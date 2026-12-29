//! Local-only bounded probes. Public results never contain targets or OS errors.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::Stdio;
use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use tinytop_collectors::process_check::{ProcessPresence, ProcessSelector, check_process};
use tokio::sync::Semaphore;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use tokio::{io::AsyncReadExt, process::Command};

const MAX_URL_BYTES: usize = 2048;
const MAX_SERVICE_BYTES: usize = 256;
#[cfg(any(target_os = "linux", target_os = "macos"))]
const MAX_SERVICE_OUTPUT_BYTES: u64 = 16 * 1024;
const MAX_TOKEN_BYTES: usize = 4096;
const TOKEN_ENV_PREFIX: &str = "TINYTOP_PACKWATCH_PROBE_";

pub(super) fn validate(check: &super::Check) -> Result<(), String> {
    if let Some(name) = &check.token_env {
        let suffix = name.strip_prefix(TOKEN_ENV_PREFIX).unwrap_or_default();
        if check.kind != "http"
            || suffix.is_empty()
            || name.len() > 128
            || !suffix
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        {
            return Err("invalid_probe_token_environment".into());
        }
    }
    match check.kind.as_str() {
        "agent" if matches!(check.target.as_str(), "" | "self" | "local") => Ok(()),
        "agent" => Err("invalid_agent_target".into()),
        "process" => ProcessSelector::parse(&check.target)
            .map(|_| ())
            .map_err(str::to_owned),
        "service" => validate_service(&check.target).map_err(str::to_owned),
        "http" => {
            if !(100..=599).contains(&check.expected) {
                return Err("invalid_expected_http_status".into());
            }
            let url = http_url(&check.target)?;
            if check.token_env.is_some()
                && url.scheme() != "https"
                && !url
                    .host_str()
                    .is_some_and(|host| matches!(host, "127.0.0.1" | "[::1]" | "localhost"))
            {
                return Err("probe_token_requires_https_or_loopback".into());
            }
            Ok(())
        }
        _ => Err("unsupported_probe_kind".into()),
    }
}

pub(super) async fn probe(check: &super::Check, timeout: Duration) -> (&'static str, String) {
    if validate(check).is_err() {
        return result("unknown", "invalid_probe_configuration");
    }
    if timeout.is_zero() {
        return result("unknown", "probe_timeout");
    }
    match tokio::time::timeout(timeout, run(check, timeout)).await {
        Ok(outcome) => outcome,
        Err(_) if check.kind == "http" => result("unhealthy", "http_timeout"),
        Err(_) => result("unknown", "probe_timeout"),
    }
}

async fn run(check: &super::Check, timeout: Duration) -> (&'static str, String) {
    match check.kind.as_str() {
        "agent" => result("healthy", "scheduler_alive"),
        "process" => process(&check.target, timeout).await,
        "service" => service(&check.target).await,
        "http" => http(check, timeout).await,
        _ => result("unknown", "unsupported_probe_kind"),
    }
}

fn result(state: &'static str, reason: &'static str) -> (&'static str, String) {
    (state, reason.to_owned())
}

async fn process(target: &str, budget: Duration) -> (&'static str, String) {
    static WORKERS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    let started = Instant::now();
    let Ok(permit) = WORKERS
        .get_or_init(|| Arc::new(Semaphore::new(1)))
        .clone()
        .acquire_owned()
        .await
    else {
        return result("unknown", "process_worker_unavailable");
    };
    let Ok(selector) = ProcessSelector::parse(target) else {
        return result("unknown", "invalid_process_selector");
    };
    let outcome = tokio::task::spawn_blocking(move || {
        // The permit belongs to the actual OS worker, even if its waiter times
        // out or is cancelled. A slow native call cannot accumulate workers.
        let _permit = permit;
        check_process(&selector, budget.saturating_sub(started.elapsed()))
    })
    .await;
    match outcome {
        Ok(ProcessPresence::Present) => result("healthy", "process_present"),
        Ok(ProcessPresence::Missing) => result("unhealthy", "process_missing"),
        Ok(ProcessPresence::NotRunning) => result("unhealthy", "process_not_running"),
        Ok(ProcessPresence::Ambiguous) => result("unknown", "process_ambiguous"),
        Ok(ProcessPresence::Inaccessible) => result("unknown", "process_inaccessible"),
        Ok(ProcessPresence::TimedOut) => result("unknown", "process_timeout"),
        Ok(ProcessPresence::Unsupported) => result("unknown", "process_unsupported"),
        Err(_) => result("unknown", "process_worker_failed"),
    }
}

