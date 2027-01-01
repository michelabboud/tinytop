use std::{
    collections::HashSet,
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    extract::{
        ConnectInfo, DefaultBodyLimit, Query, RawQuery, Request, State, rejection::JsonRejection,
    },
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as JsonValue, json};
use tinytop_collectors::{Collector, CollectorConfig, NativeCollector};
use tinytop_store::{
    DashboardSettings, DiskTransition, FreeBytesProvider, HistoryAlertCoverage, HistoryCoverage,
    HistoryFilesystemSample, HistoryGpuSample, HistoryMarker, HistoryMarkerType,
    HistoryOtelCoverage, HistoryPoint, HistoryPointMode, HistoryPointsQuery, HistoryProcessCapture,
    HistoryQuery, HistorySample, HistorySensorSample, ProcessHistorySource, ReplacedEnvVarName,
    SqliteHistoryStore, SysinfoFreeBytes, SystemSnapshot, apply_disk_measurement,
    otel_settings::{OTEL_INTERVAL_SEC_RANGE, OtelSettings},
    resolve_history_point_source_with_poll,
    settings_transfer::{
        ImportOutcome, apply_import, export_document, export_filename, import_marker, plan_import,
    },
};
use tokio::{
    net::TcpListener,
    sync::{Mutex, watch},
    task::JoinHandle,
};

use crate::alerts::{self, AlertRuntime};
use crate::host_guard::HostGuard;
use crate::otel::{
    METRIC_REGISTRY, MetricDescriptor, OtelPipeline, OtelStatus, build_pipeline, disable_pipeline,
    parse_otlp_headers, record_failure, record_success,
};
use crate::redact::{redact_command, redact_samples, redact_snapshot};
use crate::settings_token::{SettingsToken, constant_time_eq};

const DEFAULT_WINDOW_SECONDS: i64 = 300;
const DEFAULT_HISTORY_LIMIT: i64 = 120;
const OTEL_TICK_SECS: u64 = 5;
const OTEL_SETTINGS_ERROR_RETRY_SECS: u64 = 60;
const OTEL_EXPORT_TIMEOUT_SECS: u64 = 10;
const AUTO_EXPORT_TICK_SECS: u64 = 10;
const AUTO_EXPORT_TIMEOUT_SECS: u64 = 35;
const MAINTENANCE_INTERVAL_SECS: u64 = 30;
const SLOW_MAINTENANCE_LOG_MS: u64 = 100;
const MAX_REQUEST_BODY_BYTES: usize = 256 * 1024;
const SHUTDOWN_DRAIN_TIMEOUT_SECS: u64 = 5;

#[derive(Default)]
struct OtelSchedule {
    observed_settings: Option<OtelSettings>,
    last_attempt_ms: Option<i64>,
}

impl OtelSchedule {
    fn observe(&mut self, settings: &OtelSettings) -> bool {
        if self.observed_settings.as_ref() == Some(settings) {
            return false;
        }
        self.observed_settings = Some(settings.clone());
        self.last_attempt_ms = None;
        true
    }

    fn is_due(&self, now_ms: i64, interval_sec: i64) -> bool {
        let interval_sec = used_otel_interval_sec(interval_sec);
        let interval_ms = interval_sec.saturating_mul(1_000);
        self.last_attempt_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= interval_ms)
    }

    fn mark_attempt(&mut self, now_ms: i64) {
        self.last_attempt_ms = Some(now_ms);
    }

    fn make_immediately_due(&mut self) {
        self.last_attempt_ms = None;
    }
}

fn used_otel_interval_sec(stored_interval_sec: i64) -> i64 {
    stored_interval_sec.clamp(OTEL_INTERVAL_SEC_RANGE.0, OTEL_INTERVAL_SEC_RANGE.1)
}

fn next_tick_delay(tick: Duration, elapsed: Duration) -> Duration {
    tick.saturating_sub(elapsed)
}

#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub base_path: String,
    pub host: String,
    pub port: u16,
    pub sqlite_url: String,
    pub poll_ms: u64,
    pub dashboard_assets: DashboardAssets,
    pub embed_frame_ancestors: String,
    pub allow_remote: bool,
    pub allowed_hosts: Vec<String>,
    pub auto_port: bool,
    pub disable_mcp: bool,
    pub disable_api: bool,
    pub headless: bool,
}

pub(crate) const UI_TOKEN_HEADER: &str = "x-tinytop-ui";

pub(crate) struct InterfaceRuntime {
    mcp_setting: AtomicBool,
    external_api_setting: AtomicBool,
    /// `redactionDefault`, held here so that a response from memory honours it
    /// without a database read.
    redaction_setting: AtomicBool,
    cli_disable_mcp: bool,
    cli_disable_api: bool,
    ui_token: String,
}

impl InterfaceRuntime {
    pub(crate) fn new(
        settings: &DashboardSettings,
        cli_disable_mcp: bool,
        cli_disable_api: bool,
    ) -> Self {
        Self {
            mcp_setting: AtomicBool::new(settings.interfaces.mcp_enabled),
            external_api_setting: AtomicBool::new(settings.interfaces.external_api_enabled),
            redaction_setting: AtomicBool::new(settings.redaction_default),
            cli_disable_mcp,
            cli_disable_api,
            ui_token: generate_ui_session_token(),
        }
    }

    pub(crate) fn sync_from_settings(&self, settings: &DashboardSettings) {
        self.mcp_setting
            .store(settings.interfaces.mcp_enabled, Ordering::Relaxed);
        self.external_api_setting
            .store(settings.interfaces.external_api_enabled, Ordering::Relaxed);
        self.redaction_setting
            .store(settings.redaction_default, Ordering::Relaxed);
    }

    pub(crate) fn redacts_commands(&self) -> bool {
        self.redaction_setting.load(Ordering::Relaxed)
    }

    pub(crate) fn is_mcp_enabled(&self) -> bool {
        !self.cli_disable_mcp && self.mcp_setting.load(Ordering::Relaxed)
    }

    pub(crate) fn is_external_api_enabled(&self) -> bool {
        !self.cli_disable_api && self.external_api_setting.load(Ordering::Relaxed)
    }

    pub(crate) fn ui_token(&self) -> &str {
        &self.ui_token
    }

    pub(crate) fn has_valid_ui_token(&self, headers: &HeaderMap) -> bool {
        let Some(provided) = headers
            .get(UI_TOKEN_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
        else {
            return false;
        };
        constant_time_eq(provided.as_bytes(), self.ui_token.as_bytes())
    }
}

fn generate_ui_session_token() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let now_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut h1 = RandomState::new().build_hasher();
        h1.write_u128(now_nanos);
        h1.write_u32(std::process::id());
        let a = h1.finish().to_be_bytes();
        let mut h2 = RandomState::new().build_hasher();
        h2.write_u64(u64::from_be_bytes(a));
        h2.write_u128(now_nanos.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let b = h2.finish().to_be_bytes();
        bytes[..8].copy_from_slice(&a);
        bytes[8..].copy_from_slice(&b);
    }
    let mut hex = String::with_capacity(32);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

const AUTO_PORT_RANGE_START: u16 = 4277;
const AUTO_PORT_RANGE_END: u16 = 4324;

/// Finds the first bindable TCP port on `ip` in `4277..=4324` (skipping TinyTop's
/// reserved defaults `4274`, `4275`, and `4276`), falling back to an OS-assigned
/// ephemeral port if the range is exhausted.
pub fn find_free_port(ip: IpAddr) -> Option<u16> {
    for candidate in AUTO_PORT_RANGE_START..=AUTO_PORT_RANGE_END {
        if std::net::TcpListener::bind(SocketAddr::new(ip, candidate)).is_ok() {
            return Some(candidate);
        }
    }
    std::net::TcpListener::bind(SocketAddr::new(ip, 0))
        .ok()
        .and_then(|listener| listener.local_addr().ok())
        .map(|addr| addr.port())
}

async fn bind_listener_with_fallback(
    host: &str,
    port: u16,
    allow_remote: bool,
    auto_port: bool,
) -> Result<(TcpListener, SocketAddr), ServeError> {
    let address = resolve_bind_addr(host, port, allow_remote).map_err(ServeError::InvalidBind)?;
    match TcpListener::bind(address).await {
        Ok(listener) => {
            let local_addr = listener.local_addr()?;
            Ok((listener, local_addr))
        }
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => {
            if auto_port {
                for candidate in AUTO_PORT_RANGE_START..=AUTO_PORT_RANGE_END {
                    let alt = SocketAddr::new(address.ip(), candidate);
                    if let Ok(listener) = TcpListener::bind(alt).await {
                        let local_addr = listener.local_addr()?;
                        eprintln!(
                            "Port {port} on {host} is already in use; automatically bound free port {} instead.",
                            local_addr.port()
                        );
                        return Ok((listener, local_addr));
                    }
                }
                if let Ok(listener) = TcpListener::bind(SocketAddr::new(address.ip(), 0)).await {
                    let local_addr = listener.local_addr()?;
                    eprintln!(
                        "Port {port} on {host} is already in use; automatically bound ephemeral port {} instead.",
                        local_addr.port()
                    );
                    return Ok((listener, local_addr));
                }
            }
            Err(ServeError::PortInUse {
                host: host.to_string(),
                port,
            })
        }
        Err(error) => Err(ServeError::Io(error)),
    }
}

const EMBEDDED_DASHBOARD_ASSETS_SHA256: &str = env!("TINYTOP_DASHBOARD_ASSETS_SHA256");

/// Resolve `--host` / `HOST` into a `SocketAddr`, accepting `localhost`, IPv4,
/// and bracketed/unbracketed IPv6 literals, and refusing non-loopback binds
/// unless `allow_remote` is explicitly enabled (`C-HIGH bind`).
pub fn resolve_bind_addr(host: &str, port: u16, allow_remote: bool) -> Result<SocketAddr, String> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err("bind host must not be empty".to_string());
    }
    let ip: IpAddr = if trimmed.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        let bare = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(trimmed);
        bare.parse::<IpAddr>().map_err(|_| {
            format!(
                "invalid bind host {host:?}: expected 'localhost', an IPv4 address (e.g. 127.0.0.1), or an IPv6 address (e.g. ::1)"
            )
        })?
    };

    if !ip.is_loopback() && !allow_remote {
        return Err(format!(
            "refusing to bind non-loopback address {ip}: TinyTop has no authentication; pass --allow-remote or set TINYTOP_ALLOW_REMOTE=1 to expose it intentionally"
        ));
    }

    Ok(SocketAddr::new(ip, port))
}

#[derive(Debug, Clone)]
pub enum DashboardAssets {
    Embedded,
    Directory(PathBuf),
    Disabled,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SamplerHealth {
    #[serde(skip_serializing_if = "Option::is_none")]
    last_tick_duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_maintenance_duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_sample_at_ms: Option<i64>,
    poll_interval_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    lag_ms: Option<u64>,
}

#[derive(Debug, Clone)]
struct SamplerHealthState {
    last_tick_duration_ms: Option<u64>,
    last_maintenance_duration_ms: Option<u64>,
    last_sample_at_ms: Option<i64>,
    poll_interval_ms: u64,
}

impl SamplerHealthState {
    fn new(poll_interval_ms: u64) -> Self {
        Self {
            last_tick_duration_ms: None,
            last_maintenance_duration_ms: None,
            last_sample_at_ms: None,
            poll_interval_ms: poll_interval_ms.max(250),
        }
    }

    fn snapshot(&self, now_ms: i64) -> SamplerHealth {
        let lag_ms = self.last_sample_at_ms.map(|last_ms| {
            let age_ms = u64::try_from(now_ms.saturating_sub(last_ms).max(0)).unwrap_or(u64::MAX);
            age_ms.saturating_sub(self.poll_interval_ms)
        });
        SamplerHealth {
            last_tick_duration_ms: self.last_tick_duration_ms,
            last_maintenance_duration_ms: self.last_maintenance_duration_ms,
            last_sample_at_ms: self.last_sample_at_ms,
            poll_interval_ms: self.poll_interval_ms,
            lag_ms,
        }
    }
}

#[derive(Debug, Serialize)]
struct SnapshotEnvelope<'a> {
    #[serde(flatten)]
    snapshot: &'a SystemSnapshot,
    sampler: SamplerHealth,
    #[serde(rename = "driveSample", skip_serializing_if = "Option::is_none")]
    drive_sample: Option<DriveSample>,
}

/// A timestamped observation for consumers polling between detail ticks.
/// History and alerts receive fresh channels only, at the sampling tick.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DriveSample {
    pub(crate) captured_at_ms: i64,
    pub(crate) sensors: Vec<tinytop_types::SensorReading>,
    #[serde(skip)]
    taken_at: Instant,
}

#[derive(Default)]
struct DriveCache {
    interval: Duration,
    sample: Option<DriveSample>,
}

impl DriveSample {
    fn fresh(sensors: &[tinytop_types::SensorReading], captured_at_ms: i64) -> Option<Self> {
        let sensors: Vec<_> = sensors
            .iter()
            .filter(|s| s.stable_id.starts_with("drive-"))
            .cloned()
            .collect();
        (!sensors.is_empty()).then(|| Self {
            captured_at_ms,
            sensors,
            taken_at: Instant::now(),
        })
    }
}

#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) collector: Arc<Mutex<NativeCollector>>,
    pub(crate) completed_captures: Arc<std::sync::Mutex<CaptureCompletion>>,
    collector_config: Arc<Mutex<Option<CollectorConfig>>>,
    drive_sample: Arc<std::sync::Mutex<DriveCache>>,
    pub(crate) store: SqliteHistoryStore,
    dashboard_assets: DashboardAssets,
    pub(crate) daemon: DaemonMetadata,
    embed_frame_ancestors: String,
    pub(crate) allow_remote: bool,
    host_guard: Arc<HostGuard>,
    pub(crate) interfaces: Arc<InterfaceRuntime>,
    /// The token, or why protected HTTP writes are unavailable.
    settings_token: Arc<Result<SettingsToken, String>>,
    pub(crate) otel: Arc<Mutex<OtelStatus>>,
    pub(crate) alerts: Arc<AlertRuntime>,
    updates: Arc<crate::update::Checks>,
    pub(crate) latest_snapshot: Arc<watch::Sender<Option<Arc<SystemSnapshot>>>>,
    collection_poll_ms: u64,
    sampler_health: Arc<std::sync::Mutex<SamplerHealthState>>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct CaptureCompletion {
    pub(crate) sequence: u64,
    pub(crate) captured_at_ms: Option<i64>,
}

impl AppState {
    fn pending_drive_sample(&self, exported: Option<i64>) -> Option<DriveSample> {
        self.recent_drive_sample()
            .filter(|sample| Some(sample.captured_at_ms) != exported)
    }

    pub(crate) fn recent_drive_sample(&self) -> Option<DriveSample> {
        let cache = self.drive_sample.lock().unwrap_or_else(|p| p.into_inner());
        cache
            .sample
            .as_ref()
            .filter(|s| s.taken_at.elapsed() < cache.interval)
            .cloned()
    }

    pub(crate) fn is_mcp_enabled(&self) -> bool {
        self.interfaces.is_mcp_enabled()
    }

    pub(crate) fn is_external_api_enabled(&self) -> bool {
        self.interfaces.is_external_api_enabled()
    }

    pub(crate) fn sampler_health_snapshot(&self) -> SamplerHealth {
        let now = now_ms().unwrap_or_default();
        self.sampler_health
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .snapshot(now)
    }

    fn record_tick_health(&self, sample_at_ms: i64, duration_ms: u64) {
        let mut health = self
            .sampler_health
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        health.last_sample_at_ms = Some(sample_at_ms);
        health.last_tick_duration_ms = Some(duration_ms);
    }

    fn record_maintenance_duration(&self, duration_ms: u64) {
        let mut health = self
            .sampler_health
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        health.last_maintenance_duration_ms = Some(duration_ms);
    }

