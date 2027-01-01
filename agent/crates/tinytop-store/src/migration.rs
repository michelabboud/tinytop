use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sqlx::{Connection, Sqlite, SqliteConnection, SqlitePool, Transaction};
use tinytop_types::SystemSnapshot;

use crate::{MAX_TOP_PROCESS_COUNT, StoreError, backup::StagedBackup, disk};

pub const SCHEMA_VERSION: i64 = 8;

/// Historical v0→v1 JSON retention window.
///
/// Schema v3 removes the configurable JSON tier, but v0 files must still pass
/// through the loss-bounded v1 shape before the atomic v2→v3 typed backfill.
const V0_JSON_KEEP_MS: i64 = 60 * 60 * 1_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationReport {
    pub from: i64,
    pub to: i64,
    pub pre_image_path: Option<PathBuf>,
    pub samples_kept: i64,
    pub json_rows_kept: i64,
    pub bytes_before: i64,
    pub vacuumed_at_ms: Option<i64>,
    pub bytes_after: Option<i64>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MigrationAudit {
    #[serde(flatten)]
    report: MigrationReport,
    started_at_ms: i64,
}

#[doc(hidden)]
pub const CREATE_SCHEMA_V1_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS metric_samples (
  sample_id INTEGER PRIMARY KEY,
  captured_at_ms INTEGER NOT NULL UNIQUE,
  snapshot_timestamp TEXT NOT NULL,
  hostname TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  cpu_usage_percent REAL NOT NULL,
  cpu_cores INTEGER NOT NULL,
  memory_used_percent REAL NOT NULL,
  memory_used_bytes INTEGER NOT NULL,
  memory_total_bytes INTEGER NOT NULL,
  swap_used_percent REAL NOT NULL,
  swap_used_bytes INTEGER NOT NULL,
  swap_total_bytes INTEGER NOT NULL,
  load_one REAL NOT NULL,
  load_five REAL NOT NULL,
  load_fifteen REAL NOT NULL,
  load_percent REAL NOT NULL,
  runnable_threads INTEGER NOT NULL,
  total_threads INTEGER NOT NULL,
  root_used_percent REAL,
  snapshot_json TEXT
);

CREATE INDEX IF NOT EXISTS idx_metric_samples_captured_at
  ON metric_samples (captured_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_metric_samples_runtime_captured_at
  ON metric_samples (runtime_kind, captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS app_settings (
  setting_key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS metric_rollups_1m (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_cpu_usage_percent REAL,
  min_memory_used_percent REAL,
  min_swap_used_percent REAL,
  min_load_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_1m_newest
  ON metric_rollups_1m (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS metric_rollups_5m (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  min_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  min_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  min_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  min_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_5m_newest
  ON metric_rollups_5m (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS metric_rollups_1h (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  min_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  min_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  min_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  min_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_1h_newest
  ON metric_rollups_1h (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS history_state (
  state_key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS fs_samples (
  captured_at_ms INTEGER NOT NULL,
  mount TEXT NOT NULL,
  filesystem TEXT NOT NULL,
  fs_type TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  used_bytes INTEGER NOT NULL,
  available_bytes INTEGER NOT NULL,
  used_percent REAL NOT NULL,
  inode_used_percent REAL,
  inode_used INTEGER,
  inode_total INTEGER,
  PRIMARY KEY (captured_at_ms, mount)
);

CREATE INDEX IF NOT EXISTS idx_fs_samples_mount_time
  ON fs_samples (mount, captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS process_samples (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  command TEXT NOT NULL,
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at TEXT,
  PRIMARY KEY (captured_at_ms, rank)
);

CREATE INDEX IF NOT EXISTS idx_process_samples_time
  ON process_samples (captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 1;
"#;

const CREATE_SCHEMA_V2_HEAD_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS metric_samples (
  sample_id INTEGER PRIMARY KEY,
  captured_at_ms INTEGER NOT NULL UNIQUE,
  snapshot_timestamp TEXT NOT NULL,
  hostname TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  cpu_usage_percent REAL NOT NULL,
  cpu_cores INTEGER NOT NULL,
  memory_used_percent REAL NOT NULL,
  memory_used_bytes INTEGER NOT NULL,
  memory_total_bytes INTEGER NOT NULL,
  swap_used_percent REAL NOT NULL,
  swap_used_bytes INTEGER NOT NULL,
  swap_total_bytes INTEGER NOT NULL,
  load_one REAL NOT NULL,
  load_five REAL NOT NULL,
  load_fifteen REAL NOT NULL,
  load_percent REAL NOT NULL,
  runnable_threads INTEGER NOT NULL,
  total_threads INTEGER NOT NULL,
  root_used_percent REAL,
  snapshot_json TEXT
);

CREATE INDEX IF NOT EXISTS idx_metric_samples_captured_at
  ON metric_samples (captured_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_metric_samples_runtime_captured_at
  ON metric_samples (runtime_kind, captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS app_settings (
  setting_key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS metric_rollups_1m (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_cpu_usage_percent REAL,
  min_memory_used_percent REAL,
  min_swap_used_percent REAL,
  min_load_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_1m_newest
  ON metric_rollups_1m (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS metric_rollups_5m (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  min_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  min_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  min_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  min_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_5m_newest
  ON metric_rollups_5m (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS metric_rollups_1h (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  min_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  min_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  min_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  min_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_1h_newest
  ON metric_rollups_1h (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS history_state (
  state_key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS fs_samples (
  captured_at_ms INTEGER NOT NULL,
  mount TEXT NOT NULL,
  filesystem TEXT NOT NULL,
  fs_type TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  used_bytes INTEGER NOT NULL,
  available_bytes INTEGER NOT NULL,
  used_percent REAL NOT NULL,
  inode_used_percent REAL,
  inode_used INTEGER,
  inode_total INTEGER,
  PRIMARY KEY (captured_at_ms, mount)
);

CREATE INDEX IF NOT EXISTS idx_fs_samples_mount_time
  ON fs_samples (mount, captured_at_ms DESC);
"#;

const CREATE_PROCESS_COMMANDS_V2_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_commands (
  command_id INTEGER PRIMARY KEY,
  command TEXT NOT NULL UNIQUE
);
"#;

const CREATE_PROCESS_SAMPLES_FAST_V2_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_samples_fast (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  command_id INTEGER NOT NULL REFERENCES process_commands(command_id),
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at TEXT,
  gpu_percent REAL,
  PRIMARY KEY (captured_at_ms, rank)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_process_samples_fast_command
  ON process_samples_fast (command_id);
"#;

const CREATE_PROCESS_SAMPLES_V2_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_samples (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at TEXT,
  command_id INTEGER REFERENCES process_commands(command_id),
  PRIMARY KEY (captured_at_ms, rank)
);

CREATE INDEX IF NOT EXISTS idx_process_samples_time
  ON process_samples (captured_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_process_samples_command
  ON process_samples (command_id);
"#;

const CREATE_SCHEMA_V2_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 2;
"#;

#[doc(hidden)]
pub const CREATE_SCHEMA_V2_SQL: [&str; 5] = [
    CREATE_SCHEMA_V2_HEAD_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V2_SQL,
    CREATE_PROCESS_SAMPLES_V2_SQL,
    CREATE_SCHEMA_V2_TAIL_SQL,
];

const CREATE_SCHEMA_V3_HEAD_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS host_identity (
  identity_id INTEGER PRIMARY KEY,
  first_seen_ms INTEGER NOT NULL,
  hostname TEXT NOT NULL,
  platform TEXT NOT NULL,
  arch TEXT NOT NULL,
  distro TEXT NOT NULL,
  kernel TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  runtime_confidence TEXT NOT NULL,
  runtime_reason TEXT NOT NULL,
  UNIQUE (
    hostname, platform, arch, distro, kernel,
    runtime_kind, runtime_confidence, runtime_reason
  )
);

CREATE TABLE IF NOT EXISTS fs_mount_events (
  captured_at_ms INTEGER NOT NULL,
  mount TEXT NOT NULL,
  present INTEGER NOT NULL CHECK (present IN (0, 1)),
  PRIMARY KEY (mount, captured_at_ms)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS metric_samples (
  sample_id INTEGER PRIMARY KEY,
  captured_at_ms INTEGER NOT NULL UNIQUE,
  snapshot_timestamp TEXT NOT NULL,
  hostname TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  cpu_usage_percent REAL NOT NULL,
  cpu_cores INTEGER NOT NULL,
  memory_used_percent REAL NOT NULL,
  memory_used_bytes INTEGER NOT NULL,
  memory_total_bytes INTEGER NOT NULL,
  swap_used_percent REAL NOT NULL,
  swap_used_bytes INTEGER NOT NULL,
  swap_total_bytes INTEGER NOT NULL,
  load_one REAL NOT NULL,
  load_five REAL NOT NULL,
  load_fifteen REAL NOT NULL,
  load_percent REAL NOT NULL,
  runnable_threads INTEGER,
  total_threads INTEGER,
  root_used_percent REAL,
  identity_id INTEGER REFERENCES host_identity(identity_id),
  uptime_seconds INTEGER,
  memory_available_bytes INTEGER,
  swap_free_bytes INTEGER,
  last_pid INTEGER,
  filesystems_captured_at_ms INTEGER,
  CHECK (
    identity_id IS NULL OR (
      uptime_seconds IS NOT NULL
      AND memory_available_bytes IS NOT NULL
      AND swap_free_bytes IS NOT NULL
    )
  )
);
"#;

const CREATE_SCHEMA_V3_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 3;
"#;

#[doc(hidden)]
pub const CREATE_SCHEMA_V3_SQL: [&str; 6] = [
    CREATE_SCHEMA_V3_HEAD_SQL,
    CREATE_SCHEMA_V2_HEAD_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V2_SQL,
    CREATE_PROCESS_SAMPLES_V2_SQL,
    CREATE_SCHEMA_V3_TAIL_SQL,
];

const CREATE_PROCESS_SAMPLES_FAST_V4_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_samples_fast (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  command_id INTEGER NOT NULL REFERENCES process_commands(command_id),
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at_ms INTEGER,
  gpu_percent REAL,
  PRIMARY KEY (captured_at_ms, rank)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_process_samples_fast_command
  ON process_samples_fast (command_id);
"#;

const CREATE_PROCESS_SAMPLES_V4_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_samples (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at_ms INTEGER,
  command_id INTEGER REFERENCES process_commands(command_id),
  gpu_percent REAL,
  PRIMARY KEY (captured_at_ms, rank)
);

CREATE INDEX IF NOT EXISTS idx_process_samples_time
  ON process_samples (captured_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_process_samples_command
  ON process_samples (command_id);
"#;

const CREATE_GPU_TABLES_V4_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS gpu_adapters (
  adapter_id INTEGER PRIMARY KEY,
  stable_id TEXT NOT NULL UNIQUE,
  vendor TEXT NOT NULL,
  name TEXT NOT NULL,
  driver TEXT NOT NULL,
  first_seen_ms INTEGER NOT NULL,
  last_seen_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS gpu_samples (
  captured_at_ms INTEGER NOT NULL,
  adapter_id INTEGER NOT NULL REFERENCES gpu_adapters(adapter_id),
  busy_percent REAL,
  memory_used_bytes INTEGER,
  memory_total_bytes INTEGER,
  temperature_c REAL,
  PRIMARY KEY (captured_at_ms, adapter_id)
) WITHOUT ROWID;
"#;

const CREATE_SENSOR_TABLES_V5_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS sensor_dim (
  sensor_id INTEGER PRIMARY KEY,
  stable_id TEXT NOT NULL UNIQUE,
  chip TEXT NOT NULL,
  kind TEXT NOT NULL,
  label TEXT NOT NULL,
  max_c REAL,
  crit_c REAL,
  first_seen_ms INTEGER NOT NULL,
  last_seen_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sensor_samples (
  captured_at_ms INTEGER NOT NULL,
  sensor_id INTEGER NOT NULL REFERENCES sensor_dim(sensor_id),
  value REAL NOT NULL,
  PRIMARY KEY (captured_at_ms, sensor_id)
) WITHOUT ROWID;
"#;

const CREATE_SCHEMA_V4_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 4;
"#;

#[doc(hidden)]
pub const CREATE_SCHEMA_V4_SQL: [&str; 7] = [
    CREATE_SCHEMA_V3_HEAD_SQL,
    CREATE_SCHEMA_V2_HEAD_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V4_SQL,
    CREATE_PROCESS_SAMPLES_V4_SQL,
    CREATE_GPU_TABLES_V4_SQL,
    CREATE_SCHEMA_V4_TAIL_SQL,
];

const CREATE_SCHEMA_V5_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 5;
"#;

#[doc(hidden)]
pub const CREATE_SCHEMA_V5_SQL: [&str; 8] = [
    CREATE_SCHEMA_V3_HEAD_SQL,
    CREATE_SCHEMA_V2_HEAD_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V4_SQL,
    CREATE_PROCESS_SAMPLES_V4_SQL,
    CREATE_GPU_TABLES_V4_SQL,
    CREATE_SENSOR_TABLES_V5_SQL,
    CREATE_SCHEMA_V5_TAIL_SQL,
];

// Schema v6 (ADR 0036): the process tables keep two ranked lists on one row.
// The three columns are LAST and nullable so `ALTER TABLE … ADD COLUMN` on a
// v5 file produces exactly this shape (an added column is always appended).
const CREATE_PROCESS_SAMPLES_FAST_V6_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_samples_fast (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  command_id INTEGER NOT NULL REFERENCES process_commands(command_id),
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at_ms INTEGER,
  gpu_percent REAL,
  swap_bytes INTEGER,
  cpu_rank INTEGER,
  memory_rank INTEGER,
  PRIMARY KEY (captured_at_ms, rank)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_process_samples_fast_command
  ON process_samples_fast (command_id);
"#;

const CREATE_PROCESS_SAMPLES_V6_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS process_samples (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at_ms INTEGER,
  command_id INTEGER REFERENCES process_commands(command_id),
  gpu_percent REAL,
  swap_bytes INTEGER,
  cpu_rank INTEGER,
  memory_rank INTEGER,
  PRIMARY KEY (captured_at_ms, rank)
);

CREATE INDEX IF NOT EXISTS idx_process_samples_time
  ON process_samples (captured_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_process_samples_command
  ON process_samples (command_id);
"#;

const CREATE_SCHEMA_V6_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 6;
"#;

#[doc(hidden)]
pub const CREATE_SCHEMA_V6_SQL: [&str; 8] = [
    CREATE_SCHEMA_V3_HEAD_SQL,
    CREATE_SCHEMA_V2_HEAD_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V6_SQL,
    CREATE_PROCESS_SAMPLES_V6_SQL,
    CREATE_GPU_TABLES_V4_SQL,
    CREATE_SENSOR_TABLES_V5_SQL,
    CREATE_SCHEMA_V6_TAIL_SQL,
];

// Schema v7 (ADR 0039): volume-deduplicated filesystem history replaces
// per-mount `fs_samples` with `fs_volumes`, `fs_mounts`, `fs_volume_samples`
// (WITHOUT ROWID), and volume-linked `fs_mount_events`.
const CREATE_SCHEMA_V7_HEAD_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS host_identity (
  identity_id INTEGER PRIMARY KEY,
  first_seen_ms INTEGER NOT NULL,
  hostname TEXT NOT NULL,
  platform TEXT NOT NULL,
  arch TEXT NOT NULL,
  distro TEXT NOT NULL,
  kernel TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  runtime_confidence TEXT NOT NULL,
  runtime_reason TEXT NOT NULL,
  UNIQUE (
    hostname, platform, arch, distro, kernel,
    runtime_kind, runtime_confidence, runtime_reason
  )
);

CREATE TABLE IF NOT EXISTS metric_samples (
  sample_id INTEGER PRIMARY KEY,
  captured_at_ms INTEGER NOT NULL UNIQUE,
  snapshot_timestamp TEXT NOT NULL,
  hostname TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  cpu_usage_percent REAL NOT NULL,
  cpu_cores INTEGER NOT NULL,
  memory_used_percent REAL NOT NULL,
  memory_used_bytes INTEGER NOT NULL,
  memory_total_bytes INTEGER NOT NULL,
  swap_used_percent REAL NOT NULL,
  swap_used_bytes INTEGER NOT NULL,
  swap_total_bytes INTEGER NOT NULL,
  load_one REAL NOT NULL,
  load_five REAL NOT NULL,
  load_fifteen REAL NOT NULL,
  load_percent REAL NOT NULL,
  runnable_threads INTEGER,
  total_threads INTEGER,
  root_used_percent REAL,
  identity_id INTEGER REFERENCES host_identity(identity_id),
  uptime_seconds INTEGER,
  memory_available_bytes INTEGER,
  swap_free_bytes INTEGER,
  last_pid INTEGER,
  filesystems_captured_at_ms INTEGER,
  CHECK (
    identity_id IS NULL OR (
      uptime_seconds IS NOT NULL
      AND memory_available_bytes IS NOT NULL
      AND swap_free_bytes IS NOT NULL
    )
  )
);

CREATE INDEX IF NOT EXISTS idx_metric_samples_captured_at
  ON metric_samples (captured_at_ms DESC);

CREATE INDEX IF NOT EXISTS idx_metric_samples_runtime_captured_at
  ON metric_samples (runtime_kind, captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS app_settings (
  setting_key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS metric_rollups_1m (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_cpu_usage_percent REAL,
  min_memory_used_percent REAL,
  min_swap_used_percent REAL,
  min_load_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_1m_newest
  ON metric_rollups_1m (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS metric_rollups_5m (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  min_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  min_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  min_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  min_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_5m_newest
  ON metric_rollups_5m (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS metric_rollups_1h (
  bucket_start_ms INTEGER PRIMARY KEY,
  first_captured_at_ms INTEGER NOT NULL,
  newest_captured_at_ms INTEGER NOT NULL,
  sample_count INTEGER NOT NULL,
  avg_cpu_usage_percent REAL NOT NULL,
  min_cpu_usage_percent REAL NOT NULL,
  max_cpu_usage_percent REAL NOT NULL,
  avg_memory_used_percent REAL NOT NULL,
  min_memory_used_percent REAL NOT NULL,
  max_memory_used_percent REAL NOT NULL,
  avg_swap_used_percent REAL NOT NULL,
  min_swap_used_percent REAL NOT NULL,
  max_swap_used_percent REAL NOT NULL,
  avg_load_percent REAL NOT NULL,
  min_load_percent REAL NOT NULL,
  max_load_percent REAL NOT NULL,
  avg_root_used_percent REAL,
  min_root_used_percent REAL,
  max_root_used_percent REAL
);

CREATE INDEX IF NOT EXISTS idx_metric_rollups_1h_newest
  ON metric_rollups_1h (newest_captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS history_state (
  state_key TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at_ms INTEGER NOT NULL
);
"#;

const CREATE_FS_TABLES_V7_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS fs_volumes (
  volume_id INTEGER PRIMARY KEY,
  filesystem TEXT NOT NULL,
  fs_type TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  mount_scope TEXT NOT NULL DEFAULT '',
  UNIQUE (filesystem, fs_type, size_bytes, mount_scope)
);

CREATE TABLE IF NOT EXISTS fs_mounts (
  mount TEXT PRIMARY KEY,
  volume_id INTEGER NOT NULL REFERENCES fs_volumes(volume_id),
  present INTEGER NOT NULL CHECK (present IN (0, 1))
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_fs_mounts_volume
  ON fs_mounts (volume_id);

CREATE TABLE IF NOT EXISTS fs_volume_samples (
  volume_id INTEGER NOT NULL REFERENCES fs_volumes(volume_id),
  captured_at_ms INTEGER NOT NULL,
  used_bytes INTEGER NOT NULL,
  available_bytes INTEGER NOT NULL,
  used_percent REAL NOT NULL,
  inode_used_percent REAL,
  inode_used INTEGER,
  inode_total INTEGER,
  PRIMARY KEY (volume_id, captured_at_ms)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_fs_volume_samples_time
  ON fs_volume_samples (captured_at_ms DESC);

CREATE TABLE IF NOT EXISTS fs_mount_events (
  captured_at_ms INTEGER NOT NULL,
  mount TEXT NOT NULL,
  volume_id INTEGER REFERENCES fs_volumes(volume_id),
  present INTEGER NOT NULL CHECK (present IN (0, 1)),
  CHECK ((present = 0 AND volume_id IS NULL) OR (present = 1 AND volume_id IS NOT NULL)),
  PRIMARY KEY (mount, captured_at_ms)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_fs_mount_events_volume
  ON fs_mount_events (volume_id);
"#;

const CREATE_SCHEMA_V7_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 7;
"#;

const CREATE_IO_TABLES_V8_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS io_samples (
  captured_at_ms INTEGER PRIMARY KEY,
  read_bytes_per_sec REAL NOT NULL,
  write_bytes_per_sec REAL NOT NULL,
  read_iops REAL NOT NULL,
  write_iops REAL NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS net_samples (
  captured_at_ms INTEGER PRIMARY KEY,
  rx_bytes_per_sec REAL NOT NULL,
  tx_bytes_per_sec REAL NOT NULL,
  rx_packets_per_sec REAL NOT NULL,
  tx_packets_per_sec REAL NOT NULL
) WITHOUT ROWID;
"#;

const CREATE_SCHEMA_V8_TAIL_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_events (
  event_id INTEGER PRIMARY KEY,
  occurred_at_ms INTEGER NOT NULL,
  marker_type TEXT NOT NULL,
  label TEXT NOT NULL,
  details_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_app_events_occurred_type
  ON app_events (occurred_at_ms DESC, marker_type);

PRAGMA user_version = 8;
"#;

#[doc(hidden)]
pub const CREATE_SCHEMA_V7_SQL: [&str; 8] = [
    CREATE_SCHEMA_V7_HEAD_SQL,
    CREATE_FS_TABLES_V7_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V6_SQL,
    CREATE_PROCESS_SAMPLES_V6_SQL,
    CREATE_GPU_TABLES_V4_SQL,
    CREATE_SENSOR_TABLES_V5_SQL,
    CREATE_SCHEMA_V7_TAIL_SQL,
];

#[doc(hidden)]
pub const CREATE_SCHEMA_V8_SQL: [&str; 9] = [
    CREATE_SCHEMA_V7_HEAD_SQL,
    CREATE_FS_TABLES_V7_SQL,
    CREATE_PROCESS_COMMANDS_V2_SQL,
    CREATE_PROCESS_SAMPLES_FAST_V6_SQL,
    CREATE_PROCESS_SAMPLES_V6_SQL,
    CREATE_GPU_TABLES_V4_SQL,
    CREATE_SENSOR_TABLES_V5_SQL,
    CREATE_IO_TABLES_V8_SQL,
    CREATE_SCHEMA_V8_TAIL_SQL,
];

const FS_SAMPLES_V6_COLUMNS: [&str; 11] = [
    "captured_at_ms",
    "mount",
    "filesystem",
    "fs_type",
    "size_bytes",
    "used_bytes",
    "available_bytes",
    "used_percent",
    "inode_used_percent",
    "inode_used",
    "inode_total",
];

const FS_MOUNT_EVENTS_V6_COLUMNS: [&str; 3] = ["captured_at_ms", "mount", "present"];

const CREATE_FS_TABLES_V7_MIGRATION_SQL: &str = r#"
CREATE TABLE fs_volumes (
  volume_id INTEGER PRIMARY KEY,
  filesystem TEXT NOT NULL,
  fs_type TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  mount_scope TEXT NOT NULL DEFAULT '',
  UNIQUE (filesystem, fs_type, size_bytes, mount_scope)
);

CREATE TABLE fs_mounts (
  mount TEXT PRIMARY KEY,
  volume_id INTEGER NOT NULL REFERENCES fs_volumes(volume_id),
  present INTEGER NOT NULL CHECK (present IN (0, 1))
) WITHOUT ROWID;

CREATE INDEX idx_fs_mounts_volume
  ON fs_mounts (volume_id);

CREATE TABLE fs_volume_samples (
  volume_id INTEGER NOT NULL REFERENCES fs_volumes(volume_id),
  captured_at_ms INTEGER NOT NULL,
  used_bytes INTEGER NOT NULL,
  available_bytes INTEGER NOT NULL,
  used_percent REAL NOT NULL,
  inode_used_percent REAL,
  inode_used INTEGER,
  inode_total INTEGER,
  PRIMARY KEY (volume_id, captured_at_ms)
) WITHOUT ROWID;

CREATE INDEX idx_fs_volume_samples_time
  ON fs_volume_samples (captured_at_ms DESC);

CREATE TABLE fs_mount_events_v7 (
  captured_at_ms INTEGER NOT NULL,
  mount TEXT NOT NULL,
  volume_id INTEGER REFERENCES fs_volumes(volume_id),
  present INTEGER NOT NULL CHECK (present IN (0, 1)),
  CHECK ((present = 0 AND volume_id IS NULL) OR (present = 1 AND volume_id IS NOT NULL)),
  PRIMARY KEY (mount, captured_at_ms)
) WITHOUT ROWID;
"#;

/// The column names, in `cid` order, that the v5 → v6 migration requires of
/// each process table before it adds anything. A file whose process tables
/// are any other shape was not written by tinytop-agent's own DDL, and is
/// refused rather than altered.
const PROCESS_TABLE_V5_COLUMNS: [(&str, [&str; 10]); 2] = [
    (
        "process_samples_fast",
        [
            "captured_at_ms",
            "rank",
            "pid",
            "command_id",
            "cpu_percent",
            "memory_percent",
            "rss_bytes",
            "parent_pid",
            "started_at_ms",
            "gpu_percent",
        ],
    ),
    (
        "process_samples",
        [
            "captured_at_ms",
            "rank",
            "pid",
            "cpu_percent",
            "memory_percent",
            "rss_bytes",
            "parent_pid",
            "started_at_ms",
            "command_id",
            "gpu_percent",
        ],
    ),
];

/// One process table's share of the v5 → v6 migration.
struct ProcessTableV6 {
    table: &'static str,
    /// `ADD COLUMN` appends to the stored schema; no row is rewritten by it.
    add_columns: [&'static str; 3],
    /// Existing rows were the top N by CPU in CPU order, so their `rank` IS
    /// their CPU position. Their swap and memory position were never measured
    /// and stay NULL — unknown, not zero.
    backfill: &'static str,
    count: &'static str,
    /// How many captures hold more rows than the bound `?1`, and the size of
    /// the largest of them (NULL when there is none). See
    /// [`refuse_captures_larger_than_the_cpu_list`].
    oversize_captures: &'static str,
    /// Rows the backfill left in any state other than the one it promises.
    count_unverified: &'static str,
}

const PROCESS_TABLES_V6: [ProcessTableV6; 2] = [
    ProcessTableV6 {
        table: "process_samples_fast",
        add_columns: [
            "ALTER TABLE process_samples_fast ADD COLUMN swap_bytes INTEGER",
            "ALTER TABLE process_samples_fast ADD COLUMN cpu_rank INTEGER",
            "ALTER TABLE process_samples_fast ADD COLUMN memory_rank INTEGER",
        ],
        backfill: "UPDATE process_samples_fast SET cpu_rank = rank",
        count: "SELECT COUNT(*) FROM process_samples_fast",
        oversize_captures: "SELECT COUNT(*), MAX(row_count) FROM (SELECT COUNT(*) AS row_count FROM process_samples_fast GROUP BY captured_at_ms HAVING COUNT(*) > ?1)",
        count_unverified: "SELECT COUNT(*) FROM process_samples_fast WHERE cpu_rank IS NOT rank OR swap_bytes IS NOT NULL OR memory_rank IS NOT NULL",
    },
    ProcessTableV6 {
        table: "process_samples",
        add_columns: [
            "ALTER TABLE process_samples ADD COLUMN swap_bytes INTEGER",
            "ALTER TABLE process_samples ADD COLUMN cpu_rank INTEGER",
            "ALTER TABLE process_samples ADD COLUMN memory_rank INTEGER",
        ],
        backfill: "UPDATE process_samples SET cpu_rank = rank",
        count: "SELECT COUNT(*) FROM process_samples",
        oversize_captures: "SELECT COUNT(*), MAX(row_count) FROM (SELECT COUNT(*) AS row_count FROM process_samples GROUP BY captured_at_ms HAVING COUNT(*) > ?1)",
        count_unverified: "SELECT COUNT(*) FROM process_samples WHERE cpu_rank IS NOT rank OR swap_bytes IS NOT NULL OR memory_rank IS NOT NULL",
    },
];

const CREATE_PROCESS_SAMPLES_FAST_V4_TEMP_SQL: &str = r#"
CREATE TABLE process_samples_fast_v4 (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  command_id INTEGER NOT NULL REFERENCES process_commands(command_id),
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at_ms INTEGER,
  gpu_percent REAL,
  PRIMARY KEY (captured_at_ms, rank)
) WITHOUT ROWID
"#;

const CREATE_PROCESS_SAMPLES_V4_TEMP_SQL: &str = r#"
CREATE TABLE process_samples_v4 (
  captured_at_ms INTEGER NOT NULL,
  rank INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  cpu_percent REAL NOT NULL,
  memory_percent REAL NOT NULL,
  rss_bytes INTEGER NOT NULL,
  parent_pid INTEGER,
  started_at_ms INTEGER,
  command_id INTEGER REFERENCES process_commands(command_id),
  gpu_percent REAL,
  PRIMARY KEY (captured_at_ms, rank)
)
"#;

const CREATE_HOST_IDENTITY_V3_SQL: &str = r#"
CREATE TABLE host_identity (
  identity_id INTEGER PRIMARY KEY,
  first_seen_ms INTEGER NOT NULL,
  hostname TEXT NOT NULL,
  platform TEXT NOT NULL,
  arch TEXT NOT NULL,
  distro TEXT NOT NULL,
  kernel TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  runtime_confidence TEXT NOT NULL,
  runtime_reason TEXT NOT NULL,
  UNIQUE (
    hostname, platform, arch, distro, kernel,
    runtime_kind, runtime_confidence, runtime_reason
  )
)
"#;

const CREATE_FS_MOUNT_EVENTS_V3_SQL: &str = r#"
CREATE TABLE fs_mount_events (
  captured_at_ms INTEGER NOT NULL,
  mount TEXT NOT NULL,
  present INTEGER NOT NULL CHECK (present IN (0, 1)),
  PRIMARY KEY (mount, captured_at_ms)
) WITHOUT ROWID
"#;

const CREATE_METRIC_SAMPLES_V3_TEMP_SQL: &str = r#"
CREATE TABLE metric_samples_v3 (
  sample_id INTEGER PRIMARY KEY,
  captured_at_ms INTEGER NOT NULL UNIQUE,
  snapshot_timestamp TEXT NOT NULL,
  hostname TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  cpu_usage_percent REAL NOT NULL,
  cpu_cores INTEGER NOT NULL,
  memory_used_percent REAL NOT NULL,
  memory_used_bytes INTEGER NOT NULL,
  memory_total_bytes INTEGER NOT NULL,
  swap_used_percent REAL NOT NULL,
  swap_used_bytes INTEGER NOT NULL,
  swap_total_bytes INTEGER NOT NULL,
  load_one REAL NOT NULL,
  load_five REAL NOT NULL,
  load_fifteen REAL NOT NULL,
  load_percent REAL NOT NULL,
  runnable_threads INTEGER,
  total_threads INTEGER,
  root_used_percent REAL,
  identity_id INTEGER REFERENCES host_identity(identity_id),
  uptime_seconds INTEGER,
  memory_available_bytes INTEGER,
  swap_free_bytes INTEGER,
  last_pid INTEGER,
  filesystems_captured_at_ms INTEGER,
  CHECK (
    identity_id IS NULL OR (
      uptime_seconds IS NOT NULL
      AND memory_available_bytes IS NOT NULL
      AND swap_free_bytes IS NOT NULL
    )
  )
)
"#;

const COPY_METRIC_SAMPLES_TO_V3_SQL: &str = r#"
INSERT INTO metric_samples_v3 (
  sample_id,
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
  root_used_percent
)
SELECT
  sample_id,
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
  root_used_percent
FROM metric_samples
"#;

const CREATE_METRIC_SAMPLES_V1_TEMP_SQL: &str = r#"
CREATE TABLE metric_samples_v1 (
  sample_id INTEGER PRIMARY KEY,
  captured_at_ms INTEGER NOT NULL UNIQUE,
  snapshot_timestamp TEXT NOT NULL,
  hostname TEXT NOT NULL,
  runtime_kind TEXT NOT NULL,
  cpu_usage_percent REAL NOT NULL,
  cpu_cores INTEGER NOT NULL,
  memory_used_percent REAL NOT NULL,
  memory_used_bytes INTEGER NOT NULL,
  memory_total_bytes INTEGER NOT NULL,
  swap_used_percent REAL NOT NULL,
  swap_used_bytes INTEGER NOT NULL,
  swap_total_bytes INTEGER NOT NULL,
  load_one REAL NOT NULL,
  load_five REAL NOT NULL,
  load_fifteen REAL NOT NULL,
  load_percent REAL NOT NULL,
  runnable_threads INTEGER NOT NULL,
  total_threads INTEGER NOT NULL,
  root_used_percent REAL,
  snapshot_json TEXT
)
"#;

const COPY_METRIC_SAMPLES_TO_V1_SQL: &str = r#"
INSERT INTO metric_samples_v1 (
  sample_id,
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
  snapshot_json
)
SELECT
  sample_id,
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
  CASE WHEN captured_at_ms >= ? THEN snapshot_json ELSE NULL END
FROM metric_samples
"#;

const ROLLUP_1M_ADDITIVE_COLUMNS: [(&str, &str); 6] = [
    (
        "min_cpu_usage_percent",
        "ALTER TABLE metric_rollups_1m ADD COLUMN min_cpu_usage_percent REAL",
    ),
    (
        "min_memory_used_percent",
        "ALTER TABLE metric_rollups_1m ADD COLUMN min_memory_used_percent REAL",
    ),
    (
        "min_swap_used_percent",
        "ALTER TABLE metric_rollups_1m ADD COLUMN min_swap_used_percent REAL",
    ),
    (
        "min_load_percent",
        "ALTER TABLE metric_rollups_1m ADD COLUMN min_load_percent REAL",
    ),
    (
        "min_root_used_percent",
        "ALTER TABLE metric_rollups_1m ADD COLUMN min_root_used_percent REAL",
    ),
    (
        "max_root_used_percent",
        "ALTER TABLE metric_rollups_1m ADD COLUMN max_root_used_percent REAL",
    ),
];

pub(crate) async fn ensure_schema(
    pool: &SqlitePool,
    db_path: &Path,
    now_ms: i64,
) -> Result<Option<MigrationReport>, StoreError> {
    let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?;

    match user_version {
        SCHEMA_VERSION => {
            apply_schema_v8(pool).await?;
            complete_pending_migration(pool, db_path).await
        }
        7 => {
            migrate_v7_to_v8(pool, now_ms).await?;
            complete_pending_migration(pool, db_path).await
        }
        6 => {
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            complete_pending_migration(pool, db_path).await
        }
        5 => {
            migrate_v5_to_v6(pool, now_ms).await?;
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            complete_pending_migration(pool, db_path).await
        }
        4 => {
            migrate_v4_to_v5(pool, now_ms).await?;
            migrate_v5_to_v6(pool, now_ms).await?;
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            complete_pending_migration(pool, db_path).await
        }
        3 => {
            migrate_v3_to_v4(pool, now_ms).await?;
            migrate_v4_to_v5(pool, now_ms).await?;
            migrate_v5_to_v6(pool, now_ms).await?;
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            complete_pending_migration(pool, db_path).await
        }
        2 => {
            migrate_v2_to_v3(pool, now_ms).await?;
            migrate_v3_to_v4(pool, now_ms).await?;
            migrate_v4_to_v5(pool, now_ms).await?;
            migrate_v5_to_v6(pool, now_ms).await?;
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            complete_pending_migration(pool, db_path).await
        }
        1 => {
            let report = complete_pending_migration(pool, db_path).await?;
            migrate_v1_to_v2(pool, db_path, now_ms).await?;
            migrate_v2_to_v3(pool, now_ms).await?;
            migrate_v3_to_v4(pool, now_ms).await?;
            migrate_v4_to_v5(pool, now_ms).await?;
            migrate_v5_to_v6(pool, now_ms).await?;
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            Ok(report)
        }
        0 => {
            // One writer owns the source from the existence check through
            // publication of its verified pre-image and the rebuild.
            if let Some(mut transaction) = migration_step(pool, 0).await? {
                let exists: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='metric_samples')",
                )
                .fetch_one(&mut *transaction)
                .await?;
                if !exists {
                    return install_schema(transaction, &CREATE_SCHEMA_V8_SQL)
                        .await
                        .map(|()| None);
                }
                let sample_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metric_samples")
                    .fetch_one(&mut *transaction)
                    .await?;
                if sample_count == 0 {
                    rebuild_v0_schema(transaction, now_ms, V0_JSON_KEEP_MS, None).await?;
                } else {
                    migrate_populated_v0_schema_phase_inner(
                        transaction,
                        db_path,
                        now_ms,
                        V0_JSON_KEEP_MS,
                        sample_count,
                    )
                    .await?;
                }
            }
            let report = complete_pending_migration(pool, db_path).await?;
            migrate_v1_to_v2(pool, db_path, now_ms).await?;
            migrate_v2_to_v3(pool, now_ms).await?;
            migrate_v3_to_v4(pool, now_ms).await?;
            migrate_v4_to_v5(pool, now_ms).await?;
            migrate_v5_to_v6(pool, now_ms).await?;
            migrate_v6_to_v7(pool, db_path, now_ms).await?;
            migrate_v7_to_v8(pool, now_ms).await?;
            Ok(report)
        }
        other => Err(StoreError::Migration {
            reason: format!(
                "unsupported SQLite schema version {other} at {} (supported version is {SCHEMA_VERSION})",
                db_path.display()
            ),
            remedy:
                "upgrade tinytop-agent to a version that supports this database before retrying"
                    .to_string(),
        }),
    }
}

async fn apply_schema_v8(pool: &SqlitePool) -> Result<(), StoreError> {
    apply_schema_groups(pool, SCHEMA_VERSION, &CREATE_SCHEMA_V8_SQL).await
}

/// What one run of the v7 → v8 migration did once it held the write lock.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaV8Outcome {
    Migrated,
    AlreadyMigrated,
}

/// Additive schema v7 → v8 migration (ADR 0040): creates `io_samples` and
/// `net_samples` inside one `BEGIN IMMEDIATE` transaction without modifying or
/// rewriting any existing tables.
#[doc(hidden)]
pub async fn migrate_v7_to_v8(
    pool: &SqlitePool,
    now_ms: i64,
) -> Result<SchemaV8Outcome, StoreError> {
    let mut connection = pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await?;
    let outcome: Result<SchemaV8Outcome, StoreError> = async {
        let locked_version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut *connection)
            .await?;
        match locked_version {
            7 => {}
            8..=SCHEMA_VERSION => return Ok(SchemaV8Outcome::AlreadyMigrated),
            other => {
                return Err(StoreError::Migration {
                    reason: format!(
                        "schema v8 migration found schema version {other} after taking the write lock; expected 7 or 8"
                    ),
                    remedy: "stop any competing TinyTop process, run `tinytop-agent db check`, and retry".to_string(),
                });
            }
        }
        sqlx::raw_sql(CREATE_IO_TABLES_V8_SQL)
            .execute(&mut *connection)
            .await?;
        let details_json = serde_json::to_string(&serde_json::json!({
            "fromVersion": 7,
            "toVersion": 8,
            "tablesAdded": ["io_samples", "net_samples"],
        }))?;
        sqlx::query(
            r#"
            INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
            VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v7 to v8', ?)
            "#,
        )
        .bind(now_ms)
        .bind(details_json)
        .execute(&mut *connection)
        .await?;
        sqlx::query("PRAGMA user_version = 8")
            .execute(&mut *connection)
            .await?;
        Ok(SchemaV8Outcome::Migrated)
    }
    .await;
    match outcome {
        Ok(SchemaV8Outcome::AlreadyMigrated) => {
            sqlx::query("ROLLBACK").execute(&mut *connection).await?;
            Ok(SchemaV8Outcome::AlreadyMigrated)
        }
        Ok(SchemaV8Outcome::Migrated) => {
            sqlx::query("COMMIT").execute(&mut *connection).await?;
            eprintln!("history migration info: schema v7 → v8 (added io_samples and net_samples)");
            Ok(SchemaV8Outcome::Migrated)
        }
        Err(error) => {
            let _ = sqlx::query("ROLLBACK").execute(&mut *connection).await;
            Err(error)
        }
    }
}

/// What one run of the v6 → v7 migration did once it held the write lock.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaV7Outcome {
    Migrated,
    AlreadyMigrated,
}

/// Backup path created and verified before rebuilding a populated v6 database
/// into schema v7 (ADR 0039).
pub fn pre_v6_image_path(db_path: &Path) -> PathBuf {
    let mut path = OsString::from(db_path.as_os_str());
    path.push(".pre-v6.sqlite");
    PathBuf::from(path)
}

fn is_in_memory_db_path(db_path: &Path) -> bool {
    db_path.as_os_str().is_empty() || db_path == Path::new(":memory:")
}

async fn create_and_verify_v6_backup(
    connection: &mut SqliteConnection,
    db_path: &Path,
    legacy_fs_rows: i64,
) -> Result<Option<PathBuf>, StoreError> {
    if is_in_memory_db_path(db_path) || legacy_fs_rows == 0 {
        return Ok(None);
    }
    let canonical_db_path = canonical_database_path(db_path)?;
    let backup_path = pre_v6_image_path(&canonical_db_path);
    refuse_existing_pre_image(&backup_path)?;

    let database_bytes = database_bytes_with_wal(&canonical_db_path)?;
    let required_bytes = disk::required_pre_image_bytes(database_bytes);
    let database_dir = canonical_db_path
        .parent()
        .ok_or_else(|| StoreError::Migration {
            reason: format!(
                "database path {} has no parent directory",
                canonical_db_path.display()
            ),
            remedy: "move the database to an absolute path with a parent directory and retry"
                .to_string(),
        })?;
    let free_bytes = disk::free_bytes_at(database_dir).map_err(|error| StoreError::Migration {
        reason: undeterminable_free_space_reason(
            &canonical_db_path,
            database_bytes,
            required_bytes,
            &error,
        ),
        remedy: format!(
            "make the database filesystem visible and ensure at least {required_bytes} bytes are free, then retry"
        ),
    })?;
    if !disk::has_pre_image_headroom(database_bytes, free_bytes) {
        let bytes_to_free = required_bytes.saturating_sub(free_bytes);
        return Err(StoreError::Migration {
            reason: format!(
                "database {} has {free_bytes} free bytes but needs {required_bytes} bytes for a pre-v6 backup of {database_bytes} bytes",
                canonical_db_path.display()
            ),
            remedy: format!(
                "free at least {bytes_to_free} bytes on {} and retry; no migration was attempted",
                database_dir.display()
            ),
        });
    }

    backup_locked_source(
        connection,
        &canonical_db_path,
        &backup_path,
        PreImageRows::V6(legacy_fs_rows),
    )
    .await?;
    Ok(Some(backup_path))
}

/// Schema v6 → v7 (ADR 0039): replace per-mount `fs_samples` with normalized
/// `fs_volumes`, `fs_mounts`, `fs_volume_samples` (`WITHOUT ROWID`), and
/// volume-linked `fs_mount_events`, after creating and verifying a standalone
/// `.pre-v6.sqlite` backup for populated file-backed databases.
#[doc(hidden)]
pub async fn migrate_v6_to_v7(
    pool: &SqlitePool,
    db_path: &Path,
    now_ms: i64,
) -> Result<SchemaV7Outcome, StoreError> {
    let mut connection = pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await
        .map_err(|error| {
            if is_database_busy(&error) {
                database_busy_refusal_for("v7", "`BEGIN IMMEDIATE`", &error)
            } else {
                StoreError::from(error)
            }
        })?;
    let started = Instant::now();

    let migrated =
        match migrate_v6_to_v7_holding_the_write_lock(&mut connection, now_ms, started, db_path)
            .await
        {
            Ok(migrated) => migrated,
            Err(error) => return rollback_v7_transaction(&mut connection, error).await,
        };
    let Some(counts) = migrated else {
        sqlx::query("ROLLBACK").execute(&mut *connection).await?;
        drop(connection);
        eprintln!(
            "history migration info: schema v7 was applied by another process while this one waited for the database; nothing to migrate"
        );
        return Ok(SchemaV7Outcome::AlreadyMigrated);
    };
    if let Err(source) = sqlx::query("COMMIT").execute(&mut *connection).await {
        return rollback_v7_transaction(&mut connection, StoreError::from(source)).await;
    }

    eprintln!(
        "history migration info: schema v6 → v7 in {} ms ({} legacy fs_samples rows migrated into {} volumes, {} mounts, {} volume samples, {} mount events)",
        counts.duration_ms,
        counts.legacy_fs_rows,
        counts.volumes_interned,
        counts.mounts_interned,
        counts.volume_sample_rows,
        counts.mount_event_rows,
    );
    Ok(SchemaV7Outcome::Migrated)
}

struct SchemaV7Counts {
    legacy_fs_rows: i64,
    volumes_interned: i64,
    mounts_interned: i64,
    volume_sample_rows: i64,
    mount_event_rows: i64,
    duration_ms: i64,
}

async fn migrate_v6_to_v7_holding_the_write_lock(
    connection: &mut SqliteConnection,
    now_ms: i64,
    started: Instant,
    db_path: &Path,
) -> Result<Option<SchemaV7Counts>, StoreError> {
    let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *connection)
        .await?;
    match user_version {
        6 => {}
        7..=SCHEMA_VERSION => return Ok(None),
        other => {
            return Err(StoreError::Migration {
                reason: format!(
                    "schema v7 migration found schema version {other} after taking the write lock; it expected 6, or 7 if another tinytop process had just migrated the file"
                ),
                remedy: "another program changed the database while tinytop-agent was starting — stop it, run `tinytop-agent db check`, then start again; the database was not modified".to_string(),
            });
        }
    }

    for (table, expected_columns) in [
        ("fs_samples", FS_SAMPLES_V6_COLUMNS.as_slice()),
        ("fs_mount_events", FS_MOUNT_EVENTS_V6_COLUMNS.as_slice()),
    ] {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
                .bind(table)
                .fetch_all(&mut *connection)
                .await?;
        if columns != expected_columns {
            return Err(StoreError::Migration {
                reason: format!(
                    "schema v7 migration does not recognise {table}: expected the schema v6 columns [{}], found [{}]",
                    expected_columns.join(", "),
                    columns.join(", ")
                ),
                remedy: format!(
                    "{table} was changed outside tinytop-agent — restore a backup of the database (`./tinytop db backup` writes one) or move the file aside so a fresh one is created, then start again; the database was not modified"
                ),
            });
        }
    }

    let legacy_fs_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_samples")
        .fetch_one(&mut *connection)
        .await?;

    let backup_path = create_and_verify_v6_backup(connection, db_path, legacy_fs_rows).await?;
    sqlx::raw_sql(CREATE_FS_TABLES_V7_MIGRATION_SQL)
        .execute(&mut *connection)
        .await
        .map_err(|error| StoreError::Migration {
            reason: format!("creating schema v7 filesystem tables failed: {error}"),
            remedy: "inspect the database schema for conflicting objects (fs_volumes, fs_mounts, fs_volume_samples, fs_mount_events_v7) and retry; the database was not modified".to_string(),
        })?;

    sqlx::query(
        r#"
        INSERT OR IGNORE INTO fs_volumes (filesystem, fs_type, size_bytes, mount_scope)
        SELECT DISTINCT
          filesystem,
          fs_type,
          size_bytes,
          CASE
            WHEN LOWER(fs_type) IN ('tmpfs', 'ramfs', 'overlay') THEN mount
            ELSE ''
          END
        FROM fs_samples
        ORDER BY filesystem, fs_type, size_bytes, mount
        "#,
    )
    .execute(&mut *connection)
    .await?;

    sqlx::query(
        r#"
        INSERT OR REPLACE INTO fs_volume_samples (
          volume_id, captured_at_ms, used_bytes, available_bytes, used_percent,
          inode_used_percent, inode_used, inode_total
        )
        SELECT
          v.volume_id,
          f.captured_at_ms,
          f.used_bytes,
          f.available_bytes,
          f.used_percent,
          f.inode_used_percent,
          f.inode_used,
          f.inode_total
        FROM fs_samples f
        JOIN fs_volumes v
          ON v.filesystem = f.filesystem
         AND v.fs_type = f.fs_type
         AND v.size_bytes = f.size_bytes
         AND v.mount_scope = CASE
               WHEN LOWER(f.fs_type) IN ('tmpfs', 'ramfs', 'overlay') THEN f.mount
               ELSE ''
             END
        ORDER BY f.captured_at_ms ASC, LENGTH(f.mount) DESC, f.mount DESC
        "#,
    )
    .execute(&mut *connection)
    .await?;

    sqlx::query(
        r#"
        INSERT OR IGNORE INTO fs_mount_events_v7 (captured_at_ms, mount, volume_id, present)
        SELECT captured_at_ms, mount, NULL, 0
        FROM fs_mount_events
        WHERE present = 0
        "#,
    )
    .execute(&mut *connection)
    .await?;

    sqlx::query(
        r#"
        INSERT OR IGNORE INTO fs_mount_events_v7 (captured_at_ms, mount, volume_id, present)
        SELECT
          e.captured_at_ms,
          e.mount,
          COALESCE(
            (
              SELECT v.volume_id
              FROM fs_samples f
              JOIN fs_volumes v
                ON v.filesystem = f.filesystem
               AND v.fs_type = f.fs_type
               AND v.size_bytes = f.size_bytes
               AND v.mount_scope = CASE
                     WHEN LOWER(f.fs_type) IN ('tmpfs', 'ramfs', 'overlay') THEN f.mount
                     ELSE ''
                   END
              WHERE f.mount = e.mount AND f.captured_at_ms <= e.captured_at_ms
              ORDER BY f.captured_at_ms DESC
              LIMIT 1
            ),
            (
              SELECT v.volume_id
              FROM fs_samples f
              JOIN fs_volumes v
                ON v.filesystem = f.filesystem
               AND v.fs_type = f.fs_type
               AND v.size_bytes = f.size_bytes
               AND v.mount_scope = CASE
                     WHEN LOWER(f.fs_type) IN ('tmpfs', 'ramfs', 'overlay') THEN f.mount
                     ELSE ''
                   END
              WHERE f.mount = e.mount AND f.captured_at_ms > e.captured_at_ms
              ORDER BY f.captured_at_ms ASC
              LIMIT 1
            )
          ) AS volume_id,
          1
        FROM fs_mount_events e
        WHERE e.present = 1
          AND EXISTS (SELECT 1 FROM fs_samples f WHERE f.mount = e.mount)
        "#,
    )
    .execute(&mut *connection)
    .await?;

    sqlx::query(
        r#"
        WITH mount_sample_volumes AS (
          SELECT
            f.captured_at_ms,
            f.mount,
            v.volume_id,
            LAG(v.volume_id) OVER (PARTITION BY f.mount ORDER BY f.captured_at_ms) AS prev_volume_id
          FROM fs_samples f
          JOIN fs_volumes v
            ON v.filesystem = f.filesystem
           AND v.fs_type = f.fs_type
           AND v.size_bytes = f.size_bytes
           AND v.mount_scope = CASE
                 WHEN LOWER(f.fs_type) IN ('tmpfs', 'ramfs', 'overlay') THEN f.mount
                 ELSE ''
               END
        )
        INSERT OR IGNORE INTO fs_mount_events_v7 (captured_at_ms, mount, volume_id, present)
        SELECT captured_at_ms, mount, volume_id, 1
        FROM mount_sample_volumes
        WHERE (prev_volume_id IS NOT NULL AND volume_id != prev_volume_id)
           OR (prev_volume_id IS NULL AND NOT EXISTS (
                 SELECT 1 FROM fs_mount_events_v7 existing
                 WHERE existing.mount = mount_sample_volumes.mount
                   AND existing.captured_at_ms <= mount_sample_volumes.captured_at_ms
               ))
        "#,
    )
    .execute(&mut *connection)
    .await?;

    sqlx::query(
        r#"
        INSERT INTO fs_mounts (mount, volume_id, present)
        SELECT
          latest.mount,
          (
            SELECT e.volume_id
            FROM fs_mount_events_v7 e
            WHERE e.mount = latest.mount AND e.volume_id IS NOT NULL
            ORDER BY e.captured_at_ms DESC
            LIMIT 1
          ) AS volume_id,
          latest.present
        FROM fs_mount_events_v7 latest
        WHERE latest.captured_at_ms = (
          SELECT MAX(newest.captured_at_ms)
          FROM fs_mount_events_v7 newest
          WHERE newest.mount = latest.mount
        )
        AND EXISTS (
          SELECT 1 FROM fs_mount_events_v7 e
          WHERE e.mount = latest.mount AND e.volume_id IS NOT NULL
        )
        "#,
    )
    .execute(&mut *connection)
    .await?;

    let volumes_interned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volumes")
        .fetch_one(&mut *connection)
        .await?;
    let mounts_interned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_mounts")
        .fetch_one(&mut *connection)
        .await?;
    let volume_sample_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_volume_samples")
        .fetch_one(&mut *connection)
        .await?;
    let mount_event_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM fs_mount_events_v7")
        .fetch_one(&mut *connection)
        .await?;

    if legacy_fs_rows > 0
        && (volumes_interned == 0 || mounts_interned == 0 || volume_sample_rows == 0)
    {
        return Err(StoreError::Migration {
            reason: format!(
                "schema v7 migration verification failed: {legacy_fs_rows} legacy fs_samples rows produced {volumes_interned} volumes, {mounts_interned} mounts, {volume_sample_rows} volume samples"
            ),
            remedy:
                "report this with `tinytop-agent db stats --json`; the database was not modified"
                    .to_string(),
        });
    }

    sqlx::query("DROP TABLE fs_samples")
        .execute(&mut *connection)
        .await?;
    sqlx::query("DROP TABLE fs_mount_events")
        .execute(&mut *connection)
        .await?;
    sqlx::query("ALTER TABLE fs_mount_events_v7 RENAME TO fs_mount_events")
        .execute(&mut *connection)
        .await?;
    sqlx::query("CREATE INDEX idx_fs_mount_events_volume ON fs_mount_events (volume_id)")
        .execute(&mut *connection)
        .await?;

    let duration_ms = started.elapsed().as_millis().min(i64::MAX as u128) as i64;
    let details_json = serde_json::to_string(&serde_json::json!({
        "fromVersion": 6,
        "toVersion": 7,
        "legacyFsRows": legacy_fs_rows,
        "volumesInterned": volumes_interned,
        "mountsInterned": mounts_interned,
        "volumeSampleRows": volume_sample_rows,
        "mountEventRows": mount_event_rows,
        "backupPath": backup_path.map(|path| path.display().to_string()),
        "durationMs": duration_ms,
    }))?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v6 to v7', ?)
        "#,
    )
    .bind(now_ms)
    .bind(details_json)
    .execute(&mut *connection)
    .await?;
    sqlx::query("PRAGMA user_version = 7")
        .execute(&mut *connection)
        .await?;

    Ok(Some(SchemaV7Counts {
        legacy_fs_rows,
        volumes_interned,
        mounts_interned,
        volume_sample_rows,
        mount_event_rows,
        duration_ms,
    }))
}

async fn rollback_v7_transaction<T>(
    connection: &mut SqliteConnection,
    error: StoreError,
) -> Result<T, StoreError> {
    if let Err(source) = sqlx::query("ROLLBACK").execute(&mut *connection).await {
        eprintln!("schema v7 migration rollback failed after {error}: {source}");
    }
    Err(error)
}

/// What one run of the v5 → v6 migration did once it held the write lock.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaV6Outcome {
    /// This run added the columns, backfilled, wrote the marker and committed.
    Migrated,
    /// Another process committed schema v6 between this process's first read
    /// of `user_version` and its write lock. Nothing was written by this run.
    AlreadyMigrated,
}

/// Schema v5 → v6 (ADR 0036, hardened by ADR 0037): `swap_bytes`, `cpu_rank`
/// and `memory_rank` on both process tables, and `cpu_rank = rank` for every
/// row already there.
///
/// One transaction holds the version re-read, the shape check, the
/// capture-size check, the six `ADD COLUMN`s, both backfills, their
/// verification, the audit marker and `user_version = 6`. Any error rolls all
/// of it back, so a failed run leaves a v5 file exactly as it was. No row is
/// deleted or rebuilt; `ADD COLUMN` appends to the stored schema only.
///
/// The transaction is `BEGIN IMMEDIATE`, issued on an acquired connection the
/// way `put_settings` does: the write lock is taken before the first read, so
/// a second process starting at the same moment waits (up to `busy_timeout`)
/// instead of failing at its first `ALTER` with a lock error that reads like
/// a schema problem. Whoever waited then finds `user_version` already 6 and
/// writes nothing.
///
/// Public only as a test seam, like `migrate_populated_v0_schema_phase`: a
/// test cannot otherwise put a migrator behind the lock with a stale version.
#[doc(hidden)]
pub async fn migrate_v5_to_v6(
    pool: &SqlitePool,
    now_ms: i64,
) -> Result<SchemaV6Outcome, StoreError> {
    let mut connection = pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *connection)
        .await
        .map_err(|error| {
            if is_database_busy(&error) {
                database_busy_refusal("`BEGIN IMMEDIATE`", &error)
            } else {
                StoreError::from(error)
            }
        })?;
    // Started once the lock is held: `durationMs` is the migration's own
    // work, not the time spent waiting for another process.
    let started = Instant::now();

    let migrated =
        match migrate_v5_to_v6_holding_the_write_lock(&mut connection, now_ms, started).await {
            Ok(migrated) => migrated,
            Err(error) => return rollback_v6_transaction(&mut connection, error).await,
        };
    let Some(SchemaV6Counts {
        fast_rows,
        minute_rows,
        duration_ms,
    }) = migrated
    else {
        // Nothing was written; end the transaction without a commit.
        sqlx::query("ROLLBACK").execute(&mut *connection).await?;
        drop(connection);
        eprintln!(
            "history migration info: schema v6 was applied by another process while this one waited for the database; nothing to migrate"
        );
        return Ok(SchemaV6Outcome::AlreadyMigrated);
    };
    if let Err(source) = sqlx::query("COMMIT").execute(&mut *connection).await {
        return rollback_v6_transaction(&mut connection, StoreError::from(source)).await;
    }

    eprintln!(
        "history migration info: schema v5 → v6 in {duration_ms} ms (swap_bytes, cpu_rank and memory_rank added; cpu_rank backfilled from rank on {fast_rows} fast process rows and {minute_rows} minute process rows)"
    );
    Ok(SchemaV6Outcome::Migrated)
}

struct SchemaV6Counts {
    fast_rows: i64,
    minute_rows: i64,
    duration_ms: i64,
}

/// Everything the v5 → v6 migration does between `BEGIN IMMEDIATE` and
/// `COMMIT`. `Ok(None)` means the file was already at v6 and nothing was
/// written; the caller ends the transaction either way.
async fn migrate_v5_to_v6_holding_the_write_lock(
    connection: &mut SqliteConnection,
    now_ms: i64,
    started: Instant,
) -> Result<Option<SchemaV6Counts>, StoreError> {
    // `ensure_schema` read the version before this process held any lock.
    // Only the value read here, under the write lock, is safe to act on.
    let user_version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *connection)
        .await?;
    match user_version {
        5 => {}
        6..=SCHEMA_VERSION => return Ok(None),
        other => {
            return Err(StoreError::Migration {
                reason: format!(
                    "schema v6 migration found schema version {other} after taking the write lock; it expected 5, or 6 if another tinytop process had just migrated the file"
                ),
                remedy: "another program changed the database while tinytop-agent was starting — stop it, run `tinytop-agent db check`, then start again; the database was not modified".to_string(),
            });
        }
    }

    for (table, expected_columns) in PROCESS_TABLE_V5_COLUMNS {
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
                .bind(table)
                .fetch_all(&mut *connection)
                .await?;
        if columns != expected_columns {
            return Err(StoreError::Migration {
                reason: format!(
                    "schema v6 migration does not recognise {table}: expected the schema v5 columns [{}], found [{}]",
                    expected_columns.join(", "),
                    columns.join(", ")
                ),
                remedy: format!(
                    "{table} was changed outside tinytop-agent — restore a backup of the database (`./tinytop db backup` writes one) or move the file aside so a fresh one is created, then start again; the database was not modified"
                ),
            });
        }
    }

    for step in &PROCESS_TABLES_V6 {
        refuse_captures_larger_than_the_cpu_list(&mut *connection, step).await?;
    }

    let mut row_counts = [0_i64; 2];
    for (index, step) in PROCESS_TABLES_V6.iter().enumerate() {
        let table = step.table;
        let rows_before: i64 = sqlx::query_scalar(step.count)
            .fetch_one(&mut *connection)
            .await?;
        for statement in step.add_columns.into_iter().chain([step.backfill]) {
            sqlx::query(statement)
                .execute(&mut *connection)
                .await
                .map_err(|error| {
                    if is_database_busy(&error) {
                        return database_busy_refusal(&format!("`{statement}`"), &error);
                    }
                    StoreError::Migration {
                        reason: format!(
                            "`{statement}` failed inside the v5→v6 transaction: {error}"
                        ),
                        remedy: format!(
                            "the error names the cause — if it is a trigger or view on {table}, remove it — then start again; the database was not modified"
                        ),
                    }
                })?;
        }
        let rows_after: i64 = sqlx::query_scalar(step.count)
            .fetch_one(&mut *connection)
            .await?;
        let rows_unverified: i64 = sqlx::query_scalar(step.count_unverified)
            .fetch_one(&mut *connection)
            .await?;
        if rows_after != rows_before || rows_unverified != 0 {
            return Err(StoreError::Migration {
                reason: format!(
                    "schema v6 backfill of {table} did not verify: {rows_before} rows before, {rows_after} after, {rows_unverified} without cpu_rank = rank and NULL swap_bytes and memory_rank"
                ),
                remedy:
                    "report this with `tinytop-agent db stats --json`; the database was not modified"
                        .to_string(),
            });
        }
        row_counts[index] = rows_after;
    }
    let [fast_rows, minute_rows] = row_counts;

    let duration_ms = started.elapsed().as_millis().min(i64::MAX as u128) as i64;
    let details_json = serde_json::to_string(&serde_json::json!({
        "fromVersion": 5,
        "toVersion": 6,
        "fastRows": fast_rows,
        "minuteRows": minute_rows,
        "durationMs": duration_ms,
    }))?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v5 to v6', ?)
        "#,
    )
    .bind(now_ms)
    .bind(details_json)
    .execute(&mut *connection)
    .await?;
    sqlx::query("PRAGMA user_version = 6")
        .execute(&mut *connection)
        .await?;

    Ok(Some(SchemaV6Counts {
        fast_rows,
        minute_rows,
        duration_ms,
    }))
}

/// The backfill `cpu_rank = rank` is a fact only where `rank` was a position
/// in the CPU list. Before 0.13.0 a capture was the top N by CPU and N could
/// not be configured above [`MAX_TOP_PROCESS_COUNT`]; the 0.13.0 collector
/// emits up to 2N rows and its store numbered all of them with `rank`. A
/// capture larger than the bound was therefore written with `rank` as an
/// ordinal, and the backfill would give its memory-only rows a CPU rank they
/// never had. Such a file is refused before anything is written.
///
/// This catches a 0.13.0 capture only when it is larger than the bound: one
/// written at N = 12 holds at most 24 rows and is indistinguishable here from
/// a capture written at N = 24 by an older binary (ADR 0037).
async fn refuse_captures_larger_than_the_cpu_list(
    connection: &mut SqliteConnection,
    step: &ProcessTableV6,
) -> Result<(), StoreError> {
    let (oversize_captures, largest): (i64, Option<i64>) = sqlx::query_as(step.oversize_captures)
        .bind(MAX_TOP_PROCESS_COUNT)
        .fetch_one(&mut *connection)
        .await?;
    let Some(largest) = largest.filter(|_| oversize_captures > 0) else {
        return Ok(());
    };
    let table = step.table;
    Err(StoreError::Migration {
        reason: format!(
            "schema v6 migration found {oversize_captures} capture(s) in {table} holding more than {MAX_TOP_PROCESS_COUNT} process rows (the largest holds {largest}); before 0.13.0 a capture never held more than the configured process count, at most {MAX_TOP_PROCESS_COUNT}, so `rank` is already an ordinal in those captures and `cpu_rank = rank` would mislabel their rows"
        ),
        remedy: format!(
            "{table} was written by tinytop-agent 0.13.0, which must not run against a database that is migrated later — restore a backup taken before that binary ran (`./tinytop db backup` writes one) or move the file aside so a fresh one is created, then start again; the database was not modified"
        ),
    })
}

/// SQLite's primary result code for "another connection holds the lock"
/// (`SQLITE_BUSY`); sqlx reports the extended code, whose low byte it is.
const SQLITE_BUSY_PRIMARY_CODE: i64 = 5;
const SQLITE_PRIMARY_CODE_MASK: i64 = 0xff;

fn is_database_busy(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|error| error.code())
        .and_then(|code| code.parse::<i64>().ok())
        .is_some_and(|code| code & SQLITE_PRIMARY_CODE_MASK == SQLITE_BUSY_PRIMARY_CODE)
}

/// A lock collision is not a schema problem and gets its own remedy: the
/// operator has a second process to find, not a trigger or a view.
fn database_busy_refusal(statement: &str, error: &sqlx::Error) -> StoreError {
    database_busy_refusal_for("v6", statement, error)
}

fn database_busy_refusal_for(
    target_version: &str,
    statement: &str,
    error: &sqlx::Error,
) -> StoreError {
    StoreError::Migration {
        reason: format!(
            "the database is locked by another process: {statement} could not take the write lock for the schema {target_version} migration ({error})"
        ),
        remedy: "another tinytop process holds the database — stop it (`./tinytop stop`, or `./tinytop systemd stop` for the service) or wait for it to finish, then start again; the database was not modified".to_string(),
    }
}

async fn rollback_v6_transaction<T>(
    connection: &mut SqliteConnection,
    error: StoreError,
) -> Result<T, StoreError> {
    let error = match error {
        StoreError::Sqlx(ref source) if is_database_busy(source) => {
            database_busy_refusal("v5 to v6 transaction", source)
        }
        other => other,
    };
    if let Err(source) = sqlx::query("ROLLBACK").execute(&mut *connection).await {
        eprintln!("schema v6 migration rollback failed after {error}: {source}");
    }
    Err(error)
}

async fn migrate_v4_to_v5(pool: &SqlitePool, now_ms: i64) -> Result<(), StoreError> {
    let started = Instant::now();
    // ADR 0026 decision 1 is purely additive. No table is rebuilt, so the
    // row-count, pre-image, and in-flight guards required for rebuilds do not apply.
    let Some(mut transaction) = migration_step(pool, 4).await? else {
        return Ok(());
    };
    for statement_group in [CREATE_SENSOR_TABLES_V5_SQL, CREATE_SCHEMA_V5_TAIL_SQL] {
        sqlx::raw_sql(statement_group)
            .execute(&mut *transaction)
            .await?;
    }
    let duration_ms = started.elapsed().as_millis().min(i64::MAX as u128) as i64;
    let details_json = serde_json::to_string(&serde_json::json!({
        "fromVersion": 4,
        "toVersion": 5,
        "durationMs": duration_ms,
    }))?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v4 to v5', ?)
        "#,
    )
    .bind(now_ms)
    .bind(details_json)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;

    eprintln!(
        "history migration info: schema v4 → v5 in {duration_ms} ms (sensor_dim and sensor_samples created)"
    );
    Ok(())
}

/// A version observed by the dispatcher is only a hint. Validate the
/// actual file while holding the SQLite write reservation (ADR 0065).
async fn locked_schema(
    pool: &SqlitePool,
) -> Result<(Transaction<'static, Sqlite>, i64), StoreError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(|error| {
        if is_database_busy(&error) {
            database_busy_refusal_for("upgrade", "`BEGIN IMMEDIATE`", &error)
        } else {
            StoreError::from(error)
        }
    })?;
    let version = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *tx)
        .await?;
    Ok((tx, version))
}

fn changed_schema(version: i64, expected: i64) -> StoreError {
    StoreError::Migration {
        reason: format!("schema version {version} under the write lock, expected v{expected}"),
        remedy: "check for another writer and run `tinytop-agent db check` before retrying".into(),
    }
}

async fn migration_step(
    pool: &SqlitePool,
    expected: i64,
) -> Result<Option<Transaction<'static, Sqlite>>, StoreError> {
    let (tx, version) = locked_schema(pool).await?;
    if version == expected {
        Ok(Some(tx))
    } else if (expected + 1..=SCHEMA_VERSION).contains(&version) {
        tx.rollback().await?;
        Ok(None)
    } else {
        Err(changed_schema(version, expected))
    }
}

async fn apply_schema_groups(
    pool: &SqlitePool,
    expected: i64,
    statement_groups: &[&'static str],
) -> Result<(), StoreError> {
    let (tx, version) = locked_schema(pool).await?;
    if version != expected {
        return Err(changed_schema(version, expected));
    }
    install_schema(tx, statement_groups).await
}

async fn install_schema(
    mut tx: Transaction<'_, Sqlite>,
    statement_groups: &[&'static str],
) -> Result<(), StoreError> {
    for group in statement_groups {
        sqlx::raw_sql(*group).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn migrate_v1_to_v2(
    pool: &SqlitePool,
    _db_path: &Path,
    now_ms: i64,
) -> Result<(), StoreError> {
    let linked_version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(pool)
        .await?;
    require_sqlite_at_least(&linked_version, (3, 35, 0))?;

    let started = Instant::now();
    let Some(mut transaction) = migration_step(pool, 1).await? else {
        return Ok(());
    };
    sqlx::raw_sql(CREATE_PROCESS_COMMANDS_V2_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::raw_sql(CREATE_PROCESS_SAMPLES_FAST_V2_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "ALTER TABLE process_samples ADD COLUMN command_id INTEGER REFERENCES process_commands(command_id)",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT OR IGNORE INTO process_commands (command) SELECT DISTINCT command FROM process_samples",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "UPDATE process_samples SET command_id = (SELECT command_id FROM process_commands WHERE command = process_samples.command)",
    )
    .execute(&mut *transaction)
    .await?;

    let missing_command_ids: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM process_samples WHERE command_id IS NULL")
            .fetch_one(&mut *transaction)
            .await?;
    if missing_command_ids > 0 {
        return Err(StoreError::Migration {
            reason: format!(
                "schema v2 backfill left {missing_command_ids} process_samples rows without a command_id"
            ),
            remedy:
                "report this with `tinytop-agent db stats --json`; the database was not modified"
                    .to_string(),
        });
    }

    sqlx::query(
        "CREATE INDEX IF NOT EXISTS idx_process_samples_command ON process_samples (command_id)",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query("ALTER TABLE process_samples DROP COLUMN command")
        .execute(&mut *transaction)
        .await
        .map_err(|error| StoreError::Migration {
            reason: format!(
                "ALTER TABLE process_samples DROP COLUMN command failed inside the v1→v2 transaction: {error} (linked SQLite {linked_version})"
            ),
            remedy: "remove the index, trigger or view that references process_samples.command and restart; the database was not modified".to_string(),
        })?;

    let commands_interned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_commands")
        .fetch_one(&mut *transaction)
        .await?;
    let process_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples")
        .fetch_one(&mut *transaction)
        .await?;
    let duration_ms = started.elapsed().as_millis().min(i64::MAX as u128) as i64;
    let details_json = serde_json::to_string(&serde_json::json!({
        "fromVersion": 1,
        "toVersion": 2,
        "commandsInterned": commands_interned,
        "processRows": process_rows,
        "durationMs": duration_ms,
    }))?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v1 to v2', ?)
        "#,
    )
    .bind(now_ms)
    .bind(details_json)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("PRAGMA user_version = 2")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;

    eprintln!(
        "history migration info: schema v1 → v2 in {duration_ms} ms ({commands_interned} commands interned over {process_rows} process rows)"
    );
    Ok(())
}

async fn migrate_v2_to_v3(pool: &SqlitePool, now_ms: i64) -> Result<(), StoreError> {
    let started = Instant::now();
    let Some(mut transaction) = migration_step(pool, 2).await? else {
        return Ok(());
    };

    sqlx::query(CREATE_HOST_IDENTITY_V3_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(CREATE_FS_MOUNT_EVENTS_V3_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(CREATE_METRIC_SAMPLES_V3_TEMP_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(COPY_METRIC_SAMPLES_TO_V3_SQL)
        .execute(&mut *transaction)
        .await?;

    let json_rows = sqlx::query_as::<_, (i64, i64, String)>(
        r#"
        SELECT sample_id, captured_at_ms, snapshot_json
        FROM metric_samples
        WHERE snapshot_json IS NOT NULL
        ORDER BY sample_id
        "#,
    )
    .fetch_all(&mut *transaction)
    .await?;
    let json_rows_decoded = i64::try_from(json_rows.len()).map_err(|_| StoreError::Migration {
        reason: "schema v3 JSON row count exceeds SQLite INTEGER capacity".to_string(),
        remedy: "inspect the database with `db check`; the database was not modified".to_string(),
    })?;
    let mut legacy_inode_rows_normalised = 0_i64;

    for (sample_id, captured_at_ms, snapshot_json) in json_rows {
        let mut value = serde_json::from_str::<serde_json::Value>(&snapshot_json).map_err(
            |error| StoreError::Migration {
                reason: format!(
                    "metric_samples row {sample_id} holds snapshot JSON that does not decode: {error}"
                ),
                remedy: "a row this version cannot decode — back up the database, then clear that row's payload (UPDATE metric_samples SET snapshot_json = NULL WHERE sample_id = <n>; see INSTALL.md, Upgrade) and start again; the database was not modified".to_string(),
            },
        )?;
        if normalise_legacy_snapshot(&mut value) > 0 {
            legacy_inode_rows_normalised += 1;
        }
        let snapshot = serde_json::from_value::<SystemSnapshot>(value).map_err(|error| {
            StoreError::Migration {
                reason: format!(
                    "metric_samples row {sample_id} holds snapshot JSON that does not decode: {error}"
                ),
                remedy: "a row this version cannot decode — back up the database, then clear that row's payload (UPDATE metric_samples SET snapshot_json = NULL WHERE sample_id = <n>; see INSTALL.md, Upgrade) and start again; the database was not modified".to_string(),
            }
        })?;
        let identity = &snapshot.identity;
        let runtime = &identity.runtime;
        sqlx::query(
            r#"
            INSERT OR IGNORE INTO host_identity (
              first_seen_ms, hostname, platform, arch, distro, kernel,
              runtime_kind, runtime_confidence, runtime_reason
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind(captured_at_ms)
        .bind(&identity.hostname)
        .bind(&identity.platform)
        .bind(&identity.arch)
        .bind(&identity.distro)
        .bind(&identity.kernel)
        .bind(runtime.kind.as_str())
        .bind(runtime.confidence.as_str())
        .bind(&runtime.reason)
        .execute(&mut *transaction)
        .await?;

        let identity_id: i64 = sqlx::query_scalar(
            r#"
            SELECT identity_id
            FROM host_identity
            WHERE hostname = ?
              AND platform = ?
              AND arch = ?
              AND distro = ?
              AND kernel = ?
              AND runtime_kind = ?
              AND runtime_confidence = ?
              AND runtime_reason = ?
            "#,
        )
        .bind(&identity.hostname)
        .bind(&identity.platform)
        .bind(&identity.arch)
        .bind(&identity.distro)
        .bind(&identity.kernel)
        .bind(runtime.kind.as_str())
        .bind(runtime.confidence.as_str())
        .bind(&runtime.reason)
        .fetch_one(&mut *transaction)
        .await?;

        let uptime_seconds =
            migration_u64_to_i64(identity.uptime_seconds, sample_id, "identity.uptimeSeconds")?;
        let memory_available_bytes = migration_u64_to_i64(
            snapshot.memory.available_bytes,
            sample_id,
            "memory.availableBytes",
        )?;
        let swap_free_bytes =
            migration_u64_to_i64(snapshot.swap.free_bytes, sample_id, "swap.freeBytes")?;
        let last_pid = snapshot
            .load
            .last_pid
            .map(|value| migration_u64_to_i64(value, sample_id, "load.lastPid"))
            .transpose()?;

        sqlx::query(
            r#"
            UPDATE metric_samples_v3
            SET identity_id = ?,
                uptime_seconds = ?,
                memory_available_bytes = ?,
                swap_free_bytes = ?,
                last_pid = ?,
                filesystems_captured_at_ms = ?
            WHERE sample_id = ?
            "#,
        )
        .bind(identity_id)
        .bind(uptime_seconds)
        .bind(memory_available_bytes)
        .bind(swap_free_bytes)
        .bind(last_pid)
        .bind(snapshot.filesystems_captured_at_ms)
        .bind(sample_id)
        .execute(&mut *transaction)
        .await?;
    }

    let assembleable_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM metric_samples_v3 WHERE identity_id IS NOT NULL")
            .fetch_one(&mut *transaction)
            .await?;
    if assembleable_rows != json_rows_decoded {
        return Err(StoreError::Migration {
            reason: format!(
                "schema v3 backfill decoded {json_rows_decoded} JSON rows but made {assembleable_rows} metric_samples rows assembleable"
            ),
            remedy: "inspect the database with `db check`; the database was not modified"
                .to_string(),
        });
    }

    let sample_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metric_samples_v3")
        .fetch_one(&mut *transaction)
        .await?;
    let identities_interned: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM host_identity")
        .fetch_one(&mut *transaction)
        .await?;

    sqlx::query("DROP TABLE metric_samples")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("ALTER TABLE metric_samples_v3 RENAME TO metric_samples")
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "CREATE INDEX idx_metric_samples_captured_at ON metric_samples (captured_at_ms DESC)",
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "CREATE INDEX idx_metric_samples_runtime_captured_at ON metric_samples (runtime_kind, captured_at_ms DESC)",
    )
    .execute(&mut *transaction)
    .await?;

    let appear_events = sqlx::query(
        r#"
        INSERT INTO fs_mount_events (captured_at_ms, mount, present)
        SELECT MIN(captured_at_ms), mount, 1
        FROM fs_samples
        GROUP BY mount
        "#,
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    let disappear_events = sqlx::query(
        r#"
        INSERT INTO fs_mount_events (captured_at_ms, mount, present)
        SELECT MAX(captured_at_ms) + 1, mount, 0
        FROM fs_samples
        GROUP BY mount
        HAVING MAX(captured_at_ms) < (SELECT MAX(captured_at_ms) FROM fs_samples)
        "#,
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    let events_written =
        i64::try_from(appear_events.saturating_add(disappear_events)).map_err(|_| {
            StoreError::Migration {
                reason: "schema v3 filesystem event count exceeds SQLite INTEGER capacity"
                    .to_string(),
                remedy: "inspect the database with `db check`; the database was not modified"
                    .to_string(),
            }
        })?;

    let duration_ms = started.elapsed().as_millis().min(i64::MAX as u128) as i64;
    let details_json = serde_json::to_string(&serde_json::json!({
        "fromVersion": 2,
        "toVersion": 3,
        "sampleRows": sample_rows,
        "jsonRowsDecoded": json_rows_decoded,
        "legacyInodeRowsNormalised": legacy_inode_rows_normalised,
        "identitiesInterned": identities_interned,
        "eventsWritten": events_written,
        "durationMs": duration_ms,
    }))?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v2 to v3', ?)
        "#,
    )
    .bind(now_ms)
    .bind(details_json)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("PRAGMA user_version = 3")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;

    eprintln!(
        "history migration info: schema v2 → v3 in {duration_ms} ms ({json_rows_decoded} JSON rows decoded, {identities_interned} identities interned, {events_written} filesystem events written over {sample_rows} metric rows, {legacy_inode_rows_normalised} rows with legacy negative inode counts normalised)"
    );
    Ok(())
}

async fn migrate_v3_to_v4(pool: &SqlitePool, now_ms: i64) -> Result<(), StoreError> {
    let started = Instant::now();
    let Some(mut transaction) = migration_step(pool, 3).await? else {
        return Ok(());
    };

    sqlx::query(CREATE_PROCESS_SAMPLES_FAST_V4_TEMP_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(CREATE_PROCESS_SAMPLES_V4_TEMP_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::raw_sql(CREATE_GPU_TABLES_V4_SQL)
        .execute(&mut *transaction)
        .await?;

    let fast_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples_fast")
        .fetch_one(&mut *transaction)
        .await?;
    let minute_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples")
        .fetch_one(&mut *transaction)
        .await?;
    let fast_unparsed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM process_samples_fast WHERE started_at IS NOT NULL AND strftime('%s', started_at) IS NULL",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let minute_unparsed: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM process_samples WHERE started_at IS NOT NULL AND strftime('%s', started_at) IS NULL",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let started_at_unparsed =
        fast_unparsed
            .checked_add(minute_unparsed)
            .ok_or_else(|| StoreError::Migration {
                reason: "schema v4 unparsable start-time count exceeds SQLite INTEGER capacity"
                    .to_string(),
                remedy: "inspect the database with `db check`; the database was not modified"
                    .to_string(),
            })?;

    sqlx::query(
        r#"
        INSERT INTO process_samples_fast_v4 (
          captured_at_ms, rank, pid, command_id, cpu_percent, memory_percent,
          rss_bytes, parent_pid, started_at_ms, gpu_percent
        )
        SELECT captured_at_ms, rank, pid, command_id, cpu_percent, memory_percent,
               rss_bytes, parent_pid,
               CAST(strftime('%s', started_at) AS INTEGER) * 1000,
               gpu_percent
        FROM process_samples_fast
        "#,
    )
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        r#"
        INSERT INTO process_samples_v4 (
          captured_at_ms, rank, pid, cpu_percent, memory_percent, rss_bytes,
          parent_pid, started_at_ms, command_id, gpu_percent
        )
        SELECT captured_at_ms, rank, pid, cpu_percent, memory_percent, rss_bytes,
               parent_pid, CAST(strftime('%s', started_at) AS INTEGER) * 1000,
               command_id, NULL
        FROM process_samples
        "#,
    )
    .execute(&mut *transaction)
    .await?;

    let copied_fast_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples_fast_v4")
        .fetch_one(&mut *transaction)
        .await?;
    if copied_fast_rows != fast_rows {
        return Err(StoreError::Migration {
            reason: format!(
                "schema v4 rebuild copied {copied_fast_rows} of {fast_rows} process_samples_fast rows"
            ),
            remedy: "inspect the database with `db check`; the database was not modified"
                .to_string(),
        });
    }
    let copied_minute_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_samples_v4")
        .fetch_one(&mut *transaction)
        .await?;
    if copied_minute_rows != minute_rows {
        return Err(StoreError::Migration {
            reason: format!(
                "schema v4 rebuild copied {copied_minute_rows} of {minute_rows} process_samples rows"
            ),
            remedy: "inspect the database with `db check`; the database was not modified"
                .to_string(),
        });
    }

    sqlx::query("DROP TABLE process_samples_fast")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("ALTER TABLE process_samples_fast_v4 RENAME TO process_samples_fast")
        .execute(&mut *transaction)
        .await?;
    sqlx::query(
        "CREATE INDEX idx_process_samples_fast_command ON process_samples_fast (command_id)",
    )
    .execute(&mut *transaction)
    .await?;

    sqlx::query("DROP TABLE process_samples")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("ALTER TABLE process_samples_v4 RENAME TO process_samples")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("CREATE INDEX idx_process_samples_time ON process_samples (captured_at_ms DESC)")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("CREATE INDEX idx_process_samples_command ON process_samples (command_id)")
        .execute(&mut *transaction)
        .await?;

    let duration_ms = started.elapsed().as_millis().min(i64::MAX as u128) as i64;
    let details_json = serde_json::to_string(&serde_json::json!({
        "fromVersion": 3,
        "toVersion": 4,
        "fastRows": fast_rows,
        "minuteRows": minute_rows,
        "startedAtUnparsed": started_at_unparsed,
        "durationMs": duration_ms,
    }))?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        VALUES (?, 'schemaMigrated', 'SQLite schema migrated from v3 to v4', ?)
        "#,
    )
    .bind(now_ms)
    .bind(details_json)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("PRAGMA user_version = 4")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;

    eprintln!(
        "history migration info: schema v3 → v4 in {duration_ms} ms ({fast_rows} fast process rows and {minute_rows} minute process rows rebuilt with started_at_ms, {started_at_unparsed} unparsable start times stored as NULL; gpu_adapters and gpu_samples created)"
    );
    Ok(())
}

/// Normalises negative inode counts emitted by the legacy Bun collector when
/// its unclamped `inodeTotal - inodeFree` subtraction observed more free inodes
/// than total inodes. The return value counts fields changed, not rows.
fn normalise_legacy_snapshot(value: &mut serde_json::Value) -> u32 {
    let Some(filesystems) = value
        .get_mut("filesystems")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return 0;
    };
    let mut fields_changed = 0_u32;
    for filesystem in filesystems {
        let Some(filesystem) = filesystem.as_object_mut() else {
            continue;
        };
        for field in ["inodeUsed", "inodeTotal"] {
            let Some(field_value) = filesystem.get_mut(field) else {
                continue;
            };
            if field_value.as_i64().is_some_and(|value| value < 0) {
                *field_value = serde_json::Value::Null;
                fields_changed += 1;
            }
        }
    }
    fields_changed
}

fn migration_u64_to_i64(
    value: u64,
    sample_id: i64,
    field: &'static str,
) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(|_| StoreError::Migration {
        reason: format!(
            "metric_samples row {sample_id} holds {field} value {value} that does not fit SQLite INTEGER"
        ),
        remedy: "a row this version cannot decode — back up the database, then clear that row's payload (UPDATE metric_samples SET snapshot_json = NULL WHERE sample_id = <n>; see INSTALL.md, Upgrade) and start again; the database was not modified".to_string(),
    })
}

#[doc(hidden)]
pub fn require_sqlite_at_least(version: &str, minimum: (u64, u64, u64)) -> Result<(), StoreError> {
    let parsed = version
        .split('.')
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok();
    let meets_minimum = parsed
        .as_deref()
        .and_then(|parts| match parts {
            [major, minor, patch] => Some((*major, *minor, *patch) >= minimum),
            _ => None,
        })
        .unwrap_or(false);
    if meets_minimum {
        Ok(())
    } else {
        Err(sqlite_version_refusal(version))
    }
}

fn sqlite_version_refusal(version: &str) -> StoreError {
    StoreError::Migration {
        reason: format!("schema migration requires SQLite ≥ 3.35.0 (linked: {version})"),
        remedy:
            "rebuild tinytop-agent against a bundled SQLite 3.35.0 or newer; no migration was attempted"
                .to_string(),
    }
}

/// Test seam for an authentic crash after the v1 schema transaction commits
/// and before the post-commit VACUUM/audit-marker phase begins.
#[doc(hidden)]
pub async fn migrate_populated_v0_schema_phase(
    pool: &SqlitePool,
    db_path: &Path,
    now_ms: i64,
    v0_json_keep_ms: i64,
) -> Result<MigrationReport, StoreError> {
    let mut transaction = migration_step(pool, 0)
        .await?
        .ok_or_else(|| StoreError::Validation("the fixture is no longer at schema v0".into()))?;
    let sample_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM metric_samples")
        .fetch_one(&mut *transaction)
        .await?;
    let audit = migrate_populated_v0_schema_phase_inner(
        transaction,
        db_path,
        now_ms,
        v0_json_keep_ms,
        sample_count,
    )
    .await?;
    Ok(audit.report)
}

async fn migrate_populated_v0_schema_phase_inner(
    mut transaction: Transaction<'_, Sqlite>,
    db_path: &Path,
    now_ms: i64,
    v0_json_keep_ms: i64,
    sample_count: i64,
) -> Result<MigrationAudit, StoreError> {
    let canonical_db_path = canonical_database_path(db_path)?;
    let pre_image_path = pre_image_path(&canonical_db_path);
    refuse_existing_pre_image(&pre_image_path)?;

    let database_bytes = database_bytes_with_wal(&canonical_db_path)?;
    let required_bytes = disk::required_pre_image_bytes(database_bytes);
    let database_dir = canonical_db_path
        .parent()
        .ok_or_else(|| StoreError::Migration {
            reason: format!(
                "database path {} has no parent directory",
                canonical_db_path.display()
            ),
            remedy: "move the database to an absolute path with a parent directory and retry"
                .to_string(),
        })?;
    let free_bytes = disk::free_bytes_at(database_dir).map_err(|error| StoreError::Migration {
        reason: undeterminable_free_space_reason(
            &canonical_db_path,
            database_bytes,
            required_bytes,
            &error,
        ),
        remedy: format!(
            "make the database filesystem visible and ensure at least {required_bytes} bytes are free, then retry"
        ),
    })?;
    if !disk::has_pre_image_headroom(database_bytes, free_bytes) {
        let bytes_to_free = required_bytes.saturating_sub(free_bytes);
        return Err(StoreError::Migration {
            reason: format!(
                "database {} has {free_bytes} free bytes but needs {required_bytes} bytes for a pre-image of {database_bytes} bytes",
                canonical_db_path.display()
            ),
            remedy: format!(
                "free at least {bytes_to_free} bytes on {} and retry; no migration was attempted",
                database_dir.display()
            ),
        });
    }

    let cutoff_ms = now_ms.saturating_sub(v0_json_keep_ms);
    let json_rows_kept: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM metric_samples WHERE captured_at_ms >= ? AND snapshot_json IS NOT NULL",
    )
    .bind(cutoff_ms)
    .fetch_one(&mut *transaction)
    .await?;
    let bytes_before = bytes_to_i64(database_bytes, "pre-migration database")?;
    backup_locked_source(
        &mut transaction,
        &canonical_db_path,
        &pre_image_path,
        PreImageRows::V0(sample_count),
    )
    .await?;
    let audit = MigrationAudit {
        report: MigrationReport {
            from: 0,
            to: 1,
            pre_image_path: Some(pre_image_path),
            samples_kept: sample_count,
            json_rows_kept,
            bytes_before,
            vacuumed_at_ms: None,
            bytes_after: None,
            duration_ms: None,
        },
        started_at_ms: now_ms,
    };
    rebuild_v0_schema(transaction, now_ms, v0_json_keep_ms, Some(&audit)).await?;
    Ok(audit)
}

fn undeterminable_free_space_reason(
    db_path: &Path,
    database_bytes: u64,
    required_bytes: u64,
    error: &io::Error,
) -> String {
    format!(
        "cannot determine free bytes for database {} with {database_bytes} bytes; {required_bytes} bytes are required for its pre-image: {error}",
        db_path.display(),
    )
}

async fn rebuild_v0_schema(
    mut transaction: Transaction<'_, Sqlite>,
    now_ms: i64,
    v0_json_keep_ms: i64,
    migration_audit: Option<&MigrationAudit>,
) -> Result<(), StoreError> {
    let cutoff_ms = now_ms.saturating_sub(v0_json_keep_ms);
    sqlx::query(CREATE_METRIC_SAMPLES_V1_TEMP_SQL)
        .execute(&mut *transaction)
        .await?;
    sqlx::query(COPY_METRIC_SAMPLES_TO_V1_SQL)
        .bind(cutoff_ms)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("DROP TABLE metric_samples")
        .execute(&mut *transaction)
        .await?;
    sqlx::query("ALTER TABLE metric_samples_v1 RENAME TO metric_samples")
        .execute(&mut *transaction)
        .await?;
    sqlx::raw_sql(CREATE_SCHEMA_V1_SQL)
        .execute(&mut *transaction)
        .await?;
    add_rollup_1m_columns(&mut transaction).await?;
    if let Some(audit) = migration_audit {
        write_migration_state(&mut transaction, audit, now_ms).await?;
    }
    transaction.commit().await?;
    Ok(())
}

async fn add_rollup_1m_columns(
    transaction: &mut Transaction<'_, Sqlite>,
) -> Result<(), StoreError> {
    for (column, alter_sql) in ROLLUP_1M_ADDITIVE_COLUMNS {
        let exists: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('metric_rollups_1m') WHERE name = ?",
        )
        .bind(column)
        .fetch_one(&mut **transaction)
        .await?;
        if exists == 0 {
            sqlx::query(alter_sql).execute(&mut **transaction).await?;
        }
    }
    Ok(())
}

async fn backup_locked_source(
    connection: &mut SqliteConnection,
    canonical_db_path: &Path,
    destination: &Path,
    rows: PreImageRows,
) -> Result<(), StoreError> {
    let source: String =
        sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name='main'")
            .fetch_one(connection)
            .await?;
    if canonical_database_path(Path::new(&source))? != canonical_db_path {
        return Err(StoreError::Validation(
            "migration path differs from the locked SQLite database".into(),
        ));
    }
    // VACUUM INTO cannot run inside a transaction. A dedicated source
    // reader sees the same committed rows while the writer reserves the
    // database. The normal writer pool has only one connection.
    let reader = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(canonical_db_path)
                .read_only(true),
        )
        .await?;
    let backup = create_pre_image(&reader, destination, rows).await;
    reader.close().await;
    backup
}

pub fn canonical_database_path(db_path: &Path) -> Result<PathBuf, StoreError> {
    db_path
        .canonicalize()
        .map_err(|error| StoreError::Migration {
            reason: format!(
                "cannot resolve database path {} before migration: {error}",
                db_path.display()
            ),
            remedy: "make the database path accessible and retry; no migration was attempted"
                .to_string(),
        })
}

pub fn pre_image_path(db_path: &Path) -> PathBuf {
    let mut path = OsString::from(db_path.as_os_str());
    path.push(".pre-v0.sqlite");
    PathBuf::from(path)
}

fn refuse_existing_pre_image(pre_image_path: &Path) -> Result<(), StoreError> {
    match std::fs::symlink_metadata(pre_image_path) {
        Ok(_) => Err(existing_pre_image_error(pre_image_path)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(StoreError::Migration {
            reason: format!(
                "cannot verify whether pre-image path {} already exists: {error}",
                pre_image_path.display()
            ),
            remedy: "make the pre-image directory readable and retry; no migration was attempted"
                .to_string(),
        }),
    }
}

fn existing_pre_image_error(path: &Path) -> StoreError {
    StoreError::Migration {
        reason: format!("pre-image path already exists: {}", path.display()),
        remedy: "move the existing pre-image to a safe location, then retry; it is never overwritten or deleted automatically"
            .to_string(),
    }
}

enum PreImageRows {
    V0(i64),
    V6(i64),
}

async fn create_pre_image(
    pool: &SqlitePool,
    destination: &Path,
    rows: PreImageRows,
) -> Result<(), StoreError> {
    let failure = |error: String| {
        StoreError::Migration {
        reason: format!("cannot complete pre-image {}: {error}", destination.display()),
        remedy: "check free space, source database integrity and destination filesystem support, then retry; no migration was attempted"
            .to_string(),
    }
    };
    if destination.to_str().is_none() {
        return Err(failure("destination path is not valid UTF-8".to_string()));
    }

    let stage = StagedBackup::create(destination).map_err(|error| failure(error.to_string()))?;
    stage
        .copy_from(pool)
        .await
        .map_err(|error| failure(error.to_string()))?;
    let mut verification = stage
        .open()
        .await
        .map_err(|error| failure(error.to_string()))?;
    let result = verify_pre_image(&mut verification, rows).await;
    let close = verification.close().await;
    result.map_err(failure)?;
    close.map_err(|error| failure(error.to_string()))?;

    let publication = stage.publish(destination).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            existing_pre_image_error(destination)
        } else {
            failure(error.to_string())
        }
    })?;
    if let crate::backup::Publication::DirectorySyncFailed(error) = publication {
        return Err(StoreError::Migration {
            reason: format!("verified pre-image {} was published but its directory could not be synced: {error}", destination.display()),
            remedy: "no migration was attempted. Check storage health, preserve the verified copy under a separate name and retry".to_string(),
        });
    }
    Ok(())
}

async fn verify_pre_image(
    connection: &mut SqliteConnection,
    rows: PreImageRows,
) -> Result<(), String> {
    let (expected_version, table, count_sql, expected_rows) = match rows {
        PreImageRows::V0(count) => (
            0,
            "metric_samples",
            "SELECT COUNT(*) FROM metric_samples",
            count,
        ),
        PreImageRows::V6(count) => (6, "fs_samples", "SELECT COUNT(*) FROM fs_samples", count),
    };
    let integrity: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut *connection)
        .await
        .map_err(|error| error.to_string())?;
    if integrity != ["ok"] {
        return Err(format!(
            "SQLite integrity_check failed: {}",
            integrity.join("; ")
        ));
    }
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut *connection)
        .await
        .map_err(|error| error.to_string())?;
    if version != expected_version {
        return Err(format!(
            "SQLite user_version is {version}, expected {expected_version}"
        ));
    }
    let actual_rows: i64 = sqlx::query_scalar(count_sql)
        .fetch_one(connection)
        .await
        .map_err(|error| error.to_string())?;
    if actual_rows != expected_rows {
        return Err(format!(
            "{table} has {actual_rows} rows, expected {expected_rows}"
        ));
    }
    Ok(())
}

async fn complete_pending_migration(
    pool: &SqlitePool,
    db_path: &Path,
) -> Result<Option<MigrationReport>, StoreError> {
    let value_json: Option<String> = sqlx::query_scalar(
        "SELECT value_json FROM history_state WHERE state_key = 'schemaMigration'",
    )
    .fetch_optional(pool)
    .await?;
    let Some(value_json) = value_json else {
        return Ok(None);
    };
    let value: JsonValue = serde_json::from_str(&value_json)?;
    if !matches!(value.get("vacuumedAtMs"), Some(JsonValue::Null)) {
        return Ok(None);
    }

    let audit: MigrationAudit = serde_json::from_value(value)?;
    let canonical_db_path = db_path
        .canonicalize()
        .map_err(|error| StoreError::Migration {
            reason: format!(
                "schema reached v1 with an incomplete migration record, but database path {} cannot be resolved: {error}",
                db_path.display()
            ),
            remedy: "keep the pre-image, make the database path accessible, and retry startup"
                .to_string(),
        })?;
    let completed = vacuum_and_complete_migration(pool, &canonical_db_path, audit).await?;
    Ok(Some(completed.report))
}

async fn vacuum_and_complete_migration(
    pool: &SqlitePool,
    db_path: &Path,
    mut audit: MigrationAudit,
) -> Result<MigrationAudit, StoreError> {
    sqlx::query("VACUUM").execute(pool).await?;
    let vacuumed_at_ms = current_time_ms();
    let bytes_after = database_bytes_with_wal(db_path)?;
    audit.report.vacuumed_at_ms = Some(vacuumed_at_ms);
    audit.report.bytes_after = Some(bytes_to_i64(bytes_after, "post-migration database")?);
    audit.report.duration_ms = Some(vacuumed_at_ms.saturating_sub(audit.started_at_ms).max(0));
    finish_migration_audit(pool, &audit, vacuumed_at_ms).await
}

async fn write_migration_state(
    transaction: &mut Transaction<'_, Sqlite>,
    audit: &MigrationAudit,
    updated_at_ms: i64,
) -> Result<(), StoreError> {
    let value_json = serde_json::to_string(&audit)?;
    sqlx::query(
        r#"
        INSERT INTO history_state (state_key, value_json, updated_at_ms)
        VALUES ('schemaMigration', ?, ?)
        ON CONFLICT(state_key) DO UPDATE SET
          value_json = excluded.value_json,
          updated_at_ms = excluded.updated_at_ms
        "#,
    )
    .bind(&value_json)
    .bind(updated_at_ms)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn finish_migration_audit(
    pool: &SqlitePool,
    audit: &MigrationAudit,
    vacuumed_at_ms: i64,
) -> Result<MigrationAudit, StoreError> {
    let value_json = serde_json::to_string(audit)?;
    let (mut transaction, version) = locked_schema(pool).await?;
    if !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(changed_schema(version, 1));
    }
    let current: String = sqlx::query_scalar(
        "SELECT value_json FROM history_state WHERE state_key = 'schemaMigration'",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let existing: MigrationAudit = serde_json::from_str(&current)?;
    if existing.report.vacuumed_at_ms.is_some() {
        transaction.rollback().await?;
        return Ok(existing);
    }
    if existing.started_at_ms != audit.started_at_ms
        || existing.report.pre_image_path != audit.report.pre_image_path
    {
        return Err(StoreError::Validation(
            "migration audit changed during VACUUM".into(),
        ));
    }
    write_migration_state(&mut transaction, audit, vacuumed_at_ms).await?;
    sqlx::query(
        r#"
        INSERT INTO app_events (occurred_at_ms, marker_type, label, details_json)
        SELECT ?, 'schemaMigrated', 'SQLite schema migrated from v0 to v1', ?
        WHERE NOT EXISTS (
          SELECT 1 FROM app_events WHERE marker_type = 'schemaMigrated' AND label = 'SQLite schema migrated from v0 to v1'
        )
        "#,
    )
    .bind(vacuumed_at_ms)
    .bind(&value_json)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(audit.clone())
}

fn current_time_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

fn bytes_to_i64(bytes: u64, description: &str) -> Result<i64, StoreError> {
    i64::try_from(bytes).map_err(|_| StoreError::Migration {
        reason: format!("{description} size {bytes} does not fit in SQLite INTEGER"),
        remedy: "keep the pre-image and inspect the database before retrying".to_string(),
    })
}

fn database_bytes_with_wal(canonical_db_path: &Path) -> Result<u64, StoreError> {
    let main_bytes = std::fs::symlink_metadata(canonical_db_path)
        .map_err(|error| StoreError::Migration {
            reason: format!(
                "database bytes check could not read the main file at {}: {error}",
                canonical_db_path.display()
            ),
            remedy: "make the database file readable and retry; if the schema phase already committed, keep the pre-image and retry startup"
                .to_string(),
        })?
        .len();
    let mut wal_path = OsString::from(canonical_db_path.as_os_str());
    wal_path.push("-wal");
    let wal_path = PathBuf::from(wal_path);
    let wal_bytes = match std::fs::symlink_metadata(&wal_path) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => {
            return Err(StoreError::Migration {
                reason: format!(
                    "database WAL bytes check could not read {}: {error}",
                    wal_path.display()
                ),
                remedy: "make the database WAL path readable and retry; if the schema phase already committed, keep the pre-image and retry startup"
                    .to_string(),
            });
        }
    };
    main_bytes
        .checked_add(wal_bytes)
        .ok_or_else(|| StoreError::Migration {
            reason: format!(
                "database bytes check overflowed for observed main file {main_bytes} and WAL {wal_bytes} bytes"
            ),
            remedy: "keep the database and WAL unchanged and inspect their sizes before retrying"
                .to_string(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pre_image_verification_failure_leaves_destination_available_for_retry() {
        let pool = memory_pool().await;
        sqlx::raw_sql(
            "CREATE TABLE metric_samples (id INTEGER); INSERT INTO metric_samples VALUES (1);
             CREATE TABLE fs_samples (id INTEGER); INSERT INTO fs_samples VALUES (1);",
        )
        .execute(&pool)
        .await
        .unwrap();
        let directory = std::env::temp_dir().join(crate::private_files::temporary_name());
        crate::private_files::create_private_dir(&directory).unwrap();

        for (version_sql, filename, rejected, valid) in [
            (
                "PRAGMA user_version = 0",
                "pre-v0.sqlite",
                PreImageRows::V0(2),
                PreImageRows::V0(1),
            ),
            (
                "PRAGMA user_version = 6",
                "pre-v6.sqlite",
                PreImageRows::V6(2),
                PreImageRows::V6(1),
            ),
        ] {
            sqlx::query(version_sql).execute(&pool).await.unwrap();
            let destination = directory.join(filename);
            let error = create_pre_image(&pool, &destination, rejected)
                .await
                .unwrap_err();
            assert!(
                matches!(error, StoreError::Migration { reason, .. } if reason.contains("has 1 rows, expected 2"))
            );
            assert!(!destination.exists());

            create_pre_image(&pool, &destination, valid).await.unwrap();
            assert!(destination.is_file());
        }
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 2);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn normalise_legacy_snapshot_nulls_negative_inode_fields_and_counts_fields() {
        let mut only_inode_used = serde_json::json!({
            "filesystems": [{ "inodeUsed": -999001, "inodeTotal": 999 }],
        });
        assert_eq!(normalise_legacy_snapshot(&mut only_inode_used), 1);
        assert_eq!(
            only_inode_used["filesystems"][0]["inodeUsed"],
            JsonValue::Null
        );
        assert_eq!(only_inode_used["filesystems"][0]["inodeTotal"], 999);

        let mut both = serde_json::json!({
            "filesystems": [{ "inodeUsed": -1, "inodeTotal": -2 }],
        });
        assert_eq!(normalise_legacy_snapshot(&mut both), 2);
        assert_eq!(both["filesystems"][0]["inodeUsed"], JsonValue::Null);
        assert_eq!(both["filesystems"][0]["inodeTotal"], JsonValue::Null);
    }

    #[test]
    fn normalise_legacy_snapshot_leaves_other_inode_values_byte_identical() {
        let mut value = serde_json::json!({
            "filesystems": [
                { "inodeUsed": 0, "inodeTotal": 1 },
                { "inodeUsed": null, "inodeTotal": null },
                { "inodeUsed": -1.5, "inodeTotal": -2.5 },
                { "inodeUsed": "x", "inodeTotal": "x" },
                { "inodeUsed": true, "inodeTotal": true },
                { "inodeTotal": 999 },
                { "inodeUsed": 999 }
            ],
        });
        let before = serde_json::to_vec(&value).expect("fixture JSON should serialize");

        assert_eq!(normalise_legacy_snapshot(&mut value), 0);
        assert_eq!(
            serde_json::to_vec(&value).expect("normalised JSON should serialize"),
            before
        );
    }

    #[test]
    fn normalise_legacy_snapshot_leaves_other_filesystem_shapes_byte_identical() {
        for mut value in [
            serde_json::json!({ "identity": {} }),
            serde_json::json!({ "filesystems": null }),
            serde_json::json!({ "filesystems": { "inodeUsed": -1 } }),
            serde_json::json!({ "filesystems": [null, 1, "x", true, []] }),
        ] {
            let before = serde_json::to_vec(&value).expect("fixture JSON should serialize");
            assert_eq!(normalise_legacy_snapshot(&mut value), 0);
            assert_eq!(
                serde_json::to_vec(&value).expect("normalised JSON should serialize"),
                before
            );
        }
    }

    #[test]
    fn normalise_legacy_snapshot_counts_fields_across_filesystems() {
        let mut value = serde_json::json!({
            "filesystems": [
                { "mount": "/a", "inodeUsed": -1, "inodeTotal": 10 },
                { "mount": "/b", "inodeUsed": 10, "inodeTotal": -1 }
            ],
        });

        assert_eq!(normalise_legacy_snapshot(&mut value), 2);
        assert_eq!(value["filesystems"][0]["inodeUsed"], JsonValue::Null);
        assert_eq!(value["filesystems"][1]["inodeTotal"], JsonValue::Null);
    }

    #[tokio::test]
    async fn schema_group_failure_rolls_back_fresh_schema() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory fixture should connect");

        let error = apply_schema_groups(
            &pool,
            0,
            &[
                "CREATE TABLE partial_v2 (value INTEGER)",
                "this is not valid SQLite",
            ],
        )
        .await
        .expect_err("the injected schema failure should be returned");
        assert!(error.to_string().contains("syntax error"));
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'partial_v2'",
            )
            .fetch_one(&pool)
            .await
            .expect("schema should remain readable"),
            0
        );
    }

    #[test]
    fn database_bytes_with_wal_counts_the_main_file_and_optional_sidecar() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("test clock should be after the epoch")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "tinytop-migration-wal-bytes-{}-{stamp}",
            std::process::id()
        ));
        assert!(directory.starts_with(std::env::temp_dir()));
        std::fs::create_dir_all(&directory).expect("fixture directory should be created");
        let database_path = directory.join("history.sqlite");
        let wal_path = PathBuf::from(format!("{}-wal", database_path.display()));
        std::fs::write(&database_path, vec![0_u8; 4_096])
            .expect("fixture database should be written");

        assert_eq!(
            database_bytes_with_wal(&database_path).expect("main size should read"),
            4_096
        );

        std::fs::write(&wal_path, vec![0_u8; 8_192]).expect("fixture WAL should be written");
        assert_eq!(
            database_bytes_with_wal(&database_path).expect("main plus WAL size should read"),
            12_288
        );

        std::fs::remove_dir_all(&directory).expect("owned fixture directory should be removed");
    }

    #[test]
    fn undeterminable_free_space_reason_names_database_and_required_bytes() {
        let error = io::Error::new(io::ErrorKind::NotFound, "fixture mount lookup failed");

        let reason = undeterminable_free_space_reason(
            Path::new("/var/lib/tinytop/history.sqlite"),
            4_096,
            4_915,
            &error,
        );

        assert!(reason.contains("4096"), "missing database bytes: {reason}");
        assert!(reason.contains("4915"), "missing required bytes: {reason}");
    }

    type TableInfoRow = (i64, String, String, i64, Option<String>, i64);

    async fn sensor_table_info(pool: &SqlitePool, table: &str) -> Vec<TableInfoRow> {
        let query = match table {
            "sensor_dim" => "PRAGMA table_info(sensor_dim)",
            "sensor_samples" => "PRAGMA table_info(sensor_samples)",
            other => panic!("unsupported sensor table {other}"),
        };
        use sqlx::Row as _;
        sqlx::query(query)
            .fetch_all(pool)
            .await
            .expect("sensor table_info")
            .into_iter()
            .map(|row| {
                (
                    row.get("cid"),
                    row.get("name"),
                    row.get("type"),
                    row.get("notnull"),
                    row.get("dflt_value"),
                    row.get("pk"),
                )
            })
            .collect()
    }

    async fn memory_pool() -> SqlitePool {
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory fixture should connect")
    }

    #[tokio::test]
    async fn fresh_v5_and_migrated_v4_sensor_table_shapes_are_identical() {
        // Break caught: fresh-v5 and v4→v5 DDL drift in order, nullability, or keys.
        let fresh = memory_pool().await;
        apply_schema_groups(&fresh, 0, &CREATE_SCHEMA_V5_SQL)
            .await
            .expect("fresh v5 schema");
        assert_eq!(
            sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&fresh)
                .await
                .expect("fresh version"),
            5
        );

        let migrated = memory_pool().await;
        apply_schema_groups(&migrated, 0, &CREATE_SCHEMA_V4_SQL)
            .await
            .expect("v4 schema");
        migrate_v4_to_v5(&migrated, 1_000)
            .await
            .expect("v4 to v5 migration");

        for table in ["sensor_dim", "sensor_samples"] {
            assert_eq!(
                sensor_table_info(&migrated, table).await,
                sensor_table_info(&fresh, table).await,
                "table_info differs for {table}"
            );
        }
    }

    #[tokio::test]
    async fn v4_to_v5_keeps_all_existing_row_counts() {
        // Break caught: the additive migration rebuilds or deletes an existing history table.
        let pool = memory_pool().await;
        apply_schema_groups(&pool, 0, &CREATE_SCHEMA_V4_SQL)
            .await
            .expect("v4 schema");
        sqlx::query(
            r#"INSERT INTO metric_samples (
              captured_at_ms, snapshot_timestamp, hostname, runtime_kind,
              cpu_usage_percent, cpu_cores, memory_used_percent, memory_used_bytes,
              memory_total_bytes, swap_used_percent, swap_used_bytes, swap_total_bytes,
              load_one, load_five, load_fifteen, load_percent
            ) VALUES (1, 'fixture', 'host', 'linux', 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1)"#,
        )
        .execute(&pool)
        .await
        .expect("metric row");
        sqlx::query("INSERT INTO process_commands (command_id, command) VALUES (1, 'fixture')")
            .execute(&pool)
            .await
            .expect("command row");
        sqlx::query(
            "INSERT INTO process_samples_fast (captured_at_ms, rank, pid, command_id, cpu_percent, memory_percent, rss_bytes) VALUES (1, 0, 1, 1, 1, 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("fast process row");
        sqlx::query(
            "INSERT INTO process_samples (captured_at_ms, rank, pid, cpu_percent, memory_percent, rss_bytes, command_id) VALUES (1, 0, 1, 1, 1, 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("minute process row");
        sqlx::query(
            "INSERT INTO gpu_adapters (adapter_id, stable_id, vendor, name, driver, first_seen_ms, last_seen_ms) VALUES (1, 'pci-test', 'test', 'test', 'test', 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("GPU adapter");
        sqlx::query(
            "INSERT INTO gpu_samples (captured_at_ms, adapter_id, busy_percent) VALUES (1, 1, 1)",
        )
        .execute(&pool)
        .await
        .expect("GPU sample");

        migrate_v4_to_v5(&pool, 2_000)
            .await
            .expect("v4 to v5 migration");

        for table in [
            "metric_samples",
            "gpu_samples",
            "process_samples_fast",
            "process_samples",
        ] {
            let count: i64 =
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {table}")))
                    .fetch_one(&pool)
                    .await
                    .expect("preserved row count");
            assert_eq!(count, 1, "row count changed for {table}");
        }
    }

    #[tokio::test]
    async fn v1_schema_chains_to_v8_and_v9_is_refused() {
        // Break caught: the dispatcher stops at an intermediate version or accepts future DDL.
        let pool = memory_pool().await;
        sqlx::raw_sql(CREATE_SCHEMA_V1_SQL)
            .execute(&pool)
            .await
            .expect("v1 schema");
        ensure_schema(&pool, Path::new(":memory:"), 1_000)
            .await
            .expect("v1 migration chain");
        assert_eq!(
            sqlx::query_scalar::<_, i64>("PRAGMA user_version")
                .fetch_one(&pool)
                .await
                .expect("migrated version"),
            8
        );

        sqlx::query("PRAGMA user_version = 9")
            .execute(&pool)
            .await
            .expect("future version fixture");
        let error = ensure_schema(&pool, Path::new("migration-v9-fixture.sqlite"), 2_000)
            .await
            .expect_err("v9 must be refused");
        assert!(
            error
                .to_string()
                .contains("unsupported SQLite schema version 9")
        );
    }
}
