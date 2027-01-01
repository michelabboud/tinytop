pub mod alert_settings;
pub mod archive;
mod backup;
pub mod disk;
mod env_names;
pub mod export_settings;
pub mod filesystem_settings;
pub mod interface_settings;
pub mod ladder;
pub mod maintenance;
pub mod migration;
pub mod minute_summaries;
pub mod otel_settings;
pub mod packwatch;
pub mod private_files;
pub mod retention_ladder;
pub mod settings_transfer;
pub mod thermal_settings;
pub mod update;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value as JsonValue;
use sqlx::{
    AssertSqlSafe, ConnectOptions, Row, Sqlite, SqliteConnection, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tinytop_types::{
    CpuSnapshot, DiskIoSnapshot, GpuSnapshot, IdentitySnapshot, LoadSnapshot, MemorySnapshot,
    NetworkIoSnapshot, PressureGroup, PressureSnapshot, ProcessSnapshot, RuntimeConfidence,
    RuntimeDetection, RuntimeKind, SwapSnapshot,
};
pub use tinytop_types::{FilesystemSnapshot, SensorKind, SensorReading, SystemSnapshot};

pub use crate::alert_settings::{
    AlertSettings, DEFAULT_ALERT_CONSECUTIVE_TICKS, DEFAULT_ALERT_COOLDOWN_SEC,
    DEFAULT_ALERT_HEADERS_ENV_VAR, MAX_ALERT_CONSECUTIVE_TICKS, MAX_ALERT_COOLDOWN_SEC,
    MIN_ALERT_CONSECUTIVE_TICKS, MIN_ALERT_COOLDOWN_SEC, is_valid_webhook_url,
};
pub use crate::disk::{
    DiskCheckReport, DiskTransition, FreeBytesProvider, SysinfoFreeBytes, apply_disk_measurement,
    check_disk,
};
pub use crate::env_names::{ENV_VAR_PREFIX, ReplacedEnvVarName};
pub use crate::export_settings::{ExportSettings, RUNTIME_MODES};
pub use crate::filesystem_settings::{
    DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES, DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES,
    FilesystemSettings, MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES, MAX_FS_SAMPLE_HEARTBEAT_MINUTES,
    MIN_FS_SAMPLE_CHANGE_THRESHOLD_BYTES, MIN_FS_SAMPLE_HEARTBEAT_MINUTES,
};
pub use crate::interface_settings::InterfaceSettings;
use crate::ladder::{RawSampleRow, Stat, Tier, TierBucket, fold, raw_is_partial, raw_to_bucket};
pub use crate::migration::{pre_image_path, pre_v6_image_path};
use crate::otel_settings::OtelSettings;
pub use crate::packwatch::{HealthStore, PendingNotification};
pub use crate::retention_ladder::DiskPressureState;
use crate::retention_ladder::RetentionLadder;
use crate::thermal_settings::ThermalSettings;

/// How many processes each sample keeps when nothing is configured, for both
/// the live list and the two process history tables. Twelve rather than the
/// earlier eight: the list is ranked by CPU, so a memory incident is explained
/// by processes that sit just below the busiest few. `tinytop-collectors`
/// carries the same number for `collect --json`; the agent tests pin the two
/// together.
pub const DEFAULT_TOP_PROCESS_COUNT: i64 = 12;
/// A sample that keeps no process cannot answer "what was running".
pub const MIN_TOP_PROCESS_COUNT: i64 = 1;
/// Bounds the per-tick history write: every kept process is one row in
/// `process_samples_fast` on every tick.
pub const MAX_TOP_PROCESS_COUNT: i64 = 50;

/// Maximum rows deleted per statement in detail/fast-process pruning so a
/// single delete never monopolizes the SQLite writer connection (T2).
pub const DETAIL_PRUNE_BATCH_ROWS: i64 = 5_000;
/// Maximum time a write caller waits to acquire the single writer connection (T3).
pub const WRITER_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum time a read API caller waits to acquire a read-only connection (T3).
pub const READER_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(3);
/// Concurrent read-only connections kept for API queries under WAL mode (T3).
pub const READER_MAX_CONNECTIONS: u32 = 4;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneBatchOutcome {
    pub deleted: u64,
    pub budget_exhausted: bool,
}

fn budget_exceeded(deadline: Option<std::time::Instant>) -> bool {
    deadline.is_some_and(|limit| std::time::Instant::now() >= limit)
}

pub(crate) async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySample {
    /// Present only when the process capture predates the CPU divisor fix.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub process_cpu_unreliable: bool,
    pub captured_at_ms: i64,
    pub snapshot: SystemSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreStats {
    pub sample_count: i64,
    pub oldest_captured_at_ms: Option<i64>,
    pub newest_captured_at_ms: Option<i64>,
    pub gpu_adapter_count: i64,
    pub gpu_sample_count: i64,
    pub sensor_count: i64,
    pub sensor_sample_count: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct OptionalHistoryTables {
    gpu_adapters: bool,
    gpu_samples: bool,
    sensor_dim: bool,
    sensor_samples: bool,
    process_samples: bool,
    fs_volume_samples: bool,
    fs_mount_events: bool,
    io_samples: bool,
    net_samples: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSettings {
    #[serde(default = "default_runtime_mode")]
    pub mode: String,
    pub default_theme: String,
    #[serde(default = "default_layout_mode")]
    pub default_layout: String,
    pub default_graph_mode: String,
    pub poll_interval_ms: i64,
    pub default_history_window: String,
    pub retention_hours: i64,
    pub rollup_retention_days: i64,
    #[serde(default = "RetentionLadder::default_for_serde")]
    pub retention_ladder: RetentionLadder,
    #[serde(default = "OtelSettings::default_for_serde")]
    pub otel: OtelSettings,
    #[serde(default = "ThermalSettings::default_for_serde")]
    pub thermal: ThermalSettings,
    #[serde(default)]
    pub drive_temps: thermal_settings::DriveTemps,
    #[serde(default)]
    pub fans: thermal_settings::Fans,
    #[serde(default = "FilesystemSettings::default_for_serde")]
    pub filesystems: FilesystemSettings,
    #[serde(default = "AlertSettings::default_for_serde")]
    pub alerts: AlertSettings,
    #[serde(default = "InterfaceSettings::default_for_serde")]
    pub interfaces: InterfaceSettings,
    #[serde(default = "ExportSettings::default_for_serde")]
    pub export: ExportSettings,
    #[serde(default = "default_target_database_bytes")]
    pub target_database_bytes: i64,
    pub top_process_count: i64,
    pub redaction_default: bool,
    pub thresholds: DashboardThresholds,
    pub enabled_sections: DashboardSections,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardThresholds {
    pub cpu_warn: i64,
    #[serde(default = "default_cpu_critical")]
    pub cpu_critical: i64,
    pub memory_warn: i64,
    #[serde(default = "default_memory_critical")]
    pub memory_critical: i64,
    pub disk_warn: i64,
    #[serde(default = "default_disk_critical")]
    pub disk_critical: i64,
    #[serde(default = "default_load_warn")]
    pub load_warn: i64,
    #[serde(default = "default_load_critical")]
    pub load_critical: i64,
    #[serde(default = "default_pressure_warn")]
    pub pressure_warn: i64,
    #[serde(default = "default_pressure_critical")]
    pub pressure_critical: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSections {
    #[serde(default = "default_section_enabled")]
    pub status: bool,
    pub overview: bool,
    #[serde(default = "default_section_enabled")]
    pub gpu: bool,
    #[serde(default = "default_section_enabled")]
    pub thermals: bool,
    pub history: bool,
    pub filesystem: bool,
    pub pressure: bool,
    pub processes: bool,
}

impl Default for DashboardSettings {
    fn default() -> Self {
        Self {
            mode: default_runtime_mode(),
            default_theme: "midnight".to_string(),
            default_layout: default_layout_mode(),
            default_graph_mode: "line".to_string(),
            poll_interval_ms: 1_500,
            default_history_window: "live".to_string(),
            retention_hours: 72,
            rollup_retention_days: 30,
            retention_ladder: RetentionLadder::default(),
            otel: OtelSettings::default(),
            thermal: ThermalSettings::default(),
            drive_temps: Default::default(),
            fans: Default::default(),
            filesystems: FilesystemSettings::default(),
            alerts: AlertSettings::default(),
            interfaces: InterfaceSettings::default(),
            export: ExportSettings::default(),
            target_database_bytes: default_target_database_bytes(),
            top_process_count: DEFAULT_TOP_PROCESS_COUNT,
            redaction_default: false,
            thresholds: DashboardThresholds::default(),
            enabled_sections: DashboardSections::default(),
        }
    }
}

impl Default for DashboardThresholds {
    fn default() -> Self {
        Self {
            cpu_warn: 80,
            cpu_critical: default_cpu_critical(),
            memory_warn: 85,
            memory_critical: default_memory_critical(),
            disk_warn: 85,
            disk_critical: default_disk_critical(),
            load_warn: default_load_warn(),
            load_critical: default_load_critical(),
            pressure_warn: default_pressure_warn(),
            pressure_critical: default_pressure_critical(),
        }
    }
}

impl Default for DashboardSections {
    fn default() -> Self {
        Self {
            status: true,
            overview: true,
            gpu: true,
            thermals: true,
            history: true,
            filesystem: true,
            pressure: true,
            processes: true,
        }
    }
}

impl DashboardSettings {
    pub fn from_document(
        document: JsonValue,
        persisted: Option<&DashboardSettings>,
    ) -> Result<Self, StoreError> {
        let has_mode = document.get("mode").is_some();
        let has_default_layout = document.get("defaultLayout").is_some();
        let has_export = match document.get("export") {
            None => false,
            Some(value) if value.is_object() => true,
            Some(_) => {
                return Err(StoreError::Validation(
                    "export must be an object".to_string(),
                ));
            }
        };
        let (has_section_status, has_section_gpu, has_section_thermals) = match document
            .get("enabledSections")
            .and_then(JsonValue::as_object)
        {
            Some(map) => (
                map.contains_key("status"),
                map.contains_key("gpu"),
                map.contains_key("thermals"),
            ),
            None => (false, false, false),
        };
        let has_retention_ladder = document.get("retentionLadder").is_some();
        let has_all_sensors = document.pointer("/otel/allSensors").is_some();
        let has_otel = document.get("otel").is_some();
        let has_drive_temps = document.get("driveTemps").is_some();
        let has_fans = document.get("fans").is_some();
        let has_thermal = document.get("thermal").is_some();
        let has_alerts = match document.get("alerts") {
            None => false,
            Some(value) if value.is_object() => true,
            Some(_) => {
                return Err(StoreError::Validation(
                    "alerts must be an object".to_string(),
                ));
            }
        };
        let has_interfaces = match document.get("interfaces") {
            None => false,
            Some(value) if value.is_object() => true,
            Some(_) => {
                return Err(StoreError::Validation(
                    "interfaces must be an object".to_string(),
                ));
            }
        };
        let (has_filesystems, has_fs_threshold, has_fs_heartbeat) =
            match document.get("filesystems") {
                None => (false, false, false),
                Some(value) if value.is_object() => {
                    let map = value.as_object().expect("checked is_object");
                    (
                        true,
                        map.contains_key("sampleChangeThresholdBytes"),
                        map.contains_key("sampleHeartbeatMinutes"),
                    )
                }
                Some(_) => {
                    return Err(StoreError::Validation(
                        "filesystems must be an object".to_string(),
                    ));
                }
            };
        let mut settings: Self = serde_json::from_value(document).map_err(|error| {
            StoreError::Validation(format!("settings document could not be decoded: {error}"))
        })?;
        if !has_retention_ladder {
            settings.retention_ladder = match persisted {
                Some(persisted) => {
                    let mut ladder = persisted.retention_ladder.clone();
                    ladder.apply_legacy_aliases(
                        settings.retention_hours,
                        settings.rollup_retention_days,
                    );
                    ladder
                }
                None => RetentionLadder::from_legacy(
                    settings.retention_hours,
                    settings.rollup_retention_days,
                ),
            };
        }
        if !has_all_sensors && let Some(previous) = persisted {
            settings.otel.all_sensors = previous.otel.all_sensors;
        }
        if !has_otel {
            settings.otel = persisted
                .map(|value| value.otel.clone())
                .unwrap_or_default();
        }
        if let Some(previous) = persisted {
            if !has_drive_temps {
                settings.drive_temps = previous.drive_temps.clone();
            }
            if !has_fans {
                settings.fans = previous.fans.clone();
            }
        }
        if !has_thermal {
            settings.thermal = persisted
                .map(|value| value.thermal.clone())
                .unwrap_or_default();
        }
        if !has_alerts {
            settings.alerts = persisted
                .map(|value| value.alerts.clone())
                .unwrap_or_default();
        }
        if !has_interfaces {
            settings.interfaces = persisted
                .map(|value| value.interfaces.clone())
                .unwrap_or_default();
        }
        if !has_filesystems {
            settings.filesystems = persisted
                .map(|value| value.filesystems.clone())
                .unwrap_or_default();
        } else if let Some(persisted) = persisted {
            if !has_fs_threshold {
                settings.filesystems.sample_change_threshold_bytes =
                    persisted.filesystems.sample_change_threshold_bytes;
            }
            if !has_fs_heartbeat {
                settings.filesystems.sample_heartbeat_minutes =
                    persisted.filesystems.sample_heartbeat_minutes;
            }
        }
        if !has_export {
            settings.export = persisted
                .map(|value| value.export.clone())
                .unwrap_or_default();
        }
        if let Some(persisted) = persisted {
            if !has_mode {
                settings.mode = persisted.mode.clone();
            }
            if !has_default_layout {
                settings.default_layout = persisted.default_layout.clone();
            }
            if !has_section_status {
                settings.enabled_sections.status = persisted.enabled_sections.status;
            }
            if !has_section_gpu {
                settings.enabled_sections.gpu = persisted.enabled_sections.gpu;
            }
            if !has_section_thermals {
                settings.enabled_sections.thermals = persisted.enabled_sections.thermals;
            }
        }
        Ok(settings)
    }

    pub fn normalize_legacy_mirrors(&mut self) {
        self.retention_hours = self.retention_ladder.l1.keep_days.saturating_mul(24);
        self.rollup_retention_days = self.retention_ladder.l2.keep_days;
    }

    pub fn apply_mode(&mut self, mode: &str) -> Result<(), StoreError> {
        let normalized = mode.trim().to_ascii_lowercase();
        validate_one_of("mode", &normalized, RUNTIME_MODES)?;
        self.mode = normalized.clone();
        match normalized.as_str() {
            "full" | "api-only" => {
                self.interfaces.external_api_enabled = true;
                self.interfaces.mcp_enabled = true;
            }
            "dashboard-only" | "headless" => {
                self.interfaces.external_api_enabled = false;
                self.interfaces.mcp_enabled = false;
            }
            _ => {}
        }
        Ok(())
    }

    pub fn changed_keys(previous: &Self, next: &Self) -> Vec<&'static str> {
        let mut changed = Vec::new();
        if previous.mode != next.mode {
            changed.push("mode");
        }
        if previous.default_theme != next.default_theme {
            changed.push("defaultTheme");
        }
        if previous.default_layout != next.default_layout {
            changed.push("defaultLayout");
        }
        if previous.default_graph_mode != next.default_graph_mode {
            changed.push("defaultGraphMode");
        }
        if previous.poll_interval_ms != next.poll_interval_ms {
            changed.push("pollIntervalMs");
        }
        if previous.default_history_window != next.default_history_window {
            changed.push("defaultHistoryWindow");
        }
        if previous.retention_ladder != next.retention_ladder {
            changed.push("retentionLadder");
        }
        if previous.otel != next.otel {
            changed.push("otel");
        }
        if previous.thermal != next.thermal {
            changed.push("thermal");
        }
        if previous.drive_temps != next.drive_temps {
            changed.push("driveTemps");
        }
        if previous.fans != next.fans {
            changed.push("fans");
        }
        if previous.filesystems != next.filesystems {
            changed.push("filesystems");
        }
        if previous.alerts != next.alerts {
            changed.push("alerts");
        }
        if previous.interfaces != next.interfaces {
            changed.push("interfaces");
        }
        if previous.export != next.export {
            changed.push("export");
        }
        if previous.target_database_bytes != next.target_database_bytes {
            changed.push("targetDatabaseBytes");
        }
        if previous.top_process_count != next.top_process_count {
            changed.push("topProcessCount");
        }
        if previous.redaction_default != next.redaction_default {
            changed.push("redactionDefault");
        }
        if previous.thresholds != next.thresholds {
            changed.push("thresholds");
        }
        if previous.enabled_sections != next.enabled_sections {
            changed.push("enabledSections");
        }
        changed
    }

    pub fn validate(&self) -> Result<(), StoreError> {
        validate_one_of("mode", &self.mode, RUNTIME_MODES)?;
        validate_one_of(
            "defaultTheme",
            &self.default_theme,
            &["midnight", "matrix", "aurora", "solar", "ember", "thermal"],
        )?;
        validate_one_of(
            "defaultLayout",
            &self.default_layout,
            &["standard", "bento", "mission", "wallboard"],
        )?;
        validate_one_of(
            "defaultGraphMode",
            &self.default_graph_mode,
            &["line", "area", "bar", "heatmap", "treemap"],
        )?;
        validate_one_of(
            "defaultHistoryWindow",
            &self.default_history_window,
            &[
                "live", "15m", "1h", "6h", "24h", "7d", "30d", "90d", "1y", "all",
            ],
        )?;
        validate_range("pollIntervalMs", self.poll_interval_ms, 250, 60_000)?;
        validate_range(
            "targetDatabaseBytes",
            self.target_database_bytes,
            1_048_576,
            10_737_418_240,
        )?;
        validate_range(
            "topProcessCount",
            self.top_process_count,
            MIN_TOP_PROCESS_COUNT,
            MAX_TOP_PROCESS_COUNT,
        )?;
        validate_range("thresholds.cpuWarn", self.thresholds.cpu_warn, 0, 100)?;
        validate_range(
            "thresholds.cpuCritical",
            self.thresholds.cpu_critical,
            0,
            100,
        )?;
        validate_range("thresholds.memoryWarn", self.thresholds.memory_warn, 0, 100)?;
        validate_range(
            "thresholds.memoryCritical",
            self.thresholds.memory_critical,
            0,
            100,
        )?;
        validate_range("thresholds.diskWarn", self.thresholds.disk_warn, 0, 100)?;
        validate_range(
            "thresholds.diskCritical",
            self.thresholds.disk_critical,
            0,
            100,
        )?;
        validate_range("thresholds.loadWarn", self.thresholds.load_warn, 0, 100)?;
        validate_range(
            "thresholds.loadCritical",
            self.thresholds.load_critical,
            0,
            100,
        )?;
        validate_range(
            "thresholds.pressureWarn",
            self.thresholds.pressure_warn,
            0,
            100,
        )?;
        validate_range(
            "thresholds.pressureCritical",
            self.thresholds.pressure_critical,
            0,
            100,
        )?;
        validate_threshold_pair(
            "thresholds.cpu",
            self.thresholds.cpu_warn,
            self.thresholds.cpu_critical,
        )?;
        validate_threshold_pair(
            "thresholds.memory",
            self.thresholds.memory_warn,
            self.thresholds.memory_critical,
        )?;
        validate_threshold_pair(
            "thresholds.disk",
            self.thresholds.disk_warn,
            self.thresholds.disk_critical,
        )?;
        validate_threshold_pair(
            "thresholds.load",
            self.thresholds.load_warn,
            self.thresholds.load_critical,
        )?;
        validate_threshold_pair(
            "thresholds.pressure",
            self.thresholds.pressure_warn,
            self.thresholds.pressure_critical,
        )?;
        self.retention_ladder.validate(None, None)?;
        self.otel.validate()?;
        self.thermal.validate()?;
        self.fans.validate()?;
        self.filesystems.validate()?;
        self.alerts.validate()?;
        self.export.validate()?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryCoverage {
    pub sample_count: i64,
    pub oldest_captured_at_ms: Option<i64>,
    pub newest_captured_at_ms: Option<i64>,
    pub retention_hours: i64,
    pub rollup_retention_days: i64,
    pub rollup_bucket_count: i64,
    pub database_bytes: i64,
    pub target_database_bytes: i64,
    pub database_budget_percent: f64,
    pub rollup_oldest_captured_at_ms: Option<i64>,
    pub rollup_newest_captured_at_ms: Option<i64>,
    pub tiers: Vec<HistoryTierCoverage>,
    pub detail_interval_sec: i64,
    pub disk: HistoryDiskCoverage,
    pub archive: HistoryArchiveCoverage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub otel: Option<HistoryOtelCoverage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alerts: Option<HistoryAlertCoverage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<HistoryThermalCoverage>,
    pub migration: Option<JsonValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryOtelCoverage {
    pub enabled: bool,
    pub endpoint: String,
    pub interval_sec: i64,
    pub last_success_ms: Option<i64>,
    pub last_failure_ms: Option<i64>,
    pub failures: u64,
    pub last_error: Option<String>,
    /// Set while the saved headers variable was replaced and its replacement
    /// is not set, so nothing carries the headers that used to be sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryAlertCoverage {
    pub enabled: bool,
    /// `scheme://authority` only; the path and query may carry a secret.
    pub webhook_target: String,
    pub consecutive_ticks: i64,
    pub cooldown_sec: i64,
    pub last_sent_ms: Option<i64>,
    pub last_failure_ms: Option<i64>,
    pub sent_count: u64,
    pub failure_count: u64,
    pub last_error: Option<String>,
    /// As [`HistoryOtelCoverage::headers_note`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryThermalCoverage {
    pub enabled: bool,
    pub sensor_count: i64,
    /// Sensors that history leaves out because this version does not know
    /// their kind.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unknown_kind_sensors: i64,
    pub oldest_captured_at_ms: Option<i64>,
    pub newest_captured_at_ms: Option<i64>,
}

fn is_zero(count: &i64) -> bool {
    *count == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryTierCoverage {
    pub tier: String,
    pub enabled: bool,
    pub keep_days: i64,
    pub resolution_ms: i64,
    pub bucket_count: i64,
    pub oldest_ms: Option<i64>,
    pub newest_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryDiskCoverage {
    pub free_bytes: Option<i64>,
    pub min_free_bytes: i64,
    pub pressure: bool,
    pub pressure_since_ms: Option<i64>,
    pub last_check_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryArchiveCoverage {
    pub queryable: HistoryQueryableArchiveCoverage,
    pub cold: HistoryColdArchiveCoverage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQueryableArchiveCoverage {
    pub enabled: bool,
    pub path: String,
    pub bucket_count: i64,
    pub oldest_ms: Option<i64>,
    pub newest_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryColdArchiveCoverage {
    pub enabled: bool,
    pub directory: String,
    pub exported_until_month: Option<String>,
    pub file_count: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryFilesystemSample {
    pub captured_at_ms: i64,
    pub mount: String,
    pub filesystem: String,
    #[serde(rename = "type")]
    pub fs_type: String,
    pub size_bytes: i64,
    pub used_bytes: i64,
    pub available_bytes: i64,
    pub used_percent: f64,
    pub inode_used_percent: Option<f64>,
    pub inode_used: Option<i64>,
    pub inode_total: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryGpuSample {
    pub captured_at_ms: i64,
    pub id: String,
    pub vendor: String,
    pub name: String,
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_c: Option<f64>,
}

/// One stored sensor reading. The limits are the sensor's current ones: they are
/// kept once per sensor, not once per reading (ADR 0026).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistorySensorSample {
    pub captured_at_ms: i64,
    #[serde(flatten)]
    pub reading: SensorReading,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryProcessSample {
    pub rank: i64,
    pub pid: i64,
    pub command: String,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub rss_bytes: i64,
    pub parent_pid: Option<i64>,
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<f64>,
    /// Swapped-out bytes; absent when the row predates schema v6 or the
    /// platform does not expose per-process swap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_bytes: Option<i64>,
    /// Zero-based position in the sample's top-N-by-CPU list; absent when the
    /// process is only in the memory list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_rank: Option<i64>,
    /// Zero-based position in the sample's top-N-by-memory (RSS + swap) list;
    /// absent when the process is only in the CPU list, or the row predates
    /// schema v6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_rank: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryProcessCapture {
    /// Present only when the process capture predates the CPU divisor fix.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub process_cpu_unreliable: bool,
    pub captured_at_ms: i64,
    pub processes: Vec<HistoryProcessSample>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessHistorySource {
    Fast,
    Minute,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryProcessesRead {
    pub source: ProcessHistorySource,
    pub captures: Vec<HistoryProcessCapture>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct HistoryQuery {
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryPointSource {
    Raw,
    Rollup,
    #[serde(rename = "5m")]
    Rollup5m,
    #[serde(rename = "1h")]
    Rollup1h,
    Archive,
}

impl HistoryPointSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Rollup => "rollup",
            Self::Rollup5m => "5m",
            Self::Rollup1h => "1h",
            Self::Archive => "archive",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HistoryPointMode {
    #[default]
    Auto,
    Raw,
    Rollup,
    Rollup5m,
    Rollup1h,
    Archive,
}

impl HistoryPointMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Raw => "raw",
            Self::Rollup => "rollup",
            Self::Rollup5m => "5m",
            Self::Rollup1h => "1h",
            Self::Archive => "archive",
        }
    }

    pub fn resolution_ms(self, poll_interval_ms: i64) -> i64 {
        match self {
            Self::Auto | Self::Raw => poll_interval_ms,
            Self::Rollup => Tier::L2.resolution_ms(),
            Self::Rollup5m => Tier::L3.resolution_ms(),
            Self::Rollup1h | Self::Archive => Tier::L4.resolution_ms(),
        }
    }
}

impl FromStr for HistoryPointMode {
    type Err = StoreError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "auto" => Ok(Self::Auto),
            "raw" => Ok(Self::Raw),
            "rollup" | "1m" | "rollup1m" => Ok(Self::Rollup),
            "5m" => Ok(Self::Rollup5m),
            "1h" => Ok(Self::Rollup1h),
            "archive" => Ok(Self::Archive),
            other => Err(StoreError::Validation(format!(
                "source must be auto, raw, rollup, 5m, 1h, or archive, got {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct HistoryPointsQuery {
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
    pub limit: Option<i64>,
    pub source: HistoryPointMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    pub captured_at_ms: i64,
    pub source: HistoryPointSource,
    pub sample_count: i64,
    pub cpu_usage_percent: f64,
    pub memory_used_percent: f64,
    pub swap_used_percent: f64,
    pub load_percent: f64,
    pub root_used_percent: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryMarkerType {
    DaemonStart,
    SettingsChange,
    CoverageGap,
    SchemaMigrated,
    DiskPressure,
    DiskRecovered,
}

impl HistoryMarkerType {
    fn as_str(self) -> &'static str {
        match self {
            Self::DaemonStart => "daemonStart",
            Self::SettingsChange => "settingsChange",
            Self::CoverageGap => "coverageGap",
            Self::SchemaMigrated => "schemaMigrated",
            Self::DiskPressure => "diskPressure",
            Self::DiskRecovered => "diskRecovered",
        }
    }

    fn from_storage(value: &str) -> Result<Self, StoreError> {
        match value {
            "daemonStart" => Ok(Self::DaemonStart),
            "settingsChange" => Ok(Self::SettingsChange),
            "coverageGap" => Ok(Self::CoverageGap),
            "schemaMigrated" => Ok(Self::SchemaMigrated),
            "diskPressure" => Ok(Self::DiskPressure),
            "diskRecovered" => Ok(Self::DiskRecovered),
            other => Err(StoreError::Validation(format!(
                "unknown history marker type {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryMarker {
    pub occurred_at_ms: i64,
    pub marker_type: HistoryMarkerType,
    pub label: String,
    pub details: JsonValue,
}

#[derive(Debug, Clone)]
pub struct SqliteHistoryStore {
    pool: SqlitePool,
    read_pool: SqlitePool,
    database_path: PathBuf,
    writer_gate: Arc<WriterGate>,
    current_identity: Arc<Mutex<Option<CurrentIdentity>>>,
    gpu_adapters: Arc<Mutex<HashMap<String, CachedAdapter>>>,
    sensor_dim: Arc<Mutex<HashMap<String, CachedSensor>>>,
    filesystem_state: Arc<Mutex<FilesystemState>>,
    filesystem_warning_last_ms: Arc<Mutex<Option<i64>>>,
    process_warning_last_ms: Arc<Mutex<Option<i64>>>,
    started_at_warning_last_ms: Arc<Mutex<Option<i64>>>,
    sensor_kinds_checked: Arc<AtomicBool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CurrentIdentity {
    identity_id: i64,
    strings: [String; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedAdapter {
    adapter_id: i64,
    last_seen_written_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CachedSensor {
    sensor_id: i64,
    last_seen_written_ms: i64,
}

#[derive(Debug, Default)]
struct WriterGate {
    state: Mutex<WriterGateState>,
}

#[derive(Debug, Default)]
struct WriterGateState {
    locked: bool,
    next_ticket: u64,
    waiters: VecDeque<WriterWaiter>,
}

#[derive(Debug)]
struct WriterWaiter {
    ticket: u64,
    waker: Waker,
}

impl WriterGate {
    async fn lock(&self) -> WriterGateGuard<'_> {
        WriterGateLock {
            gate: self,
            ticket: None,
        }
        .await
    }
}

struct WriterGateLock<'a> {
    gate: &'a WriterGate,
    ticket: Option<u64>,
}

impl<'a> Future for WriterGateLock<'a> {
    type Output = WriterGateGuard<'a>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self
            .gate
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.ticket.is_none() {
            if !state.locked && state.waiters.is_empty() {
                state.locked = true;
                return Poll::Ready(WriterGateGuard { gate: self.gate });
            }
            let ticket = state.next_ticket;
            state.next_ticket = state.next_ticket.wrapping_add(1);
            state.waiters.push_back(WriterWaiter {
                ticket,
                waker: context.waker().clone(),
            });
            drop(state);
            self.ticket = Some(ticket);
            return Poll::Pending;
        }

        let ticket = self.ticket.expect("a queued writer has a ticket");
        let is_front = state
            .waiters
            .front()
            .is_some_and(|waiter| waiter.ticket == ticket);
        if !state.locked && is_front {
            state.waiters.pop_front();
            state.locked = true;
            drop(state);
            self.ticket = None;
            return Poll::Ready(WriterGateGuard { gate: self.gate });
        }
        if let Some(waiter) = state
            .waiters
            .iter_mut()
            .find(|waiter| waiter.ticket == ticket)
            && !waiter.waker.will_wake(context.waker())
        {
            waiter.waker = context.waker().clone();
        }
        Poll::Pending
    }
}

impl Drop for WriterGateLock<'_> {
    fn drop(&mut self) {
        let Some(ticket) = self.ticket else {
            return;
        };
        let mut state = self
            .gate
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let was_front = state
            .waiters
            .front()
            .is_some_and(|waiter| waiter.ticket == ticket);
        state.waiters.retain(|waiter| waiter.ticket != ticket);
        let next = (!state.locked && was_front)
            .then(|| state.waiters.front().map(|waiter| waiter.waker.clone()))
            .flatten();
        drop(state);
        if let Some(waker) = next {
            waker.wake();
        }
    }
}

pub(crate) struct WriterGateGuard<'a> {
    gate: &'a WriterGate,
}

impl Drop for WriterGateGuard<'_> {
    fn drop(&mut self) {
        let mut state = self
            .gate
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.locked = false;
        let next = state.waiters.front().map(|waiter| waiter.waker.clone());
        drop(state);
        if let Some(waiter) = next {
            waiter.wake();
        }
    }
}

#[cfg(test)]
mod writer_gate_tests {
    use super::*;
    use std::pin::pin;

    #[test]
    fn writer_gate_hands_off_to_three_queued_writers_in_fifo_order() {
        let gate = WriterGate::default();
        let mut context = Context::from_waker(Waker::noop());

        let mut first = pin!(gate.lock());
        let Poll::Ready(first_guard) = first.as_mut().poll(&mut context) else {
            panic!("an uncontended writer should acquire immediately");
        };
        let mut queued_one = pin!(gate.lock());
        let mut queued_two = pin!(gate.lock());
        let mut queued_three = pin!(gate.lock());
        assert!(queued_one.as_mut().poll(&mut context).is_pending());
        assert!(queued_two.as_mut().poll(&mut context).is_pending());
        assert!(queued_three.as_mut().poll(&mut context).is_pending());

        drop(first_guard);
        assert!(queued_three.as_mut().poll(&mut context).is_pending());
        assert!(queued_two.as_mut().poll(&mut context).is_pending());
        let Poll::Ready(one_guard) = queued_one.as_mut().poll(&mut context) else {
            panic!("the first queued writer should acquire first");
        };
        drop(one_guard);
        assert!(queued_three.as_mut().poll(&mut context).is_pending());
        let Poll::Ready(two_guard) = queued_two.as_mut().poll(&mut context) else {
            panic!("the second queued writer should acquire second");
        };
        drop(two_guard);
        let Poll::Ready(three_guard) = queued_three.as_mut().poll(&mut context) else {
            panic!("the third queued writer should acquire third");
        };
        drop(three_guard);
    }

    #[test]
    fn writer_gate_front_waiter_cancellation_hands_off_to_the_next_writer() {
        let gate = WriterGate::default();
        let mut context = Context::from_waker(Waker::noop());

        let mut first = pin!(gate.lock());
        let Poll::Ready(first_guard) = first.as_mut().poll(&mut context) else {
            panic!("an uncontended writer should acquire immediately");
        };
        let mut cancelled_front = Box::pin(gate.lock());
        let mut queued_next = pin!(gate.lock());
        assert!(cancelled_front.as_mut().poll(&mut context).is_pending());
        assert!(queued_next.as_mut().poll(&mut context).is_pending());

        drop(first_guard);
        drop(cancelled_front);
        let Poll::Ready(next_guard) = queued_next.as_mut().poll(&mut context) else {
            panic!("cancelling the unlocked front waiter should hand off to the next writer");
        };
        drop(next_guard);
    }
}

/// Virtual filesystems that represent independent per-mount instances even when
/// `filesystem`, `fs_type`, and `size_bytes` match across mounts (ADR 0039).
pub(crate) fn volume_mount_scope(fs_type: &str, mount: &str) -> String {
    if fs_type.eq_ignore_ascii_case("tmpfs")
        || fs_type.eq_ignore_ascii_case("ramfs")
        || fs_type.eq_ignore_ascii_case("overlay")
    {
        mount.to_string()
    } else {
        String::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct VolumeKey {
    filesystem: String,
    fs_type: String,
    size_bytes: u64,
    mount_scope: String,
}

impl VolumeKey {
    fn from_snapshot(filesystem: &FilesystemSnapshot) -> Self {
        Self {
            filesystem: filesystem.filesystem.clone(),
            fs_type: filesystem.fs_type.clone(),
            size_bytes: filesystem.size_bytes,
            mount_scope: volume_mount_scope(&filesystem.fs_type, &filesystem.mount),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VolumeSampleState {
    captured_at_ms: i64,
    used_bytes: u64,
    available_bytes: u64,
    inode_used: Option<u64>,
    inode_total: Option<u64>,
}

impl VolumeSampleState {
    fn from_snapshot(captured_at_ms: i64, filesystem: &FilesystemSnapshot) -> Self {
        Self {
            captured_at_ms,
            used_bytes: filesystem.used_bytes,
            available_bytes: filesystem.available_bytes,
            inode_used: filesystem.inode_used,
            inode_total: filesystem.inode_total,
        }
    }
}

fn should_write_volume_sample(
    previous: Option<&VolumeSampleState>,
    candidate: &VolumeSampleState,
    settings: &FilesystemSettings,
) -> bool {
    let Some(previous) = previous else {
        return true;
    };
    let heartbeat_ms = settings.sample_heartbeat_minutes.saturating_mul(60_000);
    if candidate
        .captured_at_ms
        .saturating_sub(previous.captured_at_ms)
        >= heartbeat_ms
    {
        return true;
    }
    if settings.sample_change_threshold_bytes <= 0 {
        return candidate.used_bytes != previous.used_bytes
            || candidate.available_bytes != previous.available_bytes
            || candidate.inode_used != previous.inode_used
            || candidate.inode_total != previous.inode_total;
    }
    candidate.used_bytes.abs_diff(previous.used_bytes)
        >= settings.sample_change_threshold_bytes as u64
}

#[derive(Debug, Clone, Default)]
struct FilesystemState {
    last_key_ms: Option<i64>,
    volume_ids: HashMap<VolumeKey, i64>,
    last_volume_samples: HashMap<i64, VolumeSampleState>,
    present_mounts: HashMap<String, i64>,
}

#[derive(Debug, Clone)]
struct IdentityStrings {
    hostname: String,
    platform: String,
    arch: String,
    distro: String,
    kernel: String,
    runtime_kind: String,
    runtime_confidence: String,
    runtime_reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsWrite {
    pub previous: DashboardSettings,
    pub saved: DashboardSettings,
}

pub(crate) async fn history_state_get_on<T: DeserializeOwned>(
    connection: &mut SqliteConnection,
    key: &str,
) -> Result<Option<T>, StoreError> {
    let value_json: Option<String> =
        sqlx::query_scalar("SELECT value_json FROM history_state WHERE state_key = ?")
            .bind(key)
            .fetch_optional(&mut *connection)
            .await?;
    value_json
        .map(|value| serde_json::from_str(&value))
        .transpose()
        .map_err(StoreError::from)
}

async fn get_settings_on(
    connection: &mut SqliteConnection,
) -> Result<DashboardSettings, StoreError> {
    Ok(read_settings_on(connection).await?.0)
}

/// The stored settings, plus every credential variable name that had to be
/// replaced while reading them.
async fn read_settings_on(
    connection: &mut SqliteConnection,
) -> Result<(DashboardSettings, Vec<ReplacedEnvVarName>), StoreError> {
    let row = sqlx::query(
        r#"
        SELECT value_json
        FROM app_settings
        WHERE setting_key = 'dashboard'
        "#,
    )
    .fetch_optional(&mut *connection)
    .await?;

    let Some(row) = row else {
        return Ok((DashboardSettings::default(), Vec::new()));
    };

    let value_json = row.try_get::<String, _>("value_json")?;
    let document: JsonValue = serde_json::from_str(&value_json)?;
    let mut settings = DashboardSettings::from_document(document, None)?;
    let replaced = settings.replace_foreign_env_var_names();
    settings.validate()?;
    Ok((settings, replaced))
}

async fn rollback_settings_transaction<T>(
    connection: &mut SqliteConnection,
    error: StoreError,
) -> Result<T, StoreError> {
    if let Err(source) = sqlx::query("ROLLBACK").execute(&mut *connection).await {
        eprintln!("settings rollback failed after {error}: {source}");
    }
    Err(error)
}

async fn write_settings_on(
    connection: &mut SqliteConnection,
    settings: &DashboardSettings,
    previous: &DashboardSettings,
) -> Result<DashboardSettings, StoreError> {
    let mut normalized = settings.clone();
    normalized.normalize_legacy_mirrors();
    let disk_pressure = history_state_get_on::<DiskPressureState>(connection, "diskPressure")
        .await?
        .unwrap_or_default();
    normalized.validate()?;
    normalized
        .retention_ladder
        .validate(Some(&disk_pressure), Some(&previous.retention_ladder))?;

    let value_json = serde_json::to_string(&normalized)?;
    let updated_at_ms = now_ms();
    sqlx::query(
        r#"
        INSERT INTO app_settings (setting_key, value_json, updated_at_ms)
        VALUES ('dashboard', ?, ?)
        ON CONFLICT(setting_key) DO UPDATE SET
          value_json = excluded.value_json,
          updated_at_ms = excluded.updated_at_ms
        "#,
    )
    .bind(value_json)
    .bind(updated_at_ms)
    .execute(&mut *connection)
    .await?;

    for (key, enabled) in [
        ("l3Enabled", normalized.retention_ladder.l3.enabled),
        ("l4Enabled", normalized.retention_ladder.l4.enabled),
    ] {
        let enabled_json = serde_json::to_string(&enabled)?;
        sqlx::query(
            r#"
            INSERT INTO history_state (state_key, value_json, updated_at_ms)
            VALUES (?, ?, ?)
            ON CONFLICT(state_key) DO UPDATE SET
              value_json = excluded.value_json,
              updated_at_ms = excluded.updated_at_ms
            "#,
        )
        .bind(key)
        .bind(enabled_json)
        .bind(updated_at_ms)
        .execute(&mut *connection)
        .await?;
    }

    Ok(normalized)
}

pub(crate) async fn history_state_set_on<T: Serialize>(
    connection: &mut SqliteConnection,
    key: &str,
    value: &T,
    now_ms: i64,
) -> Result<(), StoreError> {
    let value_json = serde_json::to_string(value)?;
    sqlx::query(
        r#"
        INSERT INTO history_state (state_key, value_json, updated_at_ms)
        VALUES (?, ?, ?)
        ON CONFLICT(state_key) DO UPDATE SET
          value_json = excluded.value_json,
          updated_at_ms = excluded.updated_at_ms
        "#,
    )
    .bind(key)
    .bind(value_json)
    .bind(now_ms)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

pub(crate) async fn record_event_on(
    connection: &mut SqliteConnection,
    occurred_at_ms: i64,
    marker_type: HistoryMarkerType,
    label: &str,
    details: JsonValue,
) -> Result<(), StoreError> {
    let details_json = serde_json::to_string(&details)?;
    sqlx::query(
        r#"
        INSERT INTO app_events (
          occurred_at_ms,
          marker_type,
          label,
          details_json
        ) VALUES (?, ?, ?, ?)
        "#,
    )
    .bind(occurred_at_ms)
    .bind(marker_type.as_str())
    .bind(label)
    .bind(details_json)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn intern_command(
    connection: &mut SqliteConnection,
    command: &str,
) -> Result<i64, StoreError> {
    sqlx::query("INSERT OR IGNORE INTO process_commands (command) VALUES (?)")
        .bind(command)
        .execute(&mut *connection)
        .await?;
    Ok(
        sqlx::query_scalar("SELECT command_id FROM process_commands WHERE command = ?")
            .bind(command)
            .fetch_one(&mut *connection)
            .await?,
    )
}

fn identity_strings(snapshot: &SystemSnapshot) -> [String; 8] {
    [
        snapshot.identity.hostname.clone(),
        snapshot.identity.platform.clone(),
        snapshot.identity.arch.clone(),
        snapshot.identity.distro.clone(),
        snapshot.identity.kernel.clone(),
        snapshot.identity.runtime.kind.as_str().to_string(),
        snapshot.identity.runtime.confidence.as_str().to_string(),
        snapshot.identity.runtime.reason.clone(),
    ]
}

fn sensor_kind_storage(kind: SensorKind) -> &'static str {
    match kind {
        SensorKind::Temp => "temp",
        SensorKind::Fan => "fan",
        SensorKind::Pwm => "pwm",
        SensorKind::Power => "power",
    }
}

const SENSOR_KINDS: [SensorKind; 4] = [
    SensorKind::Temp,
    SensorKind::Fan,
    SensorKind::Pwm,
    SensorKind::Power,
];

/// The kinds this version knows, as an SQL list. A newer version may have
/// stored others; history leaves those out instead of failing.
fn known_sensor_kinds_sql() -> String {
    SENSOR_KINDS
        .map(|kind| format!("'{}'", sensor_kind_storage(kind)))
        .join(", ")
}

fn sensor_kind_from_storage(value: &str) -> Result<SensorKind, StoreError> {
    SENSOR_KINDS
        .into_iter()
        .find(|kind| sensor_kind_storage(*kind) == value)
        .ok_or_else(|| StoreError::Validation(format!("unknown stored sensor kind {value:?}")))
}

fn history_sensor_from_row(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<HistorySensorSample, StoreError> {
    Ok(HistorySensorSample {
        captured_at_ms: row.try_get("captured_at_ms")?,
        reading: SensorReading {
            stable_id: row.try_get("stable_id")?,
            chip: row.try_get("chip")?,
            kind: sensor_kind_from_storage(&row.try_get::<String, _>("kind")?)?,
            label: row.try_get("label")?,
            value: row.try_get("value")?,
            max: row.try_get("max_c")?,
            crit: row.try_get("crit_c")?,
        },
    })
}

async fn intern_volume(
    transaction: &mut Transaction<'_, Sqlite>,
    key: &VolumeKey,
) -> Result<i64, StoreError> {
    let size_bytes = to_i64(key.size_bytes, "filesystem size bytes")?;
    sqlx::query(
        r#"
        INSERT OR IGNORE INTO fs_volumes (filesystem, fs_type, size_bytes, mount_scope)
        VALUES (?, ?, ?, ?)
        "#,
    )
    .bind(&key.filesystem)
    .bind(&key.fs_type)
    .bind(size_bytes)
    .bind(&key.mount_scope)
    .execute(&mut **transaction)
    .await?;
    Ok(sqlx::query_scalar(
        r#"
        SELECT volume_id
        FROM fs_volumes
        WHERE filesystem = ? AND fs_type = ? AND size_bytes = ? AND mount_scope = ?
        "#,
    )
    .bind(&key.filesystem)
    .bind(&key.fs_type)
    .bind(size_bytes)
    .bind(&key.mount_scope)
    .fetch_one(&mut **transaction)
    .await?)
}

async fn upsert_fs_mount(
    transaction: &mut Transaction<'_, Sqlite>,
    mount: &str,
    volume_id: i64,
    present: bool,
) -> Result<(), StoreError> {
    sqlx::query(
        r#"
        INSERT INTO fs_mounts (mount, volume_id, present)
        VALUES (?, ?, ?)
        ON CONFLICT(mount) DO UPDATE SET
          volume_id = excluded.volume_id,
          present = excluded.present
        "#,
    )
    .bind(mount)
    .bind(volume_id)
    .bind(i64::from(present))
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn mark_fs_mount_absent(
    transaction: &mut Transaction<'_, Sqlite>,
    mount: &str,
) -> Result<(), StoreError> {
    sqlx::query("UPDATE fs_mounts SET present = 0 WHERE mount = ?")
        .bind(mount)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

async fn upsert_mount_event(
    transaction: &mut Transaction<'_, Sqlite>,
    captured_at_ms: i64,
    mount: &str,
    volume_id: Option<i64>,
    present: bool,
) -> Result<(), StoreError> {
    sqlx::query(
        r#"
        INSERT INTO fs_mount_events (captured_at_ms, mount, volume_id, present)
        VALUES (?, ?, ?, ?)
        ON CONFLICT(mount, captured_at_ms) DO UPDATE SET
          volume_id = excluded.volume_id,
          present = excluded.present
        "#,
    )
    .bind(captured_at_ms)
    .bind(mount)
    .bind(volume_id)
    .bind(i64::from(present))
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn upsert_volume_sample(
    transaction: &mut Transaction<'_, Sqlite>,
    volume_id: i64,
    captured_at_ms: i64,
    filesystem: &FilesystemSnapshot,
) -> Result<(), StoreError> {
    sqlx::query(
        r#"
        INSERT INTO fs_volume_samples (
          volume_id, captured_at_ms, used_bytes, available_bytes, used_percent,
          inode_used_percent, inode_used, inode_total
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(volume_id, captured_at_ms) DO UPDATE SET
          used_bytes = excluded.used_bytes,
          available_bytes = excluded.available_bytes,
          used_percent = excluded.used_percent,
          inode_used_percent = excluded.inode_used_percent,
          inode_used = excluded.inode_used,
          inode_total = excluded.inode_total
        "#,
    )
    .bind(volume_id)
    .bind(captured_at_ms)
    .bind(to_i64(filesystem.used_bytes, "filesystem used bytes")?)
    .bind(to_i64(
        filesystem.available_bytes,
        "filesystem available bytes",
    )?)
    .bind(filesystem.used_percent)
    .bind(filesystem.inode_used_percent)
    .bind(
        filesystem
            .inode_used
            .map(|value| to_i64(value, "filesystem inode used"))
            .transpose()?,
    )
    .bind(
        filesystem
            .inode_total
            .map(|value| to_i64(value, "filesystem inode total"))
            .transpose()?,
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

// Windows canonical paths contain a literal `?` in the verbatim prefix. It is
// part of the filename, not the start of SQLite URL parameters. Parse any real
// parameters separately, then give SQLx the original native filename directly.
fn sqlite_connect_options(database_url: &str) -> Result<SqliteConnectOptions, sqlx::Error> {
    let path = database_url
        .strip_prefix("sqlite://")
        .or_else(|| database_url.strip_prefix("sqlite:"));
    if let Some(path) = path
        && let Some(suffix) = path.strip_prefix(r"\\?\")
    {
        let (filename, options) = if let Some(query_offset) = suffix.find('?') {
            let query_offset = query_offset + r"\\?\".len();
            let query = &path[query_offset..];
            let options = SqliteConnectOptions::from_str(&format!("sqlite:history.sqlite{query}"))?;
            (&path[..query_offset], options)
        } else {
            (path, SqliteConnectOptions::new())
        };
        return Ok(options.filename(filename));
    }
    SqliteConnectOptions::from_str(database_url)
}

#[cfg(test)]
mod sqlite_connect_options_tests {
    use super::{database_path_from_url, sqlite_connect_options, sqlite_mode};
    use std::path::Path;

    #[test]
    fn verbatim_windows_paths_keep_the_prefix_question_mark_in_the_filename() {
        for path in [
            r"\\?\C:\Users\fixture\history.sqlite",
            r"\\?\UNC\server\share\history.sqlite",
            r"\\?\C:\space and %20literal\history.sqlite",
        ] {
            for prefix in ["sqlite://", "sqlite:"] {
                let url = format!("{prefix}{path}");
                assert_eq!(
                    database_path_from_url(&url).expect("native path"),
                    Path::new(path)
                );
            }
        }
    }

    #[test]
    fn verbatim_windows_paths_keep_real_query_parameters_and_validation() {
        let path = r"\\?\C:\fixture\history.sqlite";
        let options = sqlite_connect_options(&format!("sqlite://{path}?mode=ro&cache=private"))
            .expect("native path with SQLite options");
        assert_eq!(options.get_filename(), Path::new(path));
        assert_eq!(sqlite_mode(&options), "ro");
        assert!(sqlite_connect_options(&format!("sqlite://{path}?mode=invalid")).is_err());
        assert!(sqlite_connect_options(&format!("sqlite://{path}?unknown=true")).is_err());
    }

    #[test]
    fn ordinary_sqlite_urls_keep_percent_decoding_and_memory_mode() {
        let options = sqlite_connect_options("sqlite://history%20with%3Fmark.sqlite?mode=ro")
            .expect("encoded URL");
        assert_eq!(
            options.get_filename(),
            Path::new("history with?mark.sqlite")
        );
        assert_eq!(sqlite_mode(&options), "ro");
        let memory = sqlite_connect_options("sqlite::memory:").expect("memory URL");
        assert_eq!(sqlite_mode(&memory), "memory");
    }
}

fn sqlite_mode(options: &SqliteConnectOptions) -> String {
    // Ask SQLx for the parsed mode, including URI-encoded parameters. Use a
    // fixed filename so rendering the options as a URL cannot fail on a path.
    options
        .clone()
        .filename("history.sqlite")
        .to_url_lossy()
        .query_pairs()
        .find(|(key, _)| key == "mode")
        .map_or_else(String::new, |(_, mode)| mode.into_owned())
}

impl SqliteHistoryStore {
    pub async fn connect(database_url: &str) -> Result<Self, StoreError> {
        let options = sqlite_connect_options(database_url)?;
        let db_path = options.get_filename().to_path_buf();
        let mode = sqlite_mode(&options);
        let in_memory = mode == "memory"
            || db_path.as_os_str().is_empty()
            || db_path == Path::new("file::memory:");
        if !in_memory && mode != "ro" {
            #[cfg(unix)]
            let options_path_is_uri = db_path.as_os_str().as_encoded_bytes().starts_with(b"file:");
            #[cfg(unix)]
            if options_path_is_uri {
                return Err(StoreError::Validation(
                    "use a filesystem path after sqlite://, without a nested file: URI".into(),
                ));
            }
            if let Some(parent) = db_path.parent() {
                private_files::create_private_dir_all(parent).map_err(|error| {
                    StoreError::Validation(format!(
                        "cannot create history directory {}: {error}",
                        parent.display()
                    ))
                })?;
            }
            #[cfg(unix)]
            private_files::prepare_sqlite_file(&db_path).map_err(|error| {
                StoreError::Validation(format!(
                    "cannot create private history database {}: {error}",
                    db_path.display()
                ))
            })?;
        }
        let options = options.create_if_missing(in_memory || (!cfg!(unix) && mode != "ro"));
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(WRITER_ACQUIRE_TIMEOUT)
            .connect_with(options)
            .await?;
        let mut store = Self {
            read_pool: pool.clone(),
            pool,
            database_path: db_path.clone(),
            writer_gate: Arc::new(WriterGate::default()),
            current_identity: Arc::new(Mutex::new(None)),
            gpu_adapters: Arc::new(Mutex::new(HashMap::new())),
            sensor_dim: Arc::new(Mutex::new(HashMap::new())),
            filesystem_state: Arc::new(Mutex::new(FilesystemState::default())),
            filesystem_warning_last_ms: Arc::new(Mutex::new(None)),
            process_warning_last_ms: Arc::new(Mutex::new(None)),
            started_at_warning_last_ms: Arc::new(Mutex::new(None)),
            sensor_kinds_checked: Arc::new(AtomicBool::new(false)),
        };
        store.apply_pragmas().await?;
        let _migration_report = migration::ensure_schema(&store.pool, &db_path, now_ms()).await?;
        store.migrate_runtime_kind_to_canonical().await?;
        store.prime_writer_state().await?;
        if !in_memory {
            let read_options = sqlite_connect_options(database_url)?
                .create_if_missing(false)
                .read_only(true)
                .busy_timeout(Duration::from_secs(5));
            store.read_pool = SqlitePoolOptions::new()
                .max_connections(READER_MAX_CONNECTIONS)
                .acquire_timeout(READER_ACQUIRE_TIMEOUT)
                .after_connect(|conn, _meta| {
                    Box::pin(async move {
                        sqlx::query("PRAGMA query_only = ON")
                            .execute(&mut *conn)
                            .await?;
                        Ok(())
                    })
                })
                .connect_with(read_options)
                .await?;
        }
        Ok(store)
    }

    /// Open an existing database for CLI inspection without running schema migration.
    ///
    /// Inspection never creates a missing database. Existing databases are
    /// opened as-is so pre-image removal checks can observe a pre-migration
    /// `user_version` instead of changing it first.
    pub async fn connect_for_inspection(database_url: &str) -> Result<Self, StoreError> {
        let database_path = match inspect_database_path(database_url)? {
            Some(database_path) => database_path,
            None => {
                let configured_path = database_path_from_url(database_url)?;
                return Err(StoreError::Migration {
                    reason: format!(
                        "cannot inspect database {} because it does not exist",
                        configured_path.display()
                    ),
                    remedy: "restore or recreate the database before inspecting it".to_string(),
                });
            }
        };
        let options = sqlite_connect_options(database_url)?.create_if_missing(false);

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .acquire_timeout(WRITER_ACQUIRE_TIMEOUT)
            .connect_with(options)
            .await?;
        Ok(Self {
            read_pool: pool.clone(),
            pool,
            database_path,
            writer_gate: Arc::new(WriterGate::default()),
            current_identity: Arc::new(Mutex::new(None)),
            gpu_adapters: Arc::new(Mutex::new(HashMap::new())),
            sensor_dim: Arc::new(Mutex::new(HashMap::new())),
            filesystem_state: Arc::new(Mutex::new(FilesystemState::default())),
            filesystem_warning_last_ms: Arc::new(Mutex::new(None)),
            process_warning_last_ms: Arc::new(Mutex::new(None)),
            started_at_warning_last_ms: Arc::new(Mutex::new(None)),
            sensor_kinds_checked: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    async fn prime_writer_state(&self) -> Result<(), StoreError> {
        let identity = sqlx::query(
            r#"
            SELECT h.identity_id, h.hostname, h.platform, h.arch, h.distro, h.kernel,
                   h.runtime_kind, h.runtime_confidence, h.runtime_reason
            FROM metric_samples m
            JOIN host_identity h ON h.identity_id = m.identity_id
            ORDER BY m.captured_at_ms DESC
            LIMIT 1
            "#,
        )
        .fetch_optional(&self.pool)
        .await?
        .map(|row| {
            Ok::<CurrentIdentity, StoreError>(CurrentIdentity {
                identity_id: row.try_get("identity_id")?,
                strings: [
                    row.try_get("hostname")?,
                    row.try_get("platform")?,
                    row.try_get("arch")?,
                    row.try_get("distro")?,
                    row.try_get("kernel")?,
                    row.try_get("runtime_kind")?,
                    row.try_get("runtime_confidence")?,
                    row.try_get("runtime_reason")?,
                ],
            })
        })
        .transpose()?;
        *self.current_identity.lock().map_err(|_| {
            StoreError::Validation("identity cache mutex is poisoned".to_string())
        })? = identity;

        let mut gpu_adapters = HashMap::new();
        for row in sqlx::query(
            "SELECT adapter_id, stable_id, last_seen_ms FROM gpu_adapters ORDER BY adapter_id",
        )
        .fetch_all(&self.pool)
        .await?
        {
            gpu_adapters.insert(
                row.try_get("stable_id")?,
                CachedAdapter {
                    adapter_id: row.try_get("adapter_id")?,
                    last_seen_written_ms: row.try_get("last_seen_ms")?,
                },
            );
        }
        *self.gpu_adapters.lock().map_err(|_| {
            StoreError::Validation("GPU adapter cache mutex is poisoned".to_string())
        })? = gpu_adapters;

        let mut sensor_dim = HashMap::new();
        for row in sqlx::query(
            "SELECT sensor_id, stable_id, last_seen_ms FROM sensor_dim ORDER BY sensor_id",
        )
        .fetch_all(&self.pool)
        .await?
        {
            sensor_dim.insert(
                row.try_get("stable_id")?,
                CachedSensor {
                    sensor_id: row.try_get("sensor_id")?,
                    last_seen_written_ms: row.try_get("last_seen_ms")?,
                },
            );
        }
        *self.sensor_dim.lock().map_err(|_| {
            StoreError::Validation("sensor dimension cache mutex is poisoned".to_string())
        })? = sensor_dim;

        let mut state = FilesystemState {
            last_key_ms: sqlx::query_scalar(
                "SELECT COALESCE(filesystems_captured_at_ms, captured_at_ms) FROM metric_samples ORDER BY captured_at_ms DESC LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?,
            ..FilesystemState::default()
        };
        for row in sqlx::query(
            "SELECT volume_id, filesystem, fs_type, size_bytes, mount_scope FROM fs_volumes",
        )
        .fetch_all(&self.pool)
        .await?
        {
            let volume_id: i64 = row.try_get("volume_id")?;
            let key = VolumeKey {
                filesystem: row.try_get("filesystem")?,
                fs_type: row.try_get("fs_type")?,
                size_bytes: from_i64(row.try_get("size_bytes")?, "filesystem size bytes")?,
                mount_scope: row.try_get("mount_scope")?,
            };
            state.volume_ids.insert(key, volume_id);
        }
        for row in sqlx::query(
            r#"
            SELECT s.volume_id, s.captured_at_ms, s.used_bytes, s.available_bytes,
                   s.inode_used, s.inode_total
            FROM fs_volume_samples s
            WHERE s.captured_at_ms = (
              SELECT MAX(newest.captured_at_ms)
              FROM fs_volume_samples newest
              WHERE newest.volume_id = s.volume_id
            )
            "#,
        )
        .fetch_all(&self.pool)
        .await?
        {
            state.last_volume_samples.insert(
                row.try_get("volume_id")?,
                VolumeSampleState {
                    captured_at_ms: row.try_get("captured_at_ms")?,
                    used_bytes: from_i64(row.try_get("used_bytes")?, "filesystem used bytes")?,
                    available_bytes: from_i64(
                        row.try_get("available_bytes")?,
                        "filesystem available bytes",
                    )?,
                    inode_used: row
                        .try_get::<Option<i64>, _>("inode_used")?
                        .map(|value| from_i64(value, "filesystem inode used"))
                        .transpose()?,
                    inode_total: row
                        .try_get::<Option<i64>, _>("inode_total")?
                        .map(|value| from_i64(value, "filesystem inode total"))
                        .transpose()?,
                },
            );
        }
        for row in sqlx::query(
            r#"
            SELECT e.mount, e.volume_id
            FROM fs_mount_events e
            WHERE e.captured_at_ms = (
              SELECT MAX(newest.captured_at_ms)
              FROM fs_mount_events newest
              WHERE newest.mount = e.mount
            ) AND e.present = 1 AND e.volume_id IS NOT NULL
            "#,
        )
        .fetch_all(&self.pool)
        .await?
        {
            state
                .present_mounts
                .insert(row.try_get("mount")?, row.try_get("volume_id")?);
        }
        *self.filesystem_state.lock().map_err(|_| {
            StoreError::Validation("filesystem cache mutex is poisoned".to_string())
        })? = state;
        Ok(())
    }

    pub async fn close(self) -> Result<(), StoreError> {
        self.read_pool.close().await;
        self.pool.close().await;
        Ok(())
    }

    #[doc(hidden)]
    pub async fn acquire_writer_for_test(
        &self,
    ) -> Result<sqlx::pool::PoolConnection<Sqlite>, StoreError> {
        Ok(self.pool.acquire().await?)
    }

    pub async fn user_version(&self) -> Result<i64, StoreError> {
        Ok(sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&self.read_pool)
            .await?)
    }

    #[doc(hidden)]
    pub async fn attached_database_names(&self) -> Result<Vec<String>, StoreError> {
        let mut connection = self.pool.acquire().await?;
        sqlx::query("PRAGMA database_list")
            .fetch_all(&mut *connection)
            .await?
            .into_iter()
            .map(|row| row.try_get("name").map_err(StoreError::from))
            .collect()
    }

    pub async fn get_settings(&self) -> Result<DashboardSettings, StoreError> {
        let mut connection = self.read_pool.acquire().await?;
        get_settings_on(&mut connection).await
    }

    /// Credential variable names in the stored settings that are no longer
    /// accepted. [`Self::get_settings`] already returns the defaults in their
    /// place; this lets the daemon say so once at startup.
    pub async fn replaced_env_var_names(&self) -> Result<Vec<ReplacedEnvVarName>, StoreError> {
        let mut connection = self.read_pool.acquire().await?;
        Ok(read_settings_on(&mut connection).await?.1)
    }

    pub async fn history_state_get<T: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        let mut connection = self.read_pool.acquire().await?;
        history_state_get_on(&mut connection, key).await
    }

    pub async fn history_state_set<T: Serialize>(
        &self,
        key: &str,
        value: &T,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        let mut connection = self.pool.acquire().await?;
        history_state_set_on(&mut connection, key, value, now_ms).await
    }

    pub async fn put_settings(
        &self,
        settings: &DashboardSettings,
    ) -> Result<DashboardSettings, StoreError> {
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;

        let transaction_result = async {
            let previous = get_settings_on(&mut connection).await?;
            write_settings_on(&mut connection, settings, &previous).await
        }
        .await;
        let saved = match transaction_result {
            Ok(saved) => saved,
            Err(error) => return rollback_settings_transaction(&mut connection, error).await,
        };
        if let Err(source) = sqlx::query("COMMIT").execute(&mut *connection).await {
            return rollback_settings_transaction(&mut connection, StoreError::from(source)).await;
        }

        Ok(saved)
    }

    pub async fn put_settings_document(
        &self,
        document: &JsonValue,
    ) -> Result<SettingsWrite, StoreError> {
        let mut connection = self.pool.acquire().await?;
        sqlx::query("BEGIN IMMEDIATE")
            .execute(&mut *connection)
            .await?;

        let transaction_result = async {
            let previous = get_settings_on(&mut connection).await?;
            let candidate = DashboardSettings::from_document(document.clone(), Some(&previous))?;
            let saved = write_settings_on(&mut connection, &candidate, &previous).await?;
            Ok::<SettingsWrite, StoreError>(SettingsWrite { previous, saved })
        }
        .await;
        let write = match transaction_result {
            Ok(write) => write,
            Err(error) => return rollback_settings_transaction(&mut connection, error).await,
        };
        if let Err(source) = sqlx::query("COMMIT").execute(&mut *connection).await {
            return rollback_settings_transaction(&mut connection, StoreError::from(source)).await;
        }

        Ok(write)
    }

    pub(crate) async fn lock_writer(&self) -> WriterGateGuard<'_> {
        self.writer_gate.lock().await
    }

    pub async fn insert_snapshot(
        &self,
        captured_at_ms: i64,
        snapshot: &SystemSnapshot,
    ) -> Result<HistorySample, StoreError> {
        if snapshot
            .sensors
            .iter()
            .any(|reading| reading.stable_id.is_empty())
        {
            return Err(StoreError::Validation(
                "sensor reading carries an empty stableId".to_string(),
            ));
        }
        // The scheduled loop and the manual collection route may overlap. Keep
        // the cache read, typed write, and cache publication one state change.
        let _writer_state_guard = self.writer_gate.lock().await;
        let root_used_percent = snapshot
            .filesystems
            .iter()
            .find(|filesystem| filesystem.mount == "/")
            .map(|filesystem| filesystem.used_percent);
        let new_sample = raw_to_bucket(&RawSampleRow {
            captured_at_ms,
            cpu_usage_percent: snapshot.cpu.usage_percent,
            memory_used_percent: snapshot.memory.used_percent,
            swap_used_percent: snapshot.swap.used_percent,
            load_percent: load_percent(snapshot),
            root_used_percent,
        });
        let settings = self.get_settings().await?;
        let detail_interval_ms = settings
            .retention_ladder
            .detail_interval_sec
            .saturating_mul(1_000);
        let identity_strings = identity_strings(snapshot);
        let cached_identity = self
            .current_identity
            .lock()
            .map_err(|_| StoreError::Validation("identity cache mutex is poisoned".to_string()))?
            .clone();
        let previous_fs_state = self
            .filesystem_state
            .lock()
            .map_err(|_| StoreError::Validation("filesystem cache mutex is poisoned".to_string()))?
            .clone();
        let cached_gpu_adapters = if snapshot.gpus.is_empty() {
            None
        } else {
            Some(
                self.gpu_adapters
                    .lock()
                    .map_err(|_| {
                        StoreError::Validation("GPU adapter cache mutex is poisoned".to_string())
                    })?
                    .clone(),
            )
        };
        let cached_sensor_dim = if snapshot.sensors.is_empty() {
            None
        } else {
            Some(
                self.sensor_dim
                    .lock()
                    .map_err(|_| {
                        StoreError::Validation(
                            "sensor dimension cache mutex is poisoned".to_string(),
                        )
                    })?
                    .clone(),
            )
        };
        let fs_key_ms = snapshot
            .filesystems_captured_at_ms
            .unwrap_or(captured_at_ms);
        let mut transaction = self.pool.begin().await?;
        let raw_row_existed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM metric_samples WHERE captured_at_ms = ?)",
        )
        .bind(captured_at_ms)
        .fetch_one(&mut *transaction)
        .await?;
        let identity_id = if cached_identity
            .as_ref()
            .is_some_and(|cached| cached.strings == identity_strings)
        {
            cached_identity
                .as_ref()
                .expect("identity cache was checked above")
                .identity_id
        } else {
            sqlx::query(
                r#"
                INSERT OR IGNORE INTO host_identity (
                  first_seen_ms, hostname, platform, arch, distro, kernel,
                  runtime_kind, runtime_confidence, runtime_reason
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                "#,
            )
            .bind(captured_at_ms)
            .bind(&identity_strings[0])
            .bind(&identity_strings[1])
            .bind(&identity_strings[2])
            .bind(&identity_strings[3])
            .bind(&identity_strings[4])
            .bind(&identity_strings[5])
            .bind(&identity_strings[6])
            .bind(&identity_strings[7])
            .execute(&mut *transaction)
            .await?;
            sqlx::query_scalar(
                r#"
                SELECT identity_id FROM host_identity
                WHERE hostname = ? AND platform = ? AND arch = ? AND distro = ? AND kernel = ?
                  AND runtime_kind = ? AND runtime_confidence = ? AND runtime_reason = ?
                "#,
            )
            .bind(&identity_strings[0])
            .bind(&identity_strings[1])
            .bind(&identity_strings[2])
            .bind(&identity_strings[3])
            .bind(&identity_strings[4])
            .bind(&identity_strings[5])
            .bind(&identity_strings[6])
            .bind(&identity_strings[7])
            .fetch_one(&mut *transaction)
            .await?
        };

        sqlx::query(
            r#"
            INSERT INTO metric_samples (
              captured_at_ms,
              snapshot_timestamp,
              hostname,
              runtime_kind,
              cpu_usage_percent,
              cpu_cores,
              memory_used_percent,
              memory_used_bytes,
              memory_total_bytes,
              swap_used_percent,
              swap_used_bytes,
              swap_total_bytes,
              load_one,
              load_five,
              load_fifteen,
              load_percent,
              runnable_threads,
              total_threads,
              root_used_percent,
              identity_id,
              uptime_seconds,
              memory_available_bytes,
              swap_free_bytes,
              last_pid,
              filesystems_captured_at_ms
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(captured_at_ms) DO UPDATE SET
              snapshot_timestamp = excluded.snapshot_timestamp,
              hostname = excluded.hostname,
              runtime_kind = excluded.runtime_kind,
              cpu_usage_percent = excluded.cpu_usage_percent,
              cpu_cores = excluded.cpu_cores,
              memory_used_percent = excluded.memory_used_percent,
              memory_used_bytes = excluded.memory_used_bytes,
              memory_total_bytes = excluded.memory_total_bytes,
              swap_used_percent = excluded.swap_used_percent,
              swap_used_bytes = excluded.swap_used_bytes,
              swap_total_bytes = excluded.swap_total_bytes,
              load_one = excluded.load_one,
              load_five = excluded.load_five,
              load_fifteen = excluded.load_fifteen,
              load_percent = excluded.load_percent,
              runnable_threads = excluded.runnable_threads,
              total_threads = excluded.total_threads,
              root_used_percent = excluded.root_used_percent,
              identity_id = excluded.identity_id,
              uptime_seconds = excluded.uptime_seconds,
              memory_available_bytes = excluded.memory_available_bytes,
              swap_free_bytes = excluded.swap_free_bytes,
              last_pid = excluded.last_pid,
              filesystems_captured_at_ms = excluded.filesystems_captured_at_ms
            "#,
        )
        .bind(captured_at_ms)
        .bind(&snapshot.timestamp)
        .bind(&snapshot.identity.hostname)
        .bind(snapshot.identity.runtime.kind.as_str())
        .bind(snapshot.cpu.usage_percent)
        .bind(to_i64(snapshot.cpu.cores, "cpu cores")?)
        .bind(snapshot.memory.used_percent)
        .bind(to_i64(snapshot.memory.used_bytes, "memory used bytes")?)
        .bind(to_i64(snapshot.memory.total_bytes, "memory total bytes")?)
        .bind(snapshot.swap.used_percent)
        .bind(to_i64(snapshot.swap.used_bytes, "swap used bytes")?)
        .bind(to_i64(snapshot.swap.total_bytes, "swap total bytes")?)
        .bind(snapshot.load.one)
        .bind(snapshot.load.five)
        .bind(snapshot.load.fifteen)
        .bind(load_percent(snapshot))
        .bind(
            snapshot
                .load
                .runnable
                .map(|value| to_i64(value, "runnable threads"))
                .transpose()?,
        )
        .bind(
            snapshot
                .load
                .total_threads
                .map(|value| to_i64(value, "total threads"))
                .transpose()?,
        )
        .bind(root_used_percent)
        .bind(identity_id)
        .bind(to_i64(snapshot.identity.uptime_seconds, "uptime seconds")?)
        .bind(to_i64(
            snapshot.memory.available_bytes,
            "memory available bytes",
        )?)
        .bind(to_i64(snapshot.swap.free_bytes, "swap free bytes")?)
        .bind(
            snapshot
                .load
                .last_pid
                .map(|value| to_i64(value, "last pid"))
                .transpose()?,
        )
        .bind(snapshot.filesystems_captured_at_ms)
        .execute(&mut *transaction)
        .await?;

        let mut next_fs_state = previous_fs_state.clone();
        let mut filesystem_rows_written = 0_i64;
        let filesystem_stamp_regressed = previous_fs_state
            .last_key_ms
            .is_some_and(|last_key_ms| fs_key_ms < last_key_ms);
        // A late snapshot must not rewrite the current presence state: an event
        // inserted behind the cached key cannot retroactively add its matching
        // disappearance at the already-processed successor key.
        if previous_fs_state
            .last_key_ms
            .is_none_or(|last_key_ms| fs_key_ms > last_key_ms)
        {
            let fs_settings = get_settings_on(&mut transaction).await?.filesystems;
            let mut current_mounts = HashMap::<String, i64>::new();
            let mut volume_representatives = HashMap::<i64, &FilesystemSnapshot>::new();

            for filesystem in &snapshot.filesystems {
                let volume_key = VolumeKey::from_snapshot(filesystem);
                let volume_id = if let Some(&cached) = next_fs_state.volume_ids.get(&volume_key) {
                    cached
                } else {
                    let interned = intern_volume(&mut transaction, &volume_key).await?;
                    next_fs_state.volume_ids.insert(volume_key, interned);
                    interned
                };

                let previous_volume = previous_fs_state
                    .present_mounts
                    .get(&filesystem.mount)
                    .copied();
                if previous_volume != Some(volume_id) {
                    upsert_mount_event(
                        &mut transaction,
                        fs_key_ms,
                        &filesystem.mount,
                        Some(volume_id),
                        true,
                    )
                    .await?;
                    upsert_fs_mount(&mut transaction, &filesystem.mount, volume_id, true).await?;
                }
                current_mounts.insert(filesystem.mount.clone(), volume_id);

                volume_representatives
                    .entry(volume_id)
                    .and_modify(|existing| {
                        let candidate_key = (filesystem.mount.len(), filesystem.mount.as_str());
                        let existing_key = (existing.mount.len(), existing.mount.as_str());
                        if candidate_key < existing_key {
                            *existing = filesystem;
                        }
                    })
                    .or_insert(filesystem);
            }

            let mut volume_ids_sorted = volume_representatives.keys().copied().collect::<Vec<_>>();
            volume_ids_sorted.sort_unstable();
            for volume_id in volume_ids_sorted {
                let representative = volume_representatives[&volume_id];
                let candidate = VolumeSampleState::from_snapshot(fs_key_ms, representative);
                if should_write_volume_sample(
                    previous_fs_state.last_volume_samples.get(&volume_id),
                    &candidate,
                    &fs_settings,
                ) {
                    upsert_volume_sample(&mut transaction, volume_id, fs_key_ms, representative)
                        .await?;
                    filesystem_rows_written = filesystem_rows_written.saturating_add(1);
                    next_fs_state
                        .last_volume_samples
                        .insert(volume_id, candidate);
                }
            }

            let mut disappeared = previous_fs_state
                .present_mounts
                .keys()
                .filter(|mount| !current_mounts.contains_key(*mount))
                .cloned()
                .collect::<Vec<_>>();
            disappeared.sort_unstable();
            for mount in disappeared {
                upsert_mount_event(&mut transaction, fs_key_ms, &mount, None, false).await?;
                mark_fs_mount_absent(&mut transaction, &mount).await?;
            }
            next_fs_state.last_key_ms = Some(fs_key_ms);
            next_fs_state.present_mounts = current_mounts;
        }
        let mut next_gpu_adapters = cached_gpu_adapters;
        if let Some(adapters) = next_gpu_adapters.as_mut() {
            for gpu in &snapshot.gpus {
                let cached = if let Some(cached) = adapters.get(&gpu.id).copied() {
                    if captured_at_ms.saturating_sub(cached.last_seen_written_ms) >= 60_000 {
                        sqlx::query(
                            "UPDATE gpu_adapters SET last_seen_ms = ? WHERE adapter_id = ?",
                        )
                        .bind(captured_at_ms)
                        .bind(cached.adapter_id)
                        .execute(&mut *transaction)
                        .await?;
                        let updated = CachedAdapter {
                            last_seen_written_ms: captured_at_ms,
                            ..cached
                        };
                        adapters.insert(gpu.id.clone(), updated);
                        updated
                    } else {
                        cached
                    }
                } else {
                    sqlx::query(
                        r#"
                        INSERT OR IGNORE INTO gpu_adapters (
                          stable_id, vendor, name, driver, first_seen_ms, last_seen_ms
                        ) VALUES (?, ?, ?, ?, ?, ?)
                        "#,
                    )
                    .bind(&gpu.id)
                    .bind(&gpu.vendor)
                    .bind(&gpu.name)
                    .bind(&gpu.driver)
                    .bind(captured_at_ms)
                    .bind(captured_at_ms)
                    .execute(&mut *transaction)
                    .await?;
                    let row = sqlx::query(
                        "SELECT adapter_id, last_seen_ms FROM gpu_adapters WHERE stable_id = ?",
                    )
                    .bind(&gpu.id)
                    .fetch_one(&mut *transaction)
                    .await?;
                    let cached = CachedAdapter {
                        adapter_id: row.try_get("adapter_id")?,
                        last_seen_written_ms: row.try_get("last_seen_ms")?,
                    };
                    adapters.insert(gpu.id.clone(), cached);
                    cached
                };

                sqlx::query(
                    r#"
                    INSERT INTO gpu_samples (
                      captured_at_ms, adapter_id, busy_percent, memory_used_bytes,
                      memory_total_bytes, temperature_c
                    ) VALUES (?, ?, ?, ?, ?, ?)
                    ON CONFLICT(captured_at_ms, adapter_id) DO UPDATE SET
                      busy_percent = excluded.busy_percent,
                      memory_used_bytes = excluded.memory_used_bytes,
                      memory_total_bytes = excluded.memory_total_bytes,
                      temperature_c = excluded.temperature_c
                    "#,
                )
                .bind(captured_at_ms)
                .bind(cached.adapter_id)
                .bind(gpu.busy_percent)
                .bind(
                    gpu.memory_used_bytes
                        .map(|value| to_i64(value, "GPU memory used bytes"))
                        .transpose()?,
                )
                .bind(
                    gpu.memory_total_bytes
                        .map(|value| to_i64(value, "GPU memory total bytes"))
                        .transpose()?,
                )
                .bind(gpu.temperature_c)
                .execute(&mut *transaction)
                .await?;
            }
        }
        let mut next_sensor_dim = cached_sensor_dim;
        if let Some(sensors) = next_sensor_dim.as_mut() {
            for reading in &snapshot.sensors {
                let cached = if let Some(cached) = sensors.get(&reading.stable_id).copied() {
                    if captured_at_ms.saturating_sub(cached.last_seen_written_ms) >= 60_000 {
                        sqlx::query(
                            r#"
                            UPDATE sensor_dim
                            SET label = ?, max_c = ?, crit_c = ?, last_seen_ms = ?
                            WHERE sensor_id = ?
                            "#,
                        )
                        .bind(&reading.label)
                        .bind(reading.max)
                        .bind(reading.crit)
                        .bind(captured_at_ms)
                        .bind(cached.sensor_id)
                        .execute(&mut *transaction)
                        .await?;
                        let updated = CachedSensor {
                            last_seen_written_ms: captured_at_ms,
                            ..cached
                        };
                        sensors.insert(reading.stable_id.clone(), updated);
                        updated
                    } else {
                        cached
                    }
                } else {
                    sqlx::query(
                        r#"
                        INSERT OR IGNORE INTO sensor_dim (
                          stable_id, chip, kind, label, max_c, crit_c,
                          first_seen_ms, last_seen_ms
                        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                        "#,
                    )
                    .bind(&reading.stable_id)
                    .bind(&reading.chip)
                    .bind(sensor_kind_storage(reading.kind))
                    .bind(&reading.label)
                    .bind(reading.max)
                    .bind(reading.crit)
                    .bind(captured_at_ms)
                    .bind(captured_at_ms)
                    .execute(&mut *transaction)
                    .await?;
                    let row = sqlx::query(
                        "SELECT sensor_id, last_seen_ms FROM sensor_dim WHERE stable_id = ?",
                    )
                    .bind(&reading.stable_id)
                    .fetch_one(&mut *transaction)
                    .await?;
                    let cached = CachedSensor {
                        sensor_id: row.try_get("sensor_id")?,
                        last_seen_written_ms: row.try_get("last_seen_ms")?,
                    };
                    sensors.insert(reading.stable_id.clone(), cached);
                    cached
                };

                sqlx::query(
                    r#"
                    INSERT INTO sensor_samples (captured_at_ms, sensor_id, value)
                    VALUES (?, ?, ?)
                    ON CONFLICT(captured_at_ms, sensor_id) DO UPDATE SET
                      value = excluded.value
                    "#,
                )
                .bind(captured_at_ms)
                .bind(cached.sensor_id)
                .bind(reading.value)
                .execute(&mut *transaction)
                .await?;
            }
        }
        if let Some(disk_io) = &snapshot.disk_io {
            sqlx::query(
                r#"
                INSERT INTO io_samples (
                  captured_at_ms, read_bytes_per_sec, write_bytes_per_sec, read_iops, write_iops
                ) VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(captured_at_ms) DO UPDATE SET
                  read_bytes_per_sec = excluded.read_bytes_per_sec,
                  write_bytes_per_sec = excluded.write_bytes_per_sec,
                  read_iops = excluded.read_iops,
                  write_iops = excluded.write_iops
                "#,
            )
            .bind(captured_at_ms)
            .bind(disk_io.read_bytes_per_sec)
            .bind(disk_io.write_bytes_per_sec)
            .bind(disk_io.read_iops)
            .bind(disk_io.write_iops)
            .execute(&mut *transaction)
            .await?;
        }
        if let Some(network_io) = &snapshot.network_io {
            sqlx::query(
                r#"
                INSERT INTO net_samples (
                  captured_at_ms, rx_bytes_per_sec, tx_bytes_per_sec, rx_packets_per_sec, tx_packets_per_sec
                ) VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(captured_at_ms) DO UPDATE SET
                  rx_bytes_per_sec = excluded.rx_bytes_per_sec,
                  tx_bytes_per_sec = excluded.tx_bytes_per_sec,
                  rx_packets_per_sec = excluded.rx_packets_per_sec,
                  tx_packets_per_sec = excluded.tx_packets_per_sec
                "#,
            )
            .bind(captured_at_ms)
            .bind(network_io.rx_bytes_per_sec)
            .bind(network_io.tx_bytes_per_sec)
            .bind(network_io.rx_packets_per_sec)
            .bind(network_io.tx_packets_per_sec)
            .execute(&mut *transaction)
            .await?;
        }

        // Commit the 1-minute rollup in the same transaction as metric_samples
        // so a crash can never leave raw history and L2 out of sync (B4).
        let minute_start_ms = bucket_start_ms(captured_at_ms);
        let minute_end_ms = minute_start_ms.saturating_add(Tier::L2.resolution_ms());
        let existing_bucket =
            read_tier_bucket_on(&mut transaction, Tier::L2, minute_start_ms).await?;
        let raw_count_now = sqlx::query_scalar::<_, i64>(
            r#"
            SELECT COUNT(*)
            FROM metric_samples
            WHERE captured_at_ms >= ? AND captured_at_ms < ?
            "#,
        )
        .bind(minute_start_ms)
        .bind(minute_end_ms)
        .fetch_one(&mut *transaction)
        .await?;

        let l2_changed = if let Some(existing_bucket) =
            existing_bucket.filter(|bucket| raw_is_partial(bucket.sample_count, raw_count_now))
        {
            if raw_row_existed {
                // Replay limit: after pruning, the first replay of a represented timestamp is
                // indistinguishable from a late write and adds one count; later replays must not
                // merge that already-counted raw row into the frozen/partial bucket again.
                false
            } else {
                let Some(bucket) = fold(minute_start_ms, &[existing_bucket, new_sample.clone()])
                else {
                    return Err(StoreError::Validation(
                        "an existing minute bucket and raw sample must have a positive sample count"
                            .to_string(),
                    ));
                };
                upsert_tier_bucket_on(&mut transaction, Tier::L2, &bucket).await?;
                true
            }
        } else {
            rebuild_rollup_bucket_on(&mut transaction, minute_start_ms).await?;
            true
        };

        history_state_set_on(
            &mut transaction,
            minute_summaries::LAST_COMMITTED_SAMPLE_MS,
            &captured_at_ms,
            captured_at_ms,
        )
        .await?;
        transaction.commit().await?;
        *self.current_identity.lock().map_err(|_| {
            StoreError::Validation("identity cache mutex is poisoned".to_string())
        })? = Some(CurrentIdentity {
            identity_id,
            strings: identity_strings,
        });
        *self.filesystem_state.lock().map_err(|_| {
            StoreError::Validation("filesystem cache mutex is poisoned".to_string())
        })? = next_fs_state;
        if let Some(adapters) = next_gpu_adapters {
            *self.gpu_adapters.lock().map_err(|_| {
                StoreError::Validation("GPU adapter cache mutex is poisoned".to_string())
            })? = adapters;
        }
        if let Some(sensors) = next_sensor_dim {
            *self.sensor_dim.lock().map_err(|_| {
                StoreError::Validation("sensor dimension cache mutex is poisoned".to_string())
            })? = sensors;
        }

        if filesystem_stamp_regressed && let Some(last_key_ms) = previous_fs_state.last_key_ms {
            let mut last_warning = self.filesystem_warning_last_ms.lock().map_err(|_| {
                StoreError::Validation("filesystem warning mutex is poisoned".to_string())
            })?;
            if last_warning.is_none_or(|last| captured_at_ms.saturating_sub(last) >= 60_000) {
                eprintln!(
                    "history writer warning: filesystem enumeration stamp {fs_key_ms} is older than the last processed stamp {last_key_ms}; the sample's filesystems were not stored (metric row kept)"
                );
                *last_warning = Some(captured_at_ms);
            }
        }

        let mut detail_rows = filesystem_rows_written;
        let mut process_error = None;
        if let Err(error) = self
            .write_process_fast_rows(captured_at_ms, &snapshot.processes)
            .await
        {
            process_error = Some(format!("fast process rows failed: {error}"));
        }
        match self
            .write_detail_rows_if_due(captured_at_ms, snapshot, detail_interval_ms)
            .await
        {
            Ok(rows) => detail_rows = detail_rows.saturating_add(rows),
            Err(error) => {
                process_error.get_or_insert_with(|| format!("minute process rows failed: {error}"));
            }
        }
        let tolerate_process_read_errors = process_error.is_some();
        if let Some(error) = process_error {
            let mut last_warning = self.process_warning_last_ms.lock().map_err(|_| {
                StoreError::Validation("process warning mutex is poisoned".to_string())
            })?;
            if last_warning.is_none_or(|last| captured_at_ms.saturating_sub(last) >= 60_000) {
                eprintln!("history writer warning: {error}");
                *last_warning = Some(captured_at_ms);
            }
        }
        if detail_rows > 0
            && let Err(error) = self
                .record_pending_detail_rows(detail_rows, captured_at_ms)
                .await
        {
            eprintln!("history writer warning: detail row accounting failed: {error}");
        }
        if l2_changed {
            maintenance::refold_ancestors_for_late_write(
                self,
                captured_at_ms,
                now_ms(),
                &settings.retention_ladder,
                &new_sample,
                !raw_row_existed,
            )
            .await?;
        }

        self.read_history_internal(
            HistoryQuery {
                since_ms: Some(captured_at_ms),
                until_ms: Some(captured_at_ms),
                limit: Some(1),
            },
            tolerate_process_read_errors,
            // A fresh insert comes from this collector. Avoid scanning
            // historical start events on the per-tick write path.
            None,
        )
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| {
            StoreError::Validation(format!(
                "freshly written metric_samples row {captured_at_ms} was not assembleable"
            ))
        })
    }

    pub async fn read_tier_buckets(
        &self,
        tier: Tier,
        since_ms: i64,
        until_ms: i64,
    ) -> Result<Vec<TierBucket>, StoreError> {
        if tier == Tier::L1 {
            let rows = sqlx::query(
                r#"
                SELECT captured_at_ms, cpu_usage_percent, memory_used_percent,
                       swap_used_percent, load_percent, root_used_percent
                FROM metric_samples
                WHERE captured_at_ms >= ? AND captured_at_ms < ?
                ORDER BY captured_at_ms
                "#,
            )
            .bind(since_ms)
            .bind(until_ms)
            .fetch_all(&self.read_pool)
            .await?;
            return rows
                .into_iter()
                .map(|row| {
                    Ok(raw_to_bucket(&RawSampleRow {
                        captured_at_ms: row.try_get("captured_at_ms")?,
                        cpu_usage_percent: row.try_get("cpu_usage_percent")?,
                        memory_used_percent: row.try_get("memory_used_percent")?,
                        swap_used_percent: row.try_get("swap_used_percent")?,
                        load_percent: row.try_get("load_percent")?,
                        root_used_percent: row.try_get("root_used_percent")?,
                    }))
                })
                .collect();
        }

        let sql = format!(
            r#"
            SELECT bucket_start_ms, first_captured_at_ms, newest_captured_at_ms, sample_count,
                   avg_cpu_usage_percent,
                   COALESCE(min_cpu_usage_percent, avg_cpu_usage_percent) AS min_cpu_usage_percent,
                   max_cpu_usage_percent,
                   avg_memory_used_percent,
                   COALESCE(min_memory_used_percent, avg_memory_used_percent) AS min_memory_used_percent,
                   max_memory_used_percent,
                   avg_swap_used_percent,
                   COALESCE(min_swap_used_percent, avg_swap_used_percent) AS min_swap_used_percent,
                   max_swap_used_percent,
                   avg_load_percent,
                   COALESCE(min_load_percent, avg_load_percent) AS min_load_percent,
                   max_load_percent,
                   avg_root_used_percent,
                   COALESCE(min_root_used_percent, avg_root_used_percent) AS min_root_used_percent,
                   COALESCE(max_root_used_percent, avg_root_used_percent) AS max_root_used_percent
            FROM {}
            WHERE bucket_start_ms >= ? AND bucket_start_ms < ?
            ORDER BY bucket_start_ms
            "#,
            tier.table()
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(since_ms)
            .bind(until_ms)
            .fetch_all(&self.read_pool)
            .await?;
        rows.into_iter().map(tier_bucket_from_row).collect()
    }

    pub async fn upsert_tier_bucket(
        &self,
        tier: Tier,
        bucket: &TierBucket,
    ) -> Result<(), StoreError> {
        let mut transaction = self.pool.begin().await?;
        upsert_tier_bucket_on(&mut transaction, tier, bucket).await?;
        transaction.commit().await?;
        Ok(())
    }

    pub(crate) async fn upsert_tier_bucket_and_watermark(
        &self,
        tier: Tier,
        bucket: &TierBucket,
        watermark_key: &str,
        watermark_value: i64,
        updated_at_ms: i64,
    ) -> Result<(), StoreError> {
        let mut transaction = self.pool.begin().await?;
        upsert_tier_bucket_on(&mut transaction, tier, bucket).await?;
        history_state_set_on(
            &mut transaction,
            watermark_key,
            &watermark_value,
            updated_at_ms,
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub(crate) async fn oldest_tier_bucket_start_at_or_after(
        &self,
        tier: Tier,
        since_ms: i64,
    ) -> Result<Option<i64>, StoreError> {
        let time_column = if tier == Tier::L1 {
            "captured_at_ms"
        } else {
            "bucket_start_ms"
        };
        let sql = format!(
            "SELECT MIN({time_column}) FROM {} WHERE {time_column} >= ?",
            tier.table()
        );
        Ok(sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(since_ms)
            .fetch_one(&self.pool)
            .await?)
    }

    async fn write_detail_rows_if_due(
        &self,
        captured_at_ms: i64,
        snapshot: &SystemSnapshot,
        interval_ms: i64,
    ) -> Result<i64, StoreError> {
        let last_detail_ms = self.history_state_get::<i64>("lastDetailMs").await?;
        if last_detail_ms.is_some_and(|last| {
            captured_at_ms != last && captured_at_ms.saturating_sub(last) < interval_ms
        }) {
            return Ok(0);
        }
        let detail_rows = to_i64(snapshot.processes.len(), "detail row count")?;
        let mut unparsable_started_at = None;

        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM process_samples WHERE captured_at_ms = ?")
            .bind(captured_at_ms)
            .execute(&mut *transaction)
            .await?;
        for (rank, process) in snapshot.processes.iter().enumerate() {
            // Keep the transaction-to-connection boundary explicit: command
            // interning must never acquire a second connection.
            #[allow(clippy::explicit_auto_deref)]
            let command_id = intern_command(&mut *transaction, &process.command).await?;
            let started_at_ms = started_at_ms_from_rfc3339(process.started_at.as_deref());
            if started_at_ms.is_none()
                && let Some(text) = process.started_at.as_deref()
            {
                unparsable_started_at.get_or_insert((process.pid, text.to_string()));
            }
            sqlx::query(
                r#"
                INSERT INTO process_samples (
                  captured_at_ms, rank, pid, command_id, cpu_percent, memory_percent,
                  rss_bytes, parent_pid, started_at_ms, gpu_percent,
                  swap_bytes, cpu_rank, memory_rank
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                "#,
            )
            .bind(captured_at_ms)
            .bind(to_i64(rank, "process rank")?)
            .bind(to_i64(process.pid, "process pid")?)
            .bind(command_id)
            .bind(process.cpu_percent)
            .bind(process.memory_percent)
            .bind(to_i64(process.rss_bytes, "process rss bytes")?)
            .bind(
                process
                    .parent_pid
                    .map(|value| to_i64(value, "process parent pid"))
                    .transpose()?,
            )
            .bind(started_at_ms)
            .bind(process.gpu_percent)
            .bind(
                process
                    .swap_bytes
                    .map(|value| to_i64(value, "process swap bytes"))
                    .transpose()?,
            )
            .bind(process.cpu_rank.map(i64::from))
            .bind(process.memory_rank.map(i64::from))
            .execute(&mut *transaction)
            .await?;
        }
        let value_json = serde_json::to_string(&captured_at_ms)?;
        sqlx::query(
            r#"
            INSERT INTO history_state (state_key, value_json, updated_at_ms)
            VALUES ('lastDetailMs', ?, ?)
            ON CONFLICT(state_key) DO UPDATE SET
              value_json = excluded.value_json, updated_at_ms = excluded.updated_at_ms
            "#,
        )
        .bind(value_json)
        .bind(captured_at_ms)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        if let Some((pid, text)) = unparsable_started_at {
            self.warn_unparsable_started_at(captured_at_ms, pid, &text)?;
        }
        Ok(detail_rows)
    }

    async fn record_pending_detail_rows(
        &self,
        detail_rows: i64,
        captured_at_ms: i64,
    ) -> Result<(), StoreError> {
        let previous = self
            .history_state_get::<i64>("pendingDetailRows")
            .await?
            .unwrap_or(0);
        self.history_state_set(
            "pendingDetailRows",
            &previous.saturating_add(detail_rows),
            captured_at_ms,
        )
        .await
    }

    async fn write_process_fast_rows(
        &self,
        captured_at_ms: i64,
        processes: &[tinytop_types::ProcessSnapshot],
    ) -> Result<i64, StoreError> {
        let mut unparsable_started_at = None;
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM process_samples_fast WHERE captured_at_ms = ?")
            .bind(captured_at_ms)
            .execute(&mut *transaction)
            .await?;
        for (rank, process) in processes.iter().enumerate() {
            // Keep the transaction-to-connection boundary explicit: command
            // interning must never acquire a second connection.
            #[allow(clippy::explicit_auto_deref)]
            let command_id = intern_command(&mut *transaction, &process.command).await?;
            let started_at_ms = started_at_ms_from_rfc3339(process.started_at.as_deref());
            if started_at_ms.is_none()
                && let Some(text) = process.started_at.as_deref()
            {
                unparsable_started_at.get_or_insert((process.pid, text.to_string()));
            }
            sqlx::query(
                r#"
                INSERT INTO process_samples_fast (
                  captured_at_ms, rank, pid, command_id, cpu_percent, memory_percent,
                  rss_bytes, parent_pid, started_at_ms, gpu_percent,
                  swap_bytes, cpu_rank, memory_rank
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                "#,
            )
            .bind(captured_at_ms)
            .bind(to_i64(rank, "process rank")?)
            .bind(to_i64(process.pid, "process pid")?)
            .bind(command_id)
            .bind(process.cpu_percent)
            .bind(process.memory_percent)
            .bind(to_i64(process.rss_bytes, "process rss bytes")?)
            .bind(
                process
                    .parent_pid
                    .map(|value| to_i64(value, "process parent pid"))
                    .transpose()?,
            )
            .bind(started_at_ms)
            .bind(process.gpu_percent)
            .bind(
                process
                    .swap_bytes
                    .map(|value| to_i64(value, "process swap bytes"))
                    .transpose()?,
            )
            .bind(process.cpu_rank.map(i64::from))
            .bind(process.memory_rank.map(i64::from))
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        if let Some((pid, text)) = unparsable_started_at {
            self.warn_unparsable_started_at(captured_at_ms, pid, &text)?;
        }
        to_i64(processes.len(), "fast process row count")
    }

    fn warn_unparsable_started_at(
        &self,
        captured_at_ms: i64,
        pid: u32,
        text: &str,
    ) -> Result<(), StoreError> {
        let mut last_warning = self.started_at_warning_last_ms.lock().map_err(|_| {
            StoreError::Validation("startedAt warning mutex is poisoned".to_string())
        })?;
        if last_warning.is_none_or(|last| captured_at_ms.saturating_sub(last) >= 60_000) {
            eprintln!(
                "history writer warning: process {pid} startedAt {text:?} is not RFC 3339; stored as NULL"
            );
            *last_warning = Some(captured_at_ms);
        }
        Ok(())
    }

    // Use the earliest recorded fixed start, including events outside the
    // requested window. A missing boundary is unknown, never a calendar guess.
    async fn process_cpu_fix_ms(&self) -> Result<Option<i64>, StoreError> {
        Ok(sqlx::query_scalar(
            r#"SELECT MIN(occurred_at_ms) FROM app_events
               WHERE marker_type = 'daemonStart'
                 AND CASE WHEN json_valid(details_json)
                          THEN json_extract(details_json, '$.version') END = '0.15.1'"#,
        )
        .fetch_one(&self.read_pool)
        .await?)
    }

    pub async fn read_history(
        &self,
        query: HistoryQuery,
    ) -> Result<Vec<HistorySample>, StoreError> {
        self.read_history_internal(query, false, self.process_cpu_fix_ms().await?)
            .await
    }

    async fn read_history_internal(
        &self,
        query: HistoryQuery,
        tolerate_process_read_errors: bool,
        cpu_fix_ms: Option<i64>,
    ) -> Result<Vec<HistorySample>, StoreError> {
        let limit = query.limit.unwrap_or(120).clamp(1, 10_000);
        let rows = sqlx::query(
            r#"
            SELECT sample_id, captured_at_ms, snapshot_timestamp, identity_id,
                   cpu_usage_percent, cpu_cores,
                   memory_used_percent, memory_used_bytes, memory_total_bytes,
                   memory_available_bytes, swap_used_percent, swap_used_bytes,
                   swap_total_bytes, swap_free_bytes, load_one, load_five,
                   load_fifteen, runnable_threads, total_threads, last_pid,
                   uptime_seconds, filesystems_captured_at_ms
            FROM metric_samples
            WHERE identity_id IS NOT NULL
              AND (?1 IS NULL OR captured_at_ms >= ?1)
              AND (?2 IS NULL OR captured_at_ms <= ?2)
            ORDER BY captured_at_ms DESC
            LIMIT ?3
            "#,
        )
        .bind(query.since_ms)
        .bind(query.until_ms)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;

        self.assemble_history_snapshots(rows, tolerate_process_read_errors, cpu_fix_ms)
            .await
    }

    async fn assemble_history_snapshots(
        &self,
        mut rows: Vec<sqlx::sqlite::SqliteRow>,
        tolerate_process_read_errors: bool,
        cpu_fix_ms: Option<i64>,
    ) -> Result<Vec<HistorySample>, StoreError> {
        rows.reverse();
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let mut identities = HashMap::<i64, IdentityStrings>::new();
        for row in sqlx::query(
            r#"
            SELECT identity_id, hostname, platform, arch, distro, kernel,
                   runtime_kind, runtime_confidence, runtime_reason
            FROM host_identity
            "#,
        )
        .fetch_all(&self.read_pool)
        .await?
        {
            identities.insert(
                row.try_get("identity_id")?,
                IdentityStrings {
                    hostname: row.try_get("hostname")?,
                    platform: row.try_get("platform")?,
                    arch: row.try_get("arch")?,
                    distro: row.try_get("distro")?,
                    kernel: row.try_get("kernel")?,
                    runtime_kind: row.try_get("runtime_kind")?,
                    runtime_confidence: row.try_get("runtime_confidence")?,
                    runtime_reason: row.try_get("runtime_reason")?,
                },
            );
        }

        let first_ms: i64 = rows
            .first()
            .expect("non-empty rows were checked above")
            .try_get("captured_at_ms")?;
        let last_ms: i64 = rows
            .last()
            .expect("non-empty rows were checked above")
            .try_get("captured_at_ms")?;
        let detail_interval_ms = self
            .get_settings()
            .await?
            .retention_ladder
            .detail_interval_sec
            .saturating_mul(1_000);
        let fallback_ms = detail_interval_ms.saturating_mul(2);
        let mut fast_captures = HashMap::<i64, Vec<StoredProcessSnapshot>>::new();
        let fast_rows = sqlx::query(
            r#"
            SELECT p.captured_at_ms, p.rank, p.pid, c.command, p.cpu_percent,
                   p.memory_percent, p.rss_bytes, p.parent_pid, p.started_at_ms,
                   p.gpu_percent, p.swap_bytes, p.cpu_rank, p.memory_rank
            FROM process_samples_fast p
            JOIN process_commands c ON c.command_id = p.command_id
            WHERE p.captured_at_ms >= ? AND p.captured_at_ms <= ?
            ORDER BY p.captured_at_ms, p.rank
            "#,
        )
        .bind(first_ms)
        .bind(last_ms)
        .fetch_all(&self.read_pool)
        .await;
        let fast_rows = match fast_rows {
            Ok(rows) => rows,
            Err(_) if tolerate_process_read_errors => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        for row in fast_rows {
            fast_captures
                .entry(row.try_get("captured_at_ms")?)
                .or_default()
                .push(stored_process_snapshot_from_row(&row)?);
        }
        let fast_processes = fast_captures
            .into_iter()
            .map(|(captured_at_ms, capture)| {
                Ok((captured_at_ms, history_process_snapshots(capture)?))
            })
            .collect::<Result<HashMap<i64, Vec<ProcessSnapshot>>, StoreError>>()?;
        let mut minute_captures = BTreeMap::<i64, Vec<StoredProcessSnapshot>>::new();
        let minute_rows = sqlx::query(
            r#"
            SELECT p.captured_at_ms, p.rank, p.pid, c.command, p.cpu_percent,
                   p.memory_percent, p.rss_bytes, p.parent_pid, p.started_at_ms,
                   p.gpu_percent, p.swap_bytes, p.cpu_rank, p.memory_rank
            FROM process_samples p
            JOIN process_commands c ON c.command_id = p.command_id
            WHERE p.captured_at_ms >= ? AND p.captured_at_ms <= ?
            ORDER BY p.captured_at_ms, p.rank
            "#,
        )
        .bind(first_ms.saturating_sub(fallback_ms))
        .bind(last_ms)
        .fetch_all(&self.read_pool)
        .await;
        let minute_rows = match minute_rows {
            Ok(rows) => rows,
            Err(_) if tolerate_process_read_errors => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        for row in minute_rows {
            minute_captures
                .entry(row.try_get("captured_at_ms")?)
                .or_default()
                .push(stored_process_snapshot_from_row(&row)?);
        }
        let minute_processes = minute_captures
            .into_iter()
            .map(|(captured_at_ms, capture)| {
                Ok((captured_at_ms, history_process_snapshots(capture)?))
            })
            .collect::<Result<BTreeMap<i64, Vec<ProcessSnapshot>>, StoreError>>()?;

        let mut gpus_by_capture = HashMap::<i64, Vec<GpuSnapshot>>::new();
        for row in sqlx::query(
            r#"
            SELECT s.captured_at_ms, a.stable_id, a.vendor, a.name, a.driver,
                   s.busy_percent, s.memory_used_bytes, s.memory_total_bytes,
                   s.temperature_c
            FROM gpu_samples s
            JOIN gpu_adapters a ON a.adapter_id = s.adapter_id
            WHERE s.captured_at_ms BETWEEN ? AND ?
            ORDER BY s.captured_at_ms, a.stable_id
            "#,
        )
        .bind(first_ms)
        .bind(last_ms)
        .fetch_all(&self.read_pool)
        .await?
        {
            gpus_by_capture
                .entry(row.try_get("captured_at_ms")?)
                .or_default()
                .push(GpuSnapshot {
                    id: row.try_get("stable_id")?,
                    vendor: row.try_get("vendor")?,
                    name: row.try_get("name")?,
                    driver: row.try_get("driver")?,
                    busy_percent: row.try_get("busy_percent")?,
                    memory_used_bytes: optional_u64(&row, "memory_used_bytes")?,
                    memory_total_bytes: optional_u64(&row, "memory_total_bytes")?,
                    temperature_c: row.try_get("temperature_c")?,
                });
        }

        let mut io_by_capture = HashMap::<i64, DiskIoSnapshot>::new();
        let mut net_by_capture = HashMap::<i64, NetworkIoSnapshot>::new();
        let optional_tables = self.optional_history_tables().await?;
        if optional_tables.io_samples {
            for row in sqlx::query(
                r#"
                SELECT captured_at_ms, read_bytes_per_sec, write_bytes_per_sec, read_iops, write_iops
                FROM io_samples
                WHERE captured_at_ms >= ? AND captured_at_ms <= ?
                "#,
            )
            .bind(first_ms)
            .bind(last_ms)
            .fetch_all(&self.read_pool)
            .await?
            {
                io_by_capture.insert(
                    row.try_get("captured_at_ms")?,
                    DiskIoSnapshot {
                        read_bytes_per_sec: row.try_get("read_bytes_per_sec")?,
                        write_bytes_per_sec: row.try_get("write_bytes_per_sec")?,
                        read_iops: row.try_get("read_iops")?,
                        write_iops: row.try_get("write_iops")?,
                    },
                );
            }
        }
        if optional_tables.net_samples {
            for row in sqlx::query(
                r#"
                SELECT captured_at_ms, rx_bytes_per_sec, tx_bytes_per_sec, rx_packets_per_sec, tx_packets_per_sec
                FROM net_samples
                WHERE captured_at_ms >= ? AND captured_at_ms <= ?
                "#,
            )
            .bind(first_ms)
            .bind(last_ms)
            .fetch_all(&self.read_pool)
            .await?
            {
                net_by_capture.insert(
                    row.try_get("captured_at_ms")?,
                    NetworkIoSnapshot {
                        rx_bytes_per_sec: row.try_get("rx_bytes_per_sec")?,
                        tx_bytes_per_sec: row.try_get("tx_bytes_per_sec")?,
                        rx_packets_per_sec: row.try_get("rx_packets_per_sec")?,
                        tx_packets_per_sec: row.try_get("tx_packets_per_sec")?,
                    },
                );
            }
        }

        let mut sensors_by_capture = HashMap::<i64, Vec<SensorReading>>::new();
        if optional_tables.sensor_dim && optional_tables.sensor_samples {
            self.warn_about_unknown_sensor_kinds().await?;
            for row in sqlx::query(AssertSqlSafe(format!(
                r#"
                SELECT s.captured_at_ms, d.stable_id, d.chip, d.kind, d.label,
                       s.value, d.max_c, d.crit_c
                FROM sensor_samples s
                JOIN sensor_dim d ON d.sensor_id = s.sensor_id
                WHERE s.captured_at_ms >= ? AND s.captured_at_ms <= ?
                  AND d.kind IN ({})
                ORDER BY s.captured_at_ms, d.sensor_id
                "#,
                known_sensor_kinds_sql()
            )))
            .bind(first_ms)
            .bind(last_ms)
            .fetch_all(&self.read_pool)
            .await?
            {
                let sample = history_sensor_from_row(&row)?;
                sensors_by_capture
                    .entry(sample.captured_at_ms)
                    .or_default()
                    .push(sample.reading);
            }
        }

        let mut filesystems_by_key = HashMap::<i64, Vec<FilesystemSnapshot>>::new();
        let mut keys = rows
            .iter()
            .map(|row| {
                let captured_at_ms = row.try_get::<i64, _>("captured_at_ms")?;
                Ok::<i64, StoreError>(
                    row.try_get::<Option<i64>, _>("filesystems_captured_at_ms")?
                        .unwrap_or(captured_at_ms),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        keys.sort_unstable();
        keys.dedup();
        let first_key = *keys.first().expect("history rows produce at least one key");
        let last_key = *keys.last().expect("history rows produce at least one key");
        let volume_rows = sqlx::query(
            r#"
            WITH floor AS (
              SELECT s.captured_at_ms, s.volume_id, v.filesystem, v.fs_type,
                     v.size_bytes, s.used_bytes, s.available_bytes, s.used_percent,
                     s.inode_used_percent, s.inode_used, s.inode_total
              FROM fs_volume_samples s
              JOIN fs_volumes v ON v.volume_id = s.volume_id
              WHERE s.captured_at_ms = (
                SELECT MAX(older.captured_at_ms)
                FROM fs_volume_samples older
                WHERE older.volume_id = s.volume_id AND older.captured_at_ms <= ?1
              )
            ), window_rows AS (
              SELECT s.captured_at_ms, s.volume_id, v.filesystem, v.fs_type,
                     v.size_bytes, s.used_bytes, s.available_bytes, s.used_percent,
                     s.inode_used_percent, s.inode_used, s.inode_total
              FROM fs_volume_samples s
              JOIN fs_volumes v ON v.volume_id = s.volume_id
              WHERE s.captured_at_ms > ?1 AND s.captured_at_ms <= ?2
            )
            SELECT * FROM floor
            UNION ALL
            SELECT * FROM window_rows
            ORDER BY captured_at_ms, volume_id
            "#,
        )
        .bind(first_key)
        .bind(last_key)
        .fetch_all(&self.read_pool)
        .await?;
        let filesystem_events = sqlx::query(
            r#"
            WITH floor AS (
              SELECT e.captured_at_ms, e.mount, e.volume_id, e.present
              FROM fs_mount_events e
              WHERE e.captured_at_ms = (
                SELECT MAX(older.captured_at_ms)
                FROM fs_mount_events older
                WHERE older.mount = e.mount AND older.captured_at_ms <= ?1
              )
            ), window_events AS (
              SELECT captured_at_ms, mount, volume_id, present
              FROM fs_mount_events
              WHERE captured_at_ms > ?1 AND captured_at_ms <= ?2
            )
            SELECT * FROM floor
            UNION ALL
            SELECT * FROM window_events
            ORDER BY captured_at_ms, mount
            "#,
        )
        .bind(first_key)
        .bind(last_key)
        .fetch_all(&self.read_pool)
        .await?;
        let mut row_index = 0_usize;
        let mut event_index = 0_usize;
        let mut volume_values = HashMap::<i64, FilesystemSnapshot>::new();
        let mut present_mounts = HashMap::<String, i64>::new();
        for key in keys {
            while row_index < volume_rows.len()
                && volume_rows[row_index].try_get::<i64, _>("captured_at_ms")? <= key
            {
                let (volume_id, volume_snapshot) =
                    volume_snapshot_from_row(&volume_rows[row_index])?;
                volume_values.insert(volume_id, volume_snapshot);
                row_index = row_index.saturating_add(1);
            }
            while event_index < filesystem_events.len()
                && filesystem_events[event_index].try_get::<i64, _>("captured_at_ms")? <= key
            {
                let mount: String = filesystem_events[event_index].try_get("mount")?;
                match filesystem_events[event_index].try_get::<i64, _>("present")? {
                    0 => {
                        present_mounts.remove(&mount);
                    }
                    1 => {
                        let volume_id = filesystem_events[event_index]
                            .try_get::<Option<i64>, _>("volume_id")?
                            .ok_or_else(|| {
                                StoreError::Validation(format!(
                                    "fs_mount_events row for {mount} has present = 1 without volume_id"
                                ))
                            })?;
                        present_mounts.insert(mount, volume_id);
                    }
                    present => {
                        return Err(StoreError::Validation(format!(
                            "fs_mount_events row for {mount} has invalid present value {present}"
                        )));
                    }
                }
                event_index = event_index.saturating_add(1);
            }
            let mut assembled = present_mounts
                .iter()
                .filter_map(|(mount, volume_id)| {
                    volume_values.get(volume_id).cloned().map(|mut fs| {
                        fs.mount = mount.clone();
                        fs
                    })
                })
                .collect::<Vec<_>>();
            assembled.sort_unstable_by(|left, right| left.mount.cmp(&right.mount));
            filesystems_by_key.insert(key, assembled);
        }

        rows.into_iter()
            .map(|row| {
                let sample_id: i64 = row.try_get("sample_id")?;
                let captured_at_ms: i64 = row.try_get("captured_at_ms")?;
                let identity_id: i64 =
                    row.try_get::<Option<i64>, _>("identity_id")?
                        .ok_or_else(|| {
                            StoreError::Validation(format!(
                                "metric_samples row {sample_id} has no identity_id"
                            ))
                        })?;
                let identity = identities.get(&identity_id).ok_or_else(|| {
                    StoreError::Validation(format!(
                        "metric_samples row {sample_id} references missing identity {identity_id}"
                    ))
                })?;
                let uptime_seconds = required_u64(&row, "uptime_seconds", sample_id)?;
                let fs_stamp: Option<i64> = row.try_get("filesystems_captured_at_ms")?;
                let fs_key = fs_stamp.unwrap_or(captured_at_ms);
                let (process_at, processes) = fast_processes
                    .get(&captured_at_ms)
                    .map(|processes| (captured_at_ms, processes.clone()))
                    .or_else(|| {
                        minute_processes
                            .range(..=captured_at_ms)
                            .next_back()
                            .filter(|(at, _)| captured_at_ms.saturating_sub(**at) <= fallback_ms)
                            .map(|(at, processes)| (*at, processes.clone()))
                    })
                    .unwrap_or_default();
                let runtime_kind: RuntimeKind =
                    serde_json::from_value(JsonValue::String(identity.runtime_kind.clone()))?;
                let runtime_confidence: RuntimeConfidence =
                    serde_json::from_value(JsonValue::String(identity.runtime_confidence.clone()))?;
                Ok(HistorySample {
                    process_cpu_unreliable: !processes.is_empty()
                        && cpu_fix_ms.is_some_and(|fix| process_at < fix),
                    captured_at_ms,
                    snapshot: SystemSnapshot {
                        timestamp: row.try_get("snapshot_timestamp")?,
                        filesystems_captured_at_ms: fs_stamp,
                        identity: IdentitySnapshot {
                            hostname: identity.hostname.clone(),
                            platform: identity.platform.clone(),
                            arch: identity.arch.clone(),
                            distro: identity.distro.clone(),
                            kernel: identity.kernel.clone(),
                            runtime: RuntimeDetection {
                                kind: runtime_kind,
                                confidence: runtime_confidence,
                                reason: identity.runtime_reason.clone(),
                            },
                            uptime_seconds,
                        },
                        cpu: CpuSnapshot {
                            usage_percent: row.try_get("cpu_usage_percent")?,
                            cores: usize::try_from(row.try_get::<i64, _>("cpu_cores")?).map_err(
                                |_| {
                                    StoreError::Validation(format!(
                                        "metric_samples row {sample_id} has invalid cpu_cores"
                                    ))
                                },
                            )?,
                            times: None,
                        },
                        memory: MemorySnapshot {
                            total_bytes: from_i64(
                                row.try_get("memory_total_bytes")?,
                                "memory total bytes",
                            )?,
                            available_bytes: required_u64(
                                &row,
                                "memory_available_bytes",
                                sample_id,
                            )?,
                            used_bytes: from_i64(
                                row.try_get("memory_used_bytes")?,
                                "memory used bytes",
                            )?,
                            used_percent: row.try_get("memory_used_percent")?,
                        },
                        swap: SwapSnapshot {
                            total_bytes: from_i64(
                                row.try_get("swap_total_bytes")?,
                                "swap total bytes",
                            )?,
                            free_bytes: required_u64(&row, "swap_free_bytes", sample_id)?,
                            used_bytes: from_i64(
                                row.try_get("swap_used_bytes")?,
                                "swap used bytes",
                            )?,
                            used_percent: row.try_get("swap_used_percent")?,
                        },
                        load: LoadSnapshot {
                            one: row.try_get("load_one")?,
                            five: row.try_get("load_five")?,
                            fifteen: row.try_get("load_fifteen")?,
                            runnable: optional_u64(&row, "runnable_threads")?,
                            total_threads: optional_u64(&row, "total_threads")?,
                            last_pid: optional_u64(&row, "last_pid")?,
                        },
                        pressure: PressureGroup {
                            cpu: PressureSnapshot::default(),
                            memory: PressureSnapshot::default(),
                            io: PressureSnapshot::default(),
                        },
                        filesystems: filesystems_by_key.get(&fs_key).cloned().unwrap_or_default(),
                        processes,
                        gpus: gpus_by_capture
                            .get(&captured_at_ms)
                            .cloned()
                            .unwrap_or_default(),
                        sensors: sensors_by_capture
                            .get(&captured_at_ms)
                            .cloned()
                            .unwrap_or_default(),
                        disk_io: io_by_capture.get(&captured_at_ms).cloned(),
                        network_io: net_by_capture.get(&captured_at_ms).cloned(),
                    },
                })
            })
            .collect()
    }

    pub async fn read_history_points(
        &self,
        query: HistoryPointsQuery,
    ) -> Result<Vec<HistoryPoint>, StoreError> {
        let settings = if matches!(
            query.source,
            HistoryPointMode::Auto | HistoryPointMode::Archive
        ) {
            Some(self.get_settings().await?)
        } else {
            None
        };
        let source = match query.source {
            HistoryPointMode::Auto => {
                let settings = settings
                    .as_ref()
                    .expect("auto history point reads fetch settings above");
                resolve_history_point_source_with_poll(
                    &settings.retention_ladder,
                    settings.poll_interval_ms,
                    now_ms(),
                    query,
                )
            }
            source => source,
        };
        match source {
            HistoryPointMode::Raw => self.read_tier_history_points(Tier::L1, query).await,
            HistoryPointMode::Rollup => self.read_tier_history_points(Tier::L2, query).await,
            HistoryPointMode::Rollup5m => self.read_tier_history_points(Tier::L3, query).await,
            HistoryPointMode::Rollup1h => self.read_tier_history_points(Tier::L4, query).await,
            HistoryPointMode::Archive => {
                let settings = settings
                    .as_ref()
                    .expect("archive history point reads fetch settings above");
                if !settings.retention_ladder.archive.queryable {
                    return Ok(Vec::new());
                }
                let paths = archive::archive_paths(
                    self.database_path(),
                    &settings.retention_ladder.archive,
                );
                let buckets = archive::read_archive_points(
                    &paths,
                    query.since_ms.unwrap_or(i64::MIN),
                    query.until_ms.unwrap_or(i64::MAX),
                    effective_points_limit(&query),
                )
                .await?;
                Ok(buckets
                    .into_iter()
                    .map(|bucket| history_point_from_bucket(bucket, HistoryPointSource::Archive))
                    .collect())
            }
            HistoryPointMode::Auto => unreachable!("history point source is resolved above"),
        }
    }

    pub async fn read_history_filesystems(
        &self,
        query: HistoryQuery,
        mount: Option<&str>,
    ) -> Result<Vec<HistoryFilesystemSample>, StoreError> {
        let limit = query.limit.unwrap_or(120).clamp(1, 10_000);
        let rows = sqlx::query(
            r#"
            WITH mount_volumes AS (
              SELECT DISTINCT mount, volume_id
              FROM fs_mount_events
              WHERE volume_id IS NOT NULL
                AND (?3 IS NULL OR mount = ?3)
            )
            SELECT s.captured_at_ms, mv.mount, v.filesystem, v.fs_type, v.size_bytes,
                   s.used_bytes, s.available_bytes, s.used_percent,
                   s.inode_used_percent, s.inode_used, s.inode_total
            FROM fs_volume_samples s
            JOIN fs_volumes v ON v.volume_id = s.volume_id
            JOIN mount_volumes mv ON mv.volume_id = s.volume_id
            WHERE (?1 IS NULL OR s.captured_at_ms >= ?1)
              AND (?2 IS NULL OR s.captured_at_ms <= ?2)
              AND EXISTS (
                SELECT 1
                FROM fs_mount_events e
                WHERE e.mount = mv.mount
                  AND e.captured_at_ms = (
                    SELECT MAX(prev.captured_at_ms)
                    FROM fs_mount_events prev
                    WHERE prev.mount = mv.mount
                      AND prev.captured_at_ms <= s.captured_at_ms
                  )
                  AND e.present = 1
                  AND e.volume_id = s.volume_id
              )
            ORDER BY s.captured_at_ms DESC, mv.mount DESC
            LIMIT ?4
            "#,
        )
        .bind(query.since_ms)
        .bind(query.until_ms)
        .bind(mount)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;
        let mut samples = rows
            .into_iter()
            .map(|row| {
                Ok(HistoryFilesystemSample {
                    captured_at_ms: row.try_get("captured_at_ms")?,
                    mount: row.try_get("mount")?,
                    filesystem: row.try_get("filesystem")?,
                    fs_type: row.try_get("fs_type")?,
                    size_bytes: row.try_get("size_bytes")?,
                    used_bytes: row.try_get("used_bytes")?,
                    available_bytes: row.try_get("available_bytes")?,
                    used_percent: row.try_get("used_percent")?,
                    inode_used_percent: row.try_get("inode_used_percent")?,
                    inode_used: row.try_get("inode_used")?,
                    inode_total: row.try_get("inode_total")?,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        samples.reverse();
        Ok(samples)
    }

    pub async fn read_history_gpus(
        &self,
        query: HistoryQuery,
        adapter: Option<&str>,
    ) -> Result<Vec<HistoryGpuSample>, StoreError> {
        let limit = query.limit.unwrap_or(120).clamp(1, 10_000);
        let rows = sqlx::query(
            r#"
            SELECT s.captured_at_ms, a.stable_id, a.vendor, a.name, a.driver,
                   s.busy_percent, s.memory_used_bytes, s.memory_total_bytes,
                   s.temperature_c
            FROM gpu_samples s
            JOIN gpu_adapters a ON a.adapter_id = s.adapter_id
            WHERE (?1 IS NULL OR s.captured_at_ms >= ?1)
              AND (?2 IS NULL OR s.captured_at_ms <= ?2)
              AND (?3 IS NULL OR a.stable_id = ?3)
            ORDER BY s.captured_at_ms DESC, a.stable_id DESC
            LIMIT ?4
            "#,
        )
        .bind(query.since_ms)
        .bind(query.until_ms)
        .bind(adapter)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;
        let mut samples = rows
            .into_iter()
            .map(|row| {
                Ok(HistoryGpuSample {
                    captured_at_ms: row.try_get("captured_at_ms")?,
                    id: row.try_get("stable_id")?,
                    vendor: row.try_get("vendor")?,
                    name: row.try_get("name")?,
                    driver: row.try_get("driver")?,
                    busy_percent: row.try_get("busy_percent")?,
                    memory_used_bytes: row.try_get("memory_used_bytes")?,
                    memory_total_bytes: row.try_get("memory_total_bytes")?,
                    temperature_c: row.try_get("temperature_c")?,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        samples.reverse();
        Ok(samples)
    }

    /// How many stored sensors are of a kind that this version does not know.
    /// Needs the `sensor_dim` table.
    async fn unknown_kind_sensor_count(&self) -> Result<i64, StoreError> {
        Ok(sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM sensor_dim WHERE kind NOT IN ({})",
            known_sensor_kinds_sql()
        )))
        .fetch_one(&self.read_pool)
        .await?)
    }

    /// Looks once per process: only another version can have written such a row.
    async fn warn_about_unknown_sensor_kinds(&self) -> Result<(), StoreError> {
        if self.sensor_kinds_checked.swap(true, Ordering::Relaxed) {
            return Ok(());
        }
        let count = self.unknown_kind_sensor_count().await?;
        if count > 0 {
            eprintln!(
                "history info: leaving out {count} stored sensor(s) of a kind that this version does not know; a newer TinyTop probably wrote them"
            );
        }
        Ok(())
    }

    /// Stored sensor readings, oldest first, optionally for one `stable_id`.
    /// `limit` counts readings, and the newest ones are kept.
    pub async fn read_history_sensors(
        &self,
        query: HistoryQuery,
        sensor: Option<&str>,
    ) -> Result<Vec<HistorySensorSample>, StoreError> {
        let tables = self.optional_history_tables().await?;
        if !(tables.sensor_dim && tables.sensor_samples) {
            return Ok(Vec::new());
        }
        self.warn_about_unknown_sensor_kinds().await?;
        let limit = query.limit.unwrap_or(120).clamp(1, 10_000);
        let rows = sqlx::query(AssertSqlSafe(format!(
            r#"
            SELECT s.captured_at_ms, d.stable_id, d.chip, d.kind, d.label,
                   s.value, d.max_c, d.crit_c
            FROM sensor_samples s
            JOIN sensor_dim d ON d.sensor_id = s.sensor_id
            WHERE (?1 IS NULL OR s.captured_at_ms >= ?1)
              AND (?2 IS NULL OR s.captured_at_ms <= ?2)
              AND (?3 IS NULL OR d.stable_id = ?3)
              AND d.kind IN ({})
            ORDER BY s.captured_at_ms DESC, d.stable_id DESC
            LIMIT ?4
            "#,
            known_sensor_kinds_sql()
        )))
        .bind(query.since_ms)
        .bind(query.until_ms)
        .bind(sensor)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;
        let mut samples = rows
            .iter()
            .map(history_sensor_from_row)
            .collect::<Result<Vec<_>, StoreError>>()?;
        samples.reverse();
        Ok(samples)
    }

    /// Reads per-tick rows only when the requested lower bound is wholly inside
    /// the configured fast-retention window; older and open-ended requests use
    /// the once-a-minute process tier.
    pub async fn read_history_processes(
        &self,
        query: HistoryQuery,
    ) -> Result<HistoryProcessesRead, StoreError> {
        const PROCESS_FAST_TABLE: &str = "process_samples_fast";
        const PROCESS_MINUTE_TABLE: &str = "process_samples";

        let process_fast_keep_ms = self
            .get_settings()
            .await?
            .retention_ladder
            .process_fast_keep_hours
            .saturating_mul(3_600_000);
        let fast_floor_ms = now_ms().saturating_sub(process_fast_keep_ms);
        let source = if query
            .since_ms
            .is_some_and(|since_ms| since_ms >= fast_floor_ms)
        {
            ProcessHistorySource::Fast
        } else {
            ProcessHistorySource::Minute
        };
        let table = match source {
            ProcessHistorySource::Fast => PROCESS_FAST_TABLE,
            ProcessHistorySource::Minute => PROCESS_MINUTE_TABLE,
        };
        let limit = query.limit.unwrap_or(120).clamp(1, 10_000);
        let sql = format!(
            r#"
            WITH capture_times AS (
              SELECT DISTINCT captured_at_ms
              FROM {table}
              WHERE (?1 IS NULL OR captured_at_ms >= ?1)
                AND (?2 IS NULL OR captured_at_ms <= ?2)
              ORDER BY captured_at_ms DESC
              LIMIT ?3
            )
            SELECT p.captured_at_ms, p.rank, p.pid, c.command AS command, p.cpu_percent,
                   p.memory_percent, p.rss_bytes, p.parent_pid, p.started_at_ms,
                   p.gpu_percent, p.swap_bytes, p.cpu_rank, p.memory_rank
            FROM {table} p
            INNER JOIN capture_times t ON t.captured_at_ms = p.captured_at_ms
            INNER JOIN process_commands c ON c.command_id = p.command_id
            ORDER BY p.captured_at_ms, p.rank
            "#,
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(query.since_ms)
            .bind(query.until_ms)
            .bind(limit)
            .fetch_all(&self.read_pool)
            .await?;

        let cpu_fix_ms = self.process_cpu_fix_ms().await?;
        let mut captures = Vec::<HistoryProcessCapture>::new();
        for row in rows {
            let captured_at_ms: i64 = row.try_get("captured_at_ms")?;
            if captures
                .last()
                .is_none_or(|capture| capture.captured_at_ms != captured_at_ms)
            {
                captures.push(HistoryProcessCapture {
                    process_cpu_unreliable: cpu_fix_ms.is_some_and(|fix| captured_at_ms < fix),
                    captured_at_ms,
                    processes: Vec::new(),
                });
            }
            let process = HistoryProcessSample {
                rank: row.try_get("rank")?,
                pid: row.try_get("pid")?,
                command: row.try_get("command")?,
                cpu_percent: row.try_get("cpu_percent")?,
                memory_percent: row.try_get("memory_percent")?,
                rss_bytes: row.try_get("rss_bytes")?,
                parent_pid: row.try_get("parent_pid")?,
                started_at: row
                    .try_get::<Option<i64>, _>("started_at_ms")?
                    .and_then(rfc3339_from_ms),
                gpu_percent: row.try_get("gpu_percent")?,
                swap_bytes: row.try_get("swap_bytes")?,
                cpu_rank: row.try_get("cpu_rank")?,
                memory_rank: row.try_get("memory_rank")?,
            };
            let Some(capture) = captures.last_mut() else {
                return Err(StoreError::Validation(
                    "process capture grouping produced a row without a timestamp group".to_string(),
                ));
            };
            capture.processes.push(process);
        }
        for capture in &mut captures {
            read_unranked_capture_as_cpu_list(&mut capture.processes)?;
        }
        Ok(HistoryProcessesRead { source, captures })
    }

    pub async fn record_event(
        &self,
        occurred_at_ms: i64,
        marker_type: HistoryMarkerType,
        label: &str,
        details: JsonValue,
    ) -> Result<(), StoreError> {
        let mut connection = self.pool.acquire().await?;
        record_event_on(&mut connection, occurred_at_ms, marker_type, label, details).await
    }

    pub async fn read_history_markers(
        &self,
        query: HistoryQuery,
        expected_gap_ms: i64,
    ) -> Result<Vec<HistoryMarker>, StoreError> {
        let limit = query.limit.unwrap_or(250).clamp(1, 10_000);
        let rows = sqlx::query(
            r#"
            SELECT occurred_at_ms, marker_type, label, details_json
            FROM app_events
            WHERE (?1 IS NULL OR occurred_at_ms >= ?1)
              AND (?2 IS NULL OR occurred_at_ms <= ?2)
            ORDER BY occurred_at_ms DESC
            LIMIT ?3
            "#,
        )
        .bind(query.since_ms)
        .bind(query.until_ms)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;

        let mut markers = rows
            .into_iter()
            .map(row_to_marker)
            .collect::<Result<Vec<_>, _>>()?;

        markers.extend(
            self.read_coverage_gap_markers(query, expected_gap_ms)
                .await?,
        );
        markers.sort_by_key(|marker| marker.occurred_at_ms);

        if markers.len() > limit as usize {
            let remove_count = markers.len() - limit as usize;
            markers.drain(0..remove_count);
        }

        Ok(markers)
    }

    pub async fn stats(&self) -> Result<StoreStats, StoreError> {
        let tables = self.optional_history_tables().await?;
        let gpu_adapter_count = if tables.gpu_adapters {
            "(SELECT COUNT(*) FROM gpu_adapters)"
        } else {
            "0"
        };
        let gpu_sample_count = if tables.gpu_samples {
            "(SELECT COUNT(*) FROM gpu_samples)"
        } else {
            "0"
        };
        let sensor_count = if tables.sensor_dim {
            "(SELECT COUNT(*) FROM sensor_dim)"
        } else {
            "0"
        };
        let sensor_sample_count = if tables.sensor_samples {
            "(SELECT COUNT(*) FROM sensor_samples)"
        } else {
            "0"
        };
        let row = sqlx::query(AssertSqlSafe(format!(
            r#"
            SELECT
              COUNT(*) AS sample_count,
              MIN(captured_at_ms) AS oldest_captured_at_ms,
              MAX(captured_at_ms) AS newest_captured_at_ms,
              {gpu_adapter_count} AS gpu_adapter_count,
              {gpu_sample_count} AS gpu_sample_count,
              {sensor_count} AS sensor_count,
              {sensor_sample_count} AS sensor_sample_count
            FROM metric_samples
            "#,
        )))
        .fetch_one(&self.read_pool)
        .await?;

        Ok(StoreStats {
            sample_count: row.try_get::<i64, _>("sample_count")?,
            oldest_captured_at_ms: row.try_get::<Option<i64>, _>("oldest_captured_at_ms")?,
            newest_captured_at_ms: row.try_get::<Option<i64>, _>("newest_captured_at_ms")?,
            gpu_adapter_count: row.try_get("gpu_adapter_count")?,
            gpu_sample_count: row.try_get("gpu_sample_count")?,
            sensor_count: row.try_get("sensor_count")?,
            sensor_sample_count: row.try_get("sensor_sample_count")?,
        })
    }

    async fn optional_history_tables(&self) -> Result<OptionalHistoryTables, StoreError> {
        let row = sqlx::query(
            r#"
            SELECT
              COALESCE(SUM(name = 'gpu_adapters'), 0) AS gpu_adapters,
              COALESCE(SUM(name = 'gpu_samples'), 0) AS gpu_samples,
              COALESCE(SUM(name = 'sensor_dim'), 0) AS sensor_dim,
              COALESCE(SUM(name = 'sensor_samples'), 0) AS sensor_samples,
              COALESCE(SUM(name = 'process_samples'), 0) AS process_samples,
              COALESCE(SUM(name = 'fs_volume_samples'), 0) AS fs_volume_samples,
              COALESCE(SUM(name = 'fs_mount_events'), 0) AS fs_mount_events,
              COALESCE(SUM(name = 'io_samples'), 0) AS io_samples,
              COALESCE(SUM(name = 'net_samples'), 0) AS net_samples
            FROM sqlite_master
            WHERE type = 'table'
              AND name IN (
                'gpu_adapters', 'gpu_samples', 'sensor_dim', 'sensor_samples',
                'process_samples', 'fs_volume_samples', 'fs_mount_events',
                'io_samples', 'net_samples'
              )
            "#,
        )
        .fetch_one(&self.read_pool)
        .await?;
        Ok(OptionalHistoryTables {
            gpu_adapters: row.try_get::<i64, _>("gpu_adapters")? != 0,
            gpu_samples: row.try_get::<i64, _>("gpu_samples")? != 0,
            sensor_dim: row.try_get::<i64, _>("sensor_dim")? != 0,
            sensor_samples: row.try_get::<i64, _>("sensor_samples")? != 0,
            process_samples: row.try_get::<i64, _>("process_samples")? != 0,
            fs_volume_samples: row.try_get::<i64, _>("fs_volume_samples")? != 0,
            fs_mount_events: row.try_get::<i64, _>("fs_mount_events")? != 0,
            io_samples: row.try_get::<i64, _>("io_samples")? != 0,
            net_samples: row.try_get::<i64, _>("net_samples")? != 0,
        })
    }

    pub async fn history_coverage(
        &self,
        settings: &DashboardSettings,
    ) -> Result<HistoryCoverage, StoreError> {
        settings.validate()?;
        let stats = self.stats().await?;
        let sensors_enabled = settings.thermal.enabled
            || settings.drive_temps.nvme
            || settings.drive_temps.sata
            || settings.fans.enabled;
        let thermal = if sensors_enabled || stats.sensor_count > 0 || stats.sensor_sample_count > 0
        {
            let row = sqlx::query(
                r#"
                SELECT
                  MIN(captured_at_ms) AS oldest_captured_at_ms,
                  MAX(captured_at_ms) AS newest_captured_at_ms
                FROM sensor_samples
                "#,
            )
            .fetch_one(&self.read_pool)
            .await?;
            Some(HistoryThermalCoverage {
                enabled: sensors_enabled,
                sensor_count: stats.sensor_count,
                unknown_kind_sensors: if stats.sensor_count > 0 {
                    self.unknown_kind_sensor_count().await?
                } else {
                    0
                },
                oldest_captured_at_ms: row.try_get("oldest_captured_at_ms")?,
                newest_captured_at_ms: row.try_get("newest_captured_at_ms")?,
            })
        } else {
            None
        };
        let row = sqlx::query(
            r#"
            SELECT
              COUNT(*) AS rollup_bucket_count,
              MIN(first_captured_at_ms) AS rollup_oldest_captured_at_ms,
              MAX(newest_captured_at_ms) AS rollup_newest_captured_at_ms
            FROM metric_rollups_1m
            "#,
        )
        .fetch_one(&self.read_pool)
        .await?;
        let l3_enabled = self
            .history_state_get::<bool>("l3Enabled")
            .await?
            .unwrap_or(settings.retention_ladder.l3.enabled);
        let l4_enabled = self
            .history_state_get::<bool>("l4Enabled")
            .await?
            .unwrap_or(settings.retention_ladder.l4.enabled);
        let mut tiers = Vec::with_capacity(4);
        for (tier, keep_days, enabled) in [
            (Tier::L1, settings.retention_ladder.l1.keep_days, true),
            (Tier::L2, settings.retention_ladder.l2.keep_days, true),
            (Tier::L3, settings.retention_ladder.l3.keep_days, l3_enabled),
            (Tier::L4, settings.retention_ladder.l4.keep_days, l4_enabled),
        ] {
            let time_column = if tier == Tier::L1 {
                "captured_at_ms"
            } else {
                "bucket_start_ms"
            };
            let sql = format!(
                "SELECT COUNT(*) AS bucket_count, MIN({time_column}) AS oldest_ms, MAX({time_column}) AS newest_ms FROM {}",
                tier.table()
            );
            let tier_row = sqlx::query(AssertSqlSafe(sql))
                .fetch_one(&self.read_pool)
                .await?;
            tiers.push(HistoryTierCoverage {
                tier: match tier {
                    Tier::L1 => "l1",
                    Tier::L2 => "l2",
                    Tier::L3 => "l3",
                    Tier::L4 => "l4",
                }
                .to_string(),
                enabled,
                keep_days,
                resolution_ms: if tier == Tier::L1 {
                    settings.poll_interval_ms
                } else {
                    tier.resolution_ms()
                },
                bucket_count: tier_row.try_get("bucket_count")?,
                oldest_ms: tier_row.try_get("oldest_ms")?,
                newest_ms: tier_row.try_get("newest_ms")?,
            });
        }
        let database_bytes = self.database_bytes().await?;
        let database_budget_percent = if settings.target_database_bytes > 0 {
            (database_bytes as f64 / settings.target_database_bytes as f64) * 100.0
        } else {
            0.0
        };
        let disk_pressure = self
            .history_state_get::<DiskPressureState>("diskPressure")
            .await?;
        let last_check_ms = self.history_state_get::<i64>("lastDiskCheckMs").await?;
        let migration = self
            .history_state_get::<JsonValue>("schemaMigration")
            .await?;
        let exported_until_month = self
            .history_state_get::<String>("coldExportedUntilMonth")
            .await?;
        let archive_paths =
            archive::archive_paths(self.database_path(), &settings.retention_ladder.archive);
        let (archive_bucket_count, archive_oldest_ms, archive_newest_ms) =
            archive::archive_coverage(&archive_paths).await?;
        let archive_manifest = archive::read_archive_manifest(&archive_paths).await?;
        let cold_file_count = i64::try_from(archive_manifest.len()).unwrap_or(i64::MAX);
        let cold_bytes = archive_manifest
            .iter()
            .fold(0_i64, |total, row| total.saturating_add(row.bytes));

        Ok(HistoryCoverage {
            sample_count: stats.sample_count,
            oldest_captured_at_ms: stats.oldest_captured_at_ms,
            newest_captured_at_ms: stats.newest_captured_at_ms,
            retention_hours: settings.retention_hours,
            rollup_retention_days: settings.rollup_retention_days,
            rollup_bucket_count: row.try_get::<i64, _>("rollup_bucket_count")?,
            database_bytes,
            target_database_bytes: settings.target_database_bytes,
            database_budget_percent,
            rollup_oldest_captured_at_ms: row
                .try_get::<Option<i64>, _>("rollup_oldest_captured_at_ms")?,
            rollup_newest_captured_at_ms: row
                .try_get::<Option<i64>, _>("rollup_newest_captured_at_ms")?,
            tiers,
            detail_interval_sec: settings.retention_ladder.detail_interval_sec,
            disk: HistoryDiskCoverage {
                free_bytes: disk_pressure.as_ref().map(|state| state.free_bytes),
                min_free_bytes: settings.retention_ladder.disk_check.min_free_bytes,
                pressure: disk_pressure.as_ref().is_some_and(|state| state.active),
                pressure_since_ms: disk_pressure
                    .as_ref()
                    .filter(|state| state.active)
                    .and_then(|state| state.since_ms),
                last_check_ms,
            },
            archive: HistoryArchiveCoverage {
                queryable: HistoryQueryableArchiveCoverage {
                    enabled: settings.retention_ladder.archive.queryable,
                    path: archive_paths.db.display().to_string(),
                    bucket_count: archive_bucket_count,
                    oldest_ms: archive_oldest_ms,
                    newest_ms: archive_newest_ms,
                },
                cold: HistoryColdArchiveCoverage {
                    enabled: settings.retention_ladder.archive.cold,
                    directory: archive_paths.directory.display().to_string(),
                    exported_until_month,
                    file_count: cold_file_count,
                    bytes: cold_bytes,
                },
            },
            otel: None,
            alerts: None,
            thermal,
            migration,
        })
    }

    pub async fn prune_raw_history(&self, cutoff_ms: i64) -> Result<u64, StoreError> {
        let result = sqlx::query(
            r#"
            DELETE FROM metric_samples
            WHERE captured_at_ms < ?
            "#,
        )
        .bind(cutoff_ms)
        .execute(&self.pool)
        .await?;
        let tables = self.optional_history_tables().await?;
        if tables.io_samples {
            sqlx::query("DELETE FROM io_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .execute(&self.pool)
                .await?;
        }
        if tables.net_samples {
            sqlx::query("DELETE FROM net_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .execute(&self.pool)
                .await?;
        }

        Ok(result.rows_affected())
    }

    pub async fn prune_gpu_history(&self, cutoff_ms: i64) -> Result<u64, StoreError> {
        let result = sqlx::query("DELETE FROM gpu_samples WHERE captured_at_ms < ?")
            .bind(cutoff_ms)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }

    pub async fn prune_sensor_history(&self, cutoff_ms: i64) -> Result<u64, StoreError> {
        let result = sqlx::query("DELETE FROM sensor_samples WHERE captured_at_ms < ?")
            .bind(cutoff_ms)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }

    pub async fn count_rows_older_than(
        &self,
        tier: Tier,
        cutoff_ms: i64,
    ) -> Result<i64, StoreError> {
        if tier == Tier::L1 {
            return Ok(sqlx::query_scalar(
                "SELECT COUNT(*) FROM metric_samples WHERE captured_at_ms < ?",
            )
            .bind(cutoff_ms)
            .fetch_one(&self.read_pool)
            .await?);
        }

        // Keep the primary key bare for an indexed range lookup. A
        // missing watermark (i64::MIN) cannot expire even the first bucket.
        let Some(last_start) = cutoff_ms.checked_sub(tier.resolution_ms()) else {
            return Ok(0);
        };
        let sql = format!(
            "SELECT COUNT(*) FROM {} WHERE bucket_start_ms <= ?",
            tier.table()
        );
        Ok(sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(last_start)
            .fetch_one(&self.read_pool)
            .await?)
    }

    pub async fn count_process_fast_rows_older_than(
        &self,
        cutoff_ms: i64,
    ) -> Result<i64, StoreError> {
        Ok(
            sqlx::query_scalar(
                "SELECT COUNT(*) FROM process_samples_fast WHERE captured_at_ms < ?",
            )
            .bind(cutoff_ms)
            .fetch_one(&self.read_pool)
            .await?,
        )
    }

    pub async fn count_gpu_rows_older_than(&self, cutoff_ms: i64) -> Result<i64, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM gpu_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .fetch_one(&self.read_pool)
                .await?,
        )
    }

    pub async fn count_sensor_rows_older_than(&self, cutoff_ms: i64) -> Result<i64, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM sensor_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .fetch_one(&self.read_pool)
                .await?,
        )
    }

    pub async fn count_io_rows_older_than(&self, cutoff_ms: i64) -> Result<i64, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM io_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .fetch_one(&self.read_pool)
                .await?,
        )
    }

    pub async fn count_net_rows_older_than(&self, cutoff_ms: i64) -> Result<i64, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM net_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .fetch_one(&self.read_pool)
                .await?,
        )
    }

    pub async fn count_process_rows_older_than(&self, cutoff_ms: i64) -> Result<i64, StoreError> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM process_samples WHERE captured_at_ms < ?")
                .bind(cutoff_ms)
                .fetch_one(&self.read_pool)
                .await?,
        )
    }

    pub async fn count_fs_volume_samples_older_than(
        &self,
        cutoff_ms: i64,
    ) -> Result<i64, StoreError> {
        Ok(sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM fs_volume_samples
            WHERE captured_at_ms < ?1
              AND captured_at_ms < (
                SELECT MAX(newest.captured_at_ms)
                FROM fs_volume_samples newest
                WHERE newest.volume_id = fs_volume_samples.volume_id
              )
            "#,
        )
        .bind(cutoff_ms)
        .fetch_one(&self.read_pool)
        .await?)
    }

    pub async fn count_fs_mount_events_older_than(
        &self,
        cutoff_ms: i64,
    ) -> Result<i64, StoreError> {
        Ok(sqlx::query_scalar(
            r#"
            SELECT COUNT(*) FROM fs_mount_events
            WHERE captured_at_ms < ?1
              AND (
                captured_at_ms < (
                  SELECT MAX(newest.captured_at_ms)
                  FROM fs_mount_events newest
                  WHERE newest.mount = fs_mount_events.mount
                )
                OR (
                  present = 0
                  AND captured_at_ms = (
                    SELECT MAX(newest.captured_at_ms)
                    FROM fs_mount_events newest
                    WHERE newest.mount = fs_mount_events.mount
                  )
                )
              )
            "#,
        )
        .bind(cutoff_ms)
        .fetch_one(&self.read_pool)
        .await?)
    }

    pub async fn prune_rollups(&self, tier: Tier, cutoff_end_ms: i64) -> Result<u64, StoreError> {
        if tier == Tier::L1 {
            return Err(StoreError::Validation(
                "Tier::L1 is pruned through prune_raw_history, not prune_rollups".to_string(),
            ));
        }
        // Keep the primary key bare for an indexed range lookup. A
        // missing watermark (i64::MIN) cannot expire even the first bucket.
        let Some(last_start) = cutoff_end_ms.checked_sub(tier.resolution_ms()) else {
            return Ok(0);
        };
        let sql = format!("DELETE FROM {} WHERE bucket_start_ms <= ?", tier.table());
        let result = sqlx::query(AssertSqlSafe(sql))
            .bind(last_start)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected())
    }

    pub async fn prune_detail_history_batched(
        &self,
        cutoff_ms: i64,
        batch_size: i64,
        deadline: Option<std::time::Instant>,
    ) -> Result<PruneBatchOutcome, StoreError> {
        let batch_size = batch_size.max(1);
        let mut deleted = 0_u64;

        // 1. Expired fs_volume_samples rows (WITHOUT ROWID; keeping each volume's newest carry-forward floor).
        loop {
            let batch_deleted = sqlx::query(
                r#"
                DELETE FROM fs_volume_samples
                WHERE (volume_id, captured_at_ms) IN (
                  SELECT volume_id, captured_at_ms FROM fs_volume_samples
                  WHERE captured_at_ms < ?1
                    AND captured_at_ms < (
                      SELECT MAX(newest.captured_at_ms)
                      FROM fs_volume_samples newest
                      WHERE newest.volume_id = fs_volume_samples.volume_id
                    )
                  ORDER BY captured_at_ms, volume_id
                  LIMIT ?2
                )
                "#,
            )
            .bind(cutoff_ms)
            .bind(batch_size)
            .execute(&self.pool)
            .await?
            .rows_affected();
            deleted = deleted.saturating_add(batch_deleted);
            if batch_deleted < batch_size as u64 {
                break;
            }
            if budget_exceeded(deadline) {
                return Ok(PruneBatchOutcome {
                    deleted,
                    budget_exhausted: true,
                });
            }
            yield_once().await;
        }

        if budget_exceeded(deadline) {
            return Ok(PruneBatchOutcome {
                deleted,
                budget_exhausted: true,
            });
        }

        // 2. Expired fs_mount_events rows (WITHOUT ROWID; keeping each mount's newest event).
        loop {
            let batch_deleted = sqlx::query(
                r#"
                DELETE FROM fs_mount_events
                WHERE (mount, captured_at_ms) IN (
                  SELECT mount, captured_at_ms FROM fs_mount_events
                  WHERE captured_at_ms < ?1
                    AND captured_at_ms < (
                      SELECT MAX(newest.captured_at_ms)
                      FROM fs_mount_events newest
                      WHERE newest.mount = fs_mount_events.mount
                    )
                  ORDER BY mount, captured_at_ms
                  LIMIT ?2
                )
                "#,
            )
            .bind(cutoff_ms)
            .bind(batch_size)
            .execute(&self.pool)
            .await?
            .rows_affected();
            deleted = deleted.saturating_add(batch_deleted);
            if batch_deleted < batch_size as u64 {
                break;
            }
            if budget_exceeded(deadline) {
                return Ok(PruneBatchOutcome {
                    deleted,
                    budget_exhausted: true,
                });
            }
            yield_once().await;
        }

        if budget_exceeded(deadline) {
            return Ok(PruneBatchOutcome {
                deleted,
                budget_exhausted: true,
            });
        }

        // 3. Gone mounts: drain fs_mount_events oldest-first in bounded batches so
        // an interrupted pass keeps the latest present = 0 marker and resumes
        // cleanly on the next pass, then remove the mount from fs_mounts.
        let gone_mounts = sqlx::query_scalar::<_, String>(
            r#"
            SELECT e.mount
            FROM fs_mount_events e
            WHERE e.captured_at_ms < ?1
              AND e.present = 0
              AND e.captured_at_ms = (
                SELECT MAX(newest.captured_at_ms)
                FROM fs_mount_events newest
                WHERE newest.mount = e.mount
              )
            ORDER BY e.mount
            "#,
        )
        .bind(cutoff_ms)
        .fetch_all(&self.pool)
        .await?;

        for mount in gone_mounts {
            loop {
                let batch_deleted = sqlx::query(
                    r#"
                    DELETE FROM fs_mount_events
                    WHERE (mount, captured_at_ms) IN (
                      SELECT mount, captured_at_ms FROM fs_mount_events
                      WHERE mount = ?1
                      ORDER BY captured_at_ms ASC
                      LIMIT ?2
                    )
                    "#,
                )
                .bind(&mount)
                .bind(batch_size)
                .execute(&self.pool)
                .await?
                .rows_affected();
                deleted = deleted.saturating_add(batch_deleted);
                if batch_deleted < batch_size as u64 {
                    break;
                }
                if budget_exceeded(deadline) {
                    return Ok(PruneBatchOutcome {
                        deleted,
                        budget_exhausted: true,
                    });
                }
                yield_once().await;
            }

            sqlx::query("DELETE FROM fs_mounts WHERE mount = ?1")
                .bind(&mount)
                .execute(&self.pool)
                .await?;

            if budget_exceeded(deadline) {
                return Ok(PruneBatchOutcome {
                    deleted,
                    budget_exhausted: true,
                });
            }
        }

        // 4. Orphaned volumes (no remaining references in fs_mounts or fs_mount_events):
        // drain fs_volume_samples in bounded batches, delete the fs_volumes row, and
        // evict the deleted volume_id from the writer's in-memory cache.
        let orphan_volumes = sqlx::query_scalar::<_, i64>(
            r#"
            SELECT v.volume_id
            FROM fs_volumes v
            WHERE NOT EXISTS (SELECT 1 FROM fs_mounts m WHERE m.volume_id = v.volume_id)
              AND NOT EXISTS (SELECT 1 FROM fs_mount_events e WHERE e.volume_id = v.volume_id)
            ORDER BY v.volume_id
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        for volume_id in orphan_volumes {
            loop {
                let batch_deleted = sqlx::query(
                    r#"
                    DELETE FROM fs_volume_samples
                    WHERE (volume_id, captured_at_ms) IN (
                      SELECT volume_id, captured_at_ms FROM fs_volume_samples
                      WHERE volume_id = ?1
                      ORDER BY captured_at_ms ASC
                      LIMIT ?2
                    )
                    "#,
                )
                .bind(volume_id)
                .bind(batch_size)
                .execute(&self.pool)
                .await?
                .rows_affected();
                deleted = deleted.saturating_add(batch_deleted);
                if batch_deleted < batch_size as u64 {
                    break;
                }
                if budget_exceeded(deadline) {
                    return Ok(PruneBatchOutcome {
                        deleted,
                        budget_exhausted: true,
                    });
                }
                yield_once().await;
            }

            let removed = sqlx::query(
                r#"
                DELETE FROM fs_volumes
                WHERE volume_id = ?1
                  AND NOT EXISTS (SELECT 1 FROM fs_mounts m WHERE m.volume_id = ?1)
                  AND NOT EXISTS (SELECT 1 FROM fs_mount_events e WHERE e.volume_id = ?1)
                  AND NOT EXISTS (SELECT 1 FROM fs_volume_samples s WHERE s.volume_id = ?1)
                "#,
            )
            .bind(volume_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
            if removed > 0 {
                let mut fs_state = self.filesystem_state.lock().map_err(|_| {
                    StoreError::Validation("filesystem cache mutex is poisoned".to_string())
                })?;
                fs_state.volume_ids.retain(|_, cached| *cached != volume_id);
                fs_state.last_volume_samples.remove(&volume_id);
            }

            if budget_exceeded(deadline) {
                return Ok(PruneBatchOutcome {
                    deleted,
                    budget_exhausted: true,
                });
            }
        }

        // 4. Expired minute-tier process_samples rows in bounded batches.
        loop {
            let batch_deleted = sqlx::query(
                r#"
                DELETE FROM process_samples
                WHERE rowid IN (
                  SELECT rowid FROM process_samples
                  WHERE captured_at_ms < ?1
                  ORDER BY captured_at_ms, rank
                  LIMIT ?2
                )
                "#,
            )
            .bind(cutoff_ms)
            .bind(batch_size)
            .execute(&self.pool)
            .await?
            .rows_affected();
            deleted = deleted.saturating_add(batch_deleted);
            if batch_deleted < batch_size as u64 {
                break;
            }
            if budget_exceeded(deadline) {
                return Ok(PruneBatchOutcome {
                    deleted,
                    budget_exhausted: true,
                });
            }
            yield_once().await;
        }

        Ok(PruneBatchOutcome {
            deleted,
            budget_exhausted: false,
        })
    }

    pub(crate) async fn prune_process_fast_history_batched(
        &self,
        cutoff_ms: i64,
        batch_size: i64,
        deadline: Option<std::time::Instant>,
    ) -> Result<PruneBatchOutcome, StoreError> {
        let batch_size = batch_size.max(1);
        let mut total = 0_u64;
        loop {
            let deleted = sqlx::query(
                r#"
                DELETE FROM process_samples_fast
                WHERE (captured_at_ms, rank) IN (
                  SELECT captured_at_ms, rank FROM process_samples_fast
                  WHERE captured_at_ms < ?1
                  ORDER BY captured_at_ms, rank
                  LIMIT ?2
                )
                "#,
            )
            .bind(cutoff_ms)
            .bind(batch_size)
            .execute(&self.pool)
            .await?
            .rows_affected();
            total = total.saturating_add(deleted);
            if deleted < batch_size as u64 {
                return Ok(PruneBatchOutcome {
                    deleted: total,
                    budget_exhausted: false,
                });
            }
            if budget_exceeded(deadline) {
                return Ok(PruneBatchOutcome {
                    deleted: total,
                    budget_exhausted: true,
                });
            }
            yield_once().await;
        }
    }

    pub(crate) async fn prune_orphan_commands(&self, limit: i64) -> Result<u64, StoreError> {
        // Both NOT EXISTS clauses are command_id index probes, so each
        // dictionary candidate avoids scanning either process table.
        let deleted = sqlx::query(
            r#"
            DELETE FROM process_commands
            WHERE command_id IN (
              SELECT c.command_id
              FROM process_commands c
              WHERE NOT EXISTS (
                SELECT 1 FROM process_samples p WHERE p.command_id = c.command_id
              )
                AND NOT EXISTS (
                  SELECT 1 FROM process_samples_fast f WHERE f.command_id = c.command_id
                )
              LIMIT ?
            )
            "#,
        )
        .bind(limit)
        .execute(&self.pool)
        .await?;
        Ok(deleted.rows_affected())
    }

    pub async fn integrity_check(&self) -> Result<String, StoreError> {
        let row = sqlx::query("PRAGMA integrity_check")
            .fetch_one(&self.read_pool)
            .await?;
        Ok(row.try_get::<String, _>(0)?)
    }

    pub async fn vacuum(&self) -> Result<(), StoreError> {
        sqlx::query("VACUUM").execute(&self.pool).await?;
        Ok(())
    }

    /// Stage a standalone, WAL-consistent SQLite backup via `VACUUM INTO`.
    /// After `PRAGMA integrity_check`, publish it without replacing an existing
    /// destination. The destination filesystem must support hard links.
    pub async fn backup_to(&self, destination: &Path) -> Result<u64, StoreError> {
        let destination = std::path::absolute(destination).map_err(|error| {
            StoreError::Validation(format!("cannot resolve backup destination: {error}"))
        })?;
        if destination.to_str().is_none() {
            return Err(StoreError::Validation(format!(
                "backup destination is not valid UTF-8: {}",
                destination.display()
            )));
        }
        let already_exists = || {
            StoreError::Validation(format!(
                "backup destination already exists: {}",
                destination.display()
            ))
        };
        match std::fs::symlink_metadata(&destination) {
            Ok(_) => return Err(already_exists()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(StoreError::Validation(format!(
                    "cannot inspect backup destination {}: {error}",
                    destination.display()
                )));
            }
        }
        if let Some(parent) = destination.parent() {
            private_files::create_private_dir_all(parent).map_err(|error| {
                StoreError::Validation(format!(
                    "cannot create backup parent directory {}: {error}",
                    parent.display()
                ))
            })?;
        }
        let stage = backup::StagedBackup::create(&destination).map_err(|error| {
            StoreError::Validation(format!(
                "cannot stage backup for {}: {error}",
                destination.display()
            ))
        })?;
        stage.copy_from(&self.pool).await?;
        let mut verification = stage.open().await?;
        let integrity = sqlx::query_scalar::<_, String>("PRAGMA integrity_check")
            .fetch_all(&mut verification)
            .await;
        let close = sqlx::Connection::close(verification).await;
        let integrity = integrity?;
        close?;
        if integrity != ["ok"] {
            return Err(StoreError::Validation(format!(
                "backup {} failed SQLite integrity_check: {}",
                destination.display(),
                integrity.join("; ")
            )));
        }
        let publication = stage.publish(&destination).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                already_exists()
            } else {
                StoreError::Validation(format!(
                    "cannot publish backup {} without overwriting: {error}",
                    destination.display()
                ))
            }
        })?;
        match publication {
            backup::Publication::Complete(bytes) => Ok(bytes),
            backup::Publication::DirectorySyncFailed(error) => {
                Err(StoreError::Validation(format!(
                    "verified backup {} was published but its directory could not be synced: {error}. Check storage health and preserve the copy",
                    destination.display()
                )))
            }
        }
    }

    async fn database_bytes(&self) -> Result<i64, StoreError> {
        let page_count = sqlx::query("PRAGMA page_count")
            .fetch_one(&self.read_pool)
            .await?
            .try_get::<i64, _>(0)?;
        let page_size = sqlx::query("PRAGMA page_size")
            .fetch_one(&self.read_pool)
            .await?
            .try_get::<i64, _>(0)?;
        Ok(page_count.saturating_mul(page_size))
    }

    async fn read_tier_history_points(
        &self,
        tier: Tier,
        query: HistoryPointsQuery,
    ) -> Result<Vec<HistoryPoint>, StoreError> {
        let limit = effective_points_limit(&query);
        if tier == Tier::L1 {
            let rows = sqlx::query(
                r#"
            SELECT
              captured_at_ms,
              cpu_usage_percent,
              memory_used_percent,
              swap_used_percent,
              load_percent,
              root_used_percent
            FROM metric_samples
            WHERE (?1 IS NULL OR captured_at_ms >= ?1)
              AND (?2 IS NULL OR captured_at_ms <= ?2)
            ORDER BY captured_at_ms DESC
            LIMIT ?3
            "#,
            )
            .bind(query.since_ms)
            .bind(query.until_ms)
            .bind(limit)
            .fetch_all(&self.read_pool)
            .await?;

            let mut points = rows
                .into_iter()
                .map(|row| {
                    Ok(HistoryPoint {
                        captured_at_ms: row.try_get::<i64, _>("captured_at_ms")?,
                        source: HistoryPointSource::Raw,
                        sample_count: 1,
                        cpu_usage_percent: row.try_get::<f64, _>("cpu_usage_percent")?,
                        memory_used_percent: row.try_get::<f64, _>("memory_used_percent")?,
                        swap_used_percent: row.try_get::<f64, _>("swap_used_percent")?,
                        load_percent: row.try_get::<f64, _>("load_percent")?,
                        root_used_percent: row.try_get::<Option<f64>, _>("root_used_percent")?,
                    })
                })
                .collect::<Result<Vec<_>, StoreError>>()?;
            points.reverse();
            return Ok(points);
        }

        let sql = format!(
            r#"
            SELECT
              newest_captured_at_ms,
              sample_count,
              avg_cpu_usage_percent,
              avg_memory_used_percent,
              avg_swap_used_percent,
              avg_load_percent,
              avg_root_used_percent
            FROM {}
            WHERE (?1 IS NULL OR newest_captured_at_ms >= ?1)
              AND (?2 IS NULL OR newest_captured_at_ms <= ?2)
            ORDER BY newest_captured_at_ms DESC
            LIMIT ?3
            "#,
            tier.table()
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(query.since_ms)
            .bind(query.until_ms)
            .bind(limit)
            .fetch_all(&self.read_pool)
            .await?;

        let mut points = rows
            .into_iter()
            .map(|row| {
                Ok(HistoryPoint {
                    captured_at_ms: row.try_get::<i64, _>("newest_captured_at_ms")?,
                    source: match tier {
                        Tier::L1 => unreachable!("raw points return above"),
                        Tier::L2 => HistoryPointSource::Rollup,
                        Tier::L3 => HistoryPointSource::Rollup5m,
                        Tier::L4 => HistoryPointSource::Rollup1h,
                    },
                    sample_count: row.try_get::<i64, _>("sample_count")?,
                    cpu_usage_percent: row.try_get::<f64, _>("avg_cpu_usage_percent")?,
                    memory_used_percent: row.try_get::<f64, _>("avg_memory_used_percent")?,
                    swap_used_percent: row.try_get::<f64, _>("avg_swap_used_percent")?,
                    load_percent: row.try_get::<f64, _>("avg_load_percent")?,
                    root_used_percent: row.try_get::<Option<f64>, _>("avg_root_used_percent")?,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        points.reverse();
        Ok(points)
    }

    async fn read_coverage_gap_markers(
        &self,
        query: HistoryQuery,
        expected_gap_ms: i64,
    ) -> Result<Vec<HistoryMarker>, StoreError> {
        if expected_gap_ms <= 0 {
            return Ok(Vec::new());
        }

        let limit = query.limit.unwrap_or(250).clamp(2, 10_000);
        let rows = sqlx::query(
            r#"
            SELECT captured_at_ms
            FROM metric_samples
            WHERE (?1 IS NULL OR captured_at_ms >= ?1)
              AND (?2 IS NULL OR captured_at_ms <= ?2)
            ORDER BY captured_at_ms ASC
            LIMIT ?3
            "#,
        )
        .bind(query.since_ms)
        .bind(query.until_ms)
        .bind(limit)
        .fetch_all(&self.read_pool)
        .await?;

        let mut markers = Vec::new();
        let mut previous = None;
        for row in rows {
            let captured_at_ms = row.try_get::<i64, _>("captured_at_ms")?;
            if let Some(previous_captured_at_ms) = previous {
                let gap_ms = captured_at_ms.saturating_sub(previous_captured_at_ms);
                if gap_ms > expected_gap_ms {
                    markers.push(HistoryMarker {
                        occurred_at_ms: captured_at_ms,
                        marker_type: HistoryMarkerType::CoverageGap,
                        label: format!("Coverage gap {}", format_duration_short(gap_ms)),
                        details: serde_json::json!({
                            "fromMs": previous_captured_at_ms,
                            "toMs": captured_at_ms,
                            "gapMs": gap_ms,
                        }),
                    });
                }
            }
            previous = Some(captured_at_ms);
        }

        Ok(markers)
    }

    /// Canonicalize any legacy `runtime_kind` values written before the store
    /// switched from `format!("{:?}", kind)` to `RuntimeKind::as_str()` (M4).
    ///
    /// Older rows persisted the `Debug` names (`"Wsl"`, `"MacOs"`) which diverge
    /// from the serde/JSON contract (`"WSL"`, `"macOS"`). The remaining variants
    /// (`Linux`, `Windows`, `Unknown`) are identical in both forms, so only the
    /// two divergent values need rewriting. Both statements are idempotent: after
    /// the first run there are no matching rows, so re-running on every connect is
    /// a no-op.
    async fn migrate_runtime_kind_to_canonical(&self) -> Result<(), StoreError> {
        sqlx::query("UPDATE metric_samples SET runtime_kind = ? WHERE runtime_kind = ?")
            .bind("WSL")
            .bind("Wsl")
            .execute(&self.pool)
            .await?;
        sqlx::query("UPDATE metric_samples SET runtime_kind = ? WHERE runtime_kind = ?")
            .bind("macOS")
            .bind("MacOs")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn apply_pragmas(&self) -> Result<(), StoreError> {
        sqlx::query("PRAGMA journal_mode = WAL")
            .execute(&self.pool)
            .await?;
        sqlx::query("PRAGMA synchronous = NORMAL")
            .execute(&self.pool)
            .await?;
        sqlx::query("PRAGMA busy_timeout = 5000")
            .execute(&self.pool)
            .await?;
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&self.pool)
            .await?;

        Ok(())
    }
}

pub fn database_path_from_url(database_url: &str) -> Result<PathBuf, StoreError> {
    let options = sqlite_connect_options(database_url)?;
    Ok(options.get_filename().to_path_buf())
}

pub fn inspect_database_path(database_url: &str) -> Result<Option<PathBuf>, StoreError> {
    let database_path = database_path_from_url(database_url)?;
    match std::fs::metadata(&database_path) {
        Ok(_) => migration::canonical_database_path(&database_path).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(StoreError::Migration {
            reason: format!(
                "cannot inspect database path {}: {error}",
                database_path.display()
            ),
            remedy: "make the database path accessible and retry; no database was created"
                .to_string(),
        }),
    }
}

pub fn effective_points_limit(query: &HistoryPointsQuery) -> i64 {
    query
        .limit
        .map(|limit| limit.clamp(1, 10_000))
        .unwrap_or(10_000)
}

/// Resolve `auto` without consulting SQLite so selection remains deterministic
/// and table-testable. Explicit sources pass through unchanged.
pub fn resolve_history_point_source(
    ladder: &RetentionLadder,
    now_ms: i64,
    query: HistoryPointsQuery,
) -> HistoryPointMode {
    resolve_history_point_source_with_poll(
        ladder,
        DashboardSettings::default().poll_interval_ms,
        now_ms,
        query,
    )
}

pub fn resolve_history_point_source_with_poll(
    ladder: &RetentionLadder,
    poll_interval_ms: i64,
    now_ms: i64,
    query: HistoryPointsQuery,
) -> HistoryPointMode {
    if query.source != HistoryPointMode::Auto {
        return query.source;
    }

    const DAY_MS: i64 = 86_400_000;
    let since_ms = query.since_ms.unwrap_or(now_ms);
    let until_ms = query.until_ms.unwrap_or(now_ms);
    let range_ms = until_ms.saturating_sub(since_ms).max(0);
    let limit = effective_points_limit(&query);
    let candidates = [
        (
            HistoryPointMode::Raw,
            ladder.l1.keep_days,
            true,
            poll_interval_ms.max(1),
        ),
        (
            HistoryPointMode::Rollup,
            ladder.l2.keep_days,
            true,
            Tier::L2.resolution_ms(),
        ),
        (
            HistoryPointMode::Rollup5m,
            ladder.l3.keep_days,
            ladder.l3.enabled,
            Tier::L3.resolution_ms(),
        ),
        (
            HistoryPointMode::Rollup1h,
            ladder.l4.keep_days,
            ladder.l4.enabled,
            Tier::L4.resolution_ms(),
        ),
    ];

    let mut coarsest_holding = None;
    for (source, keep_days, enabled, fixed_resolution_ms) in candidates {
        if !enabled {
            continue;
        }
        let holds_start = source == HistoryPointMode::Rollup1h && keep_days == 0
            || since_ms >= now_ms.saturating_sub(keep_days.saturating_mul(DAY_MS));
        if !holds_start {
            continue;
        }
        coarsest_holding = Some(source);
        if (range_ms / fixed_resolution_ms).saturating_add(1) <= limit {
            return source;
        }
    }

    if let Some(source) = coarsest_holding {
        return source;
    }
    if ladder.archive.queryable {
        return HistoryPointMode::Archive;
    }
    if ladder.l4.enabled {
        HistoryPointMode::Rollup1h
    } else if ladder.l3.enabled {
        HistoryPointMode::Rollup5m
    } else {
        HistoryPointMode::Rollup
    }
}

#[derive(Debug)]
pub enum StoreError {
    Sqlx(sqlx::Error),
    Json(serde_json::Error),
    IntegerOverflow {
        field: &'static str,
    },
    Migration {
        reason: String,
        remedy: String,
    },
    Archive {
        step: &'static str,
        source: ArchiveErrorSource,
    },
    DiskCheck {
        path: PathBuf,
        source: std::io::Error,
    },
    Validation(String),
}

#[derive(Debug)]
pub enum ArchiveErrorSource {
    Sqlx(sqlx::Error),
    Io(std::io::Error),
}

impl std::fmt::Display for ArchiveErrorSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlx(error) => error.fmt(formatter),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ArchiveErrorSource {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlx(error) => Some(error),
            Self::Io(error) => Some(error),
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlx(error) => write!(formatter, "{error}"),
            Self::Json(error) => write!(formatter, "{error}"),
            Self::IntegerOverflow { field } => {
                write!(formatter, "{field} does not fit in SQLite INTEGER")
            }
            Self::Migration { reason, remedy } => {
                write!(formatter, "migration refused: {reason}; remedy: {remedy}")
            }
            Self::Archive { step, source } => write!(
                formatter,
                "archive step {step} failed: {source}; remedy: {}",
                archive::archive_remedy(step)
            ),
            Self::DiskCheck { path, source } => write!(
                formatter,
                "disk check: cannot determine free bytes at {}: {source}; the last known disk-pressure state is kept — check the mount or set retentionLadder.diskCheck.minFreeBytes",
                path.display()
            ),
            Self::Validation(message) => write!(formatter, "{message}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlx(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::Archive { source, .. } => match source {
                ArchiveErrorSource::Sqlx(error) => Some(error),
                ArchiveErrorSource::Io(error) => Some(error),
            },
            Self::DiskCheck { source, .. } => Some(source),
            Self::IntegerOverflow { .. } | Self::Migration { .. } | Self::Validation(_) => None,
        }
    }
}

impl From<sqlx::Error> for StoreError {
    fn from(error: sqlx::Error) -> Self {
        Self::Sqlx(error)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

fn from_i64(value: i64, field: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Validation(format!("{field} is negative")))
}

fn required_u64(
    row: &sqlx::sqlite::SqliteRow,
    column: &'static str,
    sample_id: i64,
) -> Result<u64, StoreError> {
    let value = row.try_get::<Option<i64>, _>(column)?.ok_or_else(|| {
        StoreError::Validation(format!(
            "metric_samples row {sample_id} has NULL {column} on an assembleable row"
        ))
    })?;
    from_i64(value, column)
}

fn optional_u64(
    row: &sqlx::sqlite::SqliteRow,
    column: &'static str,
) -> Result<Option<u64>, StoreError> {
    row.try_get::<Option<i64>, _>(column)?
        .map(|value| from_i64(value, column))
        .transpose()
}

fn process_snapshot_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<ProcessSnapshot, StoreError> {
    Ok(ProcessSnapshot {
        pid: u32::try_from(row.try_get::<i64, _>("pid")?)
            .map_err(|_| StoreError::Validation("process pid is outside u32".to_string()))?,
        name: None,
        command: row.try_get("command")?,
        cpu_percent: row.try_get("cpu_percent")?,
        memory_percent: row.try_get("memory_percent")?,
        rss_bytes: from_i64(row.try_get("rss_bytes")?, "process rss bytes")?,
        parent_pid: row
            .try_get::<Option<i64>, _>("parent_pid")?
            .map(|value| {
                u32::try_from(value).map_err(|_| {
                    StoreError::Validation("process parent pid is outside u32".to_string())
                })
            })
            .transpose()?,
        started_at: row
            .try_get::<Option<i64>, _>("started_at_ms")?
            .and_then(rfc3339_from_ms),
        gpu_percent: row.try_get("gpu_percent")?,
        swap_bytes: optional_u64(row, "swap_bytes")?,
        cpu_rank: optional_rank(row, "cpu_rank")?,
        memory_rank: optional_rank(row, "memory_rank")?,
    })
}

/// A process row as a history read returns it, seen only through its ranks,
/// so the one read-time rule below serves both shapes the store hands out.
trait StoredProcessRanks {
    /// The row's `rank` column: its ordinal within the capture.
    fn stored_rank(&self) -> i64;
    /// Whether the row is a member of the CPU list or the memory list.
    fn has_a_list_rank(&self) -> bool;
    fn set_cpu_rank(&mut self, rank: i64) -> Result<(), StoreError>;
}

/// A `ProcessSnapshot` with the `rank` column it was read at; the snapshot
/// type has no field for it.
struct StoredProcessSnapshot {
    rank: i64,
    process: ProcessSnapshot,
}

impl StoredProcessRanks for StoredProcessSnapshot {
    fn stored_rank(&self) -> i64 {
        self.rank
    }

    fn has_a_list_rank(&self) -> bool {
        self.process.cpu_rank.is_some() || self.process.memory_rank.is_some()
    }

    fn set_cpu_rank(&mut self, rank: i64) -> Result<(), StoreError> {
        self.process.cpu_rank = Some(
            u32::try_from(rank)
                .map_err(|_| StoreError::Validation("process rank is outside u32".to_string()))?,
        );
        Ok(())
    }
}

impl StoredProcessRanks for HistoryProcessSample {
    fn stored_rank(&self) -> i64 {
        self.rank
    }

    fn has_a_list_rank(&self) -> bool {
        self.cpu_rank.is_some() || self.memory_rank.is_some()
    }

    fn set_cpu_rank(&mut self, rank: i64) -> Result<(), StoreError> {
        self.cpu_rank = Some(rank);
        Ok(())
    }
}

/// The read-time rule of ADR 0037, and the only place it lives: a capture in
/// which NO row has a `cpu_rank` or a `memory_rank` was written by a writer
/// that knew one list only, the top N by CPU in CPU order, so each row's
/// `rank` is its CPU position and is returned as its `cpu_rank`.
///
/// That is every capture a pre-0.14 daemon writes into a file a newer binary
/// has already migrated (its ten-column INSERT leaves the three v6 columns
/// NULL), and every capture stored from a snapshot that carried no ranks.
///
/// A capture in which at least one row has a rank is returned exactly as
/// stored, including any row of it that has none: a v6 writer produced it,
/// and what an unranked row beside ranked ones means is not known. Nothing is
/// written back; the rows on disk keep their NULLs.
///
/// `capture` must be every row the read returned for one `captured_at_ms`.
fn read_unranked_capture_as_cpu_list<P: StoredProcessRanks>(
    capture: &mut [P],
) -> Result<(), StoreError> {
    if capture.iter().any(P::has_a_list_rank) {
        return Ok(());
    }
    for process in capture {
        process.set_cpu_rank(process.stored_rank())?;
    }
    Ok(())
}

fn stored_process_snapshot_from_row(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<StoredProcessSnapshot, StoreError> {
    Ok(StoredProcessSnapshot {
        rank: row.try_get("rank")?,
        process: process_snapshot_from_row(row)?,
    })
}

/// One capture's rows, in `rank` order, as the snapshots a history sample
/// carries.
fn history_process_snapshots(
    mut capture: Vec<StoredProcessSnapshot>,
) -> Result<Vec<ProcessSnapshot>, StoreError> {
    read_unranked_capture_as_cpu_list(&mut capture)?;
    Ok(capture.into_iter().map(|row| row.process).collect())
}

/// A stored list position. NULL means "not in that list" (or, for a row older
/// than schema v6, "not recorded"); a value outside `u32` is a corrupt row and
/// is refused rather than wrapped.
fn optional_rank(
    row: &sqlx::sqlite::SqliteRow,
    column: &'static str,
) -> Result<Option<u32>, StoreError> {
    row.try_get::<Option<i64>, _>(column)?
        .map(|value| {
            u32::try_from(value)
                .map_err(|_| StoreError::Validation(format!("process {column} is outside u32")))
        })
        .transpose()
}

fn volume_snapshot_from_row(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<(i64, FilesystemSnapshot), StoreError> {
    let volume_id: i64 = row.try_get("volume_id")?;
    Ok((
        volume_id,
        FilesystemSnapshot {
            filesystem: row.try_get("filesystem")?,
            fs_type: row.try_get("fs_type")?,
            size_bytes: from_i64(row.try_get("size_bytes")?, "filesystem size bytes")?,
            used_bytes: from_i64(row.try_get("used_bytes")?, "filesystem used bytes")?,
            available_bytes: from_i64(
                row.try_get("available_bytes")?,
                "filesystem available bytes",
            )?,
            used_percent: row.try_get("used_percent")?,
            mount: String::new(),
            read_only: false,
            inode_used_percent: row.try_get("inode_used_percent")?,
            inode_used: row
                .try_get::<Option<i64>, _>("inode_used")?
                .map(|value| from_i64(value, "filesystem inode used"))
                .transpose()?,
            inode_total: row
                .try_get::<Option<i64>, _>("inode_total")?
                .map(|value| from_i64(value, "filesystem inode total"))
                .transpose()?,
        },
    ))
}

async fn read_tier_bucket_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    tier: Tier,
    bucket_start_ms: i64,
) -> Result<Option<TierBucket>, StoreError> {
    if tier == Tier::L1 {
        return Err(StoreError::Validation(
            "Tier::L1 cannot be queried by rollup bucket_start_ms".to_string(),
        ));
    }
    let sql = format!(
        r#"
        SELECT bucket_start_ms, first_captured_at_ms, newest_captured_at_ms, sample_count,
               avg_cpu_usage_percent,
               COALESCE(min_cpu_usage_percent, avg_cpu_usage_percent) AS min_cpu_usage_percent,
               max_cpu_usage_percent,
               avg_memory_used_percent,
               COALESCE(min_memory_used_percent, avg_memory_used_percent) AS min_memory_used_percent,
               max_memory_used_percent,
               avg_swap_used_percent,
               COALESCE(min_swap_used_percent, avg_swap_used_percent) AS min_swap_used_percent,
               max_swap_used_percent,
               avg_load_percent,
               COALESCE(min_load_percent, avg_load_percent) AS min_load_percent,
               max_load_percent,
               avg_root_used_percent,
               COALESCE(min_root_used_percent, avg_root_used_percent) AS min_root_used_percent,
               COALESCE(max_root_used_percent, avg_root_used_percent) AS max_root_used_percent
        FROM {}
        WHERE bucket_start_ms = ?
        "#,
        tier.table()
    );
    let row = sqlx::query(AssertSqlSafe(sql))
        .bind(bucket_start_ms)
        .fetch_optional(&mut **transaction)
        .await?;
    row.map(tier_bucket_from_row).transpose()
}

async fn upsert_tier_bucket_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    tier: Tier,
    bucket: &TierBucket,
) -> Result<(), StoreError> {
    if tier == Tier::L1 {
        return Err(StoreError::Validation(
            "Tier::L1 is written through insert_snapshot, not upsert_tier_bucket".to_string(),
        ));
    }
    let sql = format!(
        r#"
        INSERT INTO {} (
          bucket_start_ms, first_captured_at_ms, newest_captured_at_ms, sample_count,
          avg_cpu_usage_percent, min_cpu_usage_percent, max_cpu_usage_percent,
          avg_memory_used_percent, min_memory_used_percent, max_memory_used_percent,
          avg_swap_used_percent, min_swap_used_percent, max_swap_used_percent,
          avg_load_percent, min_load_percent, max_load_percent,
          avg_root_used_percent, min_root_used_percent, max_root_used_percent
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(bucket_start_ms) DO UPDATE SET
          first_captured_at_ms = excluded.first_captured_at_ms,
          newest_captured_at_ms = excluded.newest_captured_at_ms,
          sample_count = excluded.sample_count,
          avg_cpu_usage_percent = excluded.avg_cpu_usage_percent,
          min_cpu_usage_percent = excluded.min_cpu_usage_percent,
          max_cpu_usage_percent = excluded.max_cpu_usage_percent,
          avg_memory_used_percent = excluded.avg_memory_used_percent,
          min_memory_used_percent = excluded.min_memory_used_percent,
          max_memory_used_percent = excluded.max_memory_used_percent,
          avg_swap_used_percent = excluded.avg_swap_used_percent,
          min_swap_used_percent = excluded.min_swap_used_percent,
          max_swap_used_percent = excluded.max_swap_used_percent,
          avg_load_percent = excluded.avg_load_percent,
          min_load_percent = excluded.min_load_percent,
          max_load_percent = excluded.max_load_percent,
          avg_root_used_percent = excluded.avg_root_used_percent,
          min_root_used_percent = excluded.min_root_used_percent,
          max_root_used_percent = excluded.max_root_used_percent
        "#,
        tier.table()
    );
    sqlx::query(AssertSqlSafe(sql))
        .bind(bucket.bucket_start_ms)
        .bind(bucket.first_captured_at_ms)
        .bind(bucket.newest_captured_at_ms)
        .bind(bucket.sample_count)
        .bind(bucket.cpu.avg)
        .bind(bucket.cpu.min)
        .bind(bucket.cpu.max)
        .bind(bucket.memory.avg)
        .bind(bucket.memory.min)
        .bind(bucket.memory.max)
        .bind(bucket.swap.avg)
        .bind(bucket.swap.min)
        .bind(bucket.swap.max)
        .bind(bucket.load.avg)
        .bind(bucket.load.min)
        .bind(bucket.load.max)
        .bind(bucket.root_used.map(|stat| stat.avg))
        .bind(bucket.root_used.map(|stat| stat.min))
        .bind(bucket.root_used.map(|stat| stat.max))
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

async fn rebuild_rollup_bucket_on(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    bucket_start_ms: i64,
) -> Result<(), StoreError> {
    let bucket_end_ms = bucket_start_ms.saturating_add(60_000);
    let row = sqlx::query(
        r#"
        SELECT
          COUNT(*) AS sample_count,
          MIN(captured_at_ms) AS first_captured_at_ms,
          MAX(captured_at_ms) AS newest_captured_at_ms,
          AVG(cpu_usage_percent) AS avg_cpu_usage_percent,
          MIN(cpu_usage_percent) AS min_cpu_usage_percent,
          MAX(cpu_usage_percent) AS max_cpu_usage_percent,
          AVG(memory_used_percent) AS avg_memory_used_percent,
          MIN(memory_used_percent) AS min_memory_used_percent,
          MAX(memory_used_percent) AS max_memory_used_percent,
          AVG(swap_used_percent) AS avg_swap_used_percent,
          MIN(swap_used_percent) AS min_swap_used_percent,
          MAX(swap_used_percent) AS max_swap_used_percent,
          AVG(load_percent) AS avg_load_percent,
          MIN(load_percent) AS min_load_percent,
          MAX(load_percent) AS max_load_percent,
          AVG(root_used_percent) AS avg_root_used_percent,
          MIN(root_used_percent) AS min_root_used_percent,
          MAX(root_used_percent) AS max_root_used_percent
        FROM metric_samples
        WHERE captured_at_ms >= ? AND captured_at_ms < ?
        "#,
    )
    .bind(bucket_start_ms)
    .bind(bucket_end_ms)
    .fetch_one(&mut **transaction)
    .await?;

    let sample_count = row.try_get::<i64, _>("sample_count")?;
    if sample_count == 0 {
        sqlx::query("DELETE FROM metric_rollups_1m WHERE bucket_start_ms = ?")
            .bind(bucket_start_ms)
            .execute(&mut **transaction)
            .await?;
        return Ok(());
    }

    sqlx::query(
        r#"
        INSERT INTO metric_rollups_1m (
          bucket_start_ms,
          first_captured_at_ms,
          newest_captured_at_ms,
          sample_count,
          avg_cpu_usage_percent,
          min_cpu_usage_percent,
          max_cpu_usage_percent,
          avg_memory_used_percent,
          min_memory_used_percent,
          max_memory_used_percent,
          avg_swap_used_percent,
          min_swap_used_percent,
          max_swap_used_percent,
          avg_load_percent,
          min_load_percent,
          max_load_percent,
          avg_root_used_percent,
          min_root_used_percent,
          max_root_used_percent
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(bucket_start_ms) DO UPDATE SET
          first_captured_at_ms = excluded.first_captured_at_ms,
          newest_captured_at_ms = excluded.newest_captured_at_ms,
          sample_count = excluded.sample_count,
          avg_cpu_usage_percent = excluded.avg_cpu_usage_percent,
          min_cpu_usage_percent = excluded.min_cpu_usage_percent,
          max_cpu_usage_percent = excluded.max_cpu_usage_percent,
          avg_memory_used_percent = excluded.avg_memory_used_percent,
          min_memory_used_percent = excluded.min_memory_used_percent,
          max_memory_used_percent = excluded.max_memory_used_percent,
          avg_swap_used_percent = excluded.avg_swap_used_percent,
          min_swap_used_percent = excluded.min_swap_used_percent,
          max_swap_used_percent = excluded.max_swap_used_percent,
          avg_load_percent = excluded.avg_load_percent,
          min_load_percent = excluded.min_load_percent,
          max_load_percent = excluded.max_load_percent,
          avg_root_used_percent = excluded.avg_root_used_percent,
          min_root_used_percent = excluded.min_root_used_percent,
          max_root_used_percent = excluded.max_root_used_percent
        "#,
    )
    .bind(bucket_start_ms)
    .bind(row.try_get::<i64, _>("first_captured_at_ms")?)
    .bind(row.try_get::<i64, _>("newest_captured_at_ms")?)
    .bind(sample_count)
    .bind(row.try_get::<f64, _>("avg_cpu_usage_percent")?)
    .bind(row.try_get::<f64, _>("min_cpu_usage_percent")?)
    .bind(row.try_get::<f64, _>("max_cpu_usage_percent")?)
    .bind(row.try_get::<f64, _>("avg_memory_used_percent")?)
    .bind(row.try_get::<f64, _>("min_memory_used_percent")?)
    .bind(row.try_get::<f64, _>("max_memory_used_percent")?)
    .bind(row.try_get::<f64, _>("avg_swap_used_percent")?)
    .bind(row.try_get::<f64, _>("min_swap_used_percent")?)
    .bind(row.try_get::<f64, _>("max_swap_used_percent")?)
    .bind(row.try_get::<f64, _>("avg_load_percent")?)
    .bind(row.try_get::<f64, _>("min_load_percent")?)
    .bind(row.try_get::<f64, _>("max_load_percent")?)
    .bind(row.try_get::<Option<f64>, _>("avg_root_used_percent")?)
    .bind(row.try_get::<Option<f64>, _>("min_root_used_percent")?)
    .bind(row.try_get::<Option<f64>, _>("max_root_used_percent")?)
    .execute(&mut **transaction)
    .await?;

    Ok(())
}

fn tier_bucket_from_row(row: sqlx::sqlite::SqliteRow) -> Result<TierBucket, StoreError> {
    let stat =
        |avg: &'static str, min: &'static str, max: &'static str| -> Result<Stat, StoreError> {
            Ok(Stat {
                avg: row.try_get(avg)?,
                min: row.try_get(min)?,
                max: row.try_get(max)?,
            })
        };
    let root_used = row
        .try_get::<Option<f64>, _>("avg_root_used_percent")?
        .map(|avg| {
            Ok::<Stat, StoreError>(Stat {
                avg,
                min: row
                    .try_get::<Option<f64>, _>("min_root_used_percent")?
                    .unwrap_or(avg),
                max: row
                    .try_get::<Option<f64>, _>("max_root_used_percent")?
                    .unwrap_or(avg),
            })
        })
        .transpose()?;
    Ok(TierBucket {
        bucket_start_ms: row.try_get("bucket_start_ms")?,
        first_captured_at_ms: row.try_get("first_captured_at_ms")?,
        newest_captured_at_ms: row.try_get("newest_captured_at_ms")?,
        sample_count: row.try_get("sample_count")?,
        cpu: stat(
            "avg_cpu_usage_percent",
            "min_cpu_usage_percent",
            "max_cpu_usage_percent",
        )?,
        memory: stat(
            "avg_memory_used_percent",
            "min_memory_used_percent",
            "max_memory_used_percent",
        )?,
        swap: stat(
            "avg_swap_used_percent",
            "min_swap_used_percent",
            "max_swap_used_percent",
        )?,
        load: stat("avg_load_percent", "min_load_percent", "max_load_percent")?,
        root_used,
    })
}

fn history_point_from_bucket(bucket: TierBucket, source: HistoryPointSource) -> HistoryPoint {
    HistoryPoint {
        captured_at_ms: bucket.newest_captured_at_ms,
        source,
        sample_count: bucket.sample_count,
        cpu_usage_percent: bucket.cpu.avg,
        memory_used_percent: bucket.memory.avg,
        swap_used_percent: bucket.swap.avg,
        load_percent: bucket.load.avg,
        root_used_percent: bucket.root_used.map(|stat| stat.avg),
    }
}

fn row_to_marker(row: sqlx::sqlite::SqliteRow) -> Result<HistoryMarker, StoreError> {
    let details_json = row.try_get::<String, _>("details_json")?;
    Ok(HistoryMarker {
        occurred_at_ms: row.try_get::<i64, _>("occurred_at_ms")?,
        marker_type: HistoryMarkerType::from_storage(&row.try_get::<String, _>("marker_type")?)?,
        label: row.try_get::<String, _>("label")?,
        details: serde_json::from_str(&details_json)?,
    })
}

fn to_i64(value: impl TryInto<i64>, field: &'static str) -> Result<i64, StoreError> {
    value
        .try_into()
        .map_err(|_| StoreError::IntegerOverflow { field })
}

fn started_at_ms_from_rfc3339(text: Option<&str>) -> Option<i64> {
    let parsed = OffsetDateTime::parse(text?, &Rfc3339).ok()?;
    i64::try_from(parsed.unix_timestamp_nanos() / 1_000_000).ok()
}

fn rfc3339_from_ms(ms: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms).saturating_mul(1_000_000))
        .ok()?
        .format(&Rfc3339)
        .ok()
}

fn now_ms() -> i64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    millis.min(i64::MAX as u128) as i64
}

pub(crate) fn validate_one_of(
    field: &str,
    value: &str,
    allowed: &[&str],
) -> Result<(), StoreError> {
    if allowed.contains(&value) {
        return Ok(());
    }
    Err(StoreError::Validation(format!(
        "{field} must be one of {}",
        allowed.join(", ")
    )))
}

pub(crate) fn validate_range(
    field: &str,
    value: i64,
    min: i64,
    max: i64,
) -> Result<(), StoreError> {
    if (min..=max).contains(&value) {
        return Ok(());
    }
    Err(StoreError::Validation(format!(
        "{field} must be between {min} and {max}"
    )))
}

fn validate_threshold_pair(field: &str, warn: i64, critical: i64) -> Result<(), StoreError> {
    if warn <= critical {
        return Ok(());
    }
    Err(StoreError::Validation(format!(
        "{field} warning threshold must be less than or equal to critical threshold"
    )))
}

/// TinyTop's canonical normalized one-minute load percentage.
///
/// Exporters reuse this helper so stored history and outbound telemetry cannot
/// drift on zero-core handling or the 0–100 clamp.
pub fn load_percent(snapshot: &SystemSnapshot) -> f64 {
    if snapshot.cpu.cores == 0 {
        0.0
    } else {
        ((snapshot.load.one / snapshot.cpu.cores as f64) * 100.0).clamp(0.0, 100.0)
    }
}

fn bucket_start_ms(captured_at_ms: i64) -> i64 {
    captured_at_ms.div_euclid(60_000).saturating_mul(60_000)
}

fn format_duration_short(duration_ms: i64) -> String {
    let total_seconds = duration_ms.saturating_div(1_000).max(0);
    if total_seconds < 60 {
        return format!("{total_seconds}s");
    }
    let total_minutes = total_seconds / 60;
    if total_minutes < 60 {
        return format!("{total_minutes}m");
    }
    let total_hours = total_minutes / 60;
    if total_hours < 24 {
        return format!("{total_hours}h");
    }
    format!("{}d", total_hours / 24)
}

fn default_target_database_bytes() -> i64 {
    128 * 1024 * 1024
}

fn default_cpu_critical() -> i64 {
    95
}

fn default_memory_critical() -> i64 {
    95
}

fn default_disk_critical() -> i64 {
    95
}

fn default_load_warn() -> i64 {
    80
}

fn default_load_critical() -> i64 {
    100
}

fn default_pressure_warn() -> i64 {
    10
}

fn default_pressure_critical() -> i64 {
    25
}

fn default_runtime_mode() -> String {
    "full".to_string()
}

fn default_layout_mode() -> String {
    "standard".to_string()
}

fn default_section_enabled() -> bool {
    true
}

#[cfg(test)]
mod thermal_store_tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    use serde_json::json;
    use sqlx::SqlitePool;
    use tinytop_types::{SensorKind, SensorReading};

    use super::*;
    use crate::{
        maintenance::{LadderConfig, maintain_with_config},
        settings_transfer::{MAX_CONFIG_VERSION, export_document, plan_import},
    };

    const DAY_MS: i64 = 86_400_000;
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDatabase {
        dir: PathBuf,
        url: String,
    }

    impl TempDatabase {
        fn new(label: &str) -> Self {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time follows epoch")
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "hexe-thermal-store-{label}-{stamp}-{}",
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("fixture directory");
            Self {
                url: format!("sqlite://{}", dir.join("history.sqlite").display()),
                dir,
            }
        }

        async fn store(&self) -> SqliteHistoryStore {
            SqliteHistoryStore::connect(&self.url)
                .await
                .expect("fixture store")
        }

        async fn pool(&self) -> SqlitePool {
            SqlitePool::connect(&self.url)
                .await
                .expect("verification pool")
        }
    }

    impl Drop for TempDatabase {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.dir).ok();
        }
    }

    fn sensor(stable_id: &str, label: &str, value: f64) -> SensorReading {
        SensorReading {
            stable_id: stable_id.to_string(),
            chip: "coretemp".to_string(),
            kind: SensorKind::Temp,
            label: label.to_string(),
            value,
            max: Some(105.0),
            crit: Some(105.0),
        }
    }

    fn snapshot(sensors: Vec<SensorReading>) -> SystemSnapshot {
        let mut snapshot: SystemSnapshot = serde_json::from_value(json!({
            "timestamp": "2026-08-30T12:00:00Z",
            "identity": {
                "hostname": "fixture-host",
                "platform": "linux",
                "arch": "x86_64",
                "distro": "Fixture Linux",
                "kernel": "6.8.0",
                "runtime": {"kind": "Linux", "confidence": "high", "reason": "fixture"},
                "uptimeSeconds": 1
            },
            "cpu": {"usagePercent": 10.0, "cores": 4},
            "memory": {
                "totalBytes": 100, "availableBytes": 50, "usedBytes": 50,
                "usedPercent": 50.0
            },
            "swap": {
                "totalBytes": 0, "freeBytes": 0, "usedBytes": 0,
                "usedPercent": 0.0
            },
            "load": {"one": 0.1, "five": 0.1, "fifteen": 0.1},
            "pressure": {"cpu": {}, "memory": {}, "io": {}},
            "filesystems": [],
            "processes": []
        }))
        .expect("snapshot fixture");
        snapshot.sensors = sensors;
        snapshot
    }

    async fn count(pool: &SqlitePool, table: &str) -> i64 {
        let query = match table {
            "metric_samples" => "SELECT COUNT(*) FROM metric_samples",
            "sensor_dim" => "SELECT COUNT(*) FROM sensor_dim",
            "sensor_samples" => "SELECT COUNT(*) FROM sensor_samples",
            other => panic!("unsupported table {other}"),
        };
        sqlx::query_scalar(query)
            .fetch_one(pool)
            .await
            .expect("row count")
    }

    #[tokio::test]
    async fn sensor_rows_are_interned_then_reused() {
        // Break caught: a stable sensor creates a new dimension row per fast tick.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        for captured_at_ms in [1_000, 2_500] {
            store
                .insert_snapshot(
                    captured_at_ms,
                    &snapshot(vec![sensor("hwmon-coretemp-0-temp1", "Package id 0", 55.0)]),
                )
                .await
                .expect("thermal tick");
        }
        assert_eq!(count(&store.pool, "sensor_dim").await, 1);
        assert_eq!(count(&store.pool, "sensor_samples").await, 2);
    }

    #[tokio::test]
    async fn sensor_ids_survive_a_reconnect() {
        // Break caught: the sensor cache is not primed and reconnect forks the dimension.
        let fixture = TempDatabase::new("reconnect");
        let store = fixture.store().await;
        store
            .insert_snapshot(
                1_000,
                &snapshot(vec![sensor("hwmon-coretemp-0-temp1", "Package id 0", 55.0)]),
            )
            .await
            .expect("first tick");
        let pool = fixture.pool().await;
        let before: i64 = sqlx::query_scalar("SELECT sensor_id FROM sensor_dim")
            .fetch_one(&pool)
            .await
            .expect("sensor id before reconnect");
        pool.close().await;
        store.close().await.expect("close first store");

        let store = fixture.store().await;
        store
            .insert_snapshot(
                2_500,
                &snapshot(vec![sensor("hwmon-coretemp-0-temp1", "Package id 0", 56.0)]),
            )
            .await
            .expect("second tick");
        let pool = fixture.pool().await;
        let after: i64 = sqlx::query_scalar("SELECT sensor_id FROM sensor_dim")
            .fetch_one(&pool)
            .await
            .expect("sensor id after reconnect");
        assert_eq!(after, before);
        assert_eq!(count(&pool, "sensor_dim").await, 1);
    }

    #[tokio::test]
    async fn sensor_last_seen_is_minute_bounded_and_refreshes_metadata() {
        // Break caught: every tick dirties the dimension page or metadata never refreshes.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        store
            .insert_snapshot(
                0,
                &snapshot(vec![sensor("hwmon-coretemp-0-temp1", "Package id 0", 55.0)]),
            )
            .await
            .expect("first tick");
        let mut within_minute = sensor("hwmon-coretemp-0-temp1", "Renamed too early", 56.0);
        within_minute.max = Some(100.0);
        store
            .insert_snapshot(59_000, &snapshot(vec![within_minute]))
            .await
            .expect("within-minute tick");
        let row: (i64, String, Option<f64>) =
            sqlx::query_as("SELECT last_seen_ms, label, max_c FROM sensor_dim")
                .fetch_one(&store.pool)
                .await
                .expect("dimension before minute");
        assert_eq!(row, (0, "Package id 0".to_string(), Some(105.0)));

        let mut after_minute = sensor("hwmon-coretemp-0-temp1", "Package", 57.0);
        after_minute.max = Some(91.0);
        after_minute.crit = Some(103.0);
        store
            .insert_snapshot(61_000, &snapshot(vec![after_minute]))
            .await
            .expect("after-minute tick");
        let row: (i64, String, Option<f64>, Option<f64>) =
            sqlx::query_as("SELECT last_seen_ms, label, max_c, crit_c FROM sensor_dim")
                .fetch_one(&store.pool)
                .await
                .expect("dimension after minute");
        assert_eq!(
            row,
            (61_000, "Package".to_string(), Some(91.0), Some(103.0))
        );
    }

    #[tokio::test]
    async fn sensor_rows_prune_at_l1_but_dimension_survives() {
        // Break caught: maintenance skips thermal rows or deletes their stable dimension.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        for captured_at_ms in [0, 100] {
            store
                .insert_snapshot(
                    captured_at_ms,
                    &snapshot(vec![sensor("hwmon-coretemp-0-temp1", "Package id 0", 55.0)]),
                )
                .await
                .expect("thermal tick");
        }
        let config = LadderConfig {
            l1_keep_ms: 50,
            l2_keep_ms: 365 * DAY_MS,
            l3: None,
            l4: None,
            detail_interval_ms: 60_000,
            process_fast_keep_ms: DAY_MS,
            poll_interval_ms: 1_500,
        };
        let report = maintain_with_config(&store, &config, 100)
            .await
            .expect("maintenance");
        assert_eq!(report.sensor_rows, 1);
        assert_eq!(count(&store.pool, "sensor_samples").await, 1);
        assert_eq!(count(&store.pool, "sensor_dim").await, 1);
    }

    #[tokio::test]
    async fn would_delete_counts_sensor_rows() {
        // Break caught: shrinking L1 silently omits thermal rows from the import preview.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        store
            .insert_snapshot(
                0,
                &snapshot(vec![sensor("hwmon-coretemp-0-temp1", "Package id 0", 55.0)]),
            )
            .await
            .expect("thermal tick");
        let mut candidate = DashboardSettings::default();
        candidate.retention_ladder.l1.keep_days = 3;
        let document = json!({
            "tinytopConfigVersion": MAX_CONFIG_VERSION,
            "exportedAtMs": 1,
            "agentVersion": "test",
            "settings": candidate
        });
        let plan = plan_import(&store, &document, 4 * DAY_MS)
            .await
            .expect("import plan");
        assert!(plan.valid, "{:?}", plan.errors);
        assert_eq!(plan.would_delete.sensor_sample_rows, 1);
    }

    #[tokio::test]
    async fn empty_sensors_write_no_sensor_rows() {
        // Break caught: absence locks the sensor cache or creates placeholder rows.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        let cache = Arc::clone(&store.sensor_dim);
        std::thread::spawn(move || {
            let _guard = cache.lock().expect("sensor cache lock");
            panic!("poison sensor cache for empty-path proof");
        })
        .join()
        .expect_err("fixture thread should poison the cache");
        store
            .insert_snapshot(1_000, &snapshot(Vec::new()))
            .await
            .expect("sensorless tick");
        assert_eq!(count(&store.pool, "sensor_dim").await, 0);
        assert_eq!(count(&store.pool, "sensor_samples").await, 0);
    }

    #[tokio::test]
    async fn empty_stable_id_is_refused_without_rows() {
        // Break caught: malformed readings collapse into one empty-id dimension.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        let error = store
            .insert_snapshot(1_000, &snapshot(vec![sensor("", "Package id 0", 55.0)]))
            .await
            .expect_err("empty stableId must be refused");
        assert_eq!(
            error.to_string(),
            "sensor reading carries an empty stableId"
        );
        assert_eq!(count(&store.pool, "metric_samples").await, 0);
        assert_eq!(count(&store.pool, "sensor_dim").await, 0);
        assert_eq!(count(&store.pool, "sensor_samples").await, 0);
    }

    #[tokio::test]
    async fn stored_sensor_readings_come_back_in_history() {
        // Break caught: readings are written every tick but history returns none.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        let package = sensor("hwmon-coretemp-0-temp1", "Package id 0", 55.5);
        let mut fan = sensor("hwmon-coretemp-0-fan1", "CPU fan", 1_200.0);
        fan.kind = SensorKind::Fan;
        fan.max = None;
        fan.crit = None;
        store
            .insert_snapshot(1_000, &snapshot(vec![package.clone(), fan.clone()]))
            .await
            .expect("thermal tick");
        store
            .insert_snapshot(2_000, &snapshot(Vec::new()))
            .await
            .expect("sensorless tick");

        let samples = store
            .read_history(HistoryQuery {
                since_ms: None,
                until_ms: None,
                limit: Some(10),
            })
            .await
            .expect("history");
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].snapshot.sensors, [package, fan]);
        assert!(samples[1].snapshot.sensors.is_empty());
    }

    #[tokio::test]
    async fn a_sensor_kind_from_a_newer_version_is_left_out_of_history() {
        // Break caught: one unknown kind makes every history read fail.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        let known = sensor("a-temp", "Package id 0", 55.5);
        let newer = sensor("b-humidity", "Case", 40.0);
        store
            .insert_snapshot(1_000, &snapshot(vec![known.clone(), newer]))
            .await
            .expect("thermal tick");
        sqlx::query("UPDATE sensor_dim SET kind = 'humidity' WHERE stable_id = 'b-humidity'")
            .execute(&store.pool)
            .await
            .expect("a row from a newer version");

        let query = HistoryQuery {
            since_ms: None,
            until_ms: None,
            limit: Some(1),
        };
        let samples = store.read_history(query).await.expect("history");
        assert_eq!(samples[0].snapshot.sensors, std::slice::from_ref(&known));
        // The limit counts readings that can be returned.
        let sensors = store
            .read_history_sensors(query, None)
            .await
            .expect("sensor history");
        assert_eq!(sensors.len(), 1);
        assert_eq!(sensors[0].reading, known);

        let coverage = store
            .history_coverage(&DashboardSettings::default())
            .await
            .expect("coverage");
        let thermal = serde_json::to_value(coverage.thermal.expect("thermal")).expect("JSON");
        assert_eq!(thermal["unknownKindSensors"], 1);
    }

    #[tokio::test]
    async fn a_hub_does_not_get_a_sensor_kind_that_history_leaves_out() {
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        let sensors = vec![
            sensor("a-temp", "Package id 0", 55.5),
            sensor("b-humidity", "Case", 40.0),
        ];
        store
            .insert_snapshot(1_000, &snapshot(sensors))
            .await
            .expect("thermal tick");
        sqlx::query("UPDATE sensor_dim SET kind = 'humidity' WHERE stable_id = 'b-humidity'")
            .execute(&store.pool)
            .await
            .expect("a row from a newer version");
        let described = store.read_sensor_descriptions().await.expect("sensors");
        assert_eq!(described.len(), 1);
        assert_eq!(described[0].stable_id, "a-temp");
    }

    #[tokio::test]
    async fn sensor_history_filters_by_sensor_and_time_and_keeps_the_newest() {
        // Break caught: the sensor route ignores a bound, or drops the newest rows.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        for (at, value) in [(1_000, 50.0), (2_000, 60.0), (3_000, 70.0)] {
            store
                .insert_snapshot(
                    at,
                    &snapshot(vec![
                        sensor("hwmon-coretemp-0-temp1", "Package id 0", value),
                        sensor("hwmon-coretemp-0-temp2", "Core 0", value - 5.0),
                    ]),
                )
                .await
                .expect("thermal tick");
        }
        let read = async |since_ms, until_ms, limit, id| {
            store
                .read_history_sensors(
                    HistoryQuery {
                        since_ms,
                        until_ms,
                        limit,
                    },
                    id,
                )
                .await
                .expect("sensor history")
                .into_iter()
                .map(|sample| (sample.captured_at_ms, sample.reading.value))
                .collect::<Vec<_>>()
        };

        assert_eq!(read(None, None, None, None).await.len(), 6);
        assert_eq!(
            read(None, None, None, Some("hwmon-coretemp-0-temp1")).await,
            [(1_000, 50.0), (2_000, 60.0), (3_000, 70.0)]
        );
        assert_eq!(
            read(
                Some(2_000),
                Some(2_000),
                None,
                Some("hwmon-coretemp-0-temp2")
            )
            .await,
            [(2_000, 55.0)]
        );
        assert_eq!(
            read(None, None, Some(1), Some("hwmon-coretemp-0-temp1")).await,
            [(3_000, 70.0)]
        );
        assert!(
            read(None, None, None, Some("no-such-sensor"))
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn sensor_values_never_appear_in_coverage_stats_or_export() {
        // Break caught: a raw thermal value escapes the sample table through metadata APIs.
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("store");
        store
            .insert_snapshot(
                1_000,
                &snapshot(vec![sensor(
                    "hwmon-coretemp-0-temp1",
                    "Package id 0",
                    77.25,
                )]),
            )
            .await
            .expect("thermal tick");
        let mut settings = DashboardSettings::default();
        settings.thermal.enabled = true;
        let coverage_json =
            serde_json::to_string(&store.history_coverage(&settings).await.expect("coverage"))
                .expect("coverage JSON");
        let stats_json =
            serde_json::to_string(&store.stats().await.expect("stats")).expect("stats JSON");
        let export_json =
            serde_json::to_string(&export_document(&settings, 2_000, "test")).expect("export JSON");
        for (surface, value) in [
            ("coverage", coverage_json),
            ("db stats", stats_json),
            ("export", export_json),
        ] {
            assert!(!value.contains("77.25"), "value escaped through {surface}");
        }
    }
}