    fn record_poll_interval_ms(&self, poll_interval_ms: i64) {
        if let Ok(ms) = u64::try_from(poll_interval_ms) {
            let mut health = self
                .sampler_health
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            health.poll_interval_ms = ms.max(250);
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryParams {
    limit: Option<i64>,
    #[serde(alias = "window_seconds")]
    window_seconds: Option<i64>,
    #[serde(alias = "since_ms")]
    since_ms: Option<i64>,
    #[serde(alias = "until_ms")]
    until_ms: Option<i64>,
    #[serde(alias = "include_sensors")]
    include_sensors: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryPointsParams {
    limit: Option<i64>,
    #[serde(alias = "window_seconds")]
    window_seconds: Option<i64>,
    #[serde(alias = "since_ms")]
    since_ms: Option<i64>,
    #[serde(alias = "until_ms")]
    until_ms: Option<i64>,
    source: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryMarkersParams {
    limit: Option<i64>,
    #[serde(alias = "window_seconds")]
    window_seconds: Option<i64>,
    #[serde(alias = "since_ms")]
    since_ms: Option<i64>,
    #[serde(alias = "until_ms")]
    until_ms: Option<i64>,
    #[serde(alias = "expected_gap_ms")]
    expected_gap_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryFilesystemsParams {
    #[serde(alias = "since_ms")]
    since_ms: Option<i64>,
    #[serde(alias = "until_ms")]
    until_ms: Option<i64>,
    mount: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryGpusParams {
    #[serde(alias = "since_ms")]
    since_ms: Option<i64>,
    #[serde(alias = "until_ms")]
    until_ms: Option<i64>,
    adapter: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Clone)]
struct HistorySensorsParams {
    since_ms: Option<i64>,
    until_ms: Option<i64>,
    sensor: Option<String>,
    limit: Option<i64>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryProcessesParams {
    #[serde(alias = "since_ms")]
    since_ms: Option<i64>,
    #[serde(alias = "until_ms")]
    until_ms: Option<i64>,
    limit: Option<i64>,
}

#[derive(Debug, Serialize)]
struct HistoryResponse {
    samples: Vec<HistorySample>,
}

#[derive(Debug, Serialize)]
struct HistoryPointsResponse {
    points: Vec<HistoryPoint>,
    source: &'static str,
    #[serde(rename = "resolutionMs")]
    resolution_ms: i64,
    available: bool,
}

#[derive(Debug, Serialize)]
struct HistoryFilesystemsResponse {
    filesystems: Vec<HistoryFilesystemSample>,
}

#[derive(Debug, Serialize)]
struct HistoryGpusResponse {
    gpus: Vec<HistoryGpuSample>,
}

#[derive(Debug, Serialize)]
struct HistorySensorsResponse {
    sensors: Vec<HistorySensorSample>,
}

#[derive(Debug, Serialize)]
struct HistoryProcessesResponse {
    source: ProcessHistorySource,
    captures: Vec<HistoryProcessCapture>,
}

#[derive(Debug, Serialize)]
struct HistoryMarkersResponse {
    markers: Vec<HistoryMarker>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct ImportQuery {
    #[serde(rename = "dryRun", default)]
    dry_run: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ApplyImportResponse {
    applied: bool,
    #[serde(flatten)]
    outcome: ImportOutcome,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InterfacesVersionSummary {
    mcp_enabled: bool,
    external_api_enabled: bool,
    dashboard_enabled: bool,
    cli_disable_mcp: bool,
    cli_disable_api: bool,
}

#[derive(Debug, Serialize)]
struct VersionResponse {
    status: &'static str,
    app: &'static str,
    version: String,
    runtime: &'static str,
    component: &'static str,
    dashboard: &'static str,
    #[serde(
        rename = "dashboardAssetsSha256",
        skip_serializing_if = "Option::is_none"
    )]
    dashboard_assets_sha256: Option<&'static str>,
    capabilities: Vec<&'static str>,
    interfaces: InterfacesVersionSummary,
    daemon: DaemonMetadata,
    sampler: SamplerHealth,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    status: &'static str,
    app: &'static str,
    version: String,
    capabilities: Vec<&'static str>,
    daemon: DaemonMetadata,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DaemonMetadata {
    os: String,
    arch: String,
    /// The daemon's own process id, so the dashboard can say WHICH process is
    /// answering it. `bind` already identifies the port; together they let a
    /// reader tie the page in front of them to a process on the machine
    /// without guessing from a process list. ADR 0035.
    pid: u32,
    install: InstallMetadata,
    bind: BindMetadata,
    storage: StorageMetadata,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallMetadata {
    executable: String,
    working_directory: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct BindMetadata {
    host: String,
    port: u16,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StorageMetadata {
    sqlite_url: String,
    sqlite_path: String,
}

#[derive(Debug, Serialize)]
struct ErrorResponse {
    error: String,
}

pub async fn serve(mut options: ServeOptions) -> Result<(), ServeError> {
    let store = SqliteHistoryStore::connect(&options.sqlite_url).await?;
    let settings = match store.get_settings().await {
        Ok(settings) => settings,
        Err(error) => {
            let _ = store.close().await;
            return Err(error.into());
        }
    };

    for replaced in store.replaced_env_var_names().await.unwrap_or_default() {
        eprintln!(
            "tinytop: {} was set to {}, which is no longer accepted; using {} instead. Move the value to a TINYTOP_ variable and save its name in Settings.",
            replaced.field, replaced.stored, replaced.used
        );
    }

    let effective_headless = options.headless || settings.mode == "headless";
    if !effective_headless && settings.mode == "api-only" {
        options.dashboard_assets = DashboardAssets::Disabled;
    }

    // Bind the TCP listener before spawning background tasks (unless running
    // in true headless mode, which opens zero TCP ports) so port conflicts fail
    // immediately and `/api/version` reports the exact bound port.
    let bound_listener = if effective_headless {
        options.port = 0;
        None
    } else {
        match bind_listener_with_fallback(
            &options.host,
            options.port,
            options.allow_remote,
            options.auto_port,
        )
        .await
        {
            Ok((listener, local_address)) => {
                options.port = local_address.port();
                Some((listener, local_address))
            }
            Err(error) => {
                let _ = store.close().await;
                return Err(error);
            }
        }
    };

    // Without a listener nobody can send a settings request.
    let settings_token = if effective_headless {
        Err("TinyTop runs without a listener".to_string())
    } else {
        let sqlite_url = options.sqlite_url.clone();
        tokio::task::spawn_blocking(move || SettingsToken::load_or_create(&sqlite_url))
            .await
            .unwrap_or_else(|error| Err(format!("reading the settings token failed: {error}")))
    };
    let settings_token = Arc::new(settings_token);

    let (latest_snapshot, _) = watch::channel(None);
    let state = AppState {
        collector: Arc::new(Mutex::new(NativeCollector::default())),
        completed_captures: Arc::new(std::sync::Mutex::new(CaptureCompletion::default())),
        collector_config: Arc::new(Mutex::new(None)),
        drive_sample: Arc::default(),
        store,
        dashboard_assets: options.dashboard_assets.clone(),
        daemon: daemon_metadata(&options),
        embed_frame_ancestors: options.embed_frame_ancestors.clone(),
        allow_remote: options.allow_remote,
        host_guard: Arc::new(HostGuard::new(
            options.allow_remote,
            options.allowed_hosts.clone(),
        )),
        interfaces: Arc::new(InterfaceRuntime::new(
            &settings,
            options.disable_mcp,
            options.disable_api,
        )),
        settings_token: Arc::clone(&settings_token),
        otel: Arc::new(Mutex::new(OtelStatus::from_settings(&settings.otel))),
        alerts: Arc::new(AlertRuntime::new()),
        updates: Arc::default(),
        latest_snapshot: Arc::new(latest_snapshot),
        collection_poll_ms: options.poll_ms.max(250),
        sampler_health: Arc::new(std::sync::Mutex::new(SamplerHealthState::new(
            options.poll_ms,
        ))),
    };

    configure_collector_if_changed(&state).await;
    collect_and_store(&state).await?;
    state
        .store
        .record_event(
            now_ms()?,
            HistoryMarkerType::DaemonStart,
            if effective_headless {
                "Daemon started (headless)"
            } else {
                "Daemon started"
            },
            json!({
                "runtime": "rust",
                "component": if effective_headless {
                    "collector-headless-daemon"
                } else {
                    "collector-dashboard-daemon"
                },
                "mode": if effective_headless { "headless" } else { settings.mode.as_str() },
                "version": product_version(),
            }),
        )
        .await?;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let background_tasks = vec![
        spawn_collection_loop_with_shutdown(state.clone(), options.poll_ms, shutdown_rx.clone()),
        spawn_maintenance_loop_with_shutdown(
            state.clone(),
            Duration::from_secs(MAINTENANCE_INTERVAL_SECS),
            tinytop_store::maintenance::DEFAULT_MAINTENANCE_BUDGET,
            shutdown_rx.clone(),
        ),
        spawn_cold_export_loop_with_shutdown(state.clone(), shutdown_rx.clone()),
        spawn_disk_check_loop_with_shutdown(state.clone(), shutdown_rx.clone()),
        spawn_otel_export_loop_with_shutdown(
            state.clone(),
            Duration::from_secs(OTEL_TICK_SECS),
            shutdown_rx.clone(),
        ),
        spawn_auto_export_loop_with_shutdown(state.clone(), shutdown_rx.clone()),
        tokio::spawn(
            state
                .updates
                .clone()
                .run(state.store.clone(), shutdown_rx.clone()),
        ),
        crate::hub_link::spawn_with_collector(
            state.store.clone(),
            state.latest_snapshot.subscribe(),
            state.collector.clone(),
            state.completed_captures.clone(),
            shutdown_rx,
        ),
    ];

    let store_for_shutdown = state.store.clone();
    let stopped = shutdown_signal();
    let serve_result = if let Some((listener, local_address)) = bound_listener {
        let mcp_on = state.is_mcp_enabled();
        let api_on = state.is_external_api_enabled();
        let base_path = &options.base_path;
        let app = mounted_router(state, base_path);

        println!("TinyTop Rust daemon listening on http://{local_address}{base_path}");
        if mcp_on {
            println!("MCP Streamable HTTP endpoint: http://{local_address}{base_path}/mcp");
        } else {
            println!("MCP Streamable HTTP endpoint: disabled");
        }
        if !api_on {
            println!("External JSON API: disabled (dashboard-only mode)");
        }
        println!("History database: {}", options.sqlite_url);
        match settings_token.as_ref() {
            Ok(token) => println!(
                "Settings token: {} (print it with `tinytop token`)",
                token.path.display()
            ),
            Err(reason) => {
                eprintln!("tinytop: protected HTTP writes are unavailable: {reason}");
            }
        }

        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(stopped)
        .await
    } else {
        println!("TinyTop Rust daemon running in headless mode (no dashboard listener bound)");
        println!("History database: {}", options.sqlite_url);
        if settings.export.enabled {
            println!(
                "Auto-export: enabled (destination={}, format={}, compression={}, interval={}s)",
                settings.export.destination,
                settings.export.format,
                settings.export.compression,
                settings.export.interval_sec
            );
        }
        stopped.await;
        Ok(())
    };

    let _ = shutdown_tx.send(true);
    drain_background_tasks(
        background_tasks,
        Duration::from_secs(SHUTDOWN_DRAIN_TIMEOUT_SECS),
    )
    .await;
    let close_result = store_for_shutdown.close().await;

    serve_result?;
    close_result?;
    println!("TinyTop Rust daemon stopped cleanly.");
    Ok(())
}

// Normalize before route selection so every guard sees the same path as its handler.
fn mounted_router(state: AppState, prefix: &str) -> Router {
    if prefix.is_empty() {
        return router(state);
    }
    let guard = state.host_guard.clone();
    let prefix = prefix.to_owned();
    Router::new()
        .fallback_service(router(state))
        .layer(middleware::from_fn(
            move |mut request: Request, next: Next| {
                let prefix = prefix.clone();
                let guard = guard.clone();
                async move {
                    let path = request.uri().path();
                    if matches!(path, "/health" | "/api/version") {
                        return next.run(request).await;
                    }
                    if path == prefix && request.method() == axum::http::Method::GET {
                        if guard.check(request.method(), request.headers()).is_err() {
                            return StatusCode::FORBIDDEN.into_response();
                        }
                        let suffix = request
                            .uri()
                            .query()
                            .map(|q| format!("?{q}"))
                            .unwrap_or_default();
                        return axum::response::Redirect::permanent(&format!("{prefix}/{suffix}"))
                            .into_response();
                    }
                    let Some(inner) = path.strip_prefix(&prefix).filter(|s| s.starts_with('/'))
                    else {
                        return StatusCode::NOT_FOUND.into_response();
                    };
                    if inner.contains(['%', '\\'])
                        || inner.contains("//")
                        || inner.split('/').any(|s| matches!(s, "." | ".."))
                    {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    let Some(raw) = request.uri().path_and_query() else {
                        return StatusCode::BAD_REQUEST.into_response();
                    };
                    let Ok(uri) = raw.as_str()[prefix.len()..].parse::<axum::http::Uri>() else {
                        return StatusCode::BAD_REQUEST.into_response();
                    };
                    *request.uri_mut() = uri;
                    next.run(request).await
                }
            },
        ))
}

fn router(state: AppState) -> Router {
    let needs_token = middleware::from_fn_with_state(state.clone(), require_settings_token);
    Router::new()
        .route("/health", get(health))
        .route("/snapshot/latest", get(latest_snapshot))
        .route(
            "/snapshot/collect",
            get(collect_snapshot).route_layer(needs_token.clone()),
        )
        .route("/history", get(history))
        .route("/version", get(version))
        .route("/api/version", get(version))
        .route(
            "/api/settings",
            put(update_settings)
                .route_layer(needs_token.clone())
                .get(get_settings),
        )
        .route(
            "/api/packwatch",
            get(packwatch_status).route_layer(needs_token.clone()),
        )
        .route("/api/otel/metrics", get(get_otel_metrics))
        .route(
            "/api/updates",
            put(set_daily_checks)
                .route_layer(needs_token.clone())
                .get(update_status),
        )
        .route(
            "/api/updates/check",
            post(check_updates).route_layer(needs_token.clone()),
        )
        .route(
            "/api/alerts/test",
            post(post_alert_test).route_layer(needs_token.clone()),
        )
        .route(
            "/api/export/test",
            post(post_export_test).route_layer(needs_token.clone()),
        )
        .route("/api/settings/export", get(export_settings))
        .route(
            "/api/settings/import",
            post(import_settings).route_layer(needs_token),
        )
        .route("/api/snapshot", get(latest_snapshot))
        .route("/api/history/coverage", get(history_coverage))
        .route("/api/history/points", get(history_points))
        .route("/api/history/markers", get(history_markers))
        .route("/api/history/filesystems", get(history_filesystems))
        .route("/api/history/gpus", get(history_gpus))
        .route("/api/history/sensors", get(history_sensors))
        .route("/api/history/processes", get(history_processes))
        .route(
            "/mcp",
            post(crate::mcp::handle_post)
                .get(crate::mcp::handle_get)
                .delete(crate::mcp::handle_delete),
        )
        .route("/api/history", get(history))
        .route("/", get(static_file))
        .route("/embed", get(embed_file))
        .route("/index.html", get(static_file))
        .route("/favicon.svg", get(static_file))
        .route("/styles.css", get(static_file))
        .route("/app.js", get(static_file))
        .route("/vendor/echarts.min.js", get(static_file))
        .route("/ladder-rules.js", get(static_file))
        .fallback(route_not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            enforce_external_api_gate,
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            enforce_host_guard,
        ))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .with_state(state)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DailyChecks {
    daily: bool,
}

fn update_error(status: StatusCode, message: &str) -> Response {
    no_store((status, Json(json!({"error":message}))))
}

async fn update_status(State(state): State<AppState>) -> Response {
    match state.updates.status(&state.store).await {
        Ok(value) => no_store(Json(value)),
        Err(error) => update_error(StatusCode::SERVICE_UNAVAILABLE, error),
    }
}

async fn set_daily_checks(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(choice): Json<DailyChecks>,
) -> Response {
    if !peer.ip().is_loopback() {
        return update_error(
            StatusCode::FORBIDDEN,
            "Change update checks from the local dashboard.",
        );
    }
    if state
        .updates
        .set_daily(&state.store, choice.daily)
        .await
        .is_err()
    {
        return update_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Could not save update preferences.",
        );
    }
    update_status(State(state)).await
}

async fn check_updates(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Response {
    if !peer.ip().is_loopback() {
        return update_error(
            StatusCode::FORBIDDEN,
            "Run update checks from the local dashboard.",
        );
    }
    if let Err(error) = state.updates.check(&state.store, true).await {
        return update_error(StatusCode::SERVICE_UNAVAILABLE, error);
    }
    update_status(State(state)).await
}

fn is_external_api_gated_path(path: &str) -> bool {
    (path.starts_with("/api/") && path != "/api/version")
        || path.starts_with("/snapshot/")
        || path == "/history"
}

async fn enforce_host_guard(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    // The legacy collection GET (including its implicit HEAD) writes a sample.
    // Apply the same Origin policy as writes without changing its HTTP method.
    let guard_method = if request.uri().path() == "/snapshot/collect" {
        &axum::http::Method::POST
    } else {
        request.method()
    };
    match state.host_guard.check(guard_method, request.headers()) {
        Ok(()) => next.run(request).await,
        Err(refusal) => no_store((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: refusal.to_string(),
            }),
        )),
    }
}

/// Guards the routes that change settings, store a sample or make the daemon
/// send data to a configured address. `code` distinguishes this from the 401
/// of a proxy in front of the daemon.
async fn packwatch_status(State(state): State<AppState>) -> Response {
    match crate::packwatch::dashboard_status(&state.daemon.storage.sqlite_url).await {
        Ok(status) => no_store(Json(status)),
        Err(_) => no_store((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(
                json!({"error":"PackWatch status unavailable. Run tinytop packwatch status locally."}),
            ),
        )),
    }
}

async fn require_settings_token(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let token = match state.settings_token.as_ref() {
        Ok(token) => token,
        // Asking for a token would be useless: there is none that works.
        Err(reason) => {
            return no_store((
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "error": format!("Protected HTTP writes are unavailable: {reason}. Restart TinyTop after fixing this."),
                    "code": "settings_token_unavailable",
                })),
            ));
        }
    };
    if token.permits(request.headers()) {
        return next.run(request).await;
    }
    no_store((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "This request needs the settings token. Run `tinytop token` on this machine and send the result in the X-TinyTop-Token header.",
            "code": "settings_token_required",
        })),
    ))
}

async fn enforce_external_api_gate(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    if is_external_api_gated_path(request.uri().path())
        && !state.is_external_api_enabled()
        && !state.interfaces.has_valid_ui_token(request.headers())
    {
        return no_store((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: "External API is disabled (dashboard-only mode). Enable External API in Settings or restart without --no-api.".to_string(),
            }),
        ));
    }
    next.run(request).await
}

async fn route_not_found() -> Response {
    no_store((
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: "Not found".to_string(),
        }),
    ))
}

async fn method_not_allowed() -> Response {
    no_store((
        StatusCode::METHOD_NOT_ALLOWED,
        Json(ErrorResponse {
            error: "Method not allowed".to_string(),
        }),
    ))
}

fn json_rejection_response(rejection: JsonRejection) -> Response {
    no_store((
        rejection.status(),
        Json(ErrorResponse {
            error: rejection.body_text(),
        }),
    ))
}

async fn health(State(state): State<AppState>) -> Response {
    no_store(Json(HealthResponse {
        status: "ok",
        app: "tinytop",
        version: product_version(),
        capabilities: capabilities_for_state(&state),
        daemon: state.daemon,
    }))
}

async fn version(State(state): State<AppState>) -> Response {
    let sampler = state.sampler_health_snapshot();
    let dashboard_assets_sha256 = match state.dashboard_assets {
        DashboardAssets::Embedded => Some(EMBEDDED_DASHBOARD_ASSETS_SHA256),
        DashboardAssets::Directory(_) | DashboardAssets::Disabled => None,
    };
    let interfaces = InterfacesVersionSummary {
        mcp_enabled: state.is_mcp_enabled(),
        external_api_enabled: state.is_external_api_enabled(),
        dashboard_enabled: !matches!(state.dashboard_assets, DashboardAssets::Disabled),
        cli_disable_mcp: state.interfaces.cli_disable_mcp,
        cli_disable_api: state.interfaces.cli_disable_api,
    };
    no_store(Json(VersionResponse {
        status: "ok",
        app: "tinytop",
        version: product_version(),
        runtime: "rust",
        component: "collector-dashboard-daemon",
        dashboard: dashboard_asset_label(&state.dashboard_assets),
        dashboard_assets_sha256,
        capabilities: capabilities_for_state(&state),
        interfaces,
        daemon: state.daemon,
        sampler,
    }))
}

async fn get_settings(State(state): State<AppState>) -> Result<Response, ServeError> {
    Ok(no_store(Json(state.store.get_settings().await?)).into_response())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OtelMetricSelection {
    #[serde(flatten)]
    descriptor: MetricDescriptor,
    disabled: bool,
}

#[derive(Serialize)]
struct OtelMetricsResponse {
    metrics: Vec<OtelMetricSelection>,
    unknown: Vec<String>,
}

async fn get_otel_metrics(State(state): State<AppState>) -> Result<Response, ServeError> {
    let settings = state.store.get_settings().await?;
    let disabled = settings
        .otel
        .disabled_metrics
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let registry_names = METRIC_REGISTRY
        .iter()
        .map(|metric| metric.name)
        .collect::<HashSet<_>>();
    let metrics = METRIC_REGISTRY
        .iter()
        .copied()
        .map(|descriptor| OtelMetricSelection {
            disabled: disabled.contains(descriptor.name),
            descriptor,
        })
        .collect();
    let unknown = settings
        .otel
        .disabled_metrics
        .into_iter()
        .filter(|name| !registry_names.contains(name.as_str()))
        .collect();

    Ok(no_store(Json(OtelMetricsResponse { metrics, unknown })).into_response())
}

async fn export_settings(State(state): State<AppState>) -> Result<Response, ServeError> {
    let now = now_ms()?;
    let settings = state.store.get_settings().await?;
    let document = export_document(&settings, now, env!("CARGO_PKG_VERSION"));
    let bytes = serde_json::to_vec_pretty(&document).map_err(tinytop_store::StoreError::from)?;
    let mut response = bytes_response(bytes, "application/json");
    let disposition = format!("attachment; filename=\"{}\"", export_filename(now));
    let disposition = HeaderValue::from_str(&disposition).map_err(|error| {
        tinytop_store::StoreError::Validation(format!(
            "generated settings export filename is not a valid HTTP header: {error}"
        ))
    })?;
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, disposition);
    Ok(no_store(response))
}

async fn import_settings(
    State(state): State<AppState>,
    Query(query): Query<ImportQuery>,
    payload: Result<Json<JsonValue>, JsonRejection>,
) -> Result<Response, ServeError> {
    let Json(document) = match payload {
        Ok(payload) => payload,
        Err(rejection) => return Ok(json_rejection_response(rejection)),
    };
    let now = now_ms()?;
    if query.dry_run {
        let plan = plan_import(&state.store, &document, now).await?;
        return Ok(no_store(Json(plan)));
    }

    let outcome = apply_import(&state.store, &document, now).await?;
    state.interfaces.sync_from_settings(&outcome.settings);
    maintain_history(&state, &outcome.settings).await?;
    let (label, details) = import_marker(&outcome.changed_keys);
    state
        .store
        .record_event(now_ms()?, HistoryMarkerType::SettingsChange, label, details)
        .await?;
    configure_collector_if_changed(&state).await;
    Ok(no_store(Json(ApplyImportResponse {
        applied: true,
        outcome,
    })))
}

async fn update_settings(
    State(state): State<AppState>,
    payload: Result<Json<JsonValue>, JsonRejection>,
) -> Result<Response, ServeError> {
    let Json(payload) = match payload {
        Ok(payload) => payload,
        Err(rejection) => return Ok(json_rejection_response(rejection)),
    };
    let write = state.store.put_settings_document(&payload).await?;
    state.interfaces.sync_from_settings(&write.saved);
    maintain_history(&state, &write.saved).await?;
    let changed = DashboardSettings::changed_keys(&write.previous, &write.saved);
    state
        .store
        .record_event(
            now_ms()?,
            HistoryMarkerType::SettingsChange,
            "Settings changed",
            json!({ "changed": changed }),
        )
        .await?;
    configure_collector_if_changed(&state).await;
    Ok(no_store(Json(write.saved)).into_response())
}

async fn latest_snapshot(State(state): State<AppState>) -> Result<Response, ServeError> {
    // `serve` collects once before binding, so this is normally populated for
    // every production request; the 503 covers only a pre-collection state.
    let snapshot = state.latest_snapshot.borrow().clone();
    let mut snapshot = snapshot.ok_or(ServeError::NoSnapshotYet)?;
    if state.interfaces.redacts_commands() {
        redact_snapshot(Arc::make_mut(&mut snapshot));
    }
    // Only the timestamped envelope may show slow readings. A previous raw
    // snapshot may still be current when consent is withdrawn or the cache expires.
    if snapshot
        .sensors
        .iter()
        .any(|s| s.stable_id.starts_with("drive-"))
    {
        Arc::make_mut(&mut snapshot)
            .sensors
            .retain(|s| !s.stable_id.starts_with("drive-"));
    }
    let drive_sample = state.recent_drive_sample();
    let envelope = SnapshotEnvelope {
        drive_sample,
        snapshot: snapshot.as_ref(),
        sampler: state.sampler_health_snapshot(),
    };
    Ok(no_store(Json(envelope)).into_response())
}

async fn collect_snapshot(State(state): State<AppState>) -> Result<Response, ServeError> {
    let mut sample = collect_and_store(&state).await?;
    if state.interfaces.redacts_commands() {
        redact_snapshot(&mut sample.snapshot);
    }
    Ok(no_store(Json(sample.snapshot)).into_response())
}

async fn history(
    State(state): State<AppState>,
    Query(params): Query<HistoryParams>,
) -> Result<Response, ServeError> {
    let mut samples = state.store.read_history(history_query(params)).await?;
    if params.include_sensors == Some(false) {
        for sample in &mut samples {
            sample.snapshot.sensors.clear();
        }
    }
    if state.interfaces.redacts_commands() {
        redact_samples(&mut samples);
    }
    Ok(no_store(Json(HistoryResponse { samples })).into_response())
}

async fn history_coverage(State(state): State<AppState>) -> Result<Response, ServeError> {
    let settings = state.store.get_settings().await?;
    let mut coverage = state.store.history_coverage(&settings).await?;
    add_delivery_coverage(&state, &settings, &mut coverage).await?;
    Ok(no_store(Json(coverage)).into_response())
}

/// What the daemon knows about its own deliveries, which the store does not.
pub(crate) async fn add_delivery_coverage(
    state: &AppState,
    settings: &DashboardSettings,
    coverage: &mut HistoryCoverage,
) -> Result<(), tinytop_store::StoreError> {
    let replaced = state.store.replaced_env_var_names().await?;
    let headers_note =
        |field| replaced_headers_note(&replaced, field, |name| std::env::var_os(name).is_some());
    let status = state.otel.lock().await.clone();
    coverage.otel = Some(HistoryOtelCoverage {
        enabled: status.enabled,
        endpoint: status.endpoint,
        interval_sec: status.interval_sec,
        last_success_ms: status.last_success_ms,
        last_failure_ms: status.last_failure_ms,
        failures: status.failures,
        last_error: status.last_error,
        headers_note: headers_note("otel.headersEnvVar"),
    });
    coverage.alerts = Some(HistoryAlertCoverage {
        headers_note: headers_note("alerts.headersEnvVar"),
        ..state.alerts.coverage(&settings.alerts)
    });
    Ok(())
}

/// Alerts and metrics are sent without headers when their variable is not set.
/// That is normal for a receiver that needs none, but not when an upgrade
/// replaced the variable's name (ADR 0044).
fn replaced_headers_note(
    replaced: &[ReplacedEnvVarName],
    field: &str,
    is_set: impl Fn(&str) -> bool,
) -> Option<String> {
    let entry = replaced.iter().find(|entry| entry.field == field)?;
    (!is_set(&entry.used)).then(|| {
        format!(
            "sent without headers: the variable {} is no longer accepted and {} is not set",
            entry.stored, entry.used
        )
    })
}

/// Sends one test alert to the SAVED webhook configuration, even while alerts
/// are disabled, so an operator can verify a receiver before enabling them.
async fn post_alert_test(State(state): State<AppState>) -> Result<Response, ServeError> {
    let settings = state.store.get_settings().await?;
    if !tinytop_store::is_valid_webhook_url(&settings.alerts.webhook_url) {
        return Err(ServeError::Store(tinytop_store::StoreError::Validation(
            "alerts.webhookUrl must be an http:// or https:// URL with a host and without credentials; save a valid URL first".to_string(),
        )));
    }
    let now = now_ms()?;
    let hostname = state
        .latest_snapshot
        .borrow()
        .as_ref()
        .map(|snapshot| snapshot.identity.hostname.clone())
        .unwrap_or_else(|| "unknown".to_string());
    let payload = alerts::alert_payload(&alerts::test_event(now), &hostname);
    let result = match alerts::load_headers(&settings.alerts.headers_env_var, |name| {
        std::env::var(name).ok()
    }) {
        Ok(headers) => alerts::deliver(&settings.alerts.webhook_url, &headers, &payload).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(outcome) => {
            state.alerts.record_success(now);
            Ok(no_store(Json(json!({
                "ok": true,
                "httpStatus": outcome.http_status,
                "durationMs": outcome.duration_ms,
            })))
            .into_response())
        }
        Err(error) => {
            state.alerts.record_failure(now, &error);
            Ok(no_store((
                StatusCode::BAD_GATEWAY,
                Json(json!({ "ok": false, "error": error })),
            ))
            .into_response())
        }
    }
}

async fn post_export_test(State(state): State<AppState>) -> Result<Response, ServeError> {
    let settings = state.store.get_settings().await?;
    let mut effective = settings.export.clone();
    effective.enabled = true;
    effective.validate()?;

    let now = now_ms()?;
    let window_sec = effective.window_sec.clamp(
        tinytop_store::export_settings::EXPORT_WINDOW_SEC_RANGE.0,
        tinytop_store::export_settings::EXPORT_WINDOW_SEC_RANGE.1,
    );
    let mut samples = state
        .store
        .read_history(HistoryQuery {
            since_ms: Some(now.saturating_sub(window_sec.saturating_mul(1_000))),
            until_ms: Some(now),
            limit: Some(1_000),
        })
        .await?;
    if samples.is_empty()
        && let Some(latest) = state.latest_snapshot.borrow().clone()
    {
        samples.push(HistorySample {
            process_cpu_unreliable: false,
            captured_at_ms: now,
            snapshot: (*latest).clone(),
        });
    }
    if settings.redaction_default {
        redact_samples(&mut samples);
    }
    let hostname = samples
        .last()
        .map(|s| s.snapshot.identity.hostname.clone())
        .unwrap_or_else(|| "host".to_string());
    let payload =
        crate::exporter::encode_samples(&samples, &effective.format, &effective.compression, now)
            .map_err(|e| ServeError::Store(tinytop_store::StoreError::Validation(e)))?;

    match tokio::time::timeout(
        Duration::from_secs(AUTO_EXPORT_TIMEOUT_SECS),
        crate::exporter::push_export(&effective, &payload, &hostname, now),
    )
    .await
    {
        Ok(Ok(receipt)) => Ok(no_store(Json(json!({
            "ok": true,
            "destination": receipt.destination,
            "location": receipt.location,
            "format": effective.format,
            "compression": effective.compression,
            "samples": receipt.sample_count,
            "bytes": receipt.bytes_written,
        })))
        .into_response()),
        Ok(Err(error)) => Ok(no_store((
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": error })),
        ))
        .into_response()),
        Err(_) => Ok(no_store((
            StatusCode::GATEWAY_TIMEOUT,
            Json(json!({
                "ok": false,
                "error": format!("export timed out after {AUTO_EXPORT_TIMEOUT_SECS}s"),
            })),
        ))
        .into_response()),
    }
}

async fn history_points(
    State(state): State<AppState>,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, ServeError> {
    let params = parse_history_points_params(raw_query.as_deref())?;
    let query = history_points_query(params)?;
    let settings = state.store.get_settings().await?;
    let source = resolve_history_point_source_with_poll(
        &settings.retention_ladder,
        settings.poll_interval_ms,
        now_ms()?,
        query,
    );
    let points = state
        .store
        .read_history_points(HistoryPointsQuery { source, ..query })
        .await?;
    Ok(no_store(Json(HistoryPointsResponse {
        points,
        source: source.as_str(),
        resolution_ms: source.resolution_ms(settings.poll_interval_ms),
        available: source != HistoryPointMode::Archive
            || settings.retention_ladder.archive.queryable,
    }))
    .into_response())
}

async fn history_markers(
    State(state): State<AppState>,
    Query(params): Query<HistoryMarkersParams>,
) -> Result<Response, ServeError> {
    let expected_gap_ms = params.expected_gap_ms.unwrap_or(60_000).max(1);
    let markers = state
        .store
        .read_history_markers(history_query(params.into()), expected_gap_ms)
        .await?;
    Ok(no_store(Json(HistoryMarkersResponse { markers })).into_response())
}

async fn history_filesystems(
    State(state): State<AppState>,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, ServeError> {
    let params = parse_history_filesystems_params(raw_query.as_deref())?;
    let query = detail_history_query(params.since_ms, params.until_ms, params.limit);
    let filesystems = state
        .store
        .read_history_filesystems(query, params.mount.as_deref())
        .await?;
    Ok(no_store(Json(HistoryFilesystemsResponse { filesystems })).into_response())
}

async fn history_gpus(
    State(state): State<AppState>,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, ServeError> {
    let params = parse_history_gpus_params(raw_query.as_deref())?;
    let query = detail_history_query(params.since_ms, params.until_ms, params.limit);
    let gpus = state
        .store
        .read_history_gpus(query, params.adapter.as_deref())
        .await?;
    Ok(no_store(Json(HistoryGpusResponse { gpus })).into_response())
}

async fn history_sensors(
    State(state): State<AppState>,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, ServeError> {
    let params = parse_history_sensors_params(raw_query.as_deref())?;
    let query = detail_history_query(params.since_ms, params.until_ms, params.limit);
    let sensors = state
        .store
        .read_history_sensors(query, params.sensor.as_deref())
        .await?;
    Ok(no_store(Json(HistorySensorsResponse { sensors })).into_response())
}

async fn history_processes(
    State(state): State<AppState>,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, ServeError> {
    let params = parse_history_processes_params(raw_query.as_deref())?;
    let query = detail_history_query(params.since_ms, params.until_ms, params.limit);
    let mut history = state.store.read_history_processes(query).await?;
    if state.interfaces.redacts_commands() {
        for process in history
            .captures
            .iter_mut()
            .flat_map(|capture| &mut capture.processes)
        {
            process.command = redact_command(&process.command);
        }
    }
    Ok(no_store(Json(HistoryProcessesResponse {
        source: history.source,
        captures: history.captures,
    }))
    .into_response())
}

async fn static_file(
    State(state): State<AppState>,
    uri: axum::http::Uri,
) -> Result<Response, ServeError> {
    let Some(relative_path) = static_relative_path(uri.path()) else {
        return Err(ServeError::not_found("asset not found"));
    };

    if is_dashboard_html_path(uri.path()) {
        let mut response = dashboard_html_response(
            &state.dashboard_assets,
            relative_path,
            state.interfaces.ui_token(),
        )?;
        insert_static_frame_ancestors(&mut response);
        return Ok(response);
    }

    dashboard_asset_response(&state.dashboard_assets, relative_path)
}

/// The top-level dashboard HTML routes. These get a fixed `frame-ancestors 'self'`
/// CSP so the dashboard cannot be framed by another origin (D1). `/embed` is the
/// deliberate exception: it keeps its operator-configurable ancestors.
fn is_dashboard_html_path(path: &str) -> bool {
    matches!(path, "/" | "/index.html")
}

fn insert_static_frame_ancestors(response: &mut Response) {
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'self'"),
    );
}

async fn embed_file(
    State(state): State<AppState>,
    axum::extract::OriginalUri(_uri): axum::extract::OriginalUri,
) -> Result<Response, ServeError> {
    let mut response = dashboard_html_response(
        &state.dashboard_assets,
        Path::new("index.html"),
        state.interfaces.ui_token(),
    )?;
    insert_embed_frame_ancestors(&mut response, &state.embed_frame_ancestors);
    Ok(response)
}

fn dashboard_html_response(
    dashboard_assets: &DashboardAssets,
    relative_path: &Path,
    ui_token: &str,
) -> Result<Response, ServeError> {
    let raw_bytes = match dashboard_assets {
        DashboardAssets::Disabled => {
            return Err(ServeError::not_found("dashboard assets are disabled"));
        }
        DashboardAssets::Embedded => {
            include_bytes!("../../../assets/dashboard/index.html").to_vec()
        }
        DashboardAssets::Directory(public_dir) => {
            let path = public_dir.join(relative_path);
            std::fs::read(&path).map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => {
                    ServeError::not_found(format!("{} is missing", path.display()))
                }
                _ => ServeError::Io(error),
            })?
        }
    };
    let html = String::from_utf8_lossy(&raw_bytes);
    let meta_tag = format!("<meta name=\"tinytop-ui-token\" content=\"{ui_token}\" />");
    let injected = if let Some(idx) = html.find("</head>") {
        let mut out = String::with_capacity(html.len() + meta_tag.len() + 4);
        out.push_str(&html[..idx]);
        out.push_str("  ");
        out.push_str(&meta_tag);
        out.push('\n');
        out.push_str(&html[idx..]);
        out.into_bytes()
    } else {
        raw_bytes
    };
    Ok(no_store(bytes_response(
        injected,
        "text/html; charset=utf-8",
    )))
}

fn dashboard_asset_response(
    dashboard_assets: &DashboardAssets,
    relative_path: &Path,
) -> Result<Response, ServeError> {
    match dashboard_assets {
        DashboardAssets::Disabled => Err(ServeError::not_found("dashboard assets are disabled")),
        DashboardAssets::Embedded => embedded_response(relative_path),
        DashboardAssets::Directory(public_dir) => {
            let path = public_dir.join(relative_path);
            let bytes = std::fs::read(&path).map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => {
                    ServeError::not_found(format!("{} is missing", path.display()))
                }
                _ => ServeError::Io(error),
            })?;
            Ok(bytes_response(bytes, content_type(relative_path)))
        }
    }
}

fn embedded_response(path: &Path) -> Result<Response, ServeError> {
    let bytes = match path.to_str() {
        Some("index.html") => include_bytes!("../../../assets/dashboard/index.html").as_slice(),
        Some("favicon.svg") => include_bytes!("../../../assets/dashboard/favicon.svg").as_slice(),
        Some("styles.css") => include_bytes!("../../../assets/dashboard/styles.css").as_slice(),
        Some("app.js") => include_bytes!("../../../assets/dashboard/app.js").as_slice(),
        Some("vendor/echarts.min.js") => {
            include_bytes!("../../../assets/dashboard/vendor/echarts.min.js").as_slice()
        }
        Some("ladder-rules.js") => {
            include_bytes!("../../../assets/dashboard/ladder-rules.js").as_slice()
        }
        _ => return Err(ServeError::not_found("embedded asset not found")),
    };

    Ok(bytes_response(bytes, content_type(path)))
}

fn insert_embed_frame_ancestors(response: &mut Response, configured_ancestors: &str) {
    let ancestors = normalized_frame_ancestors(configured_ancestors);
    let policy = format!("frame-ancestors {ancestors}");
    // Fail closed (D2): if the configured value contains bytes that are illegal in
    // an HTTP header (control chars that slipped past the newline/CR check), fall
    // back to a static `'self'` policy rather than omitting the header entirely.
    // `'self'` is always a valid header value, so the CSP is never dropped. This
    // mirrors the Bun runtime, which rejects the same characters up front.
    let value = HeaderValue::from_str(&policy)
        .unwrap_or_else(|_| HeaderValue::from_static("frame-ancestors 'self'"));
    response
        .headers_mut()
        .insert(header::CONTENT_SECURITY_POLICY, value);
}

fn normalized_frame_ancestors(configured_ancestors: &str) -> &str {
    let trimmed = configured_ancestors.trim();
    if trimmed.is_empty() || trimmed.contains('\n') || trimmed.contains('\r') {
        "'self'"
    } else {
        trimmed
    }
}

fn bytes_response(bytes: impl Into<axum::body::Body>, content_type: &'static str) -> Response {
    let mut response = Response::new(bytes.into());
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub(crate) async fn collect_and_store(state: &AppState) -> Result<HistorySample, ServeError> {
    let tick_started = std::time::Instant::now();
    // Acquire before spawning so cancellation removes a queued request instead
    // of leaving behind an owned task waiting to collect.
    let mut collector = state.collector.clone().lock_owned().await;
    let capture_state = state.clone();
    // A cancelled HTTP/sampler caller must not drop the capture guard while
    // SQLite can still finish its commit. The owned task drains that operation.
    let (sample, snapshot, captured_at_ms) = tokio::spawn(async move {
        let snapshot = collector.collect()?;
        let captured_at_ms = now_ms()?;
        if let Some(sample) = DriveSample::fresh(&snapshot.sensors, captured_at_ms) {
            capture_state
                .drive_sample
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .sample = Some(sample);
        }
        capture_state
            .latest_snapshot
            .send_replace(Some(Arc::new(snapshot.clone())));
        let sample = capture_state
            .store
            .insert_snapshot(captured_at_ms, &snapshot)
            .await
            .map_err(ServeError::from)?;
        {
            let mut completed = capture_state
                .completed_captures
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            completed.sequence = completed.sequence.wrapping_add(1);
            completed.captured_at_ms = Some(captured_at_ms);
        }
        let tick_duration_ms = tick_started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        capture_state.record_tick_health(captured_at_ms, tick_duration_ms);
        // Reconfiguration acquires collector_config before collector. Release
        // this guard before returning to that path to retain its lock order.
        drop(collector);
        Ok::<_, ServeError>((sample, snapshot, captured_at_ms))
    })
    .await
    .map_err(|error| {
        ServeError::Io(io::Error::other(format!("collection task failed: {error}")))
    })??;
    configure_collector_if_changed(state).await;
    match state.store.get_settings().await {
        Ok(settings) => state.alerts.process_snapshot(
            &settings,
            &snapshot,
            captured_at_ms,
            state.collection_poll_ms,
        ),
        Err(error) => eprintln!("tinytop: alerts skipped: cannot read settings: {error}"),
    }
    Ok(sample)
}

pub(crate) fn collector_config_from(settings: &DashboardSettings) -> CollectorConfig {
    // Store reads validate both settings; these fallbacks preserve safe
    // invariants if a future caller bypasses that validated-read boundary.
    let top_process_count = usize::try_from(settings.top_process_count)
        .unwrap_or(1)
        .max(1);
    let filesystems_interval = Duration::from_secs(
        u64::try_from(settings.retention_ladder.detail_interval_sec)
            .unwrap_or(60)
            .max(1),
    );
    CollectorConfig {
        top_process_count,
        filesystems_interval,
        thermal_enabled: settings.thermal.enabled,
        thermal_extra_chips: settings.thermal.extra_chips.clone(),
        drive_nvme: settings.drive_temps.nvme,
        drive_sata: settings.drive_temps.sata,
        fan_chips: if settings.fans.enabled {
            settings.fans.chips.clone()
        } else {
            Vec::new()
        },
        include_container_mounts: settings.filesystems.include_container_mounts,
    }
}

async fn configure_collector_if_changed(state: &AppState) {
    // Lock order is collector_config -> collector. Collection takes only the
    // collector lock, so no reverse acquisition path exists.
    // The settings read stays inside this guard so racing callers converge on
    // the newest persisted row (ADR 0031).
    let mut applied = state.collector_config.lock().await;
    let settings = match state.store.get_settings().await {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("tinytop: failed to read settings while configuring collector: {error}");
            return;
        }
    };
    state.record_poll_interval_ms(settings.poll_interval_ms);
    state.interfaces.sync_from_settings(&settings);
    let desired = collector_config_from(&settings);
    if applied.as_ref() == Some(&desired) {
        return;
    }
    let mut collector = state.collector.lock().await;
    if applied.as_ref().is_none_or(|current| {
        current.drive_sata != desired.drive_sata
            || current.drive_nvme != desired.drive_nvme
            || current.filesystems_interval != desired.filesystems_interval
    }) {
        *state.drive_sample.lock().unwrap_or_else(|p| p.into_inner()) = DriveCache {
            interval: desired
                .filesystems_interval
                .max(Duration::from_millis(state.collection_poll_ms)),
            sample: None,
        };
    }
    collector.configure(desired.clone());
    *applied = Some(desired);
}

async fn wait_or_shutdown<F: std::future::Future>(
    fut: F,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    if *shutdown.borrow() {
        return true;
    }
    tokio::select! {
        _ = fut => *shutdown.borrow(),
        changed = shutdown.changed() => changed.is_err() || *shutdown.borrow(),
    }
}

async fn drain_background_tasks(tasks: Vec<JoinHandle<()>>, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    for mut handle in tasks {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            handle.abort();
            let _ = handle.await;
            continue;
        }
        if tokio::time::timeout(remaining, &mut handle).await.is_err() {
            handle.abort();
            let _ = handle.await;
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn spawn_otel_export_loop(state: AppState, tick: Duration) -> JoinHandle<()> {
    let (keep_alive, shutdown) = watch::channel(false);
    tokio::spawn(async move {
        let _keep_alive = keep_alive;
        run_otel_export_loop(state, tick, shutdown).await;
    })
}

fn spawn_otel_export_loop_with_shutdown(
    state: AppState,
    tick: Duration,
    shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(run_otel_export_loop(state, tick, shutdown))
}

async fn run_otel_export_loop(
    state: AppState,
    tick: Duration,
    mut shutdown: watch::Receiver<bool>,
) {
    let latest_snapshot = state.latest_snapshot.subscribe();
    let mut pipeline: Option<OtelPipeline> = None;
    let mut schedule = OtelSchedule::default();
    let mut exported_drive_ms = None;
    let mut last_warn_ms: Option<i64> = None;

    // Lock invariant: no `.await`, pipeline shutdown, or store call may run
    // while a `state.otel` status guard is alive.
    loop {
        if *shutdown.borrow() {
            break;
        }
        let iteration_started = Instant::now();
        let mut settings = match state.store.get_settings().await {
            Ok(settings) => settings.otel,
            Err(error) => {
                eprintln!("otel export skipped: cannot read settings: {error}");
                if wait_or_shutdown(
                    tokio::time::sleep(Duration::from_secs(OTEL_SETTINGS_ERROR_RETRY_SECS)),
                    &mut shutdown,
                )
                .await
                {
                    break;
                }
                continue;
            }
        };
        // The store validates 5..=3600 on every read. This belt-and-braces clamp
        // keeps sleep arithmetic inside that range; the warning is reachable only
        // if a future change breaks the validated-read invariant.
        let stored_interval_sec = settings.interval_sec;
        let interval_sec = used_otel_interval_sec(stored_interval_sec);
        if interval_sec != stored_interval_sec {
            eprintln!(
                "otel export interval out of range: stored {stored_interval_sec} seconds; using {interval_sec} seconds (validated range 5..=3600)"
            );
        }
        settings.interval_sec = interval_sec;

        let settings_changed = schedule.observe(&settings);
        if settings_changed && let Some(existing) = pipeline.take() {
            existing.shutdown_best_effort(Duration::from_secs(OTEL_EXPORT_TIMEOUT_SECS));
        }

        if !settings.enabled {
            if let Some(existing) = pipeline.take() {
                existing.shutdown_best_effort(Duration::from_secs(OTEL_EXPORT_TIMEOUT_SECS));
            }
            {
                let mut status = state.otel.lock().await;
                disable_pipeline(&mut status, &settings);
            }
            if wait_or_shutdown(tokio::time::sleep(tick), &mut shutdown).await {
                break;
            }
            continue;
        }

        {
            let mut status = state.otel.lock().await;
            status.enabled = true;
            status.endpoint.clone_from(&settings.endpoint);
            status.interval_sec = settings.interval_sec;
        }

        let now = match now_ms() {
            Ok(now) => now,
            Err(error) => {
                eprintln!("otel export skipped: cannot read clock: {error}");
                if wait_or_shutdown(tokio::time::sleep(tick), &mut shutdown).await {
                    break;
                }
                continue;
            }
        };
        let due = schedule.is_due(now, settings.interval_sec);

        if pipeline.is_none() && due {
            let snapshot = latest_snapshot.borrow().clone();
            if let Some(snapshot) = snapshot {
                schedule.mark_attempt(now);
                let build_result = std::env::var(&settings.headers_env_var)
                    .ok()
                    .as_deref()
                    .map_or_else(
                        || parse_otlp_headers(None),
                        |value| parse_otlp_headers(Some(value)),
                    )
                    .and_then(|headers| {
                        build_pipeline(
                            &settings,
                            headers,
                            &snapshot.identity.hostname,
                            Duration::from_secs(OTEL_EXPORT_TIMEOUT_SECS),
                        )
                    });
                match build_result {
                    Ok(built) => {
                        pipeline = Some(built);
                        schedule.make_immediately_due();
                    }
                    Err(error) => {
                        let warning_due = {
                            let mut status = state.otel.lock().await;
                            record_failure(&mut status, &mut last_warn_ms, now, &error)
                        };
                        if warning_due {
                            eprintln!("otel export failed: {}: {error}", settings.endpoint);
                        }
                    }
                }
            }
        }

        let now = now_ms().unwrap_or(now);
        let due = schedule.is_due(now, settings.interval_sec);
        let snapshot = latest_snapshot.borrow().clone();
        if due
            && let Some(current) = pipeline.as_ref()
            && let Some(snapshot) = snapshot
        {
            let attempt_started_ms = now;
            schedule.mark_attempt(attempt_started_ms);
            // Sampling and OTLP clocks are independent. Never re-read a disk for an export.
            let pending = state.pending_drive_sample(exported_drive_ms);
            let drives = pending
                .as_ref()
                .map_or(&[][..], |sample| sample.sensors.as_slice());
            let result = current
                .collect_and_export(&snapshot, &settings, drives)
                .await;
            if result.is_ok()
                && let Some(sample) = pending
            {
                exported_drive_ms = Some(sample.captured_at_ms);
            }
            let completed_ms = now_ms().unwrap_or(attempt_started_ms);
            match result {
                Ok(()) => {
                    let recovered = {
                        let mut status = state.otel.lock().await;
                        record_success(&mut status, completed_ms)
                    };
                    if recovered {
                        eprintln!("otel export recovered: {}", settings.endpoint);
                    }
                }
                Err(error) => {
                    let warning_due = {
                        let mut status = state.otel.lock().await;
                        record_failure(&mut status, &mut last_warn_ms, completed_ms, &error)
                    };
                    if warning_due {
                        eprintln!("otel export failed: {}: {error}", settings.endpoint);
                    }
                }
            }
        }

        if wait_or_shutdown(
            tokio::time::sleep(next_tick_delay(tick, iteration_started.elapsed())),
            &mut shutdown,
        )
        .await
        {
            break;
        }
    }

    if let Some(existing) = pipeline.take() {
        existing.shutdown_best_effort(Duration::from_secs(OTEL_EXPORT_TIMEOUT_SECS));
    }
}

fn log_maintenance_report(report: &tinytop_store::maintenance::MaintenanceReport) {
    if report.has_work() || report.budget_exhausted || report.duration_ms >= SLOW_MAINTENANCE_LOG_MS
    {
        eprintln!(
            "history maintenance info: duration_ms={} budget_exhausted={} promoted_l3={} promoted_l4={} pruned={:?} detail_pruned={} fast_pruned={} orphans={} expired_l4={} archived_l4={}",
            report.duration_ms,
            report.budget_exhausted,
            report.promoted_l3,
            report.promoted_l4,
            report.pruned,
            report.detail_rows_pruned,
            report.process_fast_rows,
            report.orphan_commands,
            report.expired_l4,
            report.archived_l4,
        );
    }
}

async fn maintain_history(
    state: &AppState,
    settings: &DashboardSettings,
) -> Result<(), ServeError> {
    let now = now_ms()?;
    let report = match tinytop_store::maintenance::maintain(&state.store, settings, now).await {
        Ok(report) => report,
        Err(error) => {
            state.record_maintenance_duration(error.report.duration_ms);
            eprintln!(
                "history maintenance completed with an error in {} ms: {error}; partial report: {:?}",
                error.report.duration_ms, error.report
            );
            return Ok(());
        }
    };
    state.record_maintenance_duration(report.duration_ms);
    log_maintenance_report(&report);
    Ok(())
}

async fn maintain_history_with_budget(
    state: &AppState,
    settings: &DashboardSettings,
    budget: Duration,
) -> Result<(), ServeError> {
    let now = now_ms()?;
    let report = match tinytop_store::maintenance::maintain_with_budget(
        &state.store,
        settings,
        now,
        budget,
    )
    .await
    {
        Ok(report) => report,
        Err(error) => {
            state.record_maintenance_duration(error.report.duration_ms);
            eprintln!(
                "history maintenance completed with an error in {} ms: {error}; partial report: {:?}",
                error.report.duration_ms, error.report
            );
            return Ok(());
        }
    };
    state.record_maintenance_duration(report.duration_ms);
    log_maintenance_report(&report);
    Ok(())
}

async fn run_scheduled_maintenance(state: &AppState, budget: Duration) -> Result<(), ServeError> {
    let settings = state.store.get_settings().await?;
    state.interfaces.sync_from_settings(&settings);
    maintain_history_with_budget(state, &settings, budget).await
}

fn spawn_maintenance_loop_with_shutdown(
    state: AppState,
    interval_duration: Duration,
    budget: Duration,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    let interval_duration = interval_duration.max(Duration::from_millis(10));
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(interval_duration);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        if wait_or_shutdown(interval.tick(), &mut shutdown).await {
            return;
        }
        loop {
            if wait_or_shutdown(interval.tick(), &mut shutdown).await {
                break;
            }
            if let Err(error) = run_scheduled_maintenance(&state, budget).await {
                eprintln!("scheduled maintenance failed: {error}");
            }
        }
    })
}

#[cfg(test)]
fn spawn_maintenance_loop_with<F, Fut>(
    interval_duration: Duration,
    skip_initial_tick: bool,
    mut step: F,
) -> JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let interval_duration = interval_duration.max(Duration::from_millis(10));
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(interval_duration);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        if skip_initial_tick {
            interval.tick().await;
        }
        loop {
            interval.tick().await;
            step().await;
        }
    })
}

