//! Detection only. There is no API to supply a URL or fetch an artifact.
use std::{path::Path, sync::OnceLock, time::Duration};

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tinytop_store::{SqliteHistoryStore, update::UpdateCache};
use tokio::sync::{Mutex, watch};

const ENDPOINT: &str = "https://api.github.com/repos/michelabboud/tinytop/releases/latest";
const RELEASES: &str = "https://github.com/michelabboud/tinytop/releases/tag";
const INSTALLED: &str = env!("CARGO_PKG_VERSION");
const MAX_RESPONSE: usize = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const DAY_MS: i64 = 86_400_000;
const MAX_BACKOFF_EXPONENT: u8 = 3;
const SCHEDULE_POLL: Duration = Duration::from_secs(60);
const INVALID: &str = "GitHub did not return a valid stable TinyTop release.";
const UNAVAILABLE: &str = "Could not check GitHub. Check connectivity or try again later.";
const STORAGE: &str = "Update settings or cache unavailable.";
const UNKNOWN: &str = "Unknown installation. See the TinyTop install guide.";
const UNSUPPORTED: &str = "No TinyTop release asset for this platform.";

fn asset(os: &str, arch: &str) -> Result<&'static str, &'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Ok("tinytop-linux-x86_64"),
        ("linux", "aarch64") => Ok("tinytop-linux-aarch64"),
        ("macos", "x86_64") => Ok("tinytop-macos-x86_64"),
        ("macos", "aarch64") => Ok("tinytop-macos-aarch64"),
        ("windows", "x86_64") => Ok("tinytop-windows-x86_64.exe"),
        _ => Err(UNSUPPORTED),
    }
}

fn platform() -> Result<&'static str, &'static str> {
    asset(std::env::consts::OS, std::env::consts::ARCH)
}

// TinyTop publishes only canonical stable vMAJOR.MINOR.PATCH tags.
// Numeric ordering avoids "0.10.0" sorting below "0.9.0".
fn stable(value: &str) -> Result<[u64; 3], &'static str> {
    let mut parts = value.split('.');
    let mut version = [0; 3];
    for item in &mut version {
        let part = parts.next().ok_or(INVALID)?;
        if (part.len() > 1 && part.starts_with('0')) || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(INVALID);
        }
        *item = part.parse().map_err(|_| INVALID)?;
    }
    if parts.next().is_some() {
        return Err(INVALID);
    }
    Ok(version)
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
}

fn parse(body: &[u8], target: &str) -> Result<String, &'static str> {
    if body.len() > MAX_RESPONSE {
        return Err(INVALID);
    }
    let release: Release = serde_json::from_slice(body).map_err(|_| INVALID)?;
    if release.draft || release.prerelease {
        return Err(INVALID);
    }
    let latest = release.tag_name.strip_prefix('v').ok_or(INVALID)?;
    stable(latest)?;
    let uploaded = |name: &str| {
        release
            .assets
            .iter()
            .any(|a| a.name == name && a.state == "uploaded" && a.size > 0)
    };
    if !uploaded(target) || !uploaded(&format!("{target}.sha256")) {
        return Err("This release is missing the platform binary or checksum.");
    }
    Ok(latest.to_owned())
}

async fn lookup(#[cfg(test)] endpoint: &str) -> Result<String, &'static str> {
    let target = platform()?;
    #[cfg(not(test))]
    let endpoint = ENDPOINT;
    let client = reqwest::Client::builder()
        .user_agent("tinytop")
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| UNAVAILABLE)?;
    let mut response = client.get(endpoint).send().await.map_err(|_| UNAVAILABLE)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(UNAVAILABLE);
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_RESPONSE as u64)
    {
        return Err(INVALID);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if chunk.len() > MAX_RESPONSE - body.len() {
            return Err(INVALID);
        }
        body.extend_from_slice(&chunk);
    }
    parse(&body, target)
}

