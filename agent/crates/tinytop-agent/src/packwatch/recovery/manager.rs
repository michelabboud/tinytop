//! Local authority for a single manager-owned service. Never expose command
//! output (it can contain arguments) or accept an operation from configuration.
use tinytop_link::{sha256, to_hex};

pub(crate) struct Inspection {
    pub identity: String,
    pub failed_exit: Option<u64>,
    pub running: bool,
}

pub(crate) fn marker(unit: &str, url: &str, observer: &str) -> String {
    let digest = to_hex(&sha256(url.as_bytes()));
    format!("file:///tinytop/packwatch/v1/{unit}/{observer}/{digest}")
}

#[cfg(target_os = "linux")]
pub(crate) use linux::{inspect, start};

#[cfg(not(target_os = "linux"))]
pub(crate) async fn inspect(_: &str, _: &str, _: &str) -> Result<Inspection, &'static str> {
    Err("manager_unsupported")
}

#[cfg(not(target_os = "linux"))]
pub(crate) async fn start(_: &str, _: &str, _: &str, _: &str, _: u64) -> Result<(), &'static str> {
    Err("manager_unsupported")
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        collections::BTreeMap,
        fs,
        io::Read,
        os::unix::fs::{FileTypeExt, MetadataExt},
        path::{Path, PathBuf},
        process::Stdio,
        time::Duration,
    };
    use tokio::{io::AsyncReadExt, process::Command, time::timeout};

    const LIMIT: u64 = 64 * 1024;
    // A timed-out blocking read can outlive the future that queued it.
    // Keep one slot per process, held until the filesystem actually returns.
    static READER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    const DEADLINE: Duration = Duration::from_secs(3);
    const UNAVAILABLE: &str = "manager_unavailable";
    const DENIED: &str = "manager_not_authorized";
    const INVALID: &str = "manager_invalid_response";

    // Positive allowlist. Require the manager to report each property,
    // including empty relationship lists. Unknown manager versions fail closed.
    const REQUIRED: &[(&str, &str)] = &[
        ("LoadState", "loaded"),
        ("Transient", "no"),
        ("DropInPaths", ""),
        ("SourcePath", ""),
        ("NeedDaemonReload", "no"),
        ("CanStart", "yes"),
        ("RefuseManualStart", "no"),
        ("Job", ""),
        ("Restart", "no"),
        ("RestartForceExitStatus", ""),
        ("RemainAfterExit", "no"),
        ("StopWhenUnneeded", "no"),
        ("DefaultDependencies", "yes"),
        ("Slice", "app.slice"),
        ("Conflicts", "shutdown.target"),
        ("Wants", ""),
        ("BindsTo", ""),
        ("Requisite", ""),
        ("PartOf", ""),
        ("Triggers", ""),
        ("TriggeredBy", ""),
        ("UpheldBy", ""),
        ("Upholds", ""),
        ("OnFailure", ""),
        ("OnSuccess", ""),
        ("OnFailureOf", ""),
        ("OnSuccessOf", ""),
        ("BoundBy", ""),
        ("RequiredBy", ""),
        ("RequisiteOf", ""),
        ("ConsistsOf", ""),
        ("PropagatesStopTo", ""),
        ("StopPropagatedFrom", ""),
        ("PropagatesReloadTo", ""),
        ("ReloadPropagatedFrom", ""),
        ("JoinsNamespaceOf", ""),
        ("RequiresMountsFor", ""),
        ("StartLimitAction", "none"),
        ("FailureAction", "none"),
        ("SuccessAction", "none"),
        ("User", ""),
        ("DynamicUser", "no"),
    ];
    const FIELDS: &str = "Id,Names,Documentation,Type,FragmentPath,Requires,ExecStart,ActiveState,SubState,Result,MainPID,ExecMainCode,ExecMainStatus,ActiveEnterTimestampMonotonic,ActiveExitTimestampMonotonic,ExecMainExitTimestampMonotonic,ConditionResult,AssertResult";

    fn valid_target(unit: &str, url: &str, observer: &str) -> bool {
        let Some(authority) = url
            .strip_prefix("http://")
            .map(|rest| rest.split('/').next().unwrap_or_default())
        else {
            return false;
        };
        let Some((host, port)) = authority.rsplit_once(':') else {
            return false;
        };
        super::super::valid_unit(unit)
            && observer.len() == 32
            && observer
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9'|b'a'..=b'f'))
            && matches!(host, "127.0.0.1" | "[::1]")
            && port.bytes().all(|c| c.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|p| p != 0)
            && url.len() <= 2048
            && !url.contains(['?', '#', '\\'])
            && url.bytes().all(|c| c.is_ascii_graphic())
            && reqwest::Url::parse(url).is_ok()
    }

    #[derive(Clone)]
    struct Scope {
        uid: u32,
        runtime: PathBuf,
    }

    impl Scope {
        fn local(unit: &str) -> Result<Self, &'static str> {
            let status = fs::read_to_string("/proc/self/status").map_err(|_| UNAVAILABLE)?;
            let mut ids = status
                .lines()
                .find_map(|s| s.strip_prefix("Uid:"))
                .ok_or(DENIED)?
                .split_whitespace();
            let uid = ids
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or(DENIED)?;
            let cgroup = fs::read_to_string("/proc/self/cgroup").map_err(|_| UNAVAILABLE)?;
            if uid == 0
                || !ids.map(|s| s.parse::<u32>().ok()).eq([Some(uid); 3])
                || cgroup
                    .lines()
                    .any(|s| s.split('/').any(|part| part == unit))
            {
                return Err(DENIED);
            }
            let runtime = PathBuf::from(format!("/run/user/{uid}"));
            let dir = runtime.symlink_metadata().map_err(|_| UNAVAILABLE)?;
            if !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o077 != 0 {
                return Err(DENIED);
            }
            for endpoint in ["bus", "systemd/private"] {
                let socket = runtime
                    .join(endpoint)
                    .symlink_metadata()
                    .map_err(|_| UNAVAILABLE)?;
                if !socket.file_type().is_socket() || socket.uid() != uid {
                    return Err(DENIED);
                }
            }
            Ok(Self { uid, runtime })
        }

        async fn run(&self, unit: &str, start: bool) -> Result<String, &'static str> {
            let mut cmd = Command::new("/usr/bin/systemctl");
            cmd.env_clear()
                .env("LC_ALL", "C")
                .env("XDG_RUNTIME_DIR", &self.runtime)
                .args(["--user", "--no-pager", "--no-ask-password"]);
            if start {
                cmd.args(["--job-mode=fail", "--no-block", "start"]);
            } else {
                let fields = REQUIRED
                    .iter()
                    .map(|(key, _)| *key)
                    .collect::<Vec<_>>()
                    .join(",");
                cmd.args(["show", "--all"])
                    .arg(format!("--property={fields},{FIELDS}"));
            }
            let mut child = cmd
                .args(["--", unit])
                .kill_on_drop(true)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|_| UNAVAILABLE)?;
            let mut bytes = Vec::new();
            child
                .stdout
                .take()
                .ok_or(UNAVAILABLE)?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)
                .await
                .map_err(|_| UNAVAILABLE)?;
            if bytes.len() as u64 > LIMIT {
                return Err(INVALID);
            }
            if !child.wait().await.map_err(|_| UNAVAILABLE)?.success() {
                return Err(UNAVAILABLE);
            }
            String::from_utf8(bytes).map_err(|_| INVALID)
        }

        fn identity(
            &self,
            unit: &str,
            path: &str,
            permission: &str,
            exec: &str,
        ) -> Result<String, &'static str> {
            let path = Path::new(path);
            let home_unit = std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".config/systemd/user").join(unit));
            if (home_unit.as_deref() != Some(path)
                && self.runtime.join("systemd/user").join(unit) != path)
                || path.canonicalize().map_err(|_| DENIED)? != path
            {
                return Err(DENIED);
            }
            let meta = path.symlink_metadata().map_err(|_| DENIED)?;
            if !meta.is_file()
                || meta.uid() != self.uid
                || meta.mode() & 0o022 != 0
                || meta.len() > LIMIT
            {
                return Err(DENIED);
            }
            let file = fs::File::open(path).map_err(|_| DENIED)?;
            let opened = file.metadata().map_err(|_| DENIED)?;
            if opened.dev() != meta.dev()
                || opened.ino() != meta.ino()
                || opened.uid() != self.uid
                || opened.mode() & 0o022 != 0
            {
                return Err(DENIED);
            }
            let mut definition = String::new();
            file.take(LIMIT + 1)
                .read_to_string(&mut definition)
                .map_err(|_| DENIED)?;
            if definition.len() as u64 > LIMIT || !direct_service(&definition, exec, permission) {
                return Err(DENIED);
            }
            let machine = fs::read_to_string("/etc/machine-id").map_err(|_| UNAVAILABLE)?;
            if machine.trim().len() != 32 {
                return Err(UNAVAILABLE);
            }
            Ok(to_hex(&sha256(
                format!(
                    "systemd-user\0{machine}\0{}\0{}\0{permission}\0{definition}",
                    self.uid,
                    path.display()
                )
                .as_bytes(),
            )))
        }
    }

    // Intentionally narrow. No shell command construction, auxiliary hooks,
    // dependency directives, line continuations or manager prefix operators.
    fn direct_service(definition: &str, exec: &str, permission: &str) -> bool {
        let mut seen = false;
        let mut opted = false;
        for line in definition.lines().map(str::trim) {
            if line.is_empty()
                || line.starts_with(['#', ';'])
                || matches!(line, "[Unit]" | "[Service]" | "[Install]")
            {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                return false;
            };
            if value.ends_with('\\') {
                return false;
            }
            match (key.trim(), value.trim()) {
                ("Description", _)
                | ("Type", "simple" | "exec")
                | ("Restart", "no")
                | ("WantedBy", "default.target") => (),
                ("Documentation", v) if !opted && v == permission => opted = true,
                ("ExecStart", v) if !seen => {
                    let Some(program) = v.split_whitespace().next() else {
                        return false;
                    };
                    let path = Path::new(program);
                    let Ok(resolved) = path.canonicalize() else {
                        return false;
                    };
                    let Some(base) = resolved.file_name().and_then(|n| n.to_str()) else {
                        return false;
                    };
                    let (Ok(target), Ok(this)) =
                        (resolved.metadata(), fs::metadata("/proc/self/exe"))
                    else {
                        return false;
                    };
                    if !target.is_file()
                        || (target.dev(), target.ino()) == (this.dev(), this.ino())
                        || !path.is_absolute()
                        || program.contains(['%', '\\', '"', '\''])
                        || matches!(
                            base,
                            "sh" | "bash"
                                | "dash"
                                | "ash"
                                | "ksh"
                                | "zsh"
                                | "fish"
                                | "env"
                                | "busybox"
                                | "tinytop"
                        )
                        || !exec.starts_with(&format!("{{ path={program} ; "))
                    {
                        return false;
                    }
                    seen = true;
                }
                _ => return false,
            }
        }
        seen && opted
    }

    type Properties<'a> = BTreeMap<&'a str, &'a str>;

    fn verify<'a>(
        output: &'a str,
        unit: &str,
        permission: &str,
    ) -> Result<Properties<'a>, &'static str> {
        let mut p = Properties::new();
        for line in output.lines() {
            let (key, value) = line.split_once('=').ok_or(INVALID)?;
            if p.insert(key, value).is_some() {
                return Err(INVALID);
            }
        }
        if !REQUIRED.iter().all(|(k, v)| p.get(k) == Some(v))
            || p.get("Id") != Some(&unit)
            || p.get("Names") != Some(&unit)
            || p.get("Documentation") != Some(&permission)
            || !matches!(p.get("Type"), Some(&"simple" | &"exec"))
            || !matches!(
                p.get("Requires"),
                Some(&"basic.target app.slice" | &"app.slice basic.target")
            )
        {
            return Err(DENIED);
        }
        Ok(p)
    }

    fn unexpected(p: &Properties<'_>) -> Result<Option<u64>, &'static str> {
        let get = |key: &str| p.get(key).copied().ok_or(INVALID);
        let number = |key: &str| get(key)?.parse::<u64>().map_err(|_| INVALID);
        match (get("ActiveState")?, get("SubState")?, get("Result")?) {
            ("active", "running", "success") | ("inactive", "dead", _) => Ok(None),
            ("failed", "failed", "exit-code") => {
                // A requested stop leaves active state *before* the main process
                // exits, even when its shutdown handler returns a nonzero code.
                let entered = number("ActiveEnterTimestampMonotonic")?;
                let exited = number("ExecMainExitTimestampMonotonic")?;
                let left = number("ActiveExitTimestampMonotonic")?;
                Ok((entered > 0
                    && entered <= exited
                    && exited < left
                    && get("MainPID")? == "0"
                    && get("ExecMainCode")? == "1"
                    && matches!(number("ExecMainStatus")?, 1..=199)
                    && get("ConditionResult")? == "yes"
                    && get("AssertResult")? == "yes")
                    .then_some(exited))
            }
            _ => Err("manager_ineligible"),
        }
    }

    async fn checked(
        unit: &str,
        url: &str,
        observer: &str,
        expected: Option<(&str, u64)>,
    ) -> Result<Inspection, &'static str> {
        if !valid_target(unit, url, observer) {
            return Err(DENIED);
        }
        let scope = Scope::local(unit)?;
        let permission = marker(unit, url, observer);
        let output = scope.run(unit, false).await?;
        let p = verify(&output, unit, &permission)?;
        let failed_exit = unexpected(&p)?;
        let running = p.get("ActiveState") == Some(&"active");
        // A home directory may be network mounted. The deadline can abandon
        // this read-only task, never a task that can dispatch a start.
        let reader = scope.clone();
        let name = unit.to_owned();
        let path = p.get("FragmentPath").ok_or(INVALID)?.to_string();
        let exec = p.get("ExecStart").ok_or(INVALID)?.to_string();
        let grant = permission.clone();
        let permit = READER.try_acquire().map_err(|_| UNAVAILABLE)?;
        let identity = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            reader.identity(&name, &path, &grant, &exec)
        })
        .await
        .map_err(|_| UNAVAILABLE)??;
        if let Some((expected, exit)) = expected {
            if failed_exit != Some(exit) || identity != expected {
                return Err(DENIED);
            }
            // StartUnit offers no atomic failed-only predicate. Recheck after
            // filesystem I/O and never replace another queued job.
            let latest = scope.run(unit, false).await?;
            if verify(&latest, unit, &permission)? != p {
                return Err(DENIED);
            }
            scope.run(unit, true).await?;
        }
        Ok(Inspection {
            identity,
            failed_exit,
            running,
        })
    }

    pub(crate) async fn inspect(
        unit: &str,
        url: &str,
        observer: &str,
    ) -> Result<Inspection, &'static str> {
        timeout(DEADLINE, checked(unit, url, observer, None))
            .await
            .map_err(|_| "manager_timeout")?
    }

    pub(crate) async fn start(
        unit: &str,
        url: &str,
        observer: &str,
        identity: &str,
        exit: u64,
    ) -> Result<(), &'static str> {
        timeout(
            DEADLINE,
            checked(unit, url, observer, Some((identity, exit))),
        )
        .await
        .map_err(|_| "manager_timeout")??;
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const UNIT: &str = "packwatch-proof.service";
        const URL: &str = "http://127.0.0.1:8099/ready";
        const OBSERVER: &str = "11111111111111111111111111111111";

        #[test]
        fn opt_in_binds_store_and_literal_readiness_url() {
            assert!(valid_target(UNIT, URL, OBSERVER));
            assert!(valid_target(UNIT, "http://[::1]:8080/", OBSERVER));
            assert_eq!(
                marker(UNIT, URL, OBSERVER),
                "file:///tinytop/packwatch/v1/packwatch-proof.service/11111111111111111111111111111111/dadb78b45e9733723aa0a0a26ef1b29a75bac3fb032739ff9424e14af270266d"
            );
            for bad in [
                "tinytop.service",
                "-foo.service",
                "other@1.service",
                "../a.service",
                "db.socket",
                "*.service",
            ] {
                assert!(!valid_target(bad, URL, OBSERVER));
            }
            for bad in [
                "http://localhost:88/",
                "http://127.0.0.1:0",
                "http://127.0.0.1:9@host/",
                "http://127.0.0.1:9/?token",
                "http://[::1]/",
                "http://127.0.0.1:+99/",
            ] {
                assert!(!valid_target(UNIT, bad, OBSERVER));
            }
            assert!(!valid_target(UNIT, URL, "../other"));
        }

        #[test]
        fn no_implicit_grants_aliases_or_manager_side_effects() {
            let permission = marker(UNIT, URL, OBSERVER);
            let mut properties = REQUIRED.iter().copied().collect::<Properties<'_>>();
            properties.extend([
                ("Type", "simple"),
                ("Id", UNIT),
                ("Names", UNIT),
                ("Documentation", &permission),
                ("Requires", "app.slice basic.target"),
            ]);
            let report = |p: &Properties<'_>| {
                p.iter()
                    .map(|(k, v)| format!("{k}={v}\n"))
                    .collect::<String>()
            };
            let output = report(&properties);
            assert!(verify(&output, UNIT, &permission).is_ok());
            assert!(verify(&output, UNIT, &marker(UNIT, URL, &"2".repeat(32))).is_err());
            assert!(
                verify(
                    &output,
                    UNIT,
                    &marker(UNIT, "http://127.0.0.1:8099/", OBSERVER)
                )
                .is_err()
            );
            assert!(verify(&format!("{output}Job=\n"), UNIT, &permission).is_err());
            for (key, value) in [
                ("Names", "packwatch-proof.service alias.service"),
                ("Id", "alias.service"),
                ("Job", "15"),
                ("DropInPaths", "override.conf"),
                ("NeedDaemonReload", "yes"),
                ("Restart", "on-failure"),
                ("TriggeredBy", "tick.timer"),
                ("OnFailure", "repair.service"),
                ("Wants", "worker.service"),
                ("Requires", "basic.target app.slice db.service"),
                ("UpheldBy", "other.service"),
                ("FailureAction", "reboot"),
            ] {
                let mut changed = properties.clone();
                changed.insert(key, value);
                assert!(
                    verify(&report(&changed), UNIT, &permission).is_err(),
                    "{key}"
                );
            }
            properties.remove("Restart");
            assert!(verify(&report(&properties), UNIT, &permission).is_err());
        }

        #[test]
        fn require_main_process_failure_after_activation_before_stop() {
            let mut p = Properties::from([
                ("ActiveState", "failed"),
                ("SubState", "failed"),
                ("Result", "exit-code"),
                ("ExecMainCode", "1"),
                ("ExecMainStatus", "17"),
                ("MainPID", "0"),
                ("ConditionResult", "yes"),
                ("AssertResult", "yes"),
                ("ActiveEnterTimestampMonotonic", "150619248892"),
                ("ExecMainExitTimestampMonotonic", "150619773643"),
                ("ActiveExitTimestampMonotonic", "150619774133"),
            ]);
            assert_eq!(unexpected(&p), Ok(Some(150619773643)));
            let mut second = p.clone();
            second.insert("ExecMainExitTimestampMonotonic", "150619774100");
            assert_eq!(unexpected(&second), Ok(Some(150619774100)));
            for (key, value) in [
                ("ActiveExitTimestampMonotonic", "150619773642"),
                ("ActiveEnterTimestampMonotonic", "0"),
                ("ExecMainCode", "2"),
                ("ExecMainStatus", "0"),
                ("ExecMainStatus", "203"),
                ("MainPID", "128"),
                ("SubState", "auto-restart"),
                ("Result", "timeout"),
            ] {
                let mut changed = p.clone();
                changed.insert(key, value);
                assert!(!matches!(unexpected(&changed), Ok(Some(_))), "{key}");
            }
            p.extend([("ActiveState", "inactive"), ("SubState", "dead")]);
            assert_eq!(unexpected(&p), Ok(None));
        }

        #[test]
        fn fragment_must_match_loaded_executable_and_one_opt_in() {
            let permission = marker(UNIT, URL, OBSERVER);
            let definition = format!(
                "[Unit]\nDocumentation={permission}\n[Service]\nType=simple\nExecStart=/usr/bin/true\nRestart=no\n"
            );
            let exec = "{ path=/usr/bin/true ; argv[]=/usr/bin/true ; }";
            assert!(direct_service(&definition, exec, &permission));
            assert!(!direct_service(
                &definition,
                "{ path=/usr/bin/false ; }",
                &permission
            ));
            assert!(!direct_service(
                &definition.replace("/usr/bin/true", "/bin/sh"),
                "{ path=/bin/sh ; }",
                &permission
            ));
            for extra in [
                "ExecStartPost=/usr/bin/true",
                "Restart=always",
                "Documentation=other",
                "Wants=other.service",
            ] {
                assert!(!direct_service(
                    &format!("{definition}{extra}"),
                    exec,
                    &permission
                ));
            }
        }
    }
}