#[cfg(test)]
fn spawn_collection_loop(state: AppState, poll_ms: u64) -> JoinHandle<()> {
    let (keep_alive, shutdown) = watch::channel(false);
    tokio::spawn(async move {
        let _keep_alive = keep_alive;
        run_collection_loop(state, poll_ms, shutdown).await;
    })
}

fn spawn_collection_loop_with_shutdown(
    state: AppState,
    poll_ms: u64,
    shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(run_collection_loop(state, poll_ms, shutdown))
}

async fn run_collection_loop(state: AppState, poll_ms: u64, mut shutdown: watch::Receiver<bool>) {
    let interval_ms = poll_ms.max(250);
    let mut interval = tokio::time::interval(Duration::from_millis(interval_ms));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        if wait_or_shutdown(interval.tick(), &mut shutdown).await {
            break;
        }
        if let Err(error) = collect_and_store(&state).await {
            eprintln!("scheduled collection failed: {error}");
        }
    }
}

fn spawn_disk_check_loop_with_shutdown(
    state: AppState,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if *shutdown.borrow() {
                break;
            }
            let settings = match state.store.get_settings().await {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("disk check skipped: cannot read settings: {error}");
                    if wait_or_shutdown(tokio::time::sleep(Duration::from_secs(60)), &mut shutdown)
                        .await
                    {
                        break;
                    }
                    continue;
                }
            };
            let dir = match state.store.database_path().parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
                _ => PathBuf::from("."),
            };
            let measurement_dir = dir.clone();
            let measurement = match tokio::task::spawn_blocking(move || {
                SysinfoFreeBytes.free_bytes(&measurement_dir)
            })
            .await
            {
                Ok(measurement) => measurement,
                Err(error) => Err(io::Error::other(format!(
                    "disk measurement task failed: {error}"
                ))),
            };
            match now_ms() {
                Ok(now) => {
                    match apply_disk_measurement(
                        &state.store,
                        &dir,
                        measurement,
                        &settings.retention_ladder,
                        now,
                    )
                    .await
                    {
                        Ok(report) if report.transition != DiskTransition::Unchanged => eprintln!(
                            "disk check info: {:?}: free {} vs minFreeBytes {} at {}",
                            report.transition,
                            report.free_bytes,
                            report.min_free_bytes,
                            report.path.display()
                        ),
                        Ok(_) => {}
                        Err(error) => eprintln!("disk check completed with an error: {error}"),
                    }
                }
                Err(error) => eprintln!("disk check completed with an error: {error}"),
            }
            // Keep this defensive clamp aligned with RetentionLadder::validate's 5..=1_440 range;
            // the persisted document may have been edited outside the validated settings API.
            let stored_interval_minutes = settings.retention_ladder.disk_check.interval_minutes;
            let interval_minutes = stored_interval_minutes.clamp(5, 1_440);
            if interval_minutes != stored_interval_minutes {
                eprintln!(
                    "disk check interval out of range: stored {stored_interval_minutes} minutes; using {interval_minutes} minutes (validated range 5..=1440)"
                );
            }
            if wait_or_shutdown(
                tokio::time::sleep(Duration::from_secs(interval_minutes as u64 * 60)),
                &mut shutdown,
            )
            .await
            {
                break;
            }
        }
    })
}

fn spawn_cold_export_loop_with_shutdown(
    state: AppState,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        if wait_or_shutdown(tokio::time::sleep(Duration::from_secs(60)), &mut shutdown).await {
            return;
        }
        let mut interval = tokio::time::interval(Duration::from_secs(3_600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            if wait_or_shutdown(interval.tick(), &mut shutdown).await {
                break;
            }
            let settings = match state.store.get_settings().await {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("cold export completed with an error: {error}");
                    continue;
                }
            };
            if !settings.retention_ladder.archive.cold {
                continue;
            }
            let now = match now_ms() {
                Ok(now) => now,
                Err(error) => {
                    eprintln!("cold export completed with an error: {error}");
                    continue;
                }
            };
            let paths = tinytop_store::archive::archive_paths(
                state.store.database_path(),
                &settings.retention_ladder.archive,
            );
            match tinytop_store::archive::export_cold_months(
                &state.store,
                &paths,
                &settings.retention_ladder,
                now,
            )
            .await
            {
                Ok(written) if !written.is_empty() => {
                    let files = written
                        .iter()
                        .map(|row| row.file.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    eprintln!("cold export info: wrote {} file(s): {files}", written.len());
                }
                Ok(_) => {}
                Err(error) => eprintln!("cold export completed with an error: {error}"),
            }
        }
    })
}

fn spawn_auto_export_loop_with_shutdown(
    state: AppState,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let tick = Duration::from_secs(AUTO_EXPORT_TICK_SECS);
        let mut last_attempt_ms: Option<i64> = None;
        let mut last_exported_sample_ms: Option<i64> = None;

        loop {
            if *shutdown.borrow() {
                break;
            }
            let iteration_started = Instant::now();
            match state.store.get_settings().await {
                Ok(settings) if settings.export.enabled => {
                    if let Ok(now) = now_ms() {
                        let interval_sec = settings.export.interval_sec.clamp(
                            tinytop_store::export_settings::EXPORT_INTERVAL_SEC_RANGE.0,
                            tinytop_store::export_settings::EXPORT_INTERVAL_SEC_RANGE.1,
                        );
                        let interval_ms = interval_sec.saturating_mul(1_000);
                        let due = last_attempt_ms
                            .is_none_or(|last| now.saturating_sub(last) >= interval_ms);

                        if due {
                            last_attempt_ms = Some(now);
                            let window_sec = settings.export.window_sec.clamp(
                                tinytop_store::export_settings::EXPORT_WINDOW_SEC_RANGE.0,
                                tinytop_store::export_settings::EXPORT_WINDOW_SEC_RANGE.1,
                            );
                            let window_ms = window_sec.saturating_mul(1_000);
                            let since_ms = match last_exported_sample_ms {
                                Some(prev) if now.saturating_sub(prev) <= window_ms => {
                                    prev.saturating_add(1)
                                }
                                _ => now.saturating_sub(window_ms),
                            };
                            match state
                                .store
                                .read_history(HistoryQuery {
                                    since_ms: Some(since_ms),
                                    until_ms: Some(now),
                                    limit: Some(10_000),
                                })
                                .await
                            {
                                Ok(mut samples) if !samples.is_empty() => {
                                    if settings.redaction_default {
                                        redact_samples(&mut samples);
                                    }
                                    let hostname = samples
                                        .last()
                                        .map(|s| s.snapshot.identity.hostname.clone())
                                        .unwrap_or_else(|| "host".to_string());
                                    let newest_ms = samples.last().map(|s| s.captured_at_ms);
                                    match crate::exporter::encode_samples(
                                        &samples,
                                        &settings.export.format,
                                        &settings.export.compression,
                                        now,
                                    ) {
                                        Ok(payload) => {
                                            match tokio::time::timeout(
                                                Duration::from_secs(AUTO_EXPORT_TIMEOUT_SECS),
                                                crate::exporter::push_export(
                                                    &settings.export,
                                                    &payload,
                                                    &hostname,
                                                    now,
                                                ),
                                            )
                                            .await
                                            {
                                                Ok(Ok(receipt)) => {
                                                    last_exported_sample_ms = newest_ms;
                                                    eprintln!(
                                                        "auto-export info: destination={} location={} samples={} bytes={}",
                                                        receipt.destination,
                                                        receipt.location,
                                                        receipt.sample_count,
                                                        receipt.bytes_written
                                                    );
                                                }
                                                Ok(Err(error)) => {
                                                    eprintln!(
                                                        "auto-export failed ({}): {error}",
                                                        settings.export.destination
                                                    );
                                                }
                                                Err(_) => {
                                                    eprintln!(
                                                        "auto-export timed out after {AUTO_EXPORT_TIMEOUT_SECS}s ({})",
                                                        settings.export.destination
                                                    );
                                                }
                                            }
                                        }
                                        Err(error) => {
                                            eprintln!("auto-export encode failed: {error}");
                                        }
                                    }
                                }
                                Ok(_) => {}
                                Err(error) => {
                                    eprintln!("auto-export read history failed: {error}");
                                }
                            }
                        }
                    }
                }
                Ok(_) => {
                    last_attempt_ms = None;
                }
                Err(error) => {
                    eprintln!("auto-export skipped: cannot read settings: {error}");
                }
            }

            if wait_or_shutdown(
                tokio::time::sleep(next_tick_delay(tick, iteration_started.elapsed())),
                &mut shutdown,
            )
            .await
            {
                break;
            }
        }
    })
}

fn history_query(params: HistoryParams) -> HistoryQuery {
    let now = now_ms().unwrap_or_default();
    let window_seconds = params
        .window_seconds
        .unwrap_or(DEFAULT_WINDOW_SECONDS)
        .max(1);
    let since_ms = params
        .since_ms
        .or_else(|| Some(now.saturating_sub(window_seconds.saturating_mul(1000))));

    HistoryQuery {
        since_ms,
        until_ms: params.until_ms,
        limit: Some(
            params
                .limit
                .unwrap_or(DEFAULT_HISTORY_LIMIT)
                .clamp(1, 10_000),
        ),
    }
}

fn history_points_query(params: HistoryPointsParams) -> Result<HistoryPointsQuery, ServeError> {
    if let Some(limit) = params.limit
        && limit < 1
    {
        return Err(invalid_query(format!(
            "limit must be between 1 and 10000; observed {limit}"
        )));
    }
    if let (Some(since_ms), Some(until_ms)) = (params.since_ms, params.until_ms)
        && since_ms > until_ms
    {
        return Err(invalid_query(format!(
            "sinceMs must be less than or equal to untilMs; observed sinceMs={since_ms}, untilMs={until_ms}"
        )));
    }
    let now = now_ms().unwrap_or_default();
    let window_seconds = params
        .window_seconds
        .unwrap_or(DEFAULT_WINDOW_SECONDS)
        .max(1);
    let since_ms = params
        .since_ms
        .or_else(|| Some(now.saturating_sub(window_seconds.saturating_mul(1000))));
    let source = params
        .source
        .as_deref()
        .unwrap_or("auto")
        .parse::<HistoryPointMode>()?;

    Ok(HistoryPointsQuery {
        since_ms,
        until_ms: params.until_ms,
        limit: Some(
            params
                .limit
                .unwrap_or(DEFAULT_HISTORY_LIMIT)
                .clamp(1, 10_000),
        ),
        source,
    })
}

fn detail_history_query(
    since_ms: Option<i64>,
    until_ms: Option<i64>,
    limit: Option<i64>,
) -> HistoryQuery {
    HistoryQuery {
        since_ms,
        until_ms,
        limit: Some(limit.unwrap_or(DEFAULT_HISTORY_LIMIT).clamp(1, 10_000)),
    }
}

fn parse_history_points_params(raw_query: Option<&str>) -> Result<HistoryPointsParams, ServeError> {
    let pairs = parse_query_pairs(raw_query)?;
    Ok(HistoryPointsParams {
        limit: query_i64(&pairs, "limit", &["limit"])?,
        window_seconds: query_i64(
            &pairs,
            "windowSeconds",
            &["windowSeconds", "window_seconds"],
        )?,
        since_ms: query_i64(&pairs, "sinceMs", &["sinceMs", "since_ms"])?,
        until_ms: query_i64(&pairs, "untilMs", &["untilMs", "until_ms"])?,
        source: query_string(&pairs, "source", &["source"])?,
    })
}

fn parse_history_filesystems_params(
    raw_query: Option<&str>,
) -> Result<HistoryFilesystemsParams, ServeError> {
    let pairs = parse_query_pairs(raw_query)?;
    Ok(HistoryFilesystemsParams {
        since_ms: query_i64(&pairs, "sinceMs", &["sinceMs", "since_ms"])?,
        until_ms: query_i64(&pairs, "untilMs", &["untilMs", "until_ms"])?,
        mount: query_string(&pairs, "mount", &["mount"])?,
        limit: query_i64(&pairs, "limit", &["limit"])?,
    })
}

fn parse_history_gpus_params(raw_query: Option<&str>) -> Result<HistoryGpusParams, ServeError> {
    let pairs = parse_query_pairs(raw_query)?;
    let params = HistoryGpusParams {
        since_ms: query_i64(&pairs, "sinceMs", &["sinceMs", "since_ms"])?,
        until_ms: query_i64(&pairs, "untilMs", &["untilMs", "until_ms"])?,
        adapter: query_string(&pairs, "adapter", &["adapter"])?,
        limit: query_i64(&pairs, "limit", &["limit"])?,
    };
    check_detail_bounds(params.since_ms, params.until_ms, params.limit)?;
    Ok(params)
}

fn parse_history_sensors_params(
    raw_query: Option<&str>,
) -> Result<HistorySensorsParams, ServeError> {
    let pairs = parse_query_pairs(raw_query)?;
    let params = HistorySensorsParams {
        since_ms: query_i64(&pairs, "sinceMs", &["sinceMs", "since_ms"])?,
        until_ms: query_i64(&pairs, "untilMs", &["untilMs", "until_ms"])?,
        sensor: query_string(&pairs, "sensor", &["sensor"])?,
        limit: query_i64(&pairs, "limit", &["limit"])?,
    };
    check_detail_bounds(params.since_ms, params.until_ms, params.limit)?;
    Ok(params)
}

fn check_detail_bounds(
    since_ms: Option<i64>,
    until_ms: Option<i64>,
    limit: Option<i64>,
) -> Result<(), ServeError> {
    if let Some(limit) = limit
        && !(1..=10_000).contains(&limit)
    {
        return Err(invalid_query(format!(
            "limit must be between 1 and 10000; observed {limit}"
        )));
    }
    if let (Some(since_ms), Some(until_ms)) = (since_ms, until_ms)
        && since_ms > until_ms
    {
        return Err(invalid_query(format!(
            "sinceMs must be less than or equal to untilMs; observed sinceMs={since_ms}, untilMs={until_ms}"
        )));
    }
    Ok(())
}

fn parse_history_processes_params(
    raw_query: Option<&str>,
) -> Result<HistoryProcessesParams, ServeError> {
    let pairs = parse_query_pairs(raw_query)?;
    Ok(HistoryProcessesParams {
        since_ms: query_i64(&pairs, "sinceMs", &["sinceMs", "since_ms"])?,
        until_ms: query_i64(&pairs, "untilMs", &["untilMs", "until_ms"])?,
        limit: query_i64(&pairs, "limit", &["limit"])?,
    })
}

fn parse_query_pairs(raw_query: Option<&str>) -> Result<Vec<(String, String)>, ServeError> {
    raw_query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (raw_name, raw_value) = pair.split_once('=').unwrap_or((pair, ""));
            let name = decode_query_component("name", raw_name)?;
            let value = decode_query_component(&name, raw_value)?;
            Ok((name, value))
        })
        .collect()
}

fn query_i64(
    pairs: &[(String, String)],
    field: &str,
    aliases: &[&str],
) -> Result<Option<i64>, ServeError> {
    let Some(value) = query_value(pairs, field, aliases)? else {
        return Ok(None);
    };
    value.parse::<i64>().map(Some).map_err(|_| {
        invalid_query(format!(
            "query parameter {field}: invalid value {value:?}; expected a signed 64-bit integer; provide {field} as an integer"
        ))
    })
}

fn query_string(
    pairs: &[(String, String)],
    field: &str,
    aliases: &[&str],
) -> Result<Option<String>, ServeError> {
    Ok(query_value(pairs, field, aliases)?.map(str::to_string))
}