fn http_url(target: &str) -> Result<reqwest::Url, &'static str> {
    if target.len() > MAX_URL_BYTES || target.chars().any(char::is_control) {
        return Err("invalid_http_url");
    }
    let url = reqwest::Url::parse(target).map_err(|_| "invalid_http_url")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err("invalid_http_url");
    }
    Ok(url)
}

async fn http(check: &super::Check, timeout: Duration) -> (&'static str, String) {
    let Ok(url) = http_url(&check.target) else {
        return result("unknown", "invalid_http_url");
    };
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        // Probes describe the configured vantage point, without ambient proxy
        // configuration moving credentials or destinations to another host.
        .no_proxy()
        .timeout(timeout)
        .connect_timeout(timeout)
        .build()
    {
        Ok(client) => client,
        Err(_) => return result("unknown", "http_client_unavailable"),
    };
    let mut request = client.get(url);
    if let Some(name) = &check.token_env {
        let token = match std::env::var(name) {
            Ok(token)
                if !token.is_empty()
                    && token.len() <= MAX_TOKEN_BYTES
                    && token.bytes().all(|byte| byte.is_ascii_graphic()) =>
            {
                token
            }
            _ => return result("unknown", "http_credential_unavailable"),
        };
        request = request.bearer_auth(token);
    }
    match request.send().await {
        // Status is sufficient for readiness. Never buffer or share a body;
        // dropping the response caps application-level body reads at zero.
        Ok(response) if response.status().as_u16() == check.expected => {
            result("healthy", "http_expected_status")
        }
        Ok(_) => result("unhealthy", "http_unexpected_status"),
        Err(error) if error.is_timeout() => result("unhealthy", "http_timeout"),
        Err(error) if error.is_builder() => result("unknown", "http_request_invalid"),
        Err(_) => result("unhealthy", "http_request_failed"),
    }
}

fn plain_service_name(target: &str) -> bool {
    !target.is_empty()
        && target.len() <= MAX_SERVICE_BYTES
        && target.as_bytes()[0].is_ascii_alphanumeric()
        && target
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'@'))
        && target != "."
        && target != ".."
}

fn validate_service(target: &str) -> Result<(), &'static str> {
    #[cfg(target_os = "linux")]
    let valid = plain_service_name(target.strip_prefix("user:").unwrap_or(target));
    #[cfg(target_os = "windows")]
    let valid = plain_service_name(target);
    #[cfg(target_os = "macos")]
    let valid = {
        let parts: Vec<_> = target.split('/').collect();
        match parts.as_slice() {
            ["system", label] => plain_service_name(label),
            ["gui", uid, label] | ["user", uid, label] => {
                !uid.is_empty()
                    && uid.parse::<u32>().is_ok()
                    && uid.bytes().all(|byte| byte.is_ascii_digit())
                    && plain_service_name(label)
            }
            _ => false,
        }
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let valid = plain_service_name(target);
    if valid {
        Ok(())
    } else {
        Err("invalid_service_identifier")
    }
}

