//! Opt-in local health checks and peer monitoring. The telemetry database is
//! never opened by a watchdog-only agent.
use crate::writer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::File,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use tinytop_store::{database_path_from_url, packwatch::HealthStore, private_files};

mod cli;
mod hub;
mod mesh;
mod probes;
mod recovery;
mod runtime;
pub use cli::cli;

const DEFAULT_INTERVAL: u64 = 5;
const DEFAULT_TIMEOUT: u64 = 2;
const DEFAULT_FAILURES: u32 = 3;
const DEFAULT_RECOVERIES: u32 = 2;
const MAX_CHECKS: usize = 64;
const MAX_ID: usize = 48;
const MAX_CONFIG_BYTES: u64 = 256 * 1024;
const DATABASE: &str = "packwatch.sqlite";
const RUN_LOCK: &str = "runner.lock";

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
enum Profile {
    #[default]
    Monitor,
    WatchdogOnly,
    Combined,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Check {
    #[serde(default = "check_version")]
    version: u32,
    #[serde(default = "enabled")]
    enabled: bool,
    #[serde(default)]
    privacy: Privacy,
    #[serde(default)]
    interval: Option<u64>,
    #[serde(default)]
    timeout: Option<u64>,
    #[serde(default)]
    failures: Option<u32>,
    #[serde(default)]
    recoveries: Option<u32>,
    id: String,
    kind: String,
    #[serde(default)]
    target: String,
    #[serde(default = "expected_status")]
    expected: u16,
    #[serde(default)]
    token_env: Option<String>,
}
fn check_version() -> u32 {
    1
}
fn enabled() -> bool {
    true
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Privacy {
    LocalOnly,
    #[default]
    ExplicitGrant,
}
fn expected_status() -> u16 {
    200
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
struct Config {
    version: u32,
    profile: Profile,
    freshness_intervals: u32,
    failure_zone: Option<String>,
    peer_zones: std::collections::BTreeMap<String, String>,
    interval: u64,
    timeout: u64,
    failures: u32,
    recoveries: u32,
    listen: Option<SocketAddr>,
    alerts: bool,
    checks: Vec<Check>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            profile: Profile::Monitor,
            freshness_intervals: 3,
            failure_zone: None,
            peer_zones: Default::default(),
            interval: DEFAULT_INTERVAL,
            timeout: DEFAULT_TIMEOUT,
            failures: DEFAULT_FAILURES,
            recoveries: DEFAULT_RECOVERIES,
            listen: None,
            alerts: false,
            checks: vec![],
        }
    }
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

impl Config {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 || self.checks.len() > MAX_CHECKS {
            return Err("unsupported configuration version or too many checks (maximum 64)".into());
        }
        if !(2..=1200).contains(&self.interval)
            || self.timeout == 0
            || self.timeout >= self.interval
            || self.timeout > 60
            || !(1..=20).contains(&self.failures)
            || !(1..=20).contains(&self.recoveries)
        {
            return Err("interval must be 2–1200 seconds, timeout 1–60 and shorter than interval, thresholds 1–20".into());
        }
        if let Some(addr) = self.listen {
            mesh::validate_endpoint(addr).map_err(
                |_| "select a specific private LAN or loopback address and nonzero port",
            )?;
        }
        if !(2..=10).contains(&self.freshness_intervals)
            || self.interval * u64::from(self.freshness_intervals) > 3600
            || self.failure_zone.as_ref().is_some_and(|v| !valid_id(v))
            || self.peer_zones.len() > 32
            || self.peer_zones.iter().any(|(k, v)| {
                k.len() != 64
                    || !k
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    || !valid_id(v)
            })
        {
            return Err(
                "invalid failure zone, peer fingerprint or freshness (2–10 intervals, at most one hour)".into(),
            );
        }
        let mut ids = std::collections::HashSet::new();
        for check in &self.checks {
            if !valid_id(&check.id) || !ids.insert(&check.id) {
                return Err("check IDs must be unique, 1–48 ASCII letters, digits, dots, underscores or hyphens".into());
            }
            let period = check.interval.unwrap_or(self.interval);
            let timeout = check.timeout.unwrap_or(self.timeout);
            if check.version != 1
                || !(2..=1200).contains(&period)
                || !(1..=60).contains(&timeout)
                || timeout >= period
                || !(1..=20).contains(&check.failures.unwrap_or(self.failures))
                || !(1..=20).contains(&check.recoveries.unwrap_or(self.recoveries))
            {
                return Err("invalid check version, interval, timeout or thresholds".into());
            }
            probes::validate(check)?;
        }
        if serde_json::to_vec(self)
            .map_err(|_| "invalid configuration")?
            .len() as u64
            > MAX_CONFIG_BYTES
        {
            return Err("configuration exceeds 256 KiB".into());
        }
        Ok(())
    }
    fn interval(&self) -> Duration {
        Duration::from_secs(self.interval)
    }
    fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout)
    }
    fn local_freshness(&self, id: &str) -> Duration {
        Duration::from_secs(
            self.checks
                .iter()
                .find(|c| c.id == id)
                .and_then(|c| c.interval)
                .unwrap_or(self.interval),
        ) * self.freshness_intervals
    }
    fn summary(&self) -> Value {
        let service_adapter = match std::env::consts::OS {
            "windows" if cfg!(feature = "windows-collector") => "SCM",
            "linux" => "systemctl",
            "macos" => "launchctl",
            _ => "unsupported",
        };
        let mut supported_checks = vec!["agent", "http"];
        if cfg!(any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos"
        )) {
            supported_checks.push("process");
        }
        if service_adapter != "unsupported" {
            supported_checks.push("service");
        }
        json!({"failure_zone":self.failure_zone,"freshness_intervals":self.freshness_intervals,
        "platform":std::env::consts::OS,
        "startup_coverage":match std::env::consts::OS {
            "windows"=>"Interactive Scheduled Task. Verify sign-in and restart coverage.",
            "linux"=>"User systemd. Verify lingering and boot. WSL requires a running distribution.",
            "macos"=>"User LaunchAgent. Verify login and sleep coverage.",
            _=>"Manual startup. Service checks unavailable on this platform."
        },
        "service_adapter":service_adapter, "supported_checks":supported_checks,
        "profile":self.profile,"interval_seconds":self.interval,"timeout_seconds":self.timeout,
        "failures":self.failures,"recoveries":self.recoveries,"alerts":self.alerts,"mesh_enabled":self.profile!=Profile::Monitor&&self.listen.is_some(),
        "checks":self.checks.iter().map(|c|json!({"id":c.id,"kind":c.kind,"version":c.version,"privacy":c.privacy,"enabled":c.enabled,
            "interval_seconds":c.interval.unwrap_or(self.interval),"timeout_seconds":c.timeout.unwrap_or(self.timeout),
            "failures":c.failures.unwrap_or(self.failures),"recoveries":c.recoveries.unwrap_or(self.recoveries)})).collect::<Vec<_>>()})
    }
}
fn directory(url: &str) -> Result<PathBuf, String> {
    let path = database_path_from_url(url).map_err(|_| "invalid history database path")?;
    if path == Path::new(":memory:") || path.file_name().is_none() {
        return Err("PackWatch requires a filesystem database path".into());
    }
    let mut name = path.into_os_string();
    name.push(".packwatch");
    Ok(name.into())
}
fn prepare(dir: &Path) -> Result<(), String> {
    #[cfg(windows)]
    tinytop_link::windows_private::create_directory_all(dir)
        .map_err(|e| format!("creating private PackWatch directory: {e}"))?;
    #[cfg(not(windows))]
    private_files::create_private_dir_all(dir)
        .map_err(|e| format!("creating PackWatch directory: {e}"))?;
    let meta = dir.symlink_metadata().map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("PackWatch directory must be a real directory".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("PackWatch requires an owner-only directory (0700)".into());
        }
    }
    Ok(())
}
fn lock(dir: &Path, name: &str) -> Result<File, String> {
    let path = dir.join(name);
    let file = match private_files::create_private_file(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => File::options()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?,
        Err(e) => return Err(e.to_string()),
    };
    file.try_lock()
        .map_err(|e| format!("PackWatch {name} is busy: {e}"))?;
    Ok(file)
}
async fn load(store: &HealthStore) -> Result<(i64, Config), String> {
    let (rev, value) = store.config().await?;
    let config: Config =
        serde_json::from_value(value).map_err(|_| "invalid stored PackWatch configuration")?;
    config.validate()?;
    Ok((rev, config))
}
pub async fn serve(options: writer::ServeOptions) -> Result<(), Box<dyn std::error::Error>> {
    let url = &options.sqlite_url;
    if !url.contains(":memory:") {
        let dir = directory(url)?;
        if dir.join(DATABASE).try_exists()? {
            prepare(&dir)?;
            let store = HealthStore::open(&dir.join(DATABASE)).await?;
            let (_, config) = load(&store).await?;
            if config.profile != Profile::Monitor {
                let _exclusive = lock(&dir, RUN_LOCK)?;
                reconcile(&dir, &store).await?;
                let (rev, config) = load(&store).await?;
                if config.profile == Profile::Monitor {
                    return writer::serve(options).await.map_err(Into::into);
                }
                let watchdog = config.profile == Profile::WatchdogOnly;
                let runner = runtime::run(dir, store, rev, config);
                tokio::pin!(runner);
                if watchdog {
                    let signal = writer::shutdown_signal();
                    tokio::select! {result=&mut runner=>result?,()=signal=>{}}
                } else {
                    let monitor = writer::serve(options);
                    tokio::pin!(monitor);
                    tokio::select! {
                        result=&mut runner=>{result?;drop(_exclusive);monitor.await?;}
                        result=&mut monitor=>result?,
                    }
                }
                return Ok(());
            }
        }
    }
    writer::serve(options).await?;
    Ok(())
}

pub(crate) async fn dashboard_status(url: &str) -> Result<Value, String> {
    cli::status(&directory(url)?).await
}

// The trust sidecar is authoritative. Reconcile on startup, reads and runner
// ticks so interruption after its atomic rename cannot strand stale grants.
// Serialize readers of the sidecar through the SQLite commit: a late reader
// must never restore a superseded grant map.
async fn reconcile(dir: &Path, store: &HealthStore) -> Result<i64, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let _serial = loop {
        match lock(dir, "sync.lock") {
            Ok(file) => break file,
            Err(_) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(25)).await
            }
            Err(error) => return Err(error),
        }
    };
    let grants = mesh::MeshStore::new(dir.into())
        .peers()?
        .into_iter()
        .map(|p| (p.id, p.grant_id))
        .collect();
    store.reconcile_peers(&grants, runtime::now()).await
}