fn query_value<'a>(
    pairs: &'a [(String, String)],
    field: &str,
    aliases: &[&str],
) -> Result<Option<&'a str>, ServeError> {
    let mut matches = pairs
        .iter()
        .filter(|(name, _)| aliases.contains(&name.as_str()));
    let first = matches.next();
    if let Some((_, observed)) = matches.next() {
        return Err(invalid_query(format!(
            "query parameter {field}: invalid value {observed:?}; the parameter may appear at most once; remove the duplicate {field} value"
        )));
    }
    Ok(first.map(|(_, value)| value.as_str()))
}

fn decode_query_component(field: &str, observed: &str) -> Result<String, ServeError> {
    let input = observed.as_bytes();
    let mut decoded = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'+' => {
                decoded.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < input.len() => {
                let Some(high) = hex_value(input[index + 1]) else {
                    return Err(invalid_query(format!(
                        "query parameter {field}: invalid value {observed:?}; percent escapes require two hexadecimal digits; percent-encode {field} correctly"
                    )));
                };
                let Some(low) = hex_value(input[index + 2]) else {
                    return Err(invalid_query(format!(
                        "query parameter {field}: invalid value {observed:?}; percent escapes require two hexadecimal digits; percent-encode {field} correctly"
                    )));
                };
                decoded.push(high * 16 + low);
                index += 3;
            }
            b'%' => {
                return Err(invalid_query(format!(
                    "query parameter {field}: invalid value {observed:?}; percent escapes require two hexadecimal digits; percent-encode {field} correctly"
                )));
            }
            byte => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).map_err(|_| {
        invalid_query(format!(
            "query parameter {field}: invalid value {observed:?}; decoded query values must be UTF-8; percent-encode {field} as UTF-8"
        ))
    })
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn invalid_query(message: String) -> ServeError {
    ServeError::Store(tinytop_store::StoreError::Validation(message))
}

impl From<HistoryMarkersParams> for HistoryParams {
    fn from(params: HistoryMarkersParams) -> Self {
        Self {
            limit: params.limit,
            window_seconds: params.window_seconds,
            since_ms: params.since_ms,
            until_ms: params.until_ms,
            include_sensors: None,
        }
    }
}

fn static_relative_path(path: &str) -> Option<&'static Path> {
    match path {
        "/" | "/index.html" => Some(Path::new("index.html")),
        "/favicon.svg" => Some(Path::new("favicon.svg")),
        "/styles.css" => Some(Path::new("styles.css")),
        "/app.js" => Some(Path::new("app.js")),
        "/vendor/echarts.min.js" => Some(Path::new("vendor/echarts.min.js")),
        "/ladder-rules.js" => Some(Path::new("ladder-rules.js")),
        _ => None,
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub(crate) fn product_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

fn dashboard_asset_label(assets: &DashboardAssets) -> &'static str {
    match assets {
        DashboardAssets::Embedded => "embedded",
        DashboardAssets::Directory(_) => "directory",
        DashboardAssets::Disabled => "disabled",
    }
}

fn capabilities_for_state(state: &AppState) -> Vec<&'static str> {
    let mut capabilities = vec!["snapshot", "history"];
    if !matches!(state.dashboard_assets, DashboardAssets::Disabled) {
        capabilities.push("embed");
    }
    if state.is_mcp_enabled() {
        capabilities.push("mcp");
    }
    capabilities
}

fn daemon_metadata(options: &ServeOptions) -> DaemonMetadata {
    DaemonMetadata {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        pid: std::process::id(),
        install: InstallMetadata {
            executable: path_or_unavailable(std::env::current_exe()),
            working_directory: path_or_unavailable(std::env::current_dir()),
        },
        bind: BindMetadata {
            host: options.host.clone(),
            port: options.port,
        },
        storage: StorageMetadata {
            sqlite_url: options.sqlite_url.clone(),
            sqlite_path: sqlite_path_label(&options.sqlite_url),
        },
    }
}

fn path_or_unavailable(path: Result<PathBuf, std::io::Error>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_else(|error| format!("unavailable: {error}"))
}

fn sqlite_path_label(sqlite_url: &str) -> String {
    if sqlite_url == "sqlite::memory:" || sqlite_url == ":memory:" {
        return "memory".to_string();
    }

    if let Some(path) = sqlite_url.strip_prefix("sqlite://") {
        return if path == ":memory:" {
            "memory".to_string()
        } else {
            path.to_string()
        };
    }

    if let Some(path) = sqlite_url.strip_prefix("sqlite:") {
        return if path == ":memory:" {
            "memory".to_string()
        } else {
            path.to_string()
        };
    }

    sqlite_url.to_string()
}

fn no_store<T: IntoResponse>(response: T) -> Response {
    let mut response = response.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn now_ms() -> Result<i64, ServeError> {
    let duration = SystemTime::now().duration_since(UNIX_EPOCH)?;
    i64::try_from(duration.as_millis()).map_err(|_| ServeError::TimeOverflow)
}

/// Listens from the moment it is called, not from the first `await`. Call it before
/// anything tells the outside that the daemon runs, or a stop that comes right
/// after that ends the process without a clean shutdown.
#[cfg(unix)]
pub(crate) fn shutdown_signal() -> impl Future<Output = ()> {
    use tokio::signal::unix::{SignalKind, signal};

    let listen = |kind, name| match signal(kind) {
        Ok(signal) => Some(signal),
        Err(error) => {
            eprintln!("failed to listen for {name} shutdown signal: {error}");
            None
        }
    };
    let interrupt = listen(SignalKind::interrupt(), "Ctrl+C");
    let terminate = listen(SignalKind::terminate(), "SIGTERM");
    let wait = async |signal: Option<tokio::signal::unix::Signal>| match signal {
        Some(mut signal) => {
            signal.recv().await;
        }
        None => std::future::pending().await,
    };
    async move {
        tokio::select! {
            () = wait(interrupt) => {}
            () = wait(terminate) => {}
        }
    }
}

/// Register synchronously, as on Unix, before the daemon announces readiness.
#[cfg(windows)]
pub(crate) fn shutdown_signal() -> impl Future<Output = ()> {
    let signal = match tokio::signal::windows::ctrl_c() {
        Ok(signal) => Some(signal),
        Err(error) => {
            eprintln!("failed to listen for Ctrl+C shutdown signal: {error}");
            None
        }
    };
    async move {
        match signal {
            Some(mut signal) => {
                signal.recv().await;
            }
            None => std::future::pending().await,
        }
    }
}

#[cfg(not(any(unix, windows)))]
pub(crate) async fn shutdown_signal() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("failed to listen for Ctrl+C shutdown signal: {error}");
    }
}

impl Default for HistoryParams {
    fn default() -> Self {
        Self {
            limit: Some(DEFAULT_HISTORY_LIMIT),
            window_seconds: Some(DEFAULT_WINDOW_SECONDS),
            since_ms: None,
            until_ms: None,
            include_sensors: None,
        }
    }
}

#[derive(Debug)]
pub enum ServeError {
    Collector(tinytop_collectors::CollectorError),
    Store(tinytop_store::StoreError),
    Io(std::io::Error),
    AddrParse(std::net::AddrParseError),
    Time(std::time::SystemTimeError),
    TimeOverflow,
    NoSnapshotYet,
    NotFound(String),
    InvalidBind(String),
    PortInUse { host: String, port: u16 },
}

impl ServeError {
    fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    fn status_code(&self) -> StatusCode {
        match self {
            Self::NoSnapshotYet => StatusCode::SERVICE_UNAVAILABLE,
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Store(tinytop_store::StoreError::Validation(_)) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Collector(error) => write!(formatter, "{error}"),
            Self::Store(error) => write!(formatter, "{error}"),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::AddrParse(error) => write!(formatter, "{error}"),
            Self::Time(error) => write!(formatter, "{error}"),
            Self::TimeOverflow => write!(formatter, "current time does not fit in milliseconds"),
            Self::NoSnapshotYet => write!(formatter, "no snapshot yet"),
            Self::NotFound(message) => write!(formatter, "{message}"),
            Self::InvalidBind(message) => write!(formatter, "{message}"),
            Self::PortInUse { host, port } => write!(
                formatter,
                "port {port} on {host} is already in use; re-run with --port <free-port> or --auto-port"
            ),
        }
    }
}

impl std::error::Error for ServeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Collector(error) => Some(error),
            Self::Store(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::AddrParse(error) => Some(error),
            Self::Time(error) => Some(error),
            Self::TimeOverflow
            | Self::NoSnapshotYet
            | Self::NotFound(_)
            | Self::InvalidBind(_)
            | Self::PortInUse { .. } => None,
        }
    }
}

impl IntoResponse for ServeError {
    fn into_response(self) -> Response {
        let status = self.status_code();
        let body = Json(ErrorResponse {
            error: self.to_string(),
        });
        (status, body).into_response()
    }
}

impl From<tinytop_collectors::CollectorError> for ServeError {
    fn from(error: tinytop_collectors::CollectorError) -> Self {
        Self::Collector(error)
    }
}

impl From<tinytop_store::StoreError> for ServeError {
    fn from(error: tinytop_store::StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<std::io::Error> for ServeError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<std::net::AddrParseError> for ServeError {
    fn from(error: std::net::AddrParseError) -> Self {
        Self::AddrParse(error)
    }
}

impl From<std::time::SystemTimeError> for ServeError {
    fn from(error: std::time::SystemTimeError) -> Self {
        Self::Time(error)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings_token::SETTINGS_TOKEN_HEADER;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use std::{
        collections::{BTreeMap, VecDeque},
        io,
        sync::Mutex as StdMutex,
    };
    use tinytop_store::{DiskTransition, FreeBytesProvider, check_disk};
    use tower::ServiceExt;

    struct ScriptedFreeBytes(StdMutex<VecDeque<Result<u64, io::ErrorKind>>>);

    impl ScriptedFreeBytes {
        fn new(readings: impl IntoIterator<Item = Result<u64, io::ErrorKind>>) -> Self {
            Self(StdMutex::new(readings.into_iter().collect()))
        }
    }

    impl FreeBytesProvider for ScriptedFreeBytes {
        fn free_bytes(&self, _path: &Path) -> io::Result<u64> {
            self.0
                .lock()
                .expect("scripted provider mutex should not be poisoned")
                .pop_front()
                .expect("scripted provider should have a reading")
                .map_err(|kind| io::Error::new(kind, "scripted free-bytes failure"))
        }
    }

    pub(crate) struct TempDatabase {
        directory: PathBuf,
        url: String,
    }

    impl TempDatabase {
        fn new(prefix: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("test clock should be after the epoch")
                .as_nanos();
            let directory = std::env::temp_dir().join(format!(
                "tinytop-agent-{prefix}-{}-{stamp}",
                std::process::id()
            ));
            assert!(directory.starts_with(std::env::temp_dir()));
            std::fs::create_dir_all(&directory).expect("temp directory should be created");
            let database_path = directory.join("history.sqlite");
            Self {
                directory,
                url: format!("sqlite://{}", database_path.display()),
            }
        }
    }

    impl Drop for TempDatabase {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.directory).ok();
        }
    }

    /// Check the shape of one sample's process rows, given each row's
    /// `(cpu_rank, memory_rank)` in emitted order, and return the length of
    /// the CPU list. A sample is the union of a CPU list and a memory list of
    /// equal length: the CPU list comes first with ranks `0..len` in order,
    /// every later row is memory-only, the memory ranks are `0..len` each
    /// once, and the row count is between one and two list lengths.
    pub(crate) fn assert_two_process_lists(
        ranks: impl IntoIterator<Item = (Option<u32>, Option<u32>)>,
    ) -> usize {
        let ranks = ranks.into_iter().collect::<Vec<_>>();
        let cpu_list = ranks.iter().filter(|(cpu, _)| cpu.is_some()).count();
        for (index, (cpu, memory)) in ranks.iter().enumerate() {
            if index < cpu_list {
                assert_eq!(*cpu, u32::try_from(index).ok(), "row {index}: {ranks:?}");
            } else {
                assert_eq!(*cpu, None, "row {index} follows the CPU list: {ranks:?}");
                assert!(memory.is_some(), "row {index} is in neither list");
            }
        }
        let mut memory_ranks = ranks
            .iter()
            .filter_map(|(_, memory)| *memory)
            .collect::<Vec<_>>();
        memory_ranks.sort_unstable();
        let expected = (0..u32::try_from(cpu_list).expect("list length")).collect::<Vec<_>>();
        assert_eq!(
            memory_ranks, expected,
            "the memory list is as long as the CPU list: {ranks:?}"
        );
        assert!(
            (cpu_list..=2 * cpu_list).contains(&ranks.len()),
            "{} rows for two lists of {cpu_list}",
            ranks.len()
        );
        cpu_list
    }

    /// History rows must carry `rank` as the contiguous ordinal `0..len`, and
    /// their stored `cpu_rank` / `memory_rank` must be two lists of exactly
    /// `count` each (see `assert_two_process_lists`), so a sample holds
    /// between `count` and `2 * count` rows. Returns the row count.
    pub(crate) fn assert_stored_process_rows<'a>(
        stored: impl IntoIterator<Item = &'a tinytop_store::HistoryProcessSample>,
        count: usize,
    ) -> usize {
        let stored = stored.into_iter().collect::<Vec<_>>();
        let ordinals = stored
            .iter()
            .map(|process| process.rank)
            .collect::<Vec<_>>();
        let expected = (0..i64::try_from(stored.len()).expect("row count")).collect::<Vec<_>>();
        assert_eq!(ordinals, expected, "rank is the row ordinal");
        let list_rank = |rank: Option<i64>| {
            rank.map(|rank| u32::try_from(rank).expect("a stored list rank fits u32"))
        };
        assert_eq!(
            assert_two_process_lists(
                stored
                    .iter()
                    .map(|process| (list_rank(process.cpu_rank), list_rank(process.memory_rank)))
            ),
            count,
            "each stored list holds the configured count"
        );
        stored.len()
    }

    /// The `(cpu_rank, memory_rank)` of each process row, in emitted order.
    pub(crate) fn process_ranks(snapshot: &SystemSnapshot) -> Vec<(Option<u32>, Option<u32>)> {
        snapshot
            .processes
            .iter()
            .map(|process| (process.cpu_rank, process.memory_rank))
            .collect()
    }

    /// The `(cpu_rank, memory_rank)` of each process row of the snapshot the
    /// last collection published, in emitted order. This is the collector's
    /// own output; the sample `collect_and_store` returns is read back from
    /// the store and must carry the same ranks.
    fn live_process_ranks(state: &AppState) -> Vec<(Option<u32>, Option<u32>)> {
        state
            .latest_snapshot
            .borrow()
            .as_ref()
            .expect("a collection should have published a snapshot")
            .processes
            .iter()
            .map(|process| (process.cpu_rank, process.memory_rank))
            .collect()
    }

    const TEST_SETTINGS_TOKEN: &str = "test-settings-token-0123456789abcdef";

    pub(crate) async fn test_state(prefix: &str) -> (TempDatabase, AppState) {
        let fixture = TempDatabase::new(prefix);
        let store = SqliteHistoryStore::connect(&fixture.url)
            .await
            .expect("fixture store should connect");
        let settings = store.get_settings().await.expect("default settings");
        let (latest_snapshot, _) = watch::channel(None);
        #[cfg(target_os = "linux")]
        let collector = NativeCollector::with_clock(Instant::now);
        #[cfg(not(target_os = "linux"))]
        let collector = NativeCollector::default();
        let state = AppState {
            collector: Arc::new(Mutex::new(collector)),
            completed_captures: Arc::new(std::sync::Mutex::new(CaptureCompletion::default())),
            collector_config: Arc::new(Mutex::new(None)),
            drive_sample: Arc::default(),
            store,
            dashboard_assets: DashboardAssets::Disabled,
            daemon: DaemonMetadata {
                os: "test".to_string(),
                arch: "test".to_string(),
                pid: std::process::id(),
                install: InstallMetadata {
                    executable: "test".to_string(),
                    working_directory: fixture.directory.display().to_string(),
                },
                bind: BindMetadata {
                    host: "127.0.0.1".to_string(),
                    port: 0,
                },
                storage: StorageMetadata {
                    sqlite_url: fixture.url.clone(),
                    sqlite_path: fixture
                        .directory
                        .join("history.sqlite")
                        .display()
                        .to_string(),
                },
            },
            embed_frame_ancestors: "'self'".to_string(),
            allow_remote: false,
            host_guard: Arc::new(HostGuard::default()),
            settings_token: Arc::new(Ok(SettingsToken::from_value(TEST_SETTINGS_TOKEN))),
            interfaces: Arc::new(InterfaceRuntime::new(&settings, false, false)),
            otel: Arc::new(Mutex::new(OtelStatus::from_settings(&settings.otel))),
            alerts: Arc::new(AlertRuntime::new()),
            updates: Arc::default(),
            latest_snapshot: Arc::new(latest_snapshot),
            collection_poll_ms: 1000,
            sampler_health: Arc::new(std::sync::Mutex::new(SamplerHealthState::new(
                u64::try_from(settings.poll_interval_ms).unwrap_or(1_500),
            ))),
        };
        (fixture, state)
    }

    pub(crate) fn test_store(state: &AppState) -> &SqliteHistoryStore {
        &state.store
    }

    async fn wait_for_otel_status(
        state: &AppState,
        maximum_wait: Duration,
        predicate: impl Fn(&OtelStatus) -> bool,
    ) -> Result<OtelStatus, String> {
        tokio::time::timeout(maximum_wait, async {
            loop {
                let status = state.otel.lock().await.clone();
                if predicate(&status) {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .map_err(|_| format!("OTel status did not converge within {maximum_wait:?}"))
    }

    async fn request_json(app: Router, uri: &str) -> (StatusCode, JsonValue) {
        request_json_with_token(app, uri, None).await
    }

    async fn request_json_with_token(
        app: Router,
        uri: &str,
        token: Option<&str>,
    ) -> (StatusCode, JsonValue) {
        let mut request = Request::builder().uri(uri);
        if let Some(token) = token {
            request = request.header(SETTINGS_TOKEN_HEADER, token);
        }
        let response = app
            .oneshot(request.body(Body::empty()).expect("request should build"))
            .await
            .expect("router request should complete");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("response body should collect")
            .to_bytes();
        let body = serde_json::from_slice(&bytes).expect("response should be JSON");
        (status, body)
    }

    async fn post_json(app: Router, uri: &str, body: JsonValue) -> (StatusCode, JsonValue) {
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&body).expect("request body should serialize"),
                    ))
                    .expect("request should build"),
            )
            .await
            .expect("router request should complete");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("response body should collect")
            .to_bytes();
        let body = serde_json::from_slice(&bytes).expect("response should be JSON");
        (status, body)
    }