fn install_route(exe: &Path, os: &str) -> &'static str {
    let Some(dir) = exe.parent() else {
        return UNKNOWN;
    };
    let Some(prefix) = dir.parent() else {
        return UNKNOWN;
    };
    let unix_installer = matches!(os, "linux" | "macos");
    if dir.ends_with("bin") {
        if unix_installer
            && prefix
                .parent()
                .is_some_and(|p| p.ends_with("Cellar/tinytop"))
            && prefix.join("INSTALL_RECEIPT.json").is_file()
        {
            return "Homebrew: brew upgrade tinytop";
        }
        // Require an exact Cargo package and executable entry, not just ~/.cargo/bin.
        let receipt = prefix.join(".crates2.json");
        if receipt
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_RESPONSE as u64)
            && let Ok(data) = std::fs::read(receipt)
            && let Ok(value) = serde_json::from_slice::<Value>(&data)
            && value["installs"].as_object().is_some_and(|entries| {
                entries.iter().any(|(key, entry)| {
                    key.starts_with(&format!("tinytop {INSTALLED} (registry+"))
                        && entry["bins"].as_array().is_some_and(|bins| {
                            bins.iter()
                                .any(|bin| bin == "tinytop" || bin == "tinytop.exe")
                        })
                })
            })
        {
            return "Cargo: cargo install tinytop --locked";
        }
    }
    if os == "windows"
        && prefix.ends_with("apps/tinytop")
        && dir.join("manifest.json").is_file()
        && dir.join("install.json").is_file()
    {
        return "Scoop: scoop update tinytop";
    }
    if os == "windows" && prefix.ends_with("WinGet/Packages")
        && dir
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.starts_with("MichelAbboud.TinyTop_"))
        // A folder name alone cannot tell us which program WinGet manages.
        && let Some(root) = prefix.parent()
        && let Ok(linked) = root.join("Links/tinytop.exe").canonicalize()
        && exe.canonicalize().is_ok_and(|actual| actual == linked)
    {
        return "WinGet: winget upgrade MichelAbboud.TinyTop";
    }
    if unix_installer
        && let Ok(digest) = file_digest(exe)
        && dir
            .join(format!(".tinytop-install-sh-{digest}"))
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
    {
        return "install.sh: follow the upgrade instructions in the TinyTop install guide.";
    }
    UNKNOWN
}

fn file_digest(path: &Path) -> std::io::Result<String> {
    use std::{fmt::Write, io::BufRead};
    let mut file = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut digest = Sha256::new();
    loop {
        let bytes = file.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        digest.update(bytes);
        let len = bytes.len();
        file.consume(len);
    }
    let mut hex = String::new();
    for byte in digest.finalize() {
        write!(&mut hex, "{byte:02x}").expect("writing to String is infallible");
    }
    Ok(hex)
}

async fn route() -> &'static str {
    static ROUTE: OnceLock<&'static str> = OnceLock::new();
    tokio::task::spawn_blocking(|| {
        *ROUTE.get_or_init(|| {
            std::env::current_exe()
                .map(|path| install_route(&path, std::env::consts::OS))
                .unwrap_or(UNKNOWN)
        })
    })
    .await
    .unwrap_or(UNKNOWN)
}

fn describe(latest: &str, installed: &str, route: &str) -> Result<Value, &'static str> {
    let status = match stable(installed)?.cmp(&stable(latest)?) {
        std::cmp::Ordering::Less => "available",
        std::cmp::Ordering::Equal => "current",
        std::cmp::Ordering::Greater => "ahead",
    };
    Ok(
        json!({"status":status, "installed":installed, "latest":latest,
              "releaseUrl":format!("{RELEASES}/v{latest}"), "method":route}),
    )
}

pub(crate) async fn cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let as_json = match args {
        [action] if action == "check" => false,
        [action, flag] if action == "check" && flag == "--json" => true,
        _ => return Err("Usage: tinytop update check [--json]".into()),
    };
    let method = route().await;
    let result = lookup(
        #[cfg(test)]
        ENDPOINT,
    )
    .await
    .and_then(|latest| describe(&latest, INSTALLED, method));
    match result {
        Ok(info) if as_json => println!("{info}"),
        Ok(info) => {
            let label = match info["status"].as_str() {
                Some("available") => "Update available",
                Some("current") => "Up to date",
                _ => "Installed build is newer than the latest release",
            };
            println!(
                "{label}. Installed {INSTALLED}, latest {}.\n{}\n{method}",
                info["latest"].as_str().unwrap_or_default(),
                info["releaseUrl"].as_str().unwrap_or_default()
            );
        }
        Err(error) if as_json => {
            println!(
                "{}",
                json!({"status":"error", "installed":INSTALLED, "error":error, "method":method})
            );
            return Err(crate::OutputAlreadyReported.into());
        }
        Err(error) => return Err(format!("{error} Installed {INSTALLED}. {method}").into()),
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Checks {
    busy: Mutex<()>,
    #[cfg(test)]
    pub(crate) endpoint: Option<String>,
}

fn due(cache: &UpdateCache, now: i64) -> bool {
    let delay = DAY_MS << cache.failures.min(MAX_BACKOFF_EXPONENT);
    cache.last_attempt_ms <= 0
        || now < cache.last_attempt_ms
        || now - cache.last_attempt_ms >= delay
}

fn clock() -> Result<i64, &'static str> {
    crate::now_ms().map_err(|_| "System clock unavailable.")
}