async fn service(target: &str) -> (&'static str, String) {
    #[cfg(target_os = "linux")]
    let mut command = {
        let path = if std::path::Path::new("/usr/bin/systemctl").is_file() {
            "/usr/bin/systemctl"
        } else {
            "/bin/systemctl"
        };
        let mut command = Command::new(path);
        if target.starts_with("user:") {
            command.arg("--user");
        }
        command.args([
            "show",
            "--no-pager",
            "--property=LoadState",
            "--property=ActiveState",
            "--property=SubState",
            "--",
            target.strip_prefix("user:").unwrap_or(target),
        ]);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("/bin/launchctl");
        command.args(["print", target]);
        command
    };
    #[cfg(all(target_os = "windows", feature = "windows-collector"))]
    {
        windows_service(target).await
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        all(target_os = "windows", feature = "windows-collector")
    )))]
    {
        let _ = target;
        result("unknown", "service_unsupported")
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        command.env("LC_ALL", "C").env("LANG", "C");
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => return result("unknown", "service_manager_unavailable"),
        };
        let Some(stdout) = child.stdout.take() else {
            return result("unknown", "service_output_unavailable");
        };
        let mut output = Vec::new();
        if stdout
            .take(MAX_SERVICE_OUTPUT_BYTES + 1)
            .read_to_end(&mut output)
            .await
            .is_err()
        {
            return result("unknown", "service_output_unavailable");
        }
        if output.len() as u64 > MAX_SERVICE_OUTPUT_BYTES {
            return result("unknown", "service_output_limit");
        }
        let status = match child.wait().await {
            Ok(status) => status,
            Err(_) => return result("unknown", "service_manager_failed"),
        };
        let Ok(output) = std::str::from_utf8(&output) else {
            return result("unknown", "service_output_invalid");
        };
        #[cfg(target_os = "linux")]
        {
            linux_state(output, status.success())
        }
        #[cfg(target_os = "macos")]
        {
            macos_state(output, status.success())
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_state(output: &str, success: bool) -> (&'static str, String) {
    let property = |name: &str| output.lines().find_map(|line| line.strip_prefix(name));
    if property("LoadState=") == Some("not-found") {
        return result("unhealthy", "service_missing");
    }
    if !success {
        return result("unknown", "service_manager_inaccessible");
    }
    match (property("LoadState="), property("ActiveState=")) {
        (Some("loaded"), Some("active")) => result("healthy", "service_running"),
        (_, Some("inactive" | "failed")) => result("unhealthy", "service_not_running"),
        (_, Some("activating" | "deactivating" | "reloading" | "refreshing")) => {
            result("unknown", "service_transitioning")
        }
        _ => result("unknown", "service_state_unavailable"),
    }
}

#[cfg(all(target_os = "windows", feature = "windows-collector"))]
async fn windows_service(target: &str) -> (&'static str, String) {
    use tinytop_collectors::windows_service::{ServiceState, query};

    // The outer probe timeout bounds the wait. An unresponsive SCM call
    // retains the sole permit until it exits, even when the waiter is gone.
    // A detached thread keeps that call from blocking Tokio shutdown.
    static WORKERS: OnceLock<Arc<Semaphore>> = OnceLock::new();
    let Ok(permit) = WORKERS
        .get_or_init(|| Arc::new(Semaphore::new(1)))
        .clone()
        .acquire_owned()
        .await
    else {
        return result("unknown", "service_worker_unavailable");
    };
    let target = target.to_owned();
    let (sender, receiver) = tokio::sync::oneshot::channel();
    if std::thread::Builder::new()
        .name("packwatch-scm".into())
        .spawn(move || {
            let _permit = permit;
            if !sender.is_closed() {
                // A timeout can drop the receiver during the native call.
                let _ = sender.send(query(&target));
            }
        })
        .is_err()
    {
        return result("unknown", "service_worker_unavailable");
    }
    match receiver.await {
        Ok(ServiceState::Running) => result("healthy", "service_running"),
        Ok(ServiceState::Stopped) => result("unhealthy", "service_not_running"),
        Ok(ServiceState::Missing) => result("unhealthy", "service_missing"),
        Ok(ServiceState::Transitioning) => result("unknown", "service_transitioning"),
        Ok(ServiceState::Inaccessible) => result("unknown", "service_manager_inaccessible"),
        Ok(ServiceState::Unknown) => result("unknown", "service_state_unavailable"),
        Err(_) => result("unknown", "service_worker_failed"),
    }
}

#[cfg(any(target_os = "macos", test))]
fn macos_state(output: &str, success: bool) -> (&'static str, String) {
    if !success {
        return result("unknown", "service_manager_inaccessible");
    }
    // launchctl print contains nested jobs; only the top-level state belongs
    // to the configured service, not a nested endpoint or environment value.
    let state = output
        .lines()
        .find_map(|line| line.strip_prefix("\tstate = "));
    match state {
        Some("running") => result("healthy", "service_running"),
        Some("not running" | "exited" | "waiting") => result("unhealthy", "service_not_running"),
        _ => result("unknown", "service_state_unavailable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn check(kind: &str, target: &str) -> super::super::Check {
        super::super::Check {
            id: "fixture".into(),
            kind: kind.into(),
            target: target.into(),
            expected: 200,
            token_env: None,
            version: 1,
            enabled: true,
            privacy: Default::default(),
            interval: None,
            timeout: None,
            failures: None,
            recoveries: None,
        }
    }

    #[test]
    fn validation_rejects_credentials_commands_and_arbitrary_environment_reads() {
        for url in [
            "file:///etc/passwd",
            "http://secret:password@localhost/",
            "http://localhost/?token=secret",
            "http://localhost/#secret",
        ] {
            assert!(validate(&check("http", url)).is_err());
        }
        for name in [
            "--user",
            "worker;touch",
            "worker\n",
            "worker *",
            "../worker",
        ] {
            assert!(validate(&check("service", name)).is_err());
        }
        let mut http = check("http", "https://localhost/ready");
        http.token_env = Some("AWS_SECRET_ACCESS_KEY".into());
        assert!(validate(&http).is_err());
        http.token_env = Some("TINYTOP_PACKWATCH_PROBE_READY_TOKEN".into());
        assert!(validate(&http).is_ok());
        http.target = "http://192.168.1.10/ready".into();
        assert!(validate(&http).is_err());
    }

    #[test]
    fn service_states_do_not_manufacture_recovery_from_inaccessible_or_transitioning_services() {
        assert_eq!(
            linux_state("LoadState=loaded\nActiveState=active\n", true).0,
            "healthy"
        );
        assert_eq!(
            linux_state("LoadState=loaded\nActiveState=activating\n", true).0,
            "unknown"
        );
        assert_eq!(linux_state("LoadState=not-found\n", false).0, "unhealthy");
        assert_eq!(linux_state("ActiveState=active\n", false).0, "unknown");
        assert_eq!(macos_state("\tstate = running\n", true).0, "healthy");
        assert_eq!(macos_state("\t\tstate = running\n", true).0, "unknown");
        assert_eq!(macos_state("\tstate = running\n", false).0, "unknown");
    }

    #[cfg(all(target_os = "windows", feature = "windows-collector"))]
    #[tokio::test]
    async fn windows_service_queries_use_local_status_without_command_output() {
        let name = format!("TinyTopMissingService{}", std::process::id());
        assert_eq!(
            probe(&check("service", &name), Duration::from_secs(5)).await,
            result("unhealthy", "service_missing")
        );
    }

    #[cfg(all(target_os = "windows", not(feature = "windows-collector")))]
    #[tokio::test]
    async fn windows_service_reports_unsupported_without_the_native_adapter() {
        assert_eq!(
            probe(&check("service", "EventLog"), Duration::from_secs(1)).await,
            result("unknown", "service_unsupported")
        );
        let status = super::super::Config::default().summary();
        assert_eq!(status["service_adapter"], "unsupported");
        assert_eq!(
            status["supported_checks"],
            serde_json::json!(["agent", "http", "process"])
        );
    }

    async fn http_fixture(response: &'static [u8]) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/ready", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).await;
            let _ = stream.write_all(response).await;
        });
        (url, task)
    }

    #[tokio::test]
    async fn http_accepts_expected_status_without_waiting_for_the_body() {
        let (url, server) =
            http_fixture(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000000\r\n\r\n").await;
        assert_eq!(
            probe(&check("http", &url), Duration::from_secs(2)).await,
            result("healthy", "http_expected_status")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn http_redirects_are_not_followed_and_failures_are_sanitized() {
        let (url, server) = http_fixture(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/private-secret\r\nContent-Length: 0\r\n\r\n").await;
        assert_eq!(
            probe(&check("http", &url), Duration::from_secs(2)).await,
            result("unhealthy", "http_unexpected_status")
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn hung_http_is_bounded_and_cannot_report_healthy() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            std::future::pending::<()>().await;
            drop(stream);
        });
        assert_eq!(
            probe(&check("http", &url), Duration::from_millis(50)).await,
            result("unhealthy", "http_timeout")
        );
        server.abort();
    }

    #[tokio::test]
    async fn missing_credential_is_unknown_without_echoing_environment_or_target() {
        let mut http = check("http", "http://127.0.0.1:1/private-secret");
        http.token_env = Some("TINYTOP_PACKWATCH_PROBE_TEST_UNSET_123985591".into());
        assert_eq!(
            probe(&http, Duration::from_secs(2)).await,
            result("unknown", "http_credential_unavailable")
        );
    }
}