    async fn put_json(app: Router, uri: &str, body: JsonValue) -> (StatusCode, JsonValue) {
        let response = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(uri)
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&body).expect("request body should serialize"),
                    ))
                    .expect("request should build"),
            )
            .await
            .expect("router request should complete");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("response body should collect")
            .to_bytes();
        let body = serde_json::from_slice(&bytes).expect("response should be JSON");
        (status, body)
    }

    async fn insert_fixture_snapshot(
        store: &SqliteHistoryStore,
        captured_at_ms: i64,
    ) -> HistorySample {
        let snapshot = serde_json::from_value(json!({
            "timestamp": format!("fixture-{captured_at_ms}"),
            "identity": {
                "hostname": "test-host",
                "platform": "linux",
                "arch": "x86_64",
                "distro": "test",
                "kernel": "test",
                "runtime": { "kind": "Linux", "confidence": "high", "reason": "fixture" },
                "uptimeSeconds": 60
            },
            "cpu": {
                "usagePercent": 10.0,
                "cores": 4,
                "times": {
                    "user": 0, "nice": 0, "system": 0, "idle": 0, "iowait": 0,
                    "irq": 0, "softirq": 0, "steal": 0, "guest": 0, "guestNice": 0,
                    "total": 0, "idleTotal": 0
                }
            },
            "memory": {
                "totalBytes": 100, "availableBytes": 40, "usedBytes": 60,
                "usedPercent": 60.0
            },
            "swap": {
                "totalBytes": 10, "freeBytes": 5, "usedBytes": 5, "usedPercent": 50.0
            },
            "load": {
                "one": 1.0, "five": 2.0, "fifteen": 3.0, "runnable": 1,
                "totalThreads": 2, "lastPid": 3
            },
            "pressure": { "cpu": {}, "memory": {}, "io": {} },
            "filesystems": [
                {
                    "filesystem": "/dev/root", "type": "ext4", "sizeBytes": 100,
                    "usedBytes": 50, "availableBytes": 50, "usedPercent": 50.0,
                    "mount": "/", "inodeUsedPercent": 10.0, "inodeUsed": 1,
                    "inodeTotal": 10
                },
                {
                    "filesystem": "/dev/data", "type": "xfs", "sizeBytes": 200,
                    "usedBytes": 100, "availableBytes": 100, "usedPercent": 50.0,
                    "mount": "/data", "inodeUsedPercent": null, "inodeUsed": null,
                    "inodeTotal": null
                }
            ],
            "processes": [
                {
                    "pid": 42, "command": "tinytop", "cpuPercent": 1.0,
                    "memoryPercent": 2.0, "rssBytes": 3, "parentPid": null,
                    "startedAt": null
                },
                {
                    "pid": 43, "command": "worker", "cpuPercent": 4.0,
                    "memoryPercent": 5.0, "rssBytes": 6, "parentPid": 42,
                    "startedAt": "2026-08-28T00:00:00Z"
                }
            ]
        }))
        .expect("fixture snapshot JSON should match SystemSnapshot");
        store
            .insert_snapshot(captured_at_ms, &snapshot)
            .await
            .expect("fixture snapshot should insert")
    }

    #[test]
    fn detail_history_query_clamps_limit() {
        assert_eq!(detail_history_query(None, None, Some(0)).limit, Some(1));
        assert_eq!(
            detail_history_query(None, None, Some(99_999)).limit,
            Some(10_000)
        );
        assert_eq!(
            detail_history_query(None, None, None).limit,
            Some(DEFAULT_HISTORY_LIMIT)
        );
    }

    async fn assert_bad_query_names_parameter(
        prefix: &str,
        path: &str,
        parameter: &str,
        observed: &str,
    ) {
        let (_fixture, state) = test_state(prefix).await;
        let (status, body) = request_json(router(state), path).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let error = body["error"].as_str().unwrap_or_default();
        assert!(error.contains(parameter), "missing {parameter} in {error}");
        assert!(error.contains(observed), "missing {observed} in {error}");
    }

    #[tokio::test]
    async fn history_points_query_rejections_name_parameter_and_observed_value() {
        assert_bad_query_names_parameter(
            "points-bad-limit",
            "/api/history/points?limit=abc",
            "limit",
            "abc",
        )
        .await;
        assert_bad_query_names_parameter(
            "points-bad-since",
            "/api/history/points?sinceMs=x",
            "sinceMs",
            "x",
        )
        .await;
    }

    #[tokio::test]
    async fn history_points_rejects_zero_limit_and_inverted_range() {
        // Break caught: boundary-invalid requests are silently clamped or queried as empty ranges.
        let (_fixture, state) = test_state("points-invalid-boundaries").await;
        let (status, body) =
            request_json(router(state.clone()), "/api/history/points?limit=0").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            json!({ "error": "limit must be between 1 and 10000; observed 0" })
        );

        let (status, body) =
            request_json(router(state), "/api/history/points?sinceMs=200&untilMs=100").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            json!({ "error": "sinceMs must be less than or equal to untilMs; observed sinceMs=200, untilMs=100" })
        );
    }

    #[tokio::test]
    async fn history_filesystems_query_rejections_name_parameter_and_observed_value() {
        assert_bad_query_names_parameter(
            "filesystems-bad-limit",
            "/api/history/filesystems?limit=abc",
            "limit",
            "abc",
        )
        .await;
        assert_bad_query_names_parameter(
            "filesystems-bad-since",
            "/api/history/filesystems?sinceMs=x",
            "sinceMs",
            "x",
        )
        .await;
    }

    #[tokio::test]
    async fn history_gpus_query_rejections_name_parameter_and_observed_value() {
        // Break caught: the GPU history route accepts malformed numeric query values or
        // reports an error that does not identify the parameter and observed value.
        assert_bad_query_names_parameter(
            "gpus-bad-limit",
            "/api/history/gpus?limit=abc",
            "limit",
            "abc",
        )
        .await;
        assert_bad_query_names_parameter(
            "gpus-bad-since",
            "/api/history/gpus?sinceMs=x",
            "sinceMs",
            "x",
        )
        .await;
    }

    #[tokio::test]
    async fn history_gpus_rejects_zero_limit_and_inverted_range() {
        // Break caught: boundary-invalid GPU history requests are silently clamped or
        // queried as empty ranges.
        let (_fixture, state) = test_state("gpus-invalid-boundaries").await;
        let (status, body) = request_json(router(state.clone()), "/api/history/gpus?limit=0").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            json!({ "error": "limit must be between 1 and 10000; observed 0" })
        );

        let (status, body) =
            request_json(router(state), "/api/history/gpus?sinceMs=200&untilMs=100").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body,
            json!({ "error": "sinceMs must be less than or equal to untilMs; observed sinceMs=200, untilMs=100" })
        );
    }

    #[tokio::test]
    async fn history_reads_do_not_collect_for_empty_relative_or_absolute_windows() {
        // Break caught: unauthenticated GET/HEAD starts collection and writes a
        // sample when the requested history range contains no persisted rows.
        let (_fixture, state) = test_state("read-only-empty-history").await;
        for stored_samples in [0, 1] {
            if stored_samples == 1 {
                insert_fixture_snapshot(&state.store, 1).await;
            }
            // A history read must not need the native collector. Holding it
            // makes the former implicit collection fail deterministically.
            let _collector = state.collector.lock().await;
            for path in ["/api/history", "/history"] {
                for query in [
                    "",
                    "?limit=2",
                    "?windowSeconds=300&includeSensors=false",
                    "?window_seconds=300&include_sensors=false",
                    "?sinceMs=2&untilMs=3",
                ] {
                    for method in ["GET", "HEAD"] {
                        let uri = format!("{path}{query}");
                        let response = tokio::time::timeout(
                            Duration::from_millis(500),
                            router(state.clone()).oneshot(
                                Request::builder()
                                    .method(method)
                                    .uri(&uri)
                                    .body(Body::empty())
                                    .expect("request"),
                            ),
                        )
                        .await
                        .expect("history reads must not wait for the collector")
                        .expect("response");
                        assert_eq!(response.status(), StatusCode::OK, "{method} {uri}");
                        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                        let bytes = response
                            .into_body()
                            .collect()
                            .await
                            .expect("response body")
                            .to_bytes();
                        if method == "HEAD" {
                            assert!(bytes.is_empty(), "HEAD {uri}");
                        } else {
                            let body: JsonValue = serde_json::from_slice(&bytes).expect("JSON");
                            assert_eq!(body, json!({ "samples": [] }), "GET {uri}");
                        }
                        assert!(state.latest_snapshot.borrow().is_none());
                        assert!(state.sampler_health_snapshot().last_sample_at_ms.is_none());
                        assert_eq!(
                            state.store.stats().await.expect("stats").sample_count,
                            stored_samples,
                            "{method} {uri} must not insert a sample"
                        );
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn history_reads_via_mcp_do_not_collect_or_store_on_empty_history() {
        // MCP's read-only history tools must not acquire the collector or fill
        // the database merely because there are no observations to return.
        let (_fixture, state) = test_state("read-only-empty-mcp-history").await;
        let before = state.store.stats().await.expect("stats").sample_count;
        let _collector = state.collector.lock().await;
        for (tool, rows_key) in [
            ("get_history_points", "points"),
            ("get_history_sensors", "readings"),
            ("get_history_markers", "markers"),
        ] {
            let response = tokio::time::timeout(
                Duration::from_millis(500),
                router(state.clone()).oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/mcp")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(
                            serde_json::to_vec(&json!({
                                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                                "params": { "name": tool, "arguments": {} }
                            }))
                            .expect("MCP request JSON"),
                        ))
                        .expect("request"),
                ),
            )
            .await
            .expect("MCP history reads must not wait for the collector")
            .expect("response");
            assert_eq!(response.status(), StatusCode::OK, "{tool}");
            let bytes = response
                .into_body()
                .collect()
                .await
                .expect("response body")
                .to_bytes();
            let body: JsonValue = serde_json::from_slice(&bytes).expect("MCP response JSON");
            assert_eq!(body["result"]["isError"], false, "{tool}: {body}");
            assert_eq!(
                body["result"]["structuredContent"][rows_key],
                json!([]),
                "{tool}: {body}"
            );
            assert!(state.latest_snapshot.borrow().is_none());
            assert!(state.sampler_health_snapshot().last_sample_at_ms.is_none());
            assert_eq!(
                state.store.stats().await.expect("stats").sample_count,
                before
            );
        }
    }

    #[tokio::test]
    async fn history_sensor_omission_is_explicit_and_preserves_stored_readings() {
        // Break caught: a payload optimization changes default/legacy thermals,
        // clears another snapshot field, or removes stored sensor readings.
        let (_fixture, state) = test_state("history-sensor-omission").await;
        let mut sample = insert_fixture_snapshot(&state.store, 1_000).await;
        sample.snapshot.sensors = synthetic_history_sensors(2);
        for captured_at_ms in [2_000, 3_000] {
            state
                .store
                .insert_snapshot(captured_at_ms, &sample.snapshot)
                .await
                .expect("sensor fixture should insert");
        }

        for path in ["/api/history", "/history"] {
            let base = format!("{path}?sinceMs=2000&untilMs=3000&limit=2");
            let (status, default_body) = request_json(router(state.clone()), &base).await;
            assert_eq!(status, StatusCode::OK);
            let samples = default_body["samples"].as_array().expect("history samples");
            assert_eq!(samples.len(), 2);
            assert_eq!(samples[0]["capturedAtMs"], 2_000);
            assert_eq!(samples[1]["capturedAtMs"], 3_000);
            for sample in samples {
                assert_eq!(sample["snapshot"]["sensors"].as_array().unwrap().len(), 2);
            }
            let (status, explicit_body) = request_json(
                router(state.clone()),
                &format!("{base}&includeSensors=true"),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(explicit_body, default_body);

            let mut expected = default_body.clone();
            for sample in expected["samples"].as_array_mut().unwrap() {
                sample["snapshot"]
                    .as_object_mut()
                    .unwrap()
                    .remove("sensors");
            }
            for parameter in ["includeSensors=false", "include_sensors=false"] {
                let (status, omitted_body) =
                    request_json(router(state.clone()), &format!("{base}&{parameter}")).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(omitted_body, expected, "{path}: {parameter}");
            }
            let (status, after_body) = request_json(router(state.clone()), &base).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(after_body, default_body, "omission must be response-local");
        }

        let (status, sensors) = request_json(
            router(state),
            "/api/history/sensors?sinceMs=2000&untilMs=3000",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(sensors["sensors"].as_array().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn history_sensor_omission_rejects_invalid_and_duplicate_booleans() {
        // Break caught: a misspelled/ambiguous opt-out silently changes a response.
        let (_fixture, state) = test_state("history-sensor-invalid-query").await;
        for path in ["/api/history", "/history"] {
            for parameter in [
                "includeSensors=0",
                "includeSensors=FALSE",
                "includeSensors=",
                "includeSensors=true&includeSensors=false",
                "includeSensors=true&include_sensors=false",
            ] {
                let response = router(state.clone())
                    .oneshot(
                        Request::builder()
                            .uri(format!("{path}?sinceMs=2000&untilMs=3000&{parameter}"))
                            .body(Body::empty())
                            .expect("request"),
                    )
                    .await
                    .expect("response");
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{parameter}");
            }
        }
    }

    fn synthetic_history_sensors(count: usize) -> Vec<tinytop_types::SensorReading> {
        (0..count)
            .map(|index| tinytop_types::SensorReading {
                stable_id: format!("synthetic-coretemp-0-temp{index}"),
                chip: "synthetic-coretemp".to_string(),
                kind: tinytop_types::SensorKind::Temp,
                label: format!("Core {index}"),
                value: 50.0 + index as f64 / 2.0,
                max: Some(90.0),
                crit: Some(100.0),
            })
            .collect()
    }

    #[tokio::test]
    #[ignore = "bounded synthetic response profile; run explicitly with --ignored --nocapture"]
    async fn history_sensor_payload_profile() {
        const SAMPLES: usize = 120;
        const SENSORS: usize = 32;
        const REPETITIONS: usize = 7;

        async fn measure(app: Router, uri: &str) -> (usize, Duration) {
            let started = Instant::now();
            let response = app
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .body(Body::empty())
                        .expect("request"),
                )
                .await
                .expect("response");
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response
                .into_body()
                .collect()
                .await
                .expect("response body")
                .to_bytes();
            (bytes.len(), started.elapsed())
        }

        let (_fixture, state) = test_state("history-sensor-payload-profile").await;
        let mut sample = insert_fixture_snapshot(&state.store, 1_000).await;
        sample.snapshot.sensors = synthetic_history_sensors(SENSORS);
        for index in 0..SAMPLES {
            state
                .store
                .insert_snapshot(2_000 + index as i64 * 1_500, &sample.snapshot)
                .await
                .expect("synthetic sensor sample");
        }
        let app = router(state);
        let default_uri = "/api/history?sinceMs=2000&untilMs=180500&limit=120";
        let omitted_uri = format!("{default_uri}&includeSensors=false");
        // Warm both routes once, then alternate the variants to limit order bias.
        measure(app.clone(), default_uri).await;
        measure(app.clone(), &omitted_uri).await;
        let mut defaults = Vec::with_capacity(REPETITIONS);
        let mut omitted = Vec::with_capacity(REPETITIONS);
        for _ in 0..REPETITIONS {
            defaults.push(measure(app.clone(), default_uri).await);
            omitted.push(measure(app.clone(), &omitted_uri).await);
        }
        let default_bytes = defaults[0].0;
        let omitted_bytes = omitted[0].0;
        assert!(default_bytes > omitted_bytes);
        assert!(defaults.iter().all(|(bytes, _)| *bytes == default_bytes));
        assert!(omitted.iter().all(|(bytes, _)| *bytes == omitted_bytes));
        defaults.sort_by_key(|(_, elapsed)| *elapsed);
        omitted.sort_by_key(|(_, elapsed)| *elapsed);
        eprintln!(
            "history sensor payload profile: samples={SAMPLES} sensors_per_sample={SENSORS} repetitions={REPETITIONS} default_bytes={default_bytes} omitted_bytes={omitted_bytes} reduction_percent={:.2} default_median_ms={:.3} omitted_median_ms={:.3}; store assembly included",
            100.0 * (default_bytes - omitted_bytes) as f64 / default_bytes as f64,
            defaults[REPETITIONS / 2].1.as_secs_f64() * 1_000.0,
            omitted[REPETITIONS / 2].1.as_secs_f64() * 1_000.0,
        );
    }

    #[tokio::test]
    async fn history_sensors_route_serves_stored_readings_and_checks_its_bounds() {
        // Break caught: stored temperatures have no route, or a bad bound reads as empty.
        let (_fixture, state) = test_state("sensors-route").await;
        let mut snapshot = collect_and_store(&state)
            .await
            .expect("collection")
            .snapshot;
        snapshot.sensors = vec![tinytop_types::SensorReading {
            stable_id: "hwmon-coretemp-0-temp1".to_string(),
            chip: "coretemp".to_string(),
            kind: tinytop_types::SensorKind::Temp,
            label: "Package id 0".to_string(),
            value: 61.5,
            max: Some(100.0),
            crit: None,
        }];
        state
            .store
            .insert_snapshot(5_000, &snapshot)
            .await
            .expect("thermal sample");

        let (status, body) = request_json(
            router(state.clone()),
            "/api/history/sensors?sensor=hwmon-coretemp-0-temp1&sinceMs=5000&untilMs=5000",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body,
            json!({ "sensors": [{
                "capturedAtMs": 5_000,
                "stableId": "hwmon-coretemp-0-temp1",
                "chip": "coretemp",
                "kind": "temp",
                "label": "Package id 0",
                "value": 61.5,
                "max": 100.0
            }] })
        );

        let (status, body) =
            request_json(router(state.clone()), "/api/history/sensors?limit=0").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body["error"],
            "limit must be between 1 and 10000; observed 0"
        );
        let (status, _) = request_json(
            router(state),
            "/api/history/sensors?sinceMs=200&untilMs=100",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn history_processes_query_rejections_name_parameter_and_observed_value() {
        assert_bad_query_names_parameter(
            "processes-bad-limit",
            "/api/history/processes?limit=abc",
            "limit",
            "abc",
        )
        .await;
        assert_bad_query_names_parameter(
            "processes-bad-since",
            "/api/history/processes?sinceMs=x",
            "sinceMs",
            "x",
        )
        .await;
    }

    #[tokio::test]
    async fn auto_picks_finest_tier_that_still_holds_the_range_start() {
        struct Case {
            name: &'static str,
            age_ms: i64,
            limit: i64,
            include_until: bool,
            l3_enabled: bool,
            l4_keep_days: i64,
            archive_queryable: bool,
            expected_source: &'static str,
            expected_resolution_ms: i64,
        }

        let hour = 3_600_000;
        let day = 86_400_000;
        let cases = [
            Case {
                name: "one hour",
                age_ms: hour,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "raw",
                expected_resolution_ms: 1_500,
            },
            Case {
                name: "two days",
                age_ms: 2 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "rollup",
                expected_resolution_ms: 60_000,
            },
            Case {
                name: "six days",
                age_ms: 6 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "rollup",
                expected_resolution_ms: 60_000,
            },
            Case {
                name: "thirty days",
                age_ms: 30 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "5m",
                expected_resolution_ms: 300_000,
            },
            Case {
                name: "sixty days",
                age_ms: 60 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "1h",
                expected_resolution_ms: 3_600_000,
            },
            Case {
                name: "three hundred days",
                age_ms: 300 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "1h",
                expected_resolution_ms: 3_600_000,
            },
            Case {
                name: "thirty days without L3",
                age_ms: 30 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: false,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "1h",
                expected_resolution_ms: 3_600_000,
            },
            Case {
                name: "thirty days at limit one hundred",
                age_ms: 30 * day,
                limit: 100,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "1h",
                expected_resolution_ms: 3_600_000,
            },
            Case {
                name: "eight hundred days",
                age_ms: 800 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "1h",
                expected_resolution_ms: 3_600_000,
            },
            Case {
                name: "eight hundred days with archive",
                age_ms: 800 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: true,
                expected_source: "archive",
                expected_resolution_ms: 3_600_000,
            },
            Case {
                name: "one hour without until",
                age_ms: hour,
                limit: 10_000,
                include_until: false,
                l3_enabled: true,
                l4_keep_days: 730,
                archive_queryable: false,
                expected_source: "raw",
                expected_resolution_ms: 1_500,
            },
            Case {
                name: "three thousand days with L4 forever",
                age_ms: 3_000 * day,
                limit: 10_000,
                include_until: true,
                l3_enabled: true,
                l4_keep_days: 0,
                archive_queryable: false,
                expected_source: "1h",
                expected_resolution_ms: 3_600_000,
            },
        ];

        for (index, case) in cases.into_iter().enumerate() {
            let (_fixture, state) = test_state(&format!("auto-{index}")).await;
            let mut settings = state.store.get_settings().await.expect("default settings");
            settings.retention_ladder.l3.enabled = case.l3_enabled;
            settings.retention_ladder.l4.keep_days = case.l4_keep_days;
            settings.retention_ladder.archive.queryable = case.archive_queryable;
            state
                .store
                .put_settings(&settings)
                .await
                .expect("case settings");

            let now = now_ms().expect("test time");
            let mut uri = format!(
                "/api/history/points?source=auto&sinceMs={}&limit={}",
                now.saturating_sub(case.age_ms),
                case.limit
            );
            if case.include_until {
                uri.push_str(&format!("&untilMs={now}"));
            }
            let (status, body) = request_json(router(state), &uri).await;
            assert_eq!(status, StatusCode::OK, "{}: {body}", case.name);
            assert_eq!(body["source"], case.expected_source, "{}", case.name);
            assert_eq!(
                body["resolutionMs"], case.expected_resolution_ms,
                "{}",
                case.name
            );
            assert_eq!(
                body["available"],
                case.expected_source != "archive" || case.archive_queryable,
                "{}",
                case.name
            );
        }
    }

    #[tokio::test]
    async fn queryable_auto_archive_response_is_available_and_contains_points() {
        // Break caught: archive-backed auto pages are returned as unavailable or empty.
        let (_fixture, state) = test_state("queryable-auto-archive").await;
        let mut settings = state.store.get_settings().await.expect("default settings");
        settings.retention_ladder.archive.queryable = true;
        state
            .store
            .put_settings(&settings)
            .await
            .expect("archive settings should persist");
        let stat = tinytop_store::ladder::Stat {
            avg: 10.0,
            min: 10.0,
            max: 10.0,
        };
        state
            .store
            .upsert_tier_bucket(
                tinytop_store::ladder::Tier::L4,
                &tinytop_store::ladder::TierBucket {
                    bucket_start_ms: 0,
                    first_captured_at_ms: 0,
                    newest_captured_at_ms: 3_599_999,
                    sample_count: 60,
                    cpu: stat,
                    memory: stat,
                    swap: stat,
                    load: stat,
                    root_used: Some(stat),
                },
            )
            .await
            .expect("L4 fixture bucket should insert");
        let paths = tinytop_store::archive::archive_paths(
            state.store.database_path(),
            &settings.retention_ladder.archive,
        );
        assert_eq!(
            tinytop_store::archive::move_expired_l4(&state.store, &paths, 7_200_000, 10)
                .await
                .expect("fixture row should archive"),
            1
        );

        let now = now_ms().expect("test time");
        let uri = format!("/api/history/points?source=auto&sinceMs=0&untilMs={now}&limit=10000");
        let (status, body) = request_json(router(state), &uri).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "archive");
        assert_eq!(body["resolutionMs"], 3_600_000);
        assert_eq!(body["available"], true);
        assert_eq!(body["points"].as_array().expect("points array").len(), 1);
        assert_eq!(body["points"][0]["source"], "archive");
    }

    #[tokio::test]
    async fn auto_counts_both_inclusive_endpoints_against_the_limit() {
        let (_fixture, state) = test_state("auto-inclusive-endpoints").await;
        let now = now_ms().expect("test time");
        let poll_interval_ms = 1_500;
        let since_ms = now.saturating_sub(poll_interval_ms);
        insert_fixture_snapshot(&state.store, since_ms).await;
        insert_fixture_snapshot(&state.store, now).await;

        let uri =
            format!("/api/history/points?source=auto&sinceMs={since_ms}&untilMs={now}&limit=1");
        let (status, body) = request_json(router(state), &uri).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_ne!(body["source"], "raw");
        assert_eq!(body["source"], "rollup");
    }

    #[tokio::test]
    async fn coverage_reports_every_tier_without_json_horizon() {
        fn sorted_object_keys(value: &JsonValue) -> Vec<&str> {
            let mut keys = value
                .as_object()
                .expect("coverage value should be an object")
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>();
            keys.sort_unstable();
            keys
        }

        let (_fixture, state) = test_state("coverage").await;
        let (status, body) = request_json(router(state), "/api/history/coverage").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let tiers = body["tiers"].as_array().expect("tiers should be an array");
        assert_eq!(
            tiers
                .iter()
                .map(|tier| tier["tier"].as_str().expect("tier name"))
                .collect::<Vec<_>>(),
            ["l1", "l2", "l3", "l4"]
        );
        for tier in tiers {
            assert_eq!(
                sorted_object_keys(tier),
                [
                    "bucketCount",
                    "enabled",
                    "keepDays",
                    "newestMs",
                    "oldestMs",
                    "resolutionMs",
                    "tier",
                ]
            );
        }
        for key in ["detailIntervalSec", "disk", "archive", "migration"] {
            assert!(
                body.get(key).is_some(),
                "coverage must contain {key}: {body}"
            );
        }
        assert_eq!(
            sorted_object_keys(&body["disk"]),
            [
                "freeBytes",
                "lastCheckMs",
                "minFreeBytes",
                "pressure",
                "pressureSinceMs",
            ]
        );
        assert_eq!(
            sorted_object_keys(&body["archive"]["queryable"]),
            ["bucketCount", "enabled", "newestMs", "oldestMs", "path"]
        );
        assert_eq!(
            sorted_object_keys(&body["archive"]["cold"]),
            [
                "bytes",
                "directory",
                "enabled",
                "exportedUntilMonth",
                "fileCount",
            ]
        );
        assert!(
            body["migration"].is_null(),
            "fresh database migration must be null: {body}"
        );
    }

    #[tokio::test]
    async fn version_reports_embedded_dashboard_assets_sha256() {
        let (_fixture, mut state) = test_state("version-assets-sha256").await;
        state.dashboard_assets = DashboardAssets::Disabled;
        let (status, body) = request_json(router(state.clone()), "/api/version").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.get("dashboardAssetsSha256").is_none());

        state.dashboard_assets = DashboardAssets::Embedded;
        let (status, body) = request_json(router(state), "/api/version").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let digest = body["dashboardAssetsSha256"]
            .as_str()
            .expect("embedded dashboard must expose dashboardAssetsSha256");
        assert_eq!(digest.len(), 64);
        assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn resolve_bind_addr_handles_localhost_ipv6_and_enforces_loopback_default() {
        assert_eq!(
            resolve_bind_addr("127.0.0.1", 4274, false).unwrap(),
            "127.0.0.1:4274".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_bind_addr("localhost", 4274, false).unwrap(),
            "127.0.0.1:4274".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_bind_addr("::1", 4274, false).unwrap(),
            "[::1]:4274".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_bind_addr("[::1]", 4274, false).unwrap(),
            "[::1]:4274".parse::<SocketAddr>().unwrap()
        );

        for non_loopback in ["0.0.0.0", "::", "192.168.1.10"] {
            let err = resolve_bind_addr(non_loopback, 4274, false)
                .expect_err("non-loopback bind must be refused by default");
            assert!(err.contains("--allow-remote"));
        }

        assert_eq!(
            resolve_bind_addr("0.0.0.0", 4274, true).unwrap(),
            "0.0.0.0:4274".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            resolve_bind_addr("::", 4274, true).unwrap(),
            "[::]:4274".parse::<SocketAddr>().unwrap()
        );
    }

    #[tokio::test]
    async fn coverage_reports_the_otel_block_from_state() {
        // Break caught: runtime exporter health disappears from the history coverage API.
        let (_fixture, state) = test_state("coverage-otel").await;

        let (status, body) = request_json(router(state), "/api/history/coverage").await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["otel"]["enabled"], false);
        assert_eq!(body["otel"]["failures"], 0);
        assert_eq!(body["otel"]["endpoint"], "http://127.0.0.1:4318/v1/metrics");
    }

    async fn save_alert_settings(state: &AppState, url: &str, enabled: bool) {
        let mut settings = state.store.get_settings().await.expect("settings");
        settings.alerts.enabled = enabled;
        settings.alerts.webhook_url = url.to_string();
        state
            .store
            .put_settings(&settings)
            .await
            .expect("alert settings should save");
    }

    #[tokio::test]
    async fn every_route_refuses_a_foreign_host_and_writes_refuse_a_foreign_origin() {
        // Break caught: a page on another host name reaches the loopback API.
        let (_fixture, state) = test_state("host-guard").await;
        let app = router(state);
        let request = |method: &str, uri: &str, host: &str, origin: Option<&str>| {
            let mut builder = Request::builder()
                .method(method)
                .uri(uri)
                .header(header::HOST, host)
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(origin) = origin {
                builder = builder.header(header::ORIGIN, origin);
            }
            builder
                .body(Body::from("{}"))
                .expect("request should build")
        };
        for (method, uri) in [
            ("GET", "/"),
            ("GET", "/health"),
            ("GET", "/api/settings"),
            ("PUT", "/api/settings"),
            ("POST", "/api/export/test"),
            ("POST", "/mcp"),
        ] {
            let response = app
                .clone()
                .oneshot(request(method, uri, "dashboard.example:4274", None))
                .await
                .expect("router request should complete");
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
        }
        let response = app
            .clone()
            .oneshot(request(
                "PUT",
                "/api/settings",
                "127.0.0.1:4274",
                Some("https://dashboard.example"),
            ))
            .await
            .expect("router request should complete");
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = app
            .oneshot(request("GET", "/api/settings", "localhost:4274", None))
            .await
            .expect("router request should complete");
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_proxy_that_rewrites_host_still_needs_its_public_name_listed_to_save() {
        // Break caught: behind nginx's default configuration `Host` is loopback
        // and `Origin` is the public name, and the refusal blamed the host name.
        let (_fixture, mut state) = test_state("proxy-origin").await;
        let settings = serde_json::to_string(&state.store.get_settings().await.expect("settings"))
            .expect("settings JSON");
        let save = |state: &AppState, origin: &str| {
            let request = Request::builder()
                .method("PUT")
                .uri("/api/settings")
                .header(header::HOST, "127.0.0.1:4274")
                .header(header::ORIGIN, origin)
                .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(settings.clone()))
                .expect("request should build");
            let app = router(state.clone());
            async move {
                let response = app.oneshot(request).await.expect("response");
                let status = response.status();
                let bytes = response.into_body().collect().await.expect("body");
                let body: JsonValue = serde_json::from_slice(&bytes.to_bytes()).expect("JSON");
                (status, body)
            }
        };

        let (status, body) = save(&state, "https://mon.example").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let error = body["error"].as_str().expect("message");
        assert!(error.contains("https://mon.example"), "{error}");
        assert!(error.contains("--allowed-host"), "{error}");
        assert!(!error.contains("This host name"), "{error}");

        state.host_guard = Arc::new(HostGuard::new(false, vec!["mon.example".to_string()]));
        let (status, body) = save(&state, "https://mon.example").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, _) = save(&state, "https://other.example").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn put_settings_refuses_a_credential_variable_of_another_program() {
        // Break caught: a settings write picks which daemon variable is sent out.
        let (_fixture, state) = test_state("put-foreign-env-name").await;
        let mut payload =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        payload["export"]["azureSasEnv"] = json!("OTHER_APP_TOKEN");
        let (status, body) = put_json(router(state), "/api/settings", payload).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            body["error"],
            "export.azureSasEnv must match ^TINYTOP_[A-Z0-9_]+$"
        );
    }

    #[tokio::test]
    async fn alert_switches_are_saved_and_must_be_booleans() {
        let (_fixture, state) = test_state("alert-switches").await;
        let mut payload = serde_json::to_value(state.store.get_settings().await.expect("settings"))
            .expect("settings should serialize");
        assert_eq!(payload["alerts"]["disks"], true);
        assert_eq!(payload["alerts"]["temperature"], false);
        payload["alerts"]["disks"] = json!(false);
        payload["alerts"]["temperature"] = json!(true);
        let (status, body) =
            put_json(router(state.clone()), "/api/settings", payload.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["alerts"]["disks"], false);
        assert_eq!(body["alerts"]["temperature"], true);

        payload["alerts"]["temperature"] = json!("yes");
        let (status, body) = put_json(router(state), "/api/settings", payload).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    }

    #[tokio::test]
    async fn import_refuses_a_credential_variable_of_another_program() {
        // ADR 0044, decision 5: a stored name is replaced, an imported one is refused.
        let (_fixture, state) = test_state("import-foreign-env-name").await;
        let previous = state.store.get_settings().await.expect("settings");
        for uri in ["/api/settings/import?dryRun=true", "/api/settings/import"] {
            let mut candidate = serde_json::to_value(&previous).expect("settings JSON");
            candidate["alerts"]["headersEnvVar"] = json!("OTHER_APP_TOKEN");
            let document = json!({ "tinytopConfigVersion": 1, "settings": candidate });
            let (status, body) = post_json(router(state.clone()), uri, document).await;
            assert!(
                body.to_string()
                    .contains("alerts.headersEnvVar must match ^TINYTOP_[A-Z0-9_]+$"),
                "{uri}: {status} {body}"
            );
            if !uri.contains("dryRun") {
                assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            }
        }
        assert_eq!(
            state.store.get_settings().await.expect("settings"),
            previous
        );
    }

    #[tokio::test]
    async fn coverage_says_when_a_replaced_headers_variable_is_not_set() {
        // Break caught: after an upgrade, alerts and metrics go out without
        // their headers and nothing but the startup log says so.
        let (fixture, state) = test_state("replaced-headers").await;
        save_alert_settings(&state, "http://127.0.0.1:1/hook", true).await;
        let (_, body) = request_json(router(state.clone()), "/api/history/coverage").await;
        assert!(body["alerts"].get("headersNote").is_none(), "{body}");
        assert!(body["otel"].get("headersNote").is_none(), "{body}");

        let pool = sqlx::SqlitePool::connect(&fixture.url).await.expect("pool");
        sqlx::query(
            "UPDATE app_settings SET value_json = json_set(value_json, '$.alerts.headersEnvVar', 'MY_HOOK_HEADERS', '$.otel.headersEnvVar', 'MY_OTEL_HEADERS') WHERE setting_key = 'dashboard'",
        )
        .execute(&pool)
        .await
        .expect("older document should be written");
        pool.close().await;

        let (status, body) = request_json(router(state.clone()), "/api/history/coverage").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for (block, stored, used) in [
            ("alerts", "MY_HOOK_HEADERS", "TINYTOP_ALERT_WEBHOOK_HEADERS"),
            ("otel", "MY_OTEL_HEADERS", "TINYTOP_OTEL_HEADERS"),
        ] {
            let note = body[block]["headersNote"].as_str().expect("a note");
            assert!(note.contains(stored) && note.contains(used), "{note}");
        }
    }

    #[test]
    fn a_replaced_variable_that_is_set_needs_no_note() {
        let replaced = [ReplacedEnvVarName {
            field: "alerts.headersEnvVar",
            stored: "MY_HOOK_HEADERS".to_string(),
            used: "TINYTOP_ALERT_WEBHOOK_HEADERS".to_string(),
        }];
        let note = |field, set| replaced_headers_note(&replaced, field, |_| set);
        assert!(note("alerts.headersEnvVar", false).is_some());
        assert_eq!(note("alerts.headersEnvVar", true), None);
        assert_eq!(note("otel.headersEnvVar", false), None);
    }

    #[tokio::test]
    async fn coverage_reports_a_quiet_alerts_block_by_default() {
        // Break caught: alert health is missing from coverage, or alerts default to on.
        let (_fixture, state) = test_state("coverage-alerts-default").await;
        let (status, body) = request_json(router(state), "/api/history/coverage").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["alerts"]["enabled"], false);
        assert_eq!(body["alerts"]["sentCount"], 0);
        assert_eq!(body["alerts"]["failureCount"], 0);
        assert_eq!(body["alerts"]["webhookTarget"], "");
    }

    #[tokio::test]
    async fn put_settings_rejects_a_bad_alert_webhook_with_400() {
        // Break caught: an invalid webhook URL passes the authoritative PUT boundary.
        let (_fixture, state) = test_state("put-bad-alert-url").await;
        let mut payload =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        payload["alerts"]["enabled"] = json!(true);
        payload["alerts"]["webhookUrl"] = json!("http://user:pw@127.0.0.1/hook");
        let (status, body) = put_json(router(state), "/api/settings", payload).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.starts_with("alerts.webhookUrl"))
        );
    }

    #[tokio::test]
    async fn packwatch_status_requires_a_settings_token_and_keeps_targets_private() {
        let (fixture, state) = test_state("packwatch-status").await;
        let app = router(state);
        let path = "/api/packwatch";
        let (status, body) = request_json(app.clone(), path).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        let (status, body) =
            request_json_with_token(app.clone(), path, Some(TEST_SETTINGS_TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["configuration"]["profile"], "monitor");
        let dir = fixture.directory.join("history.sqlite.packwatch");
        assert!(!dir.exists());
        // Let the store create its own private directory with platform ACLs.
        let db = tinytop_store::packwatch::HealthStore::open(&dir.join("packwatch.sqlite"))
            .await
            .unwrap();
        db.compare_exchange_config(
            0,
            &json!({"version":1,"profile":"combined","checks":[{
                "id":"localready","kind":"http","target":"https://example.org/private"
            }]}),
        )
        .await
        .unwrap();
        let (status, body) = request_json_with_token(app, path, Some(TEST_SETTINGS_TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["configuration"]["checks"][0]["id"], "localready");
        assert!(!body.to_string().contains("example.org"));
        assert!(!body.to_string().contains("private"));
    }

    #[tokio::test]
    async fn alert_test_without_a_saved_webhook_is_a_400() {
        // Break caught: the test button posts somewhere undefined, or 500s.
        let (_fixture, state) = test_state("alert-test-no-url").await;
        let (status, body) = post_json(router(state), "/api/alerts/test", json!({})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("alerts.webhookUrl"))
        );
    }

    #[tokio::test]
    async fn alert_test_delivers_to_the_saved_webhook_and_updates_coverage() {
        // Break caught: the endpoint does not reach the receiver, or coverage leaks the URL path.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buffer = vec![0_u8; 8192];
            let mut total = 0;
            loop {
                let read = socket.read(&mut buffer[total..]).await.expect("read");
                total += read;
                let text = String::from_utf8_lossy(&buffer[..total]).to_string();
                if text.contains("\"kind\":\"test\"") || read == 0 {
                    break;
                }
            }
            socket
                .write_all(
                    b"HTTP/1.1 204 No Content\r\nconnection: close\r\ncontent-length: 0\r\n\r\n",
                )
                .await
                .expect("write");
            String::from_utf8_lossy(&buffer[..total]).to_string()
        });
        let (_fixture, state) = test_state("alert-test-delivers").await;
        save_alert_settings(&state, &format!("http://{address}/secret-topic"), false).await;

        let app = router(state);
        let (status, body) = post_json(app.clone(), "/api/alerts/test", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], true);
        assert_eq!(body["httpStatus"], 204);
        let received = server.await.expect("server task");
        assert!(received.starts_with("POST /secret-topic"));

        let (_, coverage) = request_json(app, "/api/history/coverage").await;
        assert_eq!(coverage["alerts"]["sentCount"], 1);
        assert_eq!(
            coverage["alerts"]["webhookTarget"],
            format!("http://{address}")
        );
        assert!(!coverage.to_string().contains("secret-topic"));
    }

    #[tokio::test]
    async fn alert_test_reports_an_unreachable_webhook_as_502_and_counts_it() {
        // Break caught: a dead receiver is reported as success, hangs, or echoes the URL.
        let (_fixture, state) = test_state("alert-test-unreachable").await;
        save_alert_settings(&state, "http://127.0.0.1:1/secret-topic", false).await;
        let app = router(state);
        let (status, body) = post_json(app.clone(), "/api/alerts/test", json!({})).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
        assert_eq!(body["ok"], false);
        assert!(!body.to_string().contains("secret-topic"));
        let (_, coverage) = request_json(app, "/api/history/coverage").await;
        assert_eq!(coverage["alerts"]["failureCount"], 1);
    }

    #[tokio::test]
    async fn put_settings_rejects_a_bad_otel_endpoint_with_400() {
        // Break caught: invalid exporter endpoints pass the authoritative HTTP PUT boundary.
        let (_fixture, state) = test_state("put-bad-otel-endpoint").await;
        let mut payload =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        payload["otel"]["endpoint"] = json!("not-an-http-url");

        let (status, body) = put_json(router(state), "/api/settings", payload).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            body["error"],
            "otel.endpoint must be an http:// or https:// URL with a host and without credentials"
        );
    }

    #[tokio::test]
    async fn otel_metrics_route_returns_registry_with_all_enabled_by_default() {
        // Break caught: the route is missing, reorders the registry, or defaults a
        // metric to disabled even though the stored disabled set is empty.
        let (_fixture, state) = test_state("otel-metrics-default").await;
        let (status, body) = request_json(router(state), "/api/otel/metrics").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["unknown"], json!([]));
        let metrics = body["metrics"]
            .as_array()
            .expect("metrics should be an array");
        assert_eq!(metrics.len(), 21);
        assert_eq!(
            metrics
                .iter()
                .map(|metric| metric["name"].as_str().expect("metric name"))
                .collect::<Vec<_>>(),
            [
                "system.cpu.utilization",
                "system.memory.utilization",
                "system.memory.usage",
                "system.memory.limit",
                "system.paging.utilization",
                "system.cpu.load_average.1m",
                "system.cpu.load_average.5m",
                "system.cpu.load_average.15m",
                "system.filesystem.utilization",
                "system.filesystem.usage",
                "tinytop.load.percent",
                "tinytop.pressure.some",
                "tinytop.pressure.full",
                "tinytop.disk.io.read_bytes_per_sec",
                "tinytop.disk.io.write_bytes_per_sec",
                "tinytop.network.io.rx_bytes_per_sec",
                "tinytop.network.io.tx_bytes_per_sec",
                "hw.temperature",
                "hw.gpu.utilization",
                "hw.gpu.memory.utilization",
                "hw.gpu.memory.usage",
            ]
        );
        for metric in metrics {
            assert_eq!(metric["disabled"], false, "{metric}");
            assert!(metric["unit"].is_string(), "{metric}");
            assert!(metric["family"].is_string(), "{metric}");
            assert!(metric["description"].is_string(), "{metric}");
            assert!(metric["semanticConvention"].is_boolean(), "{metric}");
        }
    }

    #[tokio::test]
    async fn otel_metrics_route_marks_exactly_two_persisted_metrics_disabled() {
        // Break caught: persisted selections are ignored or applied to the wrong metric.
        let (_fixture, state) = test_state("otel-metrics-two-disabled").await;
        let disabled = ["system.filesystem.utilization", "system.filesystem.usage"];
        let mut settings = state.store.get_settings().await.expect("default settings");
        settings.otel.disabled_metrics = disabled.iter().map(|name| (*name).to_string()).collect();
        state
            .store
            .put_settings(&settings)
            .await
            .expect("settings should persist");

        let (status, body) = request_json(router(state), "/api/otel/metrics").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["unknown"], json!([]));
        let flags = body["metrics"]
            .as_array()
            .expect("metrics should be an array")
            .iter()
            .map(|metric| {
                (
                    metric["name"].as_str().expect("metric name"),
                    metric["disabled"].as_bool().expect("disabled flag"),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(flags.len(), 21);
        for (name, is_disabled) in flags {
            assert_eq!(is_disabled, disabled.contains(&name), "{name}");
        }
    }

    #[tokio::test]
    async fn otel_metrics_route_reports_unknown_names_without_disabling_registry_entries() {
        // Break caught: a portable future name is hidden or changes a current flag.
        let (_fixture, state) = test_state("otel-metrics-unknown").await;
        let unknown = "system.future.metric";
        let mut settings = state.store.get_settings().await.expect("default settings");
        settings.otel.disabled_metrics = vec![unknown.to_string()];
        state
            .store
            .put_settings(&settings)
            .await
            .expect("settings should persist");

        let (status, body) = request_json(router(state), "/api/otel/metrics").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["unknown"], json!([unknown]));
        let metrics = body["metrics"]
            .as_array()
            .expect("metrics should be an array");
        assert_eq!(metrics.len(), 21);
        assert!(
            metrics.iter().all(|metric| metric["disabled"] == false),
            "{body}"
        );
    }

    #[tokio::test]
    async fn put_settings_accepts_and_ignores_removed_keep_minutes() {
        let (_fixture, state) = test_state("put-ignored-json-setting").await;
        let mut document =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        document["retentionLadder"]["snapshotJsonKeepMinutes"] = json!(60);

        let (status, body) = put_json(router(state.clone()), "/api/settings", document).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body["retentionLadder"]
                .get("snapshotJsonKeepMinutes")
                .is_none()
        );
        let stored =
            serde_json::to_value(state.store.get_settings().await.expect("stored settings"))
                .expect("stored settings should serialize");
        assert!(
            stored["retentionLadder"]
                .get("snapshotJsonKeepMinutes")
                .is_none()
        );
    }

    #[tokio::test]
    async fn cancelled_collection_keeps_the_capture_guard_until_insert_finishes() {
        let (_fixture, state) = test_state("cancelled-capture-commit").await;
        let held_writer = state
            .store
            .acquire_writer_for_test()
            .await
            .expect("hold writer");
        let caller_state = state.clone();
        let caller = tokio::spawn(async move { collect_and_store(&caller_state).await });
        tokio::time::timeout(Duration::from_secs(2), async {
            while state.latest_snapshot.borrow().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("captured snapshot published before pending insertion");
        assert!(state.collector.try_lock().is_err());
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        assert!(
            state.collector.try_lock().is_err(),
            "owned task must retain the guard"
        );
        drop(held_writer);
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let completed = state
                    .completed_captures
                    .lock()
                    .expect("completion")
                    .sequence;
                if completed != 0 {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("owned insertion drains after caller cancellation");
        assert_eq!(state.store.stats().await.expect("stats").sample_count, 1);
        let _released = tokio::time::timeout(Duration::from_secs(2), state.collector.lock())
            .await
            .expect("completed insertion releases the guard");
    }

    #[tokio::test]
    async fn cancelled_queued_collection_leaves_no_owned_waiter() {
        let (_fixture, state) = test_state("cancelled-queued-capture").await;
        let held_capture = state.collector.lock().await;
        let caller_state = state.clone();
        let caller = tokio::spawn(async move { collect_and_store(&caller_state).await });
        tokio::task::yield_now().await;
        caller.abort();
        assert!(caller.await.unwrap_err().is_cancelled());
        drop(held_capture);
        tokio::task::yield_now().await;
        let _released = tokio::time::timeout(Duration::from_secs(2), state.collector.lock())
            .await
            .expect("a cancelled queued caller leaves no capture worker");
        assert!(state.latest_snapshot.borrow().is_none());
        assert_eq!(
            state
                .completed_captures
                .lock()
                .expect("completion")
                .sequence,
            0
        );
        assert_eq!(state.store.stats().await.expect("stats").sample_count, 0);
    }

    #[tokio::test]
    async fn slow_drive_sample_exports_once_and_expires() {
        let (_fixture, state) = test_state("drive-snapshot").await;
        let mut sample = insert_fixture_snapshot(&state.store, 1_000).await;
        let mut sensors = synthetic_history_sensors(2);
        sensors[0].stable_id = "drive-nvme-a-temp1".into();
        sample.snapshot.sensors = sensors.clone();
        state
            .latest_snapshot
            .send_replace(Some(Arc::new(sample.snapshot)));
        let config = CollectorConfig {
            drive_nvme: true,
            ..Default::default()
        };
        *state.collector_config.lock().await = Some(config.clone());
        *state.drive_sample.lock().unwrap() = DriveCache {
            interval: config.filesystems_interval,
            sample: DriveSample::fresh(&sensors, 900),
        };
        let (_, live) = request_json(router(state.clone()), "/api/snapshot").await;
        assert_eq!(
            state.pending_drive_sample(None).unwrap().captured_at_ms,
            900
        );
        assert!(state.pending_drive_sample(Some(900)).is_none());
        assert_eq!(live["driveSample"]["capturedAtMs"], 900);
        assert_eq!(live["driveSample"]["sensors"].as_array().unwrap().len(), 1);
        assert!(!live["sensors"].to_string().contains("drive-nvme"));
        state
            .drive_sample
            .lock()
            .unwrap()
            .sample
            .as_mut()
            .unwrap()
            .taken_at = Instant::now() - config.filesystems_interval;
        let (_, expired) = request_json(router(state), "/api/snapshot").await;
        assert!(expired.get("driveSample").is_none());
        assert!(!expired["sensors"].to_string().contains("drive-nvme"));
        assert_eq!(expired["sensors"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn latest_snapshot_is_published_by_collect_and_store() {
        // Break caught: the exporter watch channel is not updated before persistence work.
        let (_fixture, state) = test_state("latest-snapshot-watch").await;
        let receiver = state.latest_snapshot.subscribe();

        let sample = collect_and_store(&state)
            .await
            .expect("collection and persistence should succeed");

        let published = receiver
            .borrow()
            .clone()
            .expect("collector success should publish a snapshot");
        assert_eq!(published.timestamp, sample.snapshot.timestamp);
        assert_eq!(published.identity, sample.snapshot.identity);
        assert_eq!(published.memory, sample.snapshot.memory);
        assert_eq!(published.swap, sample.snapshot.swap);
        assert_eq!(published.load, sample.snapshot.load);
        // Raw /proc/stat CPU times exist only on Linux; the published copy keeps
        // them for the exporter while the persisted sample strips them.
        #[cfg(target_os = "linux")]
        assert!(published.cpu.times.is_some());
        assert!(sample.snapshot.cpu.times.is_none());
    }

    #[tokio::test]
    async fn snapshot_route_answers_503_before_the_first_collection() {
        let (_fixture, state) = test_state("snapshot-before-collection").await;

        let (status, body) = request_json(router(state), "/api/snapshot").await;

        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body, json!({ "error": "no snapshot yet" }));
    }

    #[tokio::test]
    async fn snapshot_route_answers_from_memory_with_the_store_closed() {
        let (_fixture, state) = test_state("snapshot-memory-closed-store").await;
        let sample = collect_and_store(&state)
            .await
            .expect("initial collection should succeed");
        state
            .store
            .clone()
            .close()
            .await
            .expect("store should close");

        let (coverage_status, _) =
            request_json(router(state.clone()), "/api/history/coverage").await;
        assert_eq!(coverage_status, StatusCode::INTERNAL_SERVER_ERROR);

        let (api_status, api_body) = request_json(router(state.clone()), "/api/snapshot").await;
        assert_eq!(api_status, StatusCode::OK, "{api_body}");
        assert_eq!(api_body["timestamp"], sample.snapshot.timestamp);
        assert!(api_body["filesystemsCapturedAtMs"].is_number());

        let (legacy_status, legacy_body) = request_json(router(state), "/snapshot/latest").await;
        assert_eq!(legacy_status, StatusCode::OK, "{legacy_body}");
        assert_eq!(legacy_body, api_body);
    }

    #[tokio::test]
    async fn snapshot_route_omits_gpus_when_the_collector_has_none() {
        // Break caught: an empty GPU collection serializes as `gpus: []` instead of
        // preserving the additive, absent-when-empty snapshot contract.
        let (_fixture, state) = test_state("snapshot-without-gpu").await;
        collect_and_store(&state)
            .await
            .expect("initial collection should succeed");
        // macOS and Windows hosts legitimately report a GPU, so the contract is
        // "absent exactly when the collector found none", not "always absent".
        let collected_gpus = state
            .latest_snapshot
            .borrow()
            .as_ref()
            .map(|snapshot| snapshot.gpus.len())
            .expect("a snapshot was published");

        let (status, body) = request_json(router(state), "/api/snapshot").await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body.get("gpus").is_some(), collected_gpus > 0, "{body}");
    }

    #[tokio::test]
    async fn collector_is_configured_from_settings_before_the_first_collection() {
        let (_fixture, state) = test_state("collector-first-config").await;
        let mut settings = state.store.get_settings().await.expect("default settings");
        settings.top_process_count = 3;
        let _settings = state
            .store
            .put_settings(&settings)
            .await
            .expect("settings should persist");

        configure_collector_if_changed(&state).await;
        let sample = collect_and_store(&state)
            .await
            .expect("configured collection should succeed");

        // The count is the length of each list; the sample is their union.
        // This needs a host that exposes at least three processes.
        let live = live_process_ranks(&state);
        assert_eq!(assert_two_process_lists(live.clone()), 3);
        assert!((3..=6).contains(&live.len()));
        let stored = process_ranks(&sample.snapshot);
        assert_eq!(assert_two_process_lists(stored.clone()), 3);
        assert_eq!(stored, live, "the store returns the ranks it was given");
    }

    #[test]
    fn the_store_and_the_collector_agree_on_twelve_processes_by_default() {
        // Break caught: the default is raised in one crate only, so the daemon
        // keeps twelve while `collect --json` (no database) still keeps eight.
        assert_eq!(tinytop_store::DEFAULT_TOP_PROCESS_COUNT, 12);
        assert_eq!(
            usize::try_from(tinytop_store::DEFAULT_TOP_PROCESS_COUNT).ok(),
            Some(tinytop_collectors::DEFAULT_TOP_PROCESS_COUNT)
        );
        let settings = DashboardSettings::default();
        assert_eq!(settings.top_process_count, 12);
        assert_eq!(CollectorConfig::default().top_process_count, 12);
        assert_eq!(collector_config_from(&settings).top_process_count, 12);
    }

    #[tokio::test]
    async fn a_configured_process_count_reaches_the_live_list_and_both_history_tables() {
        // Break caught: the setting trims the live list but history keeps a
        // different number of rows (or the reverse).
        let (_fixture, state) = test_state("process-count-live-and-history").await;
        let mut settings = state.store.get_settings().await.expect("default settings");
        assert_eq!(settings.top_process_count, 12);
        settings.top_process_count = 2;
        state
            .store
            .put_settings(&settings)
            .await
            .expect("settings should persist");
        configure_collector_if_changed(&state).await;

        let sample = collect_and_store(&state)
            .await
            .expect("configured collection should succeed");
        // The count is the length of each list (CPU and memory); the sample
        // is their union, so it holds between two and four rows.
        assert_eq!(
            assert_two_process_lists(live_process_ranks(&state)),
            2,
            "this test needs a host that exposes at least two processes"
        );
        let stored = process_ranks(&sample.snapshot);
        assert_eq!(assert_two_process_lists(stored.clone()), 2);
        assert_eq!(
            stored,
            live_process_ranks(&state),
            "the store returns the ranks it was given"
        );
        let collected = stored.len();
        assert!((2..=4).contains(&collected));
        let (status, live) = request_json(router(state.clone()), "/api/snapshot").await;
        assert_eq!(status, StatusCode::OK, "{live}");
        let live_ranks = live["processes"]
            .as_array()
            .expect("live processes should be an array")
            .iter()
            .map(|process| {
                let rank = |key: &str| {
                    process[key]
                        .as_u64()
                        .map(|rank| u32::try_from(rank).expect("rank fits u32"))
                };
                (rank("cpuRank"), rank("memoryRank"))
            })
            .collect::<Vec<_>>();
        assert_eq!(live_ranks.len(), collected);
        assert_eq!(assert_two_process_lists(live_ranks), 2);

        // A bounded `since` inside the fast keep window reads the per-tick
        // table; an open one reads the minute table.
        for (expected_source, since_ms) in [
            (ProcessHistorySource::Fast, Some(sample.captured_at_ms)),
            (ProcessHistorySource::Minute, None),
        ] {
            let read = state
                .store
                .read_history_processes(HistoryQuery {
                    since_ms,
                    until_ms: Some(sample.captured_at_ms),
                    limit: Some(10),
                })
                .await
                .expect("process history should read");
            assert_eq!(read.source, expected_source);
            assert_eq!(read.captures.len(), 1, "{expected_source:?}");
            assert_eq!(read.captures[0].captured_at_ms, sample.captured_at_ms);
            let stored = assert_stored_process_rows(&read.captures[0].processes, 2);
            assert_eq!(stored, collected, "{expected_source:?}");
        }
    }

    #[tokio::test]
    async fn put_settings_rejects_a_process_count_it_cannot_honour_with_400() {
        // Break caught: an out-of-range or non-numeric count passes the HTTP
        // boundary, or is refused in a different shape from other settings.
        let (_fixture, state) = test_state("put-bad-process-count").await;
        let valid =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");

        for rejected in [json!(0), json!(51), json!(-3)] {
            let mut payload = valid.clone();
            payload["topProcessCount"] = rejected.clone();
            let (status, body) = put_json(router(state.clone()), "/api/settings", payload).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}: {body}");
            assert_eq!(
                body,
                json!({ "error": "topProcessCount must be between 1 and 50" }),
                "{rejected}"
            );
        }

        for rejected in [
            json!("twelve"),
            json!("12"),
            json!(12.5),
            json!(null),
            json!(true),
        ] {
            let mut payload = valid.clone();
            payload["topProcessCount"] = rejected.clone();
            let (status, body) = put_json(router(state.clone()), "/api/settings", payload).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}: {body}");
            assert!(
                body["error"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("settings document could not be decoded: "),
                "{rejected}: {body}"
            );
        }

        // The field has no serde default: a document without it is refused,
        // never completed silently with a count the caller did not send.
        let mut without = valid.clone();
        without
            .as_object_mut()
            .expect("settings serialize to an object")
            .remove("topProcessCount");
        let (status, body) = put_json(router(state.clone()), "/api/settings", without).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(
            body["error"]
                .as_str()
                .unwrap_or_default()
                .starts_with("settings document could not be decoded: "),
            "{body}"
        );

        assert_eq!(
            state
                .store
                .get_settings()
                .await
                .expect("settings should still read")
                .top_process_count,
            12,
            "a refused write must not change the stored count"
        );
        assert!(
            state.collector_config.lock().await.is_none(),
            "a refused write must not configure the collector"
        );
    }

    #[tokio::test]
    async fn import_rejects_a_process_count_out_of_range() {
        // Break caught: the import path validates less than PUT does.
        let (_fixture, state) = test_state("import-bad-process-count").await;
        let mut candidate =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        candidate["topProcessCount"] = json!(51);
        let document = json!({ "tinytopConfigVersion": 1, "settings": candidate });

        let (status, body) =
            post_json(router(state.clone()), "/api/settings/import", document).await;

        assert_ne!(status, StatusCode::OK, "{body}");
        assert!(
            body.to_string()
                .contains("topProcessCount must be between 1 and 50"),
            "{body}"
        );
        assert_eq!(
            state
                .store
                .get_settings()
                .await
                .expect("settings should still read")
                .top_process_count,
            12
        );
    }

    #[cfg(any(
        all(target_os = "linux", feature = "linux-collector"),
        all(target_os = "macos", feature = "macos-collector"),
        all(target_os = "windows", feature = "windows-collector"),
    ))]
    #[tokio::test]
    async fn collect_and_store_reconfigures_only_when_the_settings_changed() {
        let (_fixture, state) = test_state("collector-config-change").await;
        let settings = state.store.get_settings().await.expect("default settings");
        configure_collector_if_changed(&state).await;
        assert_eq!(state.collector.lock().await.configure_calls(), 1);

        collect_and_store(&state).await.expect("first tick");
        collect_and_store(&state).await.expect("second tick");
        assert_eq!(state.collector.lock().await.configure_calls(), 1);

        let mut changed = settings;
        changed.top_process_count = 3;
        state
            .store
            .put_settings(&changed)
            .await
            .expect("changed settings should persist");

        let third = collect_and_store(&state).await.expect("third tick");
        // A live host may expose fewer processes than either configured
        // maximum. The maximum bounds each list; the sample is their union.
        let third_cpu_list = assert_two_process_lists(live_process_ranks(&state));
        assert_eq!(process_ranks(&third.snapshot), live_process_ranks(&state));
        assert!(third_cpu_list <= tinytop_collectors::DEFAULT_TOP_PROCESS_COUNT);
        assert!(
            third.snapshot.processes.len() <= 2 * tinytop_collectors::DEFAULT_TOP_PROCESS_COUNT
        );
        assert_eq!(state.collector.lock().await.configure_calls(), 2);

        let fourth = collect_and_store(&state).await.expect("fourth tick");
        let fourth_cpu_list = assert_two_process_lists(live_process_ranks(&state));
        assert_eq!(process_ranks(&fourth.snapshot), live_process_ranks(&state));
        assert!(fourth_cpu_list <= 3);
        assert!(fourth.snapshot.processes.len() <= 2 * 3);
        assert_eq!(state.collector.lock().await.configure_calls(), 2);

        changed.thermal.enabled = true;
        state
            .store
            .put_settings(&changed)
            .await
            .expect("enabled thermal settings should persist");
        collect_and_store(&state)
            .await
            .expect("thermal-enabled tick");
        assert_eq!(state.collector.lock().await.configure_calls(), 3);
        let applied = state
            .collector_config
            .lock()
            .await
            .clone()
            .expect("collector config should be recorded");
        assert!(applied.thermal_enabled);
        assert!(applied.thermal_extra_chips.is_empty());

        changed.thermal.extra_chips = vec!["cpu_thermal".to_string()];
        state
            .store
            .put_settings(&changed)
            .await
            .expect("thermal extra-chip settings should persist");
        collect_and_store(&state)
            .await
            .expect("thermal extra-chip tick");
        assert_eq!(state.collector.lock().await.configure_calls(), 4);
        let applied = state
            .collector_config
            .lock()
            .await
            .clone()
            .expect("collector config should be recorded");
        assert_eq!(applied.thermal_extra_chips, ["cpu_thermal"]);

        collect_and_store(&state)
            .await
            .expect("unchanged thermal tick");
        assert_eq!(state.collector.lock().await.configure_calls(), 4);

        changed.filesystems.include_container_mounts = true;
        state
            .store
            .put_settings(&changed)
            .await
            .expect("enabled container mounts settings should persist");
        collect_and_store(&state)
            .await
            .expect("container-mounts-enabled tick");
        assert_eq!(state.collector.lock().await.configure_calls(), 5);
        let applied = state
            .collector_config
            .lock()
            .await
            .clone()
            .expect("collector config should be recorded");
        assert!(applied.include_container_mounts);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn api_snapshot_excludes_container_mounts_by_default_and_shrinks_payload() {
        // Break caught: /api/snapshot serves 3,000 aliased Docker mounts or does not
        // respond when filesystems.includeContainerMounts is toggled via PUT /api/settings.
        let (_fixture, state) = test_state("snapshot-container-mounts").await;
        {
            let mut collector = state.collector.lock().await;
            let mut disks = vec![
                tinytop_collectors::linux::DiskEntry {
                    read_only: false,
                    name: "/dev/sdd".to_string(),
                    fs_type: "ext4".to_string(),
                    mount: std::path::PathBuf::from("/"),
                    total_bytes: 1_081_101_176_832,
                    available_bytes: 36_507_222_016,
                },
                tinytop_collectors::linux::DiskEntry {
                    read_only: false,
                    name: "C:\\".to_string(),
                    fs_type: "9p".to_string(),
                    mount: std::path::PathBuf::from("/mnt/c"),
                    total_bytes: 1_999_017_865_216,
                    available_bytes: 183_106_330_624,
                },
            ];
            disks.extend(
                (0..3_000).map(|index| tinytop_collectors::linux::DiskEntry {
                    read_only: false,
                    name: "/dev/sdd".to_string(),
                    fs_type: "ext4".to_string(),
                    mount: std::path::PathBuf::from(format!(
                        "/mnt/wsl/docker-desktop-bind-mounts/Ubuntu/{index:064x}"
                    )),
                    total_bytes: 1_081_101_176_832,
                    available_bytes: 36_507_222_016,
                }),
            );
            *collector = tinytop_collectors::linux::LinuxCollector::default()
                .with_disk_source(move || disks.clone());
        }

        collect_and_store(&state).await.expect("default collect");
        let (status, default_json) = request_json(router(state.clone()), "/api/snapshot").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            default_json["filesystems"].as_array().map(Vec::len),
            Some(2),
            "default /api/snapshot must exclude container mounts"
        );
        let default_bytes = serde_json::to_vec(&default_json)
            .expect("serialize default snapshot")
            .len();

        let mut settings =
            serde_json::to_value(state.store.get_settings().await.expect("settings"))
                .expect("settings json");
        settings["filesystems"]["includeContainerMounts"] = json!(true);
        let (put_status, put_body) =
            put_json(router(state.clone()), "/api/settings", settings).await;
        assert_eq!(put_status, StatusCode::OK, "{put_body}");

        collect_and_store(&state).await.expect("opted-in collect");
        let (status, opted_in_json) = request_json(router(state.clone()), "/api/snapshot").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            opted_in_json["filesystems"].as_array().map(Vec::len),
            Some(3_002)
        );
        let default_fs_bytes = serde_json::to_vec(&default_json["filesystems"])
            .expect("serialize default filesystems")
            .len();
        let opted_in_fs_bytes = serde_json::to_vec(&opted_in_json["filesystems"])
            .expect("serialize opted-in filesystems")
            .len();
        let opted_in_bytes = serde_json::to_vec(&opted_in_json)
            .expect("serialize opted-in snapshot")
            .len();
        assert!(
            opted_in_fs_bytes > default_fs_bytes * 100,
            "default_fs={default_fs_bytes}B opted_in_fs={opted_in_fs_bytes}B"
        );
        assert!(
            opted_in_bytes > default_bytes + 500_000,
            "default={default_bytes}B opted_in={opted_in_bytes}B"
        );
    }

    #[cfg(any(
        all(target_os = "linux", feature = "linux-collector"),
        all(target_os = "macos", feature = "macos-collector"),
        all(target_os = "windows", feature = "windows-collector"),
    ))]
    #[tokio::test]
    async fn saving_settings_through_the_router_configures_the_collector_immediately() {
        // Break caught: PUT persists settings but leaves the collector on its old
        // configuration until a collection tick finishes.
        let (_fixture, state) = test_state("settings-put-configures-collector").await;
        let mut settings =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        settings["topProcessCount"] = json!(3);

        let (status, body) = put_json(router(state.clone()), "/api/settings", settings).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        let applied = state
            .collector_config
            .lock()
            .await
            .clone()
            .expect("the save should configure the collector before responding");
        assert_eq!(applied.top_process_count, 3);
        assert_eq!(state.collector.lock().await.configure_calls(), 1);

        collect_and_store(&state)
            .await
            .expect("the following tick should succeed");
        assert_eq!(state.collector.lock().await.configure_calls(), 1);
    }

    #[cfg(any(
        all(target_os = "linux", feature = "linux-collector"),
        all(target_os = "macos", feature = "macos-collector"),
        all(target_os = "windows", feature = "windows-collector"),
    ))]
    #[tokio::test]
    async fn importing_settings_configures_the_collector_immediately() {
        // Break caught: import either skips immediate configuration or lets a dry
        // run mutate the live collector.
        let (_fixture, state) = test_state("settings-import-configures-collector").await;
        let mut candidate =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        candidate["topProcessCount"] = json!(3);
        let document = json!({ "tinytopConfigVersion": 1, "settings": candidate });

        let (dry_run_status, dry_run_body) = post_json(
            router(state.clone()),
            "/api/settings/import?dryRun=true",
            document.clone(),
        )
        .await;
        assert_eq!(dry_run_status, StatusCode::OK, "{dry_run_body}");
        assert!(state.collector_config.lock().await.is_none());
        assert_eq!(state.collector.lock().await.configure_calls(), 0);

        let (status, body) =
            post_json(router(state.clone()), "/api/settings/import", document).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        let applied = state
            .collector_config
            .lock()
            .await
            .clone()
            .expect("the import should configure the collector before responding");
        assert_eq!(applied.top_process_count, 3);
        assert_eq!(state.collector.lock().await.configure_calls(), 1);

        collect_and_store(&state)
            .await
            .expect("the following tick should succeed");
        assert_eq!(state.collector.lock().await.configure_calls(), 1);
    }

    #[tokio::test]
    async fn a_save_racing_a_tick_leaves_the_collector_matching_the_stored_settings() {
        // Break caught: a tick applies settings it read before a concurrent PUT and
        // leaves the collector disagreeing with the newest persisted row.
        let (_fixture, state) = test_state("settings-save-races-tick").await;
        let mut settings =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        settings["topProcessCount"] = json!(3);

        let (tick, (status, body)) = tokio::join!(
            collect_and_store(&state),
            put_json(router(state.clone()), "/api/settings", settings)
        );
        tick.expect("the racing tick should succeed");
        assert_eq!(status, StatusCode::OK, "{body}");

        let stored = state
            .store
            .get_settings()
            .await
            .expect("stored settings should read");
        let expected = collector_config_from(&stored);
        let applied = state
            .collector_config
            .lock()
            .await
            .clone()
            .expect("one racing caller should configure the collector");
        assert_eq!(applied, expected);
    }

    #[tokio::test]
    async fn otel_loop_never_holds_the_status_lock_across_its_sleep() {
        // Break caught: the disabled-by-default loop sleeps for a full tick while
        // holding the status lock needed by /api/history/coverage.
        let (_fixture, state) = test_state("otel-disabled-status-lock").await;
        let handle = spawn_otel_export_loop(state.clone(), Duration::from_secs(OTEL_TICK_SECS));

        tokio::time::sleep(Duration::from_millis(200)).await;
        let status = tokio::time::timeout(Duration::from_millis(500), state.otel.lock()).await;
        handle.abort();
        let _ = handle.await;

        let status = status.expect("the disabled loop must release the status lock before sleep");
        assert!(!status.enabled);
    }

    #[tokio::test]
    async fn otel_loop_counts_failures_through_the_status_and_collection_continues() {
        // New wiring coverage: the real loop owns failure accounting while collection
        // continues through the independent collector/store path.
        let (_fixture, state) = test_state("otel-loop-failure-wiring").await;
        let endpoint = "http://127.0.0.1:1/v1/metrics";
        let mut settings = state.store.get_settings().await.expect("default settings");
        settings.otel.enabled = true;
        settings.otel.endpoint = endpoint.to_string();
        settings.otel.interval_sec = OTEL_INTERVAL_SEC_RANGE.0;
        state
            .store
            .put_settings(&settings)
            .await
            .expect("enabled OTel settings should persist");
        let handle = spawn_otel_export_loop(state.clone(), Duration::from_millis(50));

        let outcome: Result<(OtelStatus, i64), String> = async {
            collect_and_store(&state)
                .await
                .map_err(|error| format!("first collection failed: {error}"))?;
            let status = wait_for_otel_status(&state, Duration::from_secs(3), |status| {
                status.failures >= 1
            })
            .await?;
            collect_and_store(&state)
                .await
                .map_err(|error| format!("second collection failed: {error}"))?;
            collect_and_store(&state)
                .await
                .map_err(|error| format!("third collection failed: {error}"))?;
            let stats = test_store(&state)
                .stats()
                .await
                .map_err(|error| format!("stats failed: {error}"))?;
            Ok((status, stats.sample_count))
        }
        .await;

        handle.abort();
        let _ = handle.await;
        let (status, sample_count) = outcome.expect("loop and collection should remain live");
        assert!(status.enabled);
        assert_eq!(status.endpoint, endpoint);
        assert!(status.last_failure_ms.is_some());
        assert!(status.last_error.is_some());
        assert_eq!(sample_count, 3);
    }

    #[tokio::test]
    async fn otel_loop_applies_a_disable_promptly_and_stops_exporting() {
        // New wiring coverage: a persisted disable reaches runtime status promptly
        // and prevents further export attempts.
        // The one-tick bound is measured outside this suite by the Fabulous
        // docs/fleet/tinytop/tools/ acceptance driver: on 2026-08-29, disable
        // applied in 8.9 s under a hung 10 s receiver; coverage took 9 ms disabled.
        let (_fixture, state) = test_state("otel-loop-disable-wiring").await;
        let mut settings = state.store.get_settings().await.expect("default settings");
        settings.otel.enabled = true;
        settings.otel.endpoint = "http://127.0.0.1:1/v1/metrics".to_string();
        settings.otel.interval_sec = OTEL_INTERVAL_SEC_RANGE.0;
        state
            .store
            .put_settings(&settings)
            .await
            .expect("enabled OTel settings should persist");
        let handle = spawn_otel_export_loop(state.clone(), Duration::from_millis(50));

        let outcome: Result<(u64, u64), String> = async {
            collect_and_store(&state)
                .await
                .map_err(|error| format!("collection failed: {error}"))?;
            wait_for_otel_status(&state, Duration::from_secs(3), |status| {
                status.failures >= 1
            })
            .await?;

            let mut disabled = state
                .store
                .get_settings()
                .await
                .map_err(|error| format!("settings read failed: {error}"))?;
            disabled.otel.enabled = false;
            state
                .store
                .put_settings(&disabled)
                .await
                .map_err(|error| format!("disable write failed: {error}"))?;
            let status =
                wait_for_otel_status(&state, Duration::from_secs(1), |status| !status.enabled)
                    .await?;
            let failures_at_disable = status.failures;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let failures_after_six_ticks = state.otel.lock().await.failures;
            Ok((failures_at_disable, failures_after_six_ticks))
        }
        .await;

        handle.abort();
        let _ = handle.await;
        let (failures_at_disable, failures_after_six_ticks) =
            outcome.expect("disable should be applied by the loop");
        assert_eq!(failures_after_six_ticks, failures_at_disable);
    }

    #[test]
    fn unchanged_build_failure_waits_for_interval() {
        // Break caught: an unchanged failed pipeline build is retried on every 5-second tick.
        let settings = tinytop_store::otel_settings::OtelSettings {
            enabled: true,
            interval_sec: 60,
            ..tinytop_store::otel_settings::OtelSettings::default()
        };
        let mut schedule = OtelSchedule::default();

        assert!(schedule.observe(&settings));
        assert!(schedule.is_due(1_000, settings.interval_sec));
        schedule.mark_attempt(1_000);
        assert!(!schedule.observe(&settings));
        assert!(!schedule.is_due(6_000, settings.interval_sec));
        assert!(schedule.is_due(61_000, settings.interval_sec));

        let changed = tinytop_store::otel_settings::OtelSettings {
            endpoint: "https://collector.example/v1/metrics".to_string(),
            ..settings
        };
        assert!(schedule.observe(&changed));
        assert!(schedule.is_due(6_000, changed.interval_sec));

        let disabled = OtelSettings {
            enabled: false,
            ..changed.clone()
        };
        assert!(schedule.observe(&disabled));
        assert!(!schedule.observe(&disabled));
        let reenabled = OtelSettings {
            enabled: true,
            ..disabled
        };
        assert!(schedule.observe(&reenabled));
        assert!(schedule.is_due(6_000, reenabled.interval_sec));
    }

    #[test]
    fn otel_schedule_clamps_intervals_edited_outside_the_settings_api() {
        // Break caught: a hand-edited zero interval exports on every tick, while
        // an oversized interval can postpone export indefinitely.
        let mut schedule = OtelSchedule::default();
        schedule.mark_attempt(1_000);

        assert!(!schedule.is_due(2_000, 0));
        assert!(schedule.is_due(6_000, 0));

        let hour_ms = 3_600_000;
        schedule.mark_attempt(1_000);
        assert!(!schedule.is_due(1_000 + hour_ms - 1, i64::MAX));
        assert!(schedule.is_due(1_000 + hour_ms, i64::MAX));
    }

    #[test]
    fn next_tick_delay_subtracts_elapsed_work_and_saturates_at_zero() {
        // Break caught: a completed export always waits one additional full tick
        // before settings are read again.
        let tick = Duration::from_secs(5);
        assert_eq!(next_tick_delay(tick, Duration::ZERO), tick);
        assert_eq!(next_tick_delay(tick, tick), Duration::ZERO);
        assert_eq!(
            next_tick_delay(tick, Duration::from_secs(7)),
            Duration::ZERO
        );
        assert_eq!(
            next_tick_delay(tick, Duration::from_secs(2)),
            Duration::from_secs(3)
        );
    }

    #[tokio::test]
    async fn coverage_reports_pressure_since_after_a_breach() {
        // Break caught: the HTTP coverage shape drops the persisted breach start/check time.
        let (_fixture, state) = test_state("coverage-pressure-since").await;
        let provider = ScriptedFreeBytes::new([Ok(100)]);
        let mut ladder = tinytop_store::retention_ladder::RetentionLadder::default();
        ladder.disk_check.min_free_bytes = 200;
        let now = 1_234_567;
        let report = check_disk(&state.store, &provider, &ladder, now)
            .await
            .expect("scripted breach should succeed");
        assert_eq!(report.transition, DiskTransition::Breached);

        let (status, body) = request_json(router(state), "/api/history/coverage").await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["disk"]["pressure"], true);
        assert!(body["disk"]["pressureSinceMs"].is_number(), "{body}");
        assert_eq!(body["disk"]["pressureSinceMs"], now);
        assert!(body["disk"]["lastCheckMs"].is_number(), "{body}");
        assert_eq!(body["disk"]["lastCheckMs"], now);
    }

    #[tokio::test]
    async fn filesystems_endpoint_filters_by_mount_and_clamps_limit() {
        let (_fixture, state) = test_state("filesystems").await;
        let now = now_ms().expect("test time");
        insert_fixture_snapshot(&state.store, now - 120_000).await;
        insert_fixture_snapshot(&state.store, now - 60_000).await;

        let uri = format!(
            "/api/history/filesystems?sinceMs={}&untilMs={now}&mount=%2Fdata&limit=0",
            now - 180_000
        );
        let (status, body) = request_json(router(state.clone()), &uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let filesystems = body["filesystems"].as_array().expect("filesystem rows");
        assert_eq!(filesystems.len(), 1, "limit=0 must clamp to one row");
        assert_eq!(filesystems[0]["mount"], "/data");
        assert_eq!(filesystems[0]["capturedAtMs"], now - 120_000);

        let uri = format!(
            "/api/history/filesystems?sinceMs={}&untilMs={now}&mount=%2Fdata&limit=99999",
            now - 180_000
        );
        let (status, body) = request_json(router(state), &uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let filesystems = body["filesystems"].as_array().expect("filesystem rows");
        assert_eq!(
            filesystems.len(),
            1,
            "schema v3 stores unchanged filesystems only once"
        );
        assert!(filesystems.iter().all(|row| row["mount"] == "/data"));
    }

    #[tokio::test]
    async fn redaction_setting_covers_every_response_that_carries_a_command() {
        const SECRET: &str = "hunter2";
        let (fixture, state) = test_state("redaction").await;
        let now = now_ms().expect("test time");
        let mut sample = insert_fixture_snapshot(&state.store, now - 60_000).await;
        sample.snapshot.processes[0].command = format!("worker --password {SECRET} --port 80");
        state
            .store
            .insert_snapshot(now - 30_000, &sample.snapshot)
            .await
            .expect("snapshot should insert");
        state
            .latest_snapshot
            .send_replace(Some(Arc::new(sample.snapshot)));
        let uris = [
            "/api/snapshot".to_string(),
            "/snapshot/latest".to_string(),
            format!("/api/history?sinceMs={}&untilMs={now}", now - 90_000),
            format!("/history?sinceMs={}&untilMs={now}", now - 90_000),
            format!(
                "/api/history/processes?sinceMs={}&untilMs={now}",
                now - 90_000
            ),
        ];

        for uri in &uris {
            let (status, body) = request_json(router(state.clone()), uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {body}");
            assert!(body.to_string().contains(SECRET), "{uri}: {body}");
        }

        let mut settings = state.store.get_settings().await.expect("settings");
        settings.redaction_default = true;
        let (status, body) = put_json(
            router(state.clone()),
            "/api/settings",
            serde_json::to_value(&settings).expect("settings JSON"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        // The rows were stored before the switch, so this also covers history.
        for uri in &uris {
            let (status, body) = request_json(router(state.clone()), uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {body}");
            let body = body.to_string();
            assert!(!body.contains(SECRET), "{uri}: {body}");
            assert!(
                body.contains("worker --password [redacted] --port 80"),
                "{uri}: {body}"
            );
        }

        // MCP: the text filter must not find what the result hides.
        for (filter, matches) in [("--password", 1), (SECRET, 0)] {
            let (status, body) = post_json(
                router(state.clone()),
                "/mcp",
                json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": "get_top_processes", "arguments": { "filter": filter } }
                }),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let result = &body["result"]["structuredContent"];
            let processes = result["processes"].as_array().expect("processes");
            assert_eq!(processes.len(), matches, "{filter}: {result}");
            assert!(!result.to_string().contains(SECRET), "{result}");
        }

        // A pushed export.
        let mut settings = state.store.get_settings().await.expect("settings");
        settings.export.destination = "local".to_string();
        settings.export.local_dir = fixture.directory.join("exports").display().to_string();
        settings.export.format = "json".to_string();
        settings.export.compression = "none".to_string();
        state.store.put_settings(&settings).await.expect("save");
        let (status, receipt) =
            post_json(router(state.clone()), "/api/export/test", json!({})).await;
        assert_eq!(status, StatusCode::OK, "{receipt}");
        let exported =
            std::fs::read_to_string(receipt["location"].as_str().expect("location")).expect("file");
        assert!(!exported.contains(SECRET));
        assert!(exported.contains("worker --password [redacted] --port 80"));

        // The database keeps what was collected.
        let stored = state
            .store
            .read_history(HistoryQuery {
                since_ms: Some(now - 90_000),
                until_ms: Some(now),
                limit: Some(10),
            })
            .await
            .expect("history");
        assert!(
            serde_json::to_string(&stored)
                .expect("history JSON")
                .contains(SECRET)
        );
    }

    #[tokio::test]
    async fn the_scheduled_export_is_redacted() {
        const SECRET: &str = "hunter2";
        let (fixture, state) = test_state("scheduled-redaction").await;
        let now = now_ms().expect("test time");
        let mut sample = insert_fixture_snapshot(&state.store, now - 60_000).await;
        sample.snapshot.processes[0].command = format!("worker --password {SECRET} --port 80");
        state
            .store
            .insert_snapshot(now - 30_000, &sample.snapshot)
            .await
            .expect("snapshot should insert");
        let exports = fixture.directory.join("exports");
        let mut settings = state.store.get_settings().await.expect("settings");
        settings.redaction_default = true;
        settings.export.enabled = true;
        settings.export.destination = "local".to_string();
        settings.export.local_dir = exports.display().to_string();
        settings.export.format = "json".to_string();
        settings.export.compression = "none".to_string();
        state.store.put_settings(&settings).await.expect("save");

        let (shutdown, shutdown_rx) = watch::channel(false);
        let export_loop = spawn_auto_export_loop_with_shutdown(state, shutdown_rx);
        let exported = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                // The file sits in folders named after the host and the date.
                let mut path = exports.clone();
                while let Some(entry) = std::fs::read_dir(&path)
                    .ok()
                    .and_then(|mut entries| entries.next()?.ok())
                {
                    path = entry.path();
                }
                let written = std::fs::read_to_string(&path).ok();
                // The file is complete once it parses.
                if let Some(text) = written
                    && serde_json::from_str::<JsonValue>(&text).is_ok()
                {
                    return text;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the scheduled export should write a file");
        shutdown.send(true).expect("shutdown");
        export_loop.await.expect("export loop");

        assert!(!exported.contains(SECRET));
        assert!(exported.contains("worker --password [redacted] --port 80"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_requested_collection_is_redacted() {
        struct Busy(std::process::Child);
        impl Drop for Busy {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let secret = format!("hunter2-{}", std::process::id());
        let flag = format!("--probe-{}-password", std::process::id());
        // It has to use the processor to be among the listed processes.
        let _busy = Busy(
            std::process::Command::new("sh")
                .args(["-c", "while :; do :; done", "probe", &flag, &secret])
                .spawn()
                .expect("probe process"),
        );
        let (_fixture, state) = test_state("collect-redaction").await;
        let mut settings = state.store.get_settings().await.expect("settings");
        settings.top_process_count = tinytop_store::MAX_TOP_PROCESS_COUNT;
        let mut collect_until = async |redact: bool, wanted: String| {
            settings.redaction_default = redact;
            let document = serde_json::to_value(&settings).expect("settings JSON");
            let (status, body) = put_json(router(state.clone()), "/api/settings", document).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            for _ in 0..60 {
                let (status, body) = request_json_with_token(
                    router(state.clone()),
                    "/snapshot/collect",
                    Some(TEST_SETTINGS_TOKEN),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{body}");
                let body = body.to_string();
                assert!(!redact || !body.contains(&secret), "the secret got out");
                if body.contains(&wanted) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            panic!("the probe process was never listed as {wanted:?}");
        };
        collect_until(false, format!("{flag} {secret}")).await;
        collect_until(true, format!("{flag} [redacted]")).await;
    }

    #[tokio::test]
    async fn base_path_routes_only_after_normalization() {
        let (_db, state) = test_state("prefix").await;
        let app = mounted_router(state.clone(), "/tools/mon");
        let send = |path: &str| {
            app.clone().oneshot(
                axum::http::Request::builder()
                    .uri(path)
                    .header(header::HOST, "127.0.0.1:4274")
                    .body(Body::empty())
                    .unwrap(),
            )
        };
        let redirect = send("/tools/mon?a=1%202").await.unwrap();
        assert_eq!(redirect.status(), StatusCode::PERMANENT_REDIRECT);
        assert_eq!(redirect.headers()[header::LOCATION], "/tools/mon/?a=1%202");
        for path in [
            "/api/version",
            "/health",
            "/tools/mon/api/version",
            "/tools/mon/health",
        ] {
            assert_eq!(send(path).await.unwrap().status(), StatusCode::OK, "{path}");
        }
        for path in [
            "/",
            "/version",
            "/api/settings",
            "/tools/mon2/health",
            "/tools/mon//health",
            "/tools/mon/../health",
            "/tools/mon/%2fhealth",
            "/tools/mon/%2e%2e/api/settings",
            "/tools/mon/tools/mon/health",
        ] {
            assert_eq!(
                send(path).await.unwrap().status(),
                StatusCode::NOT_FOUND,
                "{path}"
            );
        }
        assert_eq!(
            send("/tools/mon/snapshot/collect").await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        for path in [
            "/",
            "/embed",
            "/api/settings",
            "/api/snapshot",
            "/app.js",
            "/mcp",
        ] {
            let bare = router(state.clone())
                .oneshot(
                    axum::http::Request::builder()
                        .uri(path)
                        .header(header::HOST, "127.0.0.1:4274")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                send(&format!("/tools/mon{path}")).await.unwrap().status(),
                bare.status(),
                "{path}"
            );
        }
    }
    #[tokio::test]
    async fn legacy_collect_requires_a_token_and_a_permitted_origin_before_collecting() {
        let (_fixture, state) = test_state("collect-write-guard").await;
        let before = state.store.stats().await.expect("stats").sample_count;
        for (method, uri, token, origin, expected) in [
            (
                "GET",
                "/snapshot/collect",
                None,
                None,
                StatusCode::UNAUTHORIZED,
            ),
            (
                "GET",
                "/snapshot/collect?compatibility=true",
                Some("wrong"),
                None,
                StatusCode::UNAUTHORIZED,
            ),
            (
                "HEAD",
                "/snapshot/collect",
                None,
                None,
                StatusCode::UNAUTHORIZED,
            ),
            (
                "GET",
                "/snapshot/collect",
                Some(TEST_SETTINGS_TOKEN),
                Some("https://foreign.example"),
                StatusCode::FORBIDDEN,
            ),
            (
                "GET",
                "/snapshot/collect",
                Some(TEST_SETTINGS_TOKEN),
                Some("null"),
                StatusCode::FORBIDDEN,
            ),
        ] {
            let mut request = Request::builder()
                .method(method)
                .uri(uri)
                .header(header::HOST, "127.0.0.1:4274")
                .header(UI_TOKEN_HEADER, state.interfaces.ui_token());
            if let Some(token) = token {
                request = request.header(SETTINGS_TOKEN_HEADER, token);
            }
            if let Some(origin) = origin {
                request = request.header(header::ORIGIN, origin);
            }
            let response = router(state.clone())
                .oneshot(request.body(Body::empty()).expect("request"))
                .await
                .expect("response");
            assert_eq!(response.status(), expected, "{method} {uri} {origin:?}");
            assert!(state.latest_snapshot.borrow().is_none());
            assert_eq!(
                state.store.stats().await.expect("stats").sample_count,
                before,
                "a refused collection must not write history"
            );
        }

        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/snapshot/collect?compatibility=true")
                    .header(header::HOST, "localhost:4274")
                    .header(header::ORIGIN, "http://localhost:4274")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.expect("body");
        let snapshot: JsonValue = serde_json::from_slice(&bytes.to_bytes()).expect("snapshot JSON");
        assert!(
            snapshot["cpu"].is_object(),
            "the legacy response remains a snapshot"
        );
        assert!(state.latest_snapshot.borrow().is_some());
        assert_eq!(
            state.store.stats().await.expect("stats").sample_count,
            before + 1
        );

        // Reading that stored snapshot still needs no write credential.
        for uri in ["/api/snapshot", "/snapshot/latest", "/history"] {
            let (status, body) = request_json(router(state.clone()), uri).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        }
    }

    #[tokio::test]
    async fn update_checks_require_local_operator_and_token() {
        let (_fixture, state) = test_state("update-local").await;
        for (method, path) in [("PUT", "/api/updates"), ("POST", "/api/updates/check")] {
            for (peer, token, expected) in [
                ("127.0.0.1:1234", "", StatusCode::UNAUTHORIZED),
                ("192.0.2.1:1234", TEST_SETTINGS_TOKEN, StatusCode::FORBIDDEN),
            ] {
                let request = Request::builder()
                    .method(method)
                    .uri(path)
                    .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()))
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(SETTINGS_TOKEN_HEADER, token)
                    .body(Body::from(r#"{"daily":true}"#))
                    .unwrap();
                let response = router(state.clone()).oneshot(request).await.unwrap();
                assert_eq!(response.status(), expected);
            }
        }
        assert!(!state.store.daily_updates_enabled().await.unwrap());
        let request = Request::builder()
            .method("PUT")
            .uri("/api/updates")
            .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
            .header(header::CONTENT_TYPE, "application/json")
            .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
            .body(Body::from(r#"{"daily":true}"#))
            .unwrap();
        assert_eq!(
            router(state.clone())
                .oneshot(request)
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert!(state.store.daily_updates_enabled().await.unwrap());
        state.store.close().await.unwrap();
    }

    #[tokio::test]
    async fn allow_remote_does_not_remove_collection_authentication() {
        let (_fixture, mut state) = test_state("collect-remote-token").await;
        state.host_guard = Arc::new(HostGuard::new(true, Vec::new()));
        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/snapshot/collect")
                    .header(header::HOST, "foreign.example")
                    .header(header::ORIGIN, "https://foreign.example")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(state.store.stats().await.expect("stats").sample_count, 0);
        assert!(state.latest_snapshot.borrow().is_none());
    }

    #[tokio::test]
    async fn settings_change_only_with_the_token() {
        let (_fixture, state) = test_state("settings-token").await;
        let before = state.store.get_settings().await.expect("settings");
        let mut changed = before.clone();
        changed.top_process_count = 7;
        let changed = serde_json::to_string(&changed).expect("settings JSON");
        let send = |method: &'static str, uri: &'static str, token: Option<&'static str>| {
            let mut request = Request::builder()
                .method(method)
                .uri(uri)
                .header(header::CONTENT_TYPE, "application/json")
                // The dashboard's page token is not enough: any local process
                // can read it from the served page.
                .header(UI_TOKEN_HEADER, state.interfaces.ui_token());
            if let Some(token) = token {
                request = request.header(SETTINGS_TOKEN_HEADER, token);
            }
            let request = request
                .body(Body::from(changed.clone()))
                .expect("request should build");
            let app = router(state.clone());
            async move {
                let response = app.oneshot(request).await.expect("response");
                let status = response.status();
                let bytes = response.into_body().collect().await.expect("body");
                (
                    status,
                    serde_json::from_slice::<JsonValue>(&bytes.to_bytes()).expect("JSON"),
                )
            }
        };

        for (method, uri) in [
            ("PUT", "/api/settings"),
            ("POST", "/api/settings/import"),
            ("POST", "/api/settings/import?dryRun=true"),
            ("POST", "/api/alerts/test"),
            ("POST", "/api/export/test"),
        ] {
            for token in [None, Some(""), Some("test-settings-token")] {
                let (status, body) = send(method, uri, token).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}: {body}");
                assert_eq!(body["code"], "settings_token_required");
                assert!(!body.to_string().contains(TEST_SETTINGS_TOKEN));
            }
            let (status, body) = send(method, uri, Some(TEST_SETTINGS_TOKEN)).await;
            assert_ne!(status, StatusCode::UNAUTHORIZED, "{method} {uri}: {body}");
        }
        assert_eq!(
            state
                .store
                .get_settings()
                .await
                .expect("settings")
                .top_process_count,
            7,
            "the request with the token should have been applied"
        );

        // Reading stays open, and other refusals keep their status.
        for (method, uri, expected) in [
            ("GET", "/api/settings", StatusCode::OK),
            ("GET", "/api/settings/export", StatusCode::OK),
            ("DELETE", "/api/settings", StatusCode::METHOD_NOT_ALLOWED),
            ("GET", "/api/alerts/test", StatusCode::METHOD_NOT_ALLOWED),
            ("POST", "/snapshot/collect", StatusCode::METHOD_NOT_ALLOWED),
            ("POST", "/api/missing", StatusCode::NOT_FOUND),
        ] {
            let (status, body) = send(method, uri, None).await;
            assert_eq!(status, expected, "{method} {uri}: {body}");
        }
    }

    #[tokio::test]
    async fn without_a_usable_token_every_settings_route_says_why() {
        let (_fixture, mut state) = test_state("no-settings-token").await;
        state.settings_token = Arc::new(Err("cannot create /data/x.token: denied".to_string()));
        for uri in [
            "/api/settings/import",
            "/api/settings/import?dryRun=true",
            "/api/alerts/test",
            "/api/export/test",
        ] {
            let (status, body) = post_json(router(state.clone()), uri, json!({})).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}: {body}");
            assert_eq!(body["code"], "settings_token_unavailable");
            let error = body["error"].as_str().expect("message");
            assert!(
                error.contains("cannot create /data/x.token: denied"),
                "{error}"
            );
        }
        let (status, _) = put_json(router(state.clone()), "/api/settings", json!({})).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        let (status, body) = request_json_with_token(
            router(state.clone()),
            "/snapshot/collect",
            Some(TEST_SETTINGS_TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "settings_token_unavailable");
        assert!(state.latest_snapshot.borrow().is_none());
        assert_eq!(state.store.stats().await.expect("stats").sample_count, 0);
        let (status, _) = request_json(router(state), "/api/settings").await;
        assert_eq!(status, StatusCode::OK, "reading stays open");
    }

    #[tokio::test]
    async fn processes_endpoint_groups_by_capture_time() {
        let (_fixture, state) = test_state("processes").await;
        let now = now_ms().expect("test time");
        insert_fixture_snapshot(&state.store, now - 120_000).await;
        insert_fixture_snapshot(&state.store, now - 60_000).await;

        let uri = format!(
            "/api/history/processes?sinceMs={}&untilMs={now}&limit=10",
            now - 180_000
        );
        let (status, body) = request_json(router(state.clone()), &uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let captures = body["captures"].as_array().expect("process captures");
        assert_eq!(captures.len(), 2);
        assert_eq!(captures[0]["capturedAtMs"], now - 120_000);
        assert_eq!(captures[1]["capturedAtMs"], now - 60_000);
        assert_eq!(captures[0]["processes"].as_array().unwrap().len(), 2);
        assert_eq!(captures[0]["processes"][0]["rank"], 0);
        assert_eq!(captures[0]["processes"][1]["rank"], 1);

        let uri = format!(
            "/api/history/processes?sinceMs={}&untilMs={now}&limit=99999",
            now - 180_000
        );
        let (status, body) = request_json(router(state), &uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let captures = body["captures"].as_array().expect("process captures");
        assert_eq!(captures.len(), 2, "large limit must return every capture");
    }

    #[tokio::test]
    async fn history_route_returns_the_assembled_snapshot_written_by_the_store() {
        let (_fixture, state) = test_state("assembled-history-route").await;
        let now = now_ms().expect("test time");
        let recent_at = now - 10 * 60_000;
        let written = insert_fixture_snapshot(&state.store, recent_at).await;

        let uri = format!(
            "/api/history?sinceMs={}&untilMs={now}&limit=10",
            now - 15 * 60_000
        );
        let (status, body) = request_json(router(state), &uri).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let samples = body["samples"].as_array().expect("history samples");
        assert_eq!(samples.len(), 1);
        assert_eq!(
            samples[0],
            serde_json::to_value(written).expect("written sample should serialize")
        );
    }

    #[test]
    fn static_relative_path_serves_ladder_rules() {
        assert_eq!(
            static_relative_path("/ladder-rules.js"),
            Some(Path::new("ladder-rules.js"))
        );
    }

    fn csp(response: &Response) -> &str {
        response
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .expect("CSP header should be present")
            .to_str()
            .expect("CSP header should be valid ASCII")
    }

    #[test]
    fn embed_frame_ancestors_preserves_a_valid_configuration() {
        let mut response = Response::new(Body::empty());
        insert_embed_frame_ancestors(&mut response, "'self' https://example.com");
        assert_eq!(csp(&response), "frame-ancestors 'self' https://example.com");
    }

    #[test]
    fn embed_frame_ancestors_falls_back_to_self_on_invalid_header_bytes() {
        // A bell control char passes the newline/CR check but is rejected by
        // HeaderValue::from_str — the header must still be set, to `'self'` (D2).
        let mut response = Response::new(Body::empty());
        insert_embed_frame_ancestors(&mut response, "'self'\u{7}evil.example.com");
        assert_eq!(csp(&response), "frame-ancestors 'self'");
    }

    #[test]
    fn embed_frame_ancestors_falls_back_to_self_when_empty() {
        let mut response = Response::new(Body::empty());
        insert_embed_frame_ancestors(&mut response, "   ");
        assert_eq!(csp(&response), "frame-ancestors 'self'");
    }

    #[tokio::test]
    async fn export_route_sets_attachment_headers_and_the_envelope() {
        // Break caught: the export route omits the versioned document or serves it
        // as cacheable inline JSON instead of a human-downloadable attachment.
        let (_fixture, state) = test_state("settings-export").await;
        let response = router(state)
            .oneshot(
                Request::builder()
                    .uri("/api/settings/export")
                    .body(Body::empty())
                    .expect("request should build"),
            )
            .await
            .expect("router request should complete");

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            HeaderValue::from_static("no-store")
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            HeaderValue::from_static("application/json")
        );
        let disposition = response.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .expect("content disposition should be ASCII");
        let prefix = "attachment; filename=\"tinytop-settings-";
        let suffix = ".json\"";
        assert!(
            disposition.starts_with(prefix) && disposition.ends_with(suffix),
            "unexpected content disposition: {disposition}"
        );
        let timestamp = &disposition[prefix.len()..disposition.len() - suffix.len()];
        assert_eq!(timestamp.len(), 13, "expected YYYYMMDD-HHMM");
        assert_eq!(&timestamp[8..9], "-");
        assert!(
            timestamp
                .bytes()
                .enumerate()
                .all(|(index, byte)| index == 8 || byte.is_ascii_digit()),
            "unexpected timestamp token: {timestamp}"
        );

        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("response body should collect")
            .to_bytes();
        let body: JsonValue = serde_json::from_slice(&bytes).expect("export should be JSON");
        assert_eq!(body["tinytopConfigVersion"], 1);
        assert_eq!(body["agentVersion"], env!("CARGO_PKG_VERSION"));
        assert!(body["exportedAtMs"].is_number());
        assert!(body["settings"].is_object());
    }

    #[tokio::test]
    async fn import_dry_run_route_returns_the_plan_without_applying() {
        // Break caught: a preview mutates app_settings or drops the server-computed plan.
        let (_fixture, state) = test_state("settings-import-dry-run").await;
        let previous = state.store.get_settings().await.expect("default settings");
        let mut candidate = serde_json::to_value(&previous).expect("settings should serialize");
        candidate["retentionLadder"]["l2"]["keepDays"] = json!(10);
        let document = json!({ "tinytopConfigVersion": 1, "settings": candidate });

        let (status, body) = post_json(
            router(state.clone()),
            "/api/settings/import?dryRun=true",
            document,
        )
        .await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["valid"], true);
        assert_eq!(body["changedKeys"], json!(["retentionLadder"]));
        assert!(body["wouldDelete"].is_object());
        assert_eq!(
            state
                .store
                .get_settings()
                .await
                .expect("settings after preview"),
            previous
        );
        assert!(
            state
                .store
                .read_history_markers(HistoryQuery::default(), 60_000)
                .await
                .expect("markers should read")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn import_route_applies_runs_maintenance_and_records_the_import_marker() {
        // Break caught: a real import skips persistence, immediate daemon maintenance,
        // or the source-qualified settingsChange marker.
        let (_fixture, state) = test_state("settings-import-apply").await;
        insert_fixture_snapshot(&state.store, 1).await;
        let mut candidate =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        candidate["retentionLadder"]["l2"]["keepDays"] = json!(10);
        let document = json!({ "tinytopConfigVersion": 1, "settings": candidate });

        let (status, body) =
            post_json(router(state.clone()), "/api/settings/import", document).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["applied"], true);
        assert_eq!(body["changedKeys"], json!(["retentionLadder"]));
        assert_eq!(body["settings"]["retentionLadder"]["l2"]["keepDays"], 10);
        assert_eq!(
            state
                .store
                .stats()
                .await
                .expect("stats after maintenance")
                .sample_count,
            0,
            "the import route should run maintenance after applying"
        );

        let (settings_status, settings_body) =
            request_json(router(state.clone()), "/api/settings").await;
        assert_eq!(settings_status, StatusCode::OK);
        assert_eq!(settings_body, body["settings"]);

        let (markers_status, markers_body) =
            request_json(router(state), "/api/history/markers?windowSeconds=3600").await;
        assert_eq!(markers_status, StatusCode::OK, "{markers_body}");
        let settings_markers = markers_body["markers"]
            .as_array()
            .expect("markers should be an array")
            .iter()
            .filter(|marker| marker["markerType"] == "settingsChange")
            .collect::<Vec<_>>();
        assert_eq!(settings_markers.len(), 1, "{markers_body}");
        assert_eq!(settings_markers[0]["label"], "Settings imported");
        assert_eq!(settings_markers[0]["details"]["source"], "import");
        assert_eq!(
            settings_markers[0]["details"]["changed"],
            json!(["retentionLadder"])
        );
    }

    #[tokio::test]
    async fn import_route_rejects_a_newer_document_with_400() {
        // Break caught: unsupported config envelopes are applied or reported in a
        // different shape from existing settings validation failures.
        let (_fixture, state) = test_state("settings-import-newer").await;
        let previous = state.store.get_settings().await.expect("default settings");
        let document = json!({
            "tinytopConfigVersion": 2,
            "settings": serde_json::to_value(&previous).expect("settings should serialize")
        });

        let (status, body) =
            post_json(router(state.clone()), "/api/settings/import", document).await;

        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(
            body["error"]
                .as_str()
                .unwrap_or_default()
                .contains("maximum supported 1"),
            "{body}"
        );
        assert_eq!(
            state
                .store
                .get_settings()
                .await
                .expect("settings after refusal"),
            previous
        );
    }

    #[tokio::test]
    async fn put_settings_marker_details_keep_their_shape() {
        // Break caught: the additive import source field leaks into existing PUT
        // markers and changes the contract consumed by current clients.
        let (_fixture, state) = test_state("settings-put-marker-shape").await;
        let mut settings =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        settings["defaultTheme"] = json!("matrix");

        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::to_vec(&settings).expect("request body should serialize"),
                    ))
                    .expect("request should build"),
            )
            .await
            .expect("router request should complete");
        assert_eq!(response.status(), StatusCode::OK);

        let markers = state
            .store
            .read_history_markers(HistoryQuery::default(), 60_000)
            .await
            .expect("markers should read");
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].details, json!({ "changed": ["defaultTheme"] }));
        assert!(markers[0].details.get("source").is_none());
    }

    #[tokio::test]
    async fn put_settings_marker_changed_list_comes_from_transactional_write_pair() {
        // Break caught: the PUT marker is computed from a stale pre-transaction
        // read instead of the exact previous/saved pair written by the store.
        let (_fixture, state) = test_state("settings-put-marker-write-pair").await;
        let mut settings =
            serde_json::to_value(state.store.get_settings().await.expect("default settings"))
                .expect("settings should serialize");
        settings["otel"]["enabled"] = json!(true);

        let (status, body) = put_json(router(state.clone()), "/api/settings", settings).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["otel"]["enabled"], true);
        let markers = state
            .store
            .read_history_markers(HistoryQuery::default(), 60_000)
            .await
            .expect("markers should read");
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].details, json!({ "changed": ["otel"] }));
    }

    #[tokio::test]
    async fn collect_and_store_does_not_run_maintenance_inline() {
        // Break caught: collect_and_store still awaits maintain_history inline on
        // every sampler tick instead of leaving pruning to the maintenance task.
        let (_fixture, state) = test_state("collect-no-inline-maintenance").await;
        let aged_ms = now_ms().expect("now") - (10 * 86_400_000_i64);
        insert_fixture_snapshot(&state.store, aged_ms).await;

        collect_and_store(&state).await.expect("sampler tick");
        let after_tick = state
            .store
            .read_history(HistoryQuery {
                since_ms: Some(aged_ms),
                until_ms: Some(aged_ms),
                limit: Some(5),
            })
            .await
            .expect("read aged row after tick");
        assert_eq!(
            after_tick.len(),
            1,
            "sampler tick must not run retention pruning inline"
        );

        run_scheduled_maintenance(
            &state,
            tinytop_store::maintenance::DEFAULT_MAINTENANCE_BUDGET,
        )
        .await
        .expect("scheduled maintenance");
        let after_maintenance = state
            .store
            .read_history(HistoryQuery {
                since_ms: Some(aged_ms),
                until_ms: Some(aged_ms),
                limit: Some(5),
            })
            .await
            .expect("read aged row after maintenance");
        assert_eq!(
            after_maintenance.len(),
            0,
            "scheduled maintenance task must prune expired rows"
        );
    }

    #[tokio::test]
    async fn sleeping_maintenance_step_does_not_delay_the_next_sample() {
        // Break caught: a slow or sleeping maintenance step blocks the sampler loop
        // from emitting the next live sample on cadence (T2 regression).
        let (_fixture, state) = test_state("sleeping-maintenance-does-not-block-sampler").await;
        #[cfg(target_os = "linux")]
        {
            let mut collector = state.collector.lock().await;
            *collector =
                tinytop_collectors::linux::LinuxCollector::default().with_disk_source(|| {
                    vec![tinytop_collectors::linux::DiskEntry {
                        read_only: false,
                        name: "/dev/sdd".to_string(),
                        fs_type: "ext4".to_string(),
                        mount: std::path::PathBuf::from("/"),
                        total_bytes: 1_000_000,
                        available_bytes: 500_000,
                    }]
                });
        }
        // Prime the first-sample 200 ms CPU baseline so subsequent ticks run at
        // steady-state speed.
        collect_and_store(&state).await.expect("warmup sample");

        let maint_started = Arc::new(tokio::sync::Notify::new());
        let maint_finished = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let started_signal = Arc::clone(&maint_started);
        let finished_flag = Arc::clone(&maint_finished);

        let maintenance_task =
            spawn_maintenance_loop_with(Duration::from_millis(20), false, move || {
                let started_signal = Arc::clone(&started_signal);
                let finished_flag = Arc::clone(&finished_flag);
                async move {
                    started_signal.notify_one();
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    finished_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            });

        // Wait until the sleeping maintenance step is actively in flight.
        tokio::time::timeout(Duration::from_secs(2), maint_started.notified())
            .await
            .expect("maintenance step should start promptly");

        let mut rx = state.latest_snapshot.subscribe();
        let collection_task = spawn_collection_loop(state.clone(), 250);

        let started_sampling = std::time::Instant::now();
        for sample_index in 1..=2 {
            tokio::time::timeout(Duration::from_millis(600), rx.changed())
                .await
                .unwrap_or_else(|_| panic!("sample #{sample_index} was delayed by maintenance"))
                .expect("snapshot channel open");
        }
        let elapsed = started_sampling.elapsed();
        let maintenance_done = maint_finished.load(std::sync::atomic::Ordering::SeqCst);

        collection_task.abort();
        maintenance_task.abort();

        assert!(
            !maintenance_done,
            "two samples should arrive before the 800 ms sleeping maintenance finishes (elapsed={elapsed:?})"
        );
    }

    #[tokio::test]
    async fn version_and_snapshot_report_sampler_tick_maintenance_and_lag() {
        // Break caught: /version or /api/snapshot omits sampler health metrics or
        // fails to surface growing lag when no fresh sample arrives (T3).
        let (_fixture, state) = test_state("sampler-health-surface").await;
        collect_and_store(&state).await.expect("initial sample");
        run_scheduled_maintenance(
            &state,
            tinytop_store::maintenance::DEFAULT_MAINTENANCE_BUDGET,
        )
        .await
        .expect("scheduled maintenance");

        let (v_status, version_json) = request_json(router(state.clone()), "/version").await;
        assert_eq!(v_status, StatusCode::OK);
        assert!(version_json["sampler"]["lastTickDurationMs"].is_u64());
        assert!(version_json["sampler"]["lastMaintenanceDurationMs"].is_u64());
        assert!(version_json["sampler"]["lastSampleAtMs"].is_i64());
        assert_eq!(version_json["sampler"]["pollIntervalMs"], json!(1_500));
        assert!(version_json["sampler"]["lagMs"].is_u64());

        let (s_status, snap_json) = request_json(router(state.clone()), "/api/snapshot").await;
        assert_eq!(s_status, StatusCode::OK);
        assert!(snap_json["sampler"]["lastTickDurationMs"].is_u64());
        assert!(snap_json["sampler"]["lastMaintenanceDurationMs"].is_u64());
        assert!(snap_json["sampler"]["lastSampleAtMs"].is_i64());
        assert_eq!(snap_json["sampler"]["pollIntervalMs"], json!(1_500));

        // Simulate a 60-second sampler stall and verify both routes report lag.
        {
            let mut health = state.sampler_health.lock().expect("sampler health mutex");
            health.last_sample_at_ms = Some(now_ms().expect("now") - 60_000);
        }
        let (_, stale_version) = request_json(router(state.clone()), "/version").await;
        let (_, stale_snap) = request_json(router(state.clone()), "/api/snapshot").await;
        let version_lag = stale_version["sampler"]["lagMs"]
            .as_u64()
            .expect("version lagMs");
        let snap_lag = stale_snap["sampler"]["lagMs"]
            .as_u64()
            .expect("snapshot lagMs");
        assert!(
            version_lag >= 55_000,
            "expected >= 55000 ms lag on /version, got {version_lag}"
        );
        assert!(
            snap_lag >= 55_000,
            "expected >= 55000 ms lag on /api/snapshot, got {snap_lag}"
        );
    }

    #[tokio::test]
    async fn api_reads_succeed_while_writer_connection_is_held() {
        // Break caught: /api/settings, /api/history, /api/history/points, or
        // /api/history/coverage stalls behind a busy writer connection (T3).
        let (_fixture, state) = test_state("api-reads-independent-of-writer").await;
        collect_and_store(&state).await.expect("seed sample");

        let _writer_conn = state
            .store
            .acquire_writer_for_test()
            .await
            .expect("hold writer");

        let app = router(state.clone());
        let results = tokio::time::timeout(Duration::from_millis(500), async {
            let s = request_json(app.clone(), "/api/settings").await;
            let c = request_json(app.clone(), "/api/history/coverage").await;
            let h = request_json(app.clone(), "/api/history").await;
            let p = request_json(app.clone(), "/api/history/points").await;
            (s, c, h, p)
        })
        .await
        .expect("read API routes must not block behind a held writer");

        assert_eq!(results.0.0, StatusCode::OK);
        assert_eq!(results.1.0, StatusCode::OK);
        assert_eq!(results.2.0, StatusCode::OK);
        assert_eq!(results.3.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn unknown_route_and_wrong_method_return_json_404_and_405() {
        let (_fixture, state) = test_state("json-404-405").await;
        let app = router(state);

        let not_found_response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/does-not-exist")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(not_found_response.status(), StatusCode::NOT_FOUND);
        assert!(
            not_found_response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .contains("application/json")
        );
        let not_found_bytes = not_found_response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let not_found_json: JsonValue =
            serde_json::from_slice(&not_found_bytes).expect("404 body should be JSON");
        assert_eq!(not_found_json["error"], "Not found");

        let wrong_method_response = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/settings")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(
            wrong_method_response.status(),
            StatusCode::METHOD_NOT_ALLOWED
        );
        assert!(
            wrong_method_response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .contains("application/json")
        );
        let wrong_method_bytes = wrong_method_response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let wrong_method_json: JsonValue =
            serde_json::from_slice(&wrong_method_bytes).expect("405 body should be JSON");
        assert_eq!(wrong_method_json["error"], "Method not allowed");
    }

    #[tokio::test]
    async fn oversized_settings_body_returns_json_413() {
        let (_fixture, state) = test_state("oversized-body-413").await;
        let app = router(state);
        let huge_payload = format!(
            r#"{{"pad":"{}"}}"#,
            "x".repeat(MAX_REQUEST_BODY_BYTES + 1024)
        );

        let response = app
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(huge_payload))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let body_bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let body_json: JsonValue =
            serde_json::from_slice(&body_bytes).expect("413 body should be JSON");
        assert!(body_json["error"].is_string());
    }

    #[tokio::test]
    async fn mcp_streamable_http_supports_2026_07_28_stateless_etag_and_security_guards() {
        let (_fixture, state) = test_state("mcp-streamable-http").await;
        collect_and_store(&state).await.expect("initial snapshot");
        let app = router(state);

        // 1. Stateless 2026-07-28 tools/list (no initialize handshake) returns ETag + _meta
        let list_req = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientInfo": { "name": "test-mcp", "version": "1.0" }
                }
            }
        }))
        .expect("serialize");
        let list_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("MCP-Protocol-Version", "2026-07-28")
                    .header("Mcp-Method", "tools/list")
                    .body(Body::from(list_req.clone()))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(list_resp.status(), StatusCode::OK);
        assert_eq!(
            list_resp
                .headers()
                .get("mcp-protocol-version")
                .and_then(|v| v.to_str().ok()),
            Some("2026-07-28")
        );
        let etag = list_resp
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .expect("ETag header on tools/list")
            .to_string();
        let list_bytes = list_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let list_json: JsonValue = serde_json::from_slice(&list_bytes).expect("json");
        assert_eq!(
            list_json["result"]["tools"].as_array().map(Vec::len),
            Some(8)
        );
        assert_eq!(
            list_json["result"]["_meta"]["io.modelcontextprotocol/protocolVersion"],
            "2026-07-28"
        );

        // 2. Conditional ETag returns 304 Not Modified
        let cached_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("MCP-Protocol-Version", "2026-07-28")
                    .header(header::IF_NONE_MATCH, etag)
                    .body(Body::from(list_req))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(cached_resp.status(), StatusCode::NOT_MODIFIED);

        // 3. tools/call get_health returns structuredContent against live daemon state
        let call_req = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "get_health",
                "arguments": {},
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" }
            }
        }))
        .expect("serialize");
        let call_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("MCP-Protocol-Version", "2026-07-28")
                    .header("Mcp-Method", "tools/call")
                    .header("Mcp-Name", "get_health")
                    .body(Body::from(call_req))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(call_resp.status(), StatusCode::OK);
        let call_bytes = call_resp
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let call_json: JsonValue = serde_json::from_slice(&call_bytes).expect("json");
        assert_eq!(call_json["result"]["isError"], false);
        assert_eq!(call_json["result"]["structuredContent"]["mode"], "daemon");
        assert_eq!(call_json["result"]["structuredContent"]["status"], "ok");

        // 4. Foreign Origin header is rejected with 403 Forbidden (DNS-rebinding guard)
        let evil_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::ORIGIN, "https://evil.example")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(evil_resp.status(), StatusCode::FORBIDDEN);

        // 5. Mismatched Mcp-Method header is rejected with 400 Bad Request
        let bad_hdr_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header("Mcp-Method", "tools/call")
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#))
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(bad_hdr_resp.status(), StatusCode::BAD_REQUEST);

        // 6. GET /mcp -> 405 Method Not Allowed, DELETE /mcp -> 204 No Content
        let get_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/mcp")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(get_resp.status(), StatusCode::METHOD_NOT_ALLOWED);

        let del_resp = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/mcp")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn bind_listener_reports_port_in_use_and_auto_port_picks_free_port() {
        let occupied = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("occupy ephemeral port");
        let busy_port = occupied.local_addr().expect("addr").port();

        let err = bind_listener_with_fallback("127.0.0.1", busy_port, false, false)
            .await
            .expect_err("busy port without auto_port must fail");
        assert!(matches!(err, ServeError::PortInUse { port, .. } if port == busy_port));
        assert!(err.to_string().contains("--auto-port"));

        let (_listener, bound_addr) =
            bind_listener_with_fallback("127.0.0.1", busy_port, false, true)
                .await
                .expect("busy port with auto_port should pick a free port");
        assert_ne!(bound_addr.port(), busy_port);
    }

    #[tokio::test]
    async fn mcp_and_external_api_settings_toggle_live_and_dashboard_token_still_works() {
        let (_fixture, mut state) = test_state("interfaces-gate").await;
        state.dashboard_assets = DashboardAssets::Embedded;
        collect_and_store(&state).await.expect("initial sample");
        let app = router(state.clone());

        // 1. Fetch HTML and extract the runtime UI token meta tag.
        let html_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .body(Body::empty())
                    .expect("html request"),
            )
            .await
            .expect("html response");
        assert_eq!(html_resp.status(), StatusCode::OK);
        let html_body = String::from_utf8(
            html_resp
                .into_body()
                .collect()
                .await
                .expect("html body")
                .to_bytes()
                .to_vec(),
        )
        .expect("utf8 html");
        let marker = r#"<meta name="tinytop-ui-token" content=""#;
        let token_start = html_body.find(marker).expect("ui token meta tag") + marker.len();
        let token_end = html_body[token_start..].find('"').expect("closing quote") + token_start;
        let ui_token = html_body[token_start..token_end].to_string();
        assert_eq!(ui_token.len(), 32);

        // 2. Disable BOTH MCP and External API via PUT /api/settings.
        let mut settings = state.store.get_settings().await.expect("settings");
        settings.interfaces.mcp_enabled = false;
        settings.interfaces.external_api_enabled = false;
        let put_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&settings).expect("json")))
                    .expect("put request"),
            )
            .await
            .expect("put response");
        assert_eq!(put_resp.status(), StatusCode::OK);

        // 3. /mcp returns 403 on POST/GET/DELETE and disappears from /api/version capabilities.
        for (method, body) in [
            ("POST", r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#),
            ("GET", ""),
            ("DELETE", ""),
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri("/mcp")
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body))
                        .expect("mcp request"),
                )
                .await
                .expect("mcp response");
            assert_eq!(resp.status(), StatusCode::FORBIDDEN, "method={method}");
        }

        let ver_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/version")
                    .body(Body::empty())
                    .expect("version request"),
            )
            .await
            .expect("version response");
        assert_eq!(ver_resp.status(), StatusCode::OK);
        let ver_json: JsonValue = serde_json::from_slice(
            &ver_resp
                .into_body()
                .collect()
                .await
                .expect("version body")
                .to_bytes(),
        )
        .expect("version json");
        let caps = ver_json["capabilities"].as_array().expect("caps");
        assert!(!caps.iter().any(|c| c == "mcp"));
        assert_eq!(ver_json["interfaces"]["mcpEnabled"], json!(false));
        assert_eq!(ver_json["interfaces"]["externalApiEnabled"], json!(false));

        // 4. External API calls without X-TinyTop-UI are rejected with 403.
        for path in [
            "/api/snapshot",
            "/api/history/coverage",
            "/api/settings",
            "/snapshot/latest",
            "/history",
        ] {
            let blocked = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .body(Body::empty())
                        .expect("blocked request"),
                )
                .await
                .expect("blocked response");
            assert_eq!(blocked.status(), StatusCode::FORBIDDEN, "path={path}");
        }

        // 5. Dashboard requests carrying X-TinyTop-UI still work and can re-enable External API & MCP.
        let ui_snap = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/snapshot")
                    .header(UI_TOKEN_HEADER, &ui_token)
                    .body(Body::empty())
                    .expect("ui snap request"),
            )
            .await
            .expect("ui snap response");
        assert_eq!(ui_snap.status(), StatusCode::OK);

        settings.interfaces.mcp_enabled = true;
        settings.interfaces.external_api_enabled = true;
        let reenable = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(UI_TOKEN_HEADER, &ui_token)
                    .body(Body::from(serde_json::to_vec(&settings).expect("json")))
                    .expect("reenable request"),
            )
            .await
            .expect("reenable response");
        assert_eq!(reenable.status(), StatusCode::OK);

        let unblocked = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/snapshot")
                    .body(Body::empty())
                    .expect("unblocked request"),
            )
            .await
            .expect("unblocked response");
        assert_eq!(unblocked.status(), StatusCode::OK);

        let mcp_ok = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#))
                    .expect("mcp ok request"),
            )
            .await
            .expect("mcp ok response");
        assert_eq!(mcp_ok.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn cli_disable_flags_override_enabled_settings() {
        let (_fixture, mut state) = test_state("cli-disable-overrides").await;
        let settings = state.store.get_settings().await.expect("default settings");
        assert!(settings.interfaces.mcp_enabled);
        assert!(settings.interfaces.external_api_enabled);
        state.interfaces = Arc::new(InterfaceRuntime::new(&settings, true, true));
        collect_and_store(&state).await.expect("initial sample");
        let app = router(state);

        let snap = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/snapshot")
                    .body(Body::empty())
                    .expect("snap"),
            )
            .await
            .expect("resp");
        assert_eq!(snap.status(), StatusCode::FORBIDDEN);

        let mcp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/mcp")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#))
                    .expect("mcp"),
            )
            .await
            .expect("resp");
        assert_eq!(mcp.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn export_test_route_validates_and_writes_local_export() {
        let (fixture, state) = test_state("export-test-route").await;
        collect_and_store(&state).await.expect("initial sample");
        let app = router(state.clone());

        // Without localDir saved, POST /api/export/test rejects with 400
        let invalid = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/export/test")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .body(Body::empty())
                    .expect("invalid export test req"),
            )
            .await
            .expect("invalid export test resp");
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);

        // Save local export dir via settings and verify POST /api/export/test succeeds
        let out_dir = fixture.directory.join("gui-test-exports");
        let mut settings = state.store.get_settings().await.expect("settings");
        settings.export.destination = "local".to_string();
        settings.export.local_dir = out_dir.display().to_string();
        settings.export.format = "toml".to_string();
        settings.export.compression = "gzip".to_string();
        state.store.put_settings(&settings).await.expect("save");

        let ok = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/export/test")
                    .header(SETTINGS_TOKEN_HEADER, TEST_SETTINGS_TOKEN)
                    .body(Body::empty())
                    .expect("ok export test req"),
            )
            .await
            .expect("ok export test resp");
        assert_eq!(ok.status(), StatusCode::OK);
        let body = ok.into_body().collect().await.expect("body").to_bytes();
        let parsed: JsonValue = serde_json::from_slice(&body).expect("json");
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["destination"], "local");
        assert_eq!(parsed["format"], "toml");
        assert_eq!(parsed["compression"], "gzip");
        let loc = parsed["location"].as_str().expect("location");
        assert!(std::path::Path::new(loc).exists());
    }
}