fn fresh(cache: &UpdateCache, now: i64) -> bool {
    cache.failures == 0
        && cache
            .last_success_ms
            .is_some_and(|last| (0..DAY_MS).contains(&now.saturating_sub(last)))
}

impl Checks {
    pub(crate) async fn set_daily(
        &self,
        store: &SqliteHistoryStore,
        daily: bool,
    ) -> Result<(), &'static str> {
        // A disable waits for an already authorized check to finish. A scheduled
        // check obtains this same lock before it reads consent.
        let _guard = self.busy.lock().await;
        store
            .set_daily_updates_enabled(daily)
            .await
            .map_err(|_| STORAGE)
    }

    async fn cache(&self, store: &SqliteHistoryStore) -> Result<UpdateCache, &'static str> {
        let cache = store.update_cache().await.map_err(|_| STORAGE)?;
        if cache.platform == platform().unwrap_or_default() {
            Ok(cache)
        } else {
            Ok(UpdateCache::default())
        }
    }

    pub(crate) async fn status(&self, store: &SqliteHistoryStore) -> Result<Value, &'static str> {
        let daily = store.daily_updates_enabled().await.map_err(|_| STORAGE)?;
        let cache = self.cache(store).await?;
        let mut value = match cache.latest.as_deref() {
            Some(version) if fresh(&cache, clock()?) => {
                describe(version, INSTALLED, route().await)?
            }
            Some(_) => json!({"installed":INSTALLED, "status":"stale"}),
            None => json!({"installed":INSTALLED, "status":"unchecked"}),
        };
        value["daily"] = daily.into();
        value["lastSuccessMs"] = cache.last_success_ms.into();
        value["failed"] = (cache.failures > 0).into();
        Ok(value)
    }

    pub(crate) async fn check(
        &self,
        store: &SqliteHistoryStore,
        manual: bool,
    ) -> Result<(), &'static str> {
        let _guard = self
            .busy
            .try_lock()
            .map_err(|_| "An update check is already running.")?;
        if !manual && !store.daily_updates_enabled().await.map_err(|_| STORAGE)? {
            return Ok(());
        }
        let mut cache = self.cache(store).await?;
        if !manual && !due(&cache, clock()?) {
            return Ok(());
        }
        cache.platform = platform()?.to_owned();
        // Reserve the retry window before network I/O. If the process exits,
        // the request is cancelled, or the final write fails, a subsequent
        // timer tick must not turn one consent into a request every minute.
        cache.last_attempt_ms = clock()?;
        cache.failures = cache.failures.saturating_add(1);
        store.save_update_cache(&cache).await.map_err(|_| STORAGE)?;
        let latest = lookup(
            #[cfg(test)]
            self.endpoint.as_deref().unwrap_or(ENDPOINT),
        )
        .await?;
        cache.latest = Some(latest);
        cache.last_attempt_ms = clock()?;
        cache.last_success_ms = Some(cache.last_attempt_ms);
        cache.failures = 0;
        store.save_update_cache(&cache).await.map_err(|_| STORAGE)
    }

    pub(crate) async fn run(
        self: std::sync::Arc<Self>,
        store: SqliteHistoryStore,
        mut shutdown: watch::Receiver<bool>,
    ) {
        let mut timer = tokio::time::interval(SCHEDULE_POLL);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut previous_error = None;
        loop {
            tokio::select! {
                _ = shutdown.changed() => return,
                _ = timer.tick() => {
                    let error = self.check(&store, false).await.err();
                    if error != previous_error && let Some(message) = error {
                        eprintln!("TinyTop daily release check: {message}");
                    }
                    previous_error = error;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn release(target: &str) -> Value {
        json!({"tag_name":"v0.10.1","draft":false,"prerelease":false,
        "assets":[{"name":target,"size":10,"state":"uploaded"},{"name":format!("{target}.sha256"),"size":32,"state":"uploaded"}]})
    }

    #[test]
    fn update_stable_platform_assets_and_comparison() {
        for (os, arch, suffix) in [
            ("linux", "x86_64", "linux-x86_64"),
            ("linux", "aarch64", "linux-aarch64"),
            ("windows", "x86_64", "windows-x86_64.exe"),
            ("macos", "x86_64", "macos-x86_64"),
            ("macos", "aarch64", "macos-aarch64"),
        ] {
            let target = asset(os, arch).unwrap();
            assert_eq!(target, format!("tinytop-{suffix}"));
            let raw = release(target).to_string();
            assert_eq!(parse(raw.as_bytes(), target), Ok("0.10.1".into()));
            assert!(parse(raw.as_bytes(), "different").is_err());
        }
        assert!(asset("windows", "aarch64").is_err());
        for (installed, status) in [
            ("0.9.99", "available"),
            ("0.10.1", "current"),
            ("0.10.2", "ahead"),
        ] {
            assert_eq!(
                describe("0.10.1", installed, UNKNOWN).unwrap()["status"],
                status
            );
        }
        for invalid in [
            "0.0.0-beta",
            "1.0.0+private",
            "0.1.02",
            "0.2",
            "1.0.0.1",
            "1.0.+1",
            "1.0.9/other",
        ] {
            assert!(describe(invalid, INSTALLED, UNKNOWN).is_err());
        }
        for field in ["draft", "prerelease"] {
            let mut value = release("a");
            value[field] = true.into();
            assert!(parse(value.to_string().as_bytes(), "a").is_err());
        }
        for index in [0, 1] {
            let mut value = release("a");
            value["assets"].as_array_mut().unwrap().remove(index);
            assert!(parse(value.to_string().as_bytes(), "a").is_err());
        }
        assert!(parse(b"broken", "a").is_err());
        assert!(parse(&vec![b' '; MAX_RESPONSE + 1], "a").is_err());
    }

    #[test]
    fn update_provenance_requires_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("tinytop");
        std::fs::write(&exe, b"binary").unwrap();
        assert_eq!(install_route(&exe, "linux"), UNKNOWN);
        let hash = file_digest(&exe).unwrap();
        std::fs::create_dir(dir.path().join(format!(".tinytop-install-sh-{hash}"))).unwrap();
        assert!(install_route(&exe, "linux").starts_with("install.sh"));
        std::fs::write(&exe, b"new binary").unwrap();
        assert_eq!(install_route(&exe, "linux"), UNKNOWN);
    }

    #[test]
    fn update_expiry_and_failed_refresh() {
        let mut cache = UpdateCache {
            last_success_ms: Some(100),
            ..Default::default()
        };
        assert!(fresh(&cache, 100 + DAY_MS - 1));
        assert!(!fresh(&cache, 100 + DAY_MS));
        assert!(!fresh(&cache, 99));
        cache.failures = 1;
        assert!(!fresh(&cache, 101));
    }

    #[test]
    fn update_installer_os_and_ownership() {
        let dir = tempfile::tempdir().unwrap();
        let package = dir
            .path()
            .join("WinGet/Packages/MichelAbboud.TinyTop_source");
        std::fs::create_dir_all(&package).unwrap();
        let exe = package.join("tinytop.exe");
        std::fs::write(&exe, b"binary").unwrap();
        assert_eq!(install_route(&exe, "windows"), UNKNOWN);
        #[cfg(unix)]
        {
            let links = dir.path().join("WinGet/Links");
            std::fs::create_dir_all(&links).unwrap();
            std::os::unix::fs::symlink(&exe, links.join("tinytop.exe")).unwrap();
            assert!(install_route(&exe, "windows").starts_with("WinGet"));
            assert_eq!(install_route(&exe, "linux"), UNKNOWN);
        }
        let scoop = dir.path().join("apps/tinytop/1.0.0");
        std::fs::create_dir_all(&scoop).unwrap();
        let exe = scoop.join("tinytop.exe");
        std::fs::write(&exe, b"binary").unwrap();
        assert_eq!(install_route(&exe, "windows"), UNKNOWN);
        for receipt in ["manifest.json", "install.json"] {
            std::fs::write(scoop.join(receipt), b"{}").unwrap();
        }
        assert!(install_route(&exe, "windows").starts_with("Scoop"));
        assert_eq!(install_route(&exe, "macos"), UNKNOWN);
        let brew = dir.path().join("Cellar/tinytop/1.0.0");
        std::fs::create_dir_all(brew.join("bin")).unwrap();
        let exe = brew.join("bin/tinytop");
        std::fs::write(&exe, b"binary").unwrap();
        assert_eq!(install_route(&exe, "macos"), UNKNOWN);
        std::fs::write(brew.join("INSTALL_RECEIPT.json"), b"{}").unwrap();
        assert!(install_route(&exe, "macos").starts_with("Homebrew"));
        assert_eq!(install_route(&exe, "windows"), UNKNOWN);
    }

    #[tokio::test]
    async fn update_disable_serializes_with_inflight_check() {
        let tmp = tempfile::tempdir().unwrap();
        let store = SqliteHistoryStore::connect(&format!(
            "sqlite://{}",
            tmp.path().join("history.db").display()
        ))
        .await
        .unwrap();
        let checks = Checks::default();
        checks.set_daily(&store, true).await.unwrap();
        let running = checks.busy.lock().await;
        {
            let disable = checks.set_daily(&store, false);
            tokio::pin!(disable);
            tokio::select! {
                biased;
                _ = &mut disable => panic!("disable acknowledged before the current check completed"),
                _ = tokio::task::yield_now() => {}
            }
            drop(running);
            disable.await.unwrap();
        }
        assert!(!store.daily_updates_enabled().await.unwrap());
        checks.check(&store, false).await.unwrap();
        assert_eq!(store.update_cache().await.unwrap().last_attempt_ms, 0);
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn update_cli_rejects_non_check_actions_and_source_arguments() {
        for args in [
            vec![],
            vec!["install"],
            vec!["check", "--source"],
            vec!["check", "--json", "more"],
        ] {
            let args: Vec<_> = args.into_iter().map(str::to_owned).collect();
            assert!(cli(&args).await.is_err());
        }
        assert!(
            crate::help::render_subcommand("update", false)
                .unwrap()
                .contains("update check [--json]")
        );
    }

    #[tokio::test]
    async fn update_daily_opt_in_cache_and_backoff() {
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let app = axum::Router::new().route(
            "/",
            axum::routing::get(move |headers: axum::http::HeaderMap| async move {
                assert_eq!(headers["user-agent"], "tinytop");
                if count.fetch_add(1, Ordering::SeqCst) == 0 {
                    axum::Json(release(platform().unwrap()))
                } else {
                    axum::Json(json!({}))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let checks = Checks {
            endpoint: Some(format!("http://{}/", listener.local_addr().unwrap())),
            ..Default::default()
        };
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let tmp = tempfile::tempdir().unwrap();
        let store = SqliteHistoryStore::connect(&format!(
            "sqlite://{}",
            tmp.path().join("history.db").display()
        ))
        .await
        .unwrap();
        checks.check(&store, false).await.unwrap();
        assert_eq!(checks.status(&store).await.unwrap()["daily"], false);
        assert_eq!(requests.load(Ordering::SeqCst), 0);
        use tinytop_store::settings_transfer::{apply_import, export_document};
        let now = clock().unwrap();
        let settings = store.get_settings().await.unwrap();
        let mut doc = serde_json::to_value(export_document(&settings, now, INSTALLED)).unwrap();
        assert!(doc["settings"].get("dailyUpdateCheck").is_none());
        doc["settings"]["dailyUpdateCheck"] = true.into();
        apply_import(&store, &doc, now).await.unwrap();
        assert!(!store.daily_updates_enabled().await.unwrap());
        store.set_daily_updates_enabled(true).await.unwrap();
        doc["settings"]["dailyUpdateCheck"] = false.into();
        apply_import(&store, &doc, now).await.unwrap();
        assert!(store.daily_updates_enabled().await.unwrap());
        checks.check(&store, false).await.unwrap();
        checks.check(&store, false).await.unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert!(checks.check(&store, true).await.is_err());
        let cache = store.update_cache().await.unwrap();
        assert_eq!(cache.latest.as_deref(), Some("0.10.1"));
        assert_eq!(cache.failures, 1);
        assert!(!due(&cache, cache.last_attempt_ms + DAY_MS));
        assert!(due(&cache, cache.last_attempt_ms + 2 * DAY_MS));
        store.set_daily_updates_enabled(false).await.unwrap();
        assert!(!store.daily_updates_enabled().await.unwrap());
        store.close().await.unwrap();
        server.abort();
    }
}
