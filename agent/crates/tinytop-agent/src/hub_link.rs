//! Sends this machine's data to a hub, if its owner joined one.
//!
//! The daemon looks at the link file every few seconds, so `tinytop hub join`
//! and `tinytop hub leave` take effect without a restart. The file holds a
//! token. It is not in the database on purpose: exporting settings or copying
//! the database can't carry it along.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tinytop_collectors::NativeCollector;
use tinytop_link::{
    FilesystemFacts, GpuFacts, MinuteBlock, ProcessLine, SeriesDef, Unit,
    limits::{DISK_SUMMARY_MINUTES, MAX_MINUTES_PER_BATCH, MINUTE_MS},
    sender::{Facts, LinkStatus, MinuteBuilder, Reading, Sender, Source},
    state::{LinkState, replace_file},
};
use tinytop_store::{
    HistoryQuery, SqliteHistoryStore, StoreError,
    ladder::{Stat, Tier},
    load_percent,
    minute_summaries::{MinuteMetric, SensorDescription},
};
use tinytop_types::{SensorKind, SystemSnapshot};
use tokio::{
    sync::{Mutex, watch},
    task::JoinHandle,
};

use crate::writer::CaptureCompletion;

const LINK_FILE: &str = "hub-link.json";
const STATUS_FILE: &str = "hub-link-status.json";
const LEGACY_OWNER_FILE: &str = "hub-link-owner.json";
const MAX_OWNER_BYTES: u64 = 4 * 1024;
const LOOK_EVERY: Duration = Duration::from_secs(5);
const WRITE_STATUS_EVERY: Duration = Duration::from_secs(30);
/// The mount whose use the one-minute tier keeps.
const ROOT: &str = "/";
/// Rows in one read of the disks' history, the most that the store returns.
const DISK_ROWS: i64 = 10_000;
/// Longest program name that is sent.
const NAME_CHARS: usize = 64;

type Latest = watch::Receiver<Option<Arc<SystemSnapshot>>>;
type Capture = Arc<Mutex<NativeCollector>>;
type Completions = Arc<std::sync::Mutex<CaptureCompletion>>;

/// Use the same identity for a daemon, CLI command and symlink to a database.
/// Resolve existing parents even before a new database has been created.
pub(crate) fn resolve_database_path(database: &Path) -> std::io::Result<PathBuf> {
    let mut ancestor = database.to_path_buf();
    let mut missing = Vec::new();
    loop {
        match std::fs::canonicalize(&ancestor) {
            Ok(mut resolved) => {
                for name in missing.into_iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if std::fs::symlink_metadata(&ancestor).is_ok() {
                    return Err(error);
                }
                let name = ancestor.file_name().ok_or(error)?.to_os_string();
                missing.push(name);
                ancestor = ancestor.parent().unwrap_or(Path::new(".")).to_path_buf();
                if ancestor.as_os_str().is_empty() {
                    ancestor = PathBuf::from(".");
                }
            }
            Err(error) => return Err(error),
        }
    }
}

/// Scoped state follows the real database; 0.33 legacy state follows the
/// configured file name. Resolving only the parent preserves a database-file
/// symlink's original legacy hub instead of silently choosing another folder.
pub(crate) struct HubPaths {
    database: PathBuf,
    configured_database: PathBuf,
}

impl HubPaths {
    pub(crate) fn new(configured: &Path) -> std::io::Result<Self> {
        let database = resolve_database_path(configured)?;
        let name = configured
            .file_name()
            .ok_or_else(|| std::io::Error::other("the configured database has no file name"))?;
        let parent = configured
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let configured_database = resolve_database_path(parent)?.join(name);
        Ok(Self {
            database,
            configured_database,
        })
    }
}

impl std::ops::Deref for HubPaths {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.database
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct LegacyOwner {
    pub(crate) database: String,
    #[serde(default)]
    pub(crate) stopped: bool,
}

pub(crate) fn legacy_owner(database: &HubPaths) -> std::io::Result<Option<LegacyOwner>> {
    use std::io::Read;
    let path = legacy_owner_path(database);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(metadata) if !metadata.is_file() => {
            return Err(std::io::Error::other(
                "the legacy hub owner marker is not a regular file",
            ));
        }
        Ok(_) => {}
    }
    #[cfg(windows)]
    let file = tinytop_link::windows_private::read(&path)?;
    #[cfg(not(windows))]
    let file = std::fs::File::open(&path)?;
    let mut bytes = Vec::new();
    file.take(MAX_OWNER_BYTES + 1).read_to_end(&mut bytes)?;
    let owner: LegacyOwner = serde_json::from_slice(&bytes).map_err(|_| {
        std::io::Error::other(
            "the legacy hub owner marker is damaged; legacy reporting is disabled",
        )
    })?;
    if bytes.len() > usize::try_from(MAX_OWNER_BYTES).unwrap_or(usize::MAX)
        || owner.database.is_empty()
        || Path::new(&owner.database).file_name() != Some(owner.database.as_ref())
    {
        return Err(std::io::Error::other(
            "the legacy hub owner marker names an invalid database",
        ));
    }
    Ok(Some(owner))
}

pub(crate) fn write_legacy_owner(database: &HubPaths, stopped: bool) -> std::io::Result<()> {
    let name = database
        .configured_database
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| std::io::Error::other("the database has no UTF-8 file name"))?;
    let bytes = serde_json::to_vec(&LegacyOwner {
        database: name.to_string(),
        stopped,
    })
    .map_err(std::io::Error::other)?;
    replace_file(&legacy_owner_path(database), &bytes)
}

fn with_suffix(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

pub(crate) fn scoped_link_path(database: &HubPaths) -> PathBuf {
    with_suffix(database, ".hub-link.json")
}

pub(crate) fn legacy_link_path(database: &HubPaths) -> PathBuf {
    database.configured_database.with_file_name(LINK_FILE)
}

pub(crate) fn legacy_owner_path(database: &HubPaths) -> PathBuf {
    database
        .configured_database
        .with_file_name(LEGACY_OWNER_FILE)
}

/// An explicit scoped join/leave permanently chooses database-scoped state. Keep
/// this marker after leaving, so the old shared credential cannot reactivate.
pub(crate) fn mark_scoped(database: &HubPaths) -> std::io::Result<()> {
    replace_file(
        &with_suffix(database, ".hub-link-managed"),
        b"database-scoped\n",
    )
}

fn exists(path: &Path) -> bool {
    !matches!(std::fs::symlink_metadata(path), Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// Preserve pre-upgrade links in place until their owner explicitly adopts
/// them. The old file has no database identity, so guessing an owner is unsafe.
pub(crate) fn link_path(database: &HubPaths) -> PathBuf {
    let scoped = scoped_link_path(database);
    let legacy = legacy_link_path(database);
    if exists(&scoped) || exists(&with_suffix(database, ".hub-link-managed")) {
        return scoped;
    }
    match legacy_owner(database) {
        Ok(Some(owner))
            if !owner.stopped
                && database.configured_database.file_name() == Some(owner.database.as_ref()) =>
        {
            legacy
        }
        Ok(None) if exists(&legacy) => legacy,
        // Missing ownership is shared for compatibility. Damaged, inaccessible,
        // stopped and differently owned markers never permit legacy reporting.
        _ => scoped,
    }
}

pub(crate) fn legacy_is_shared(database: &HubPaths) -> bool {
    link_path(database) == legacy_link_path(database) && matches!(legacy_owner(database), Ok(None))
}

pub(crate) fn status_path(database: &HubPaths) -> PathBuf {
    if link_path(database) == legacy_link_path(database) {
        database.configured_database.with_file_name(STATUS_FILE)
    } else {
        with_suffix(database, ".hub-link-status.json")
    }
}

/// Reads the link file, but not one that somebody else put beside the database: it
/// decides where this machine's data goes.
pub(crate) fn load_link(path: &Path, database: &Path) -> std::io::Result<Option<LinkState>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(link), Ok(database)) = (std::fs::symlink_metadata(path), database.metadata())
            && link.uid() != database.uid()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the hub link file belongs to a different user than the database",
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = database;
    LinkState::load(path)
}

/// What the daemon last knew, for `tinytop hub status`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedStatus {
    /// Which link this is about, so an old file is not taken for a new link.
    pub(crate) machine_id: String,
    pub(crate) written_at_ms: i64,
    pub(crate) connected: bool,
    pub(crate) revoked: bool,
    pub(crate) last_success_ms: Option<i64>,
    pub(crate) last_error: Option<String>,
    pub(crate) minutes_behind: i64,
    /// Why no history is sent although live reports work.
    #[serde(default)]
    pub(crate) history_error: Option<String>,
    /// Minutes that the hub refused since the daemon started.
    #[serde(default)]
    pub(crate) minutes_left_out: u64,
    pub(crate) fast_seconds: u32,
    pub(crate) slow_seconds: u32,
}

fn now_ms() -> i64 {
    // The clock can only be outside this range if it is thousands of years off.
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000).unwrap_or(i64::MAX)
}

fn series(key: impl Into<String>, unit: Unit, label: impl Into<String>) -> SeriesDef {
    SeriesDef {
        key: key.into(),
        unit,
        label: label.into(),
        high: None,
        critical: None,
    }
}

fn main_series(key: &'static str) -> SeriesDef {
    let (unit, label) = match key {
        "cpu.percent" => (Unit::Percent, "CPU"),
        "memory.percent" => (Unit::Percent, "Memory"),
        "swap.percent" => (Unit::Percent, "Swap"),
        "load.percent" => (Unit::Percent, "Load"),
        "load.1m" => (Unit::Number, "Load, 1 minute"),
        "load.5m" => (Unit::Number, "Load, 5 minutes"),
        "load.15m" => (Unit::Number, "Load, 15 minutes"),
        "disk.read" => (Unit::BytesPerSecond, "Disk read"),
        "disk.write" => (Unit::BytesPerSecond, "Disk write"),
        "network.received" => (Unit::BytesPerSecond, "Received"),
        "network.sent" => (Unit::BytesPerSecond, "Sent"),
        "pressure.cpu" => (Unit::Percent, "Pressure, CPU"),
        "pressure.memory" => (Unit::Percent, "Pressure, memory"),
        "pressure.io" => (Unit::Percent, "Pressure, I/O"),
        _ => (Unit::Unknown, key),
    };
    series(key, unit, label)
}

/// The same for a live reading and for history, or a chart would fall apart.
fn sensor_series(sensor: &SensorDescription) -> SeriesDef {
    let unit = match sensor.kind.as_str() {
        "temp" => Unit::Celsius,
        "fan" => Unit::Rpm,
        "power" => Unit::Watt,
        _ => Unit::Number,
    };
    SeriesDef {
        key: format!("{}:{}", sensor.kind, sensor.stable_id),
        unit,
        // Several chips have a sensor called `temp1`.
        label: format!("{} ({})", sensor.label, sensor.chip),
        high: sensor.max.filter(|limit| limit.is_finite()),
        critical: sensor.critical.filter(|limit| limit.is_finite()),
    }
}

fn gpu_series(metric: MinuteMetric, id: &str, name: &str) -> Option<SeriesDef> {
    let (key, unit, label) = match metric {
        MinuteMetric::GpuBusy => ("gpu.busy", Unit::Percent, "busy"),
        MinuteMetric::GpuMemory => ("gpu.memory", Unit::Percent, "memory"),
        MinuteMetric::GpuTemperature => ("gpu.temp", Unit::Celsius, "temperature"),
        _ => return None,
    };
    Some(series(
        format!("{key}:{id}"),
        unit,
        format!("{name} {label}"),
    ))
}

const fn kind_name(kind: SensorKind) -> &'static str {
    match kind {
        SensorKind::Temp => "temp",
        SensorKind::Fan => "fan",
        SensorKind::Pwm => "pwm",
        SensorKind::Power => "power",
    }
}

#[allow(clippy::cast_precision_loss, reason = "a percentage for a chart")]
fn share(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then_some(part as f64 * 100.0 / whole as f64)
}

/// Every number of a snapshot that is sent. Command lines, users, paths of
/// tinytop and its settings have no place here.
fn reading(snapshot: &SystemSnapshot) -> Option<Reading> {
    let captured = OffsetDateTime::parse(&snapshot.timestamp, &Rfc3339).ok()?;
    let captured_at_ms = i64::try_from(captured.unix_timestamp_nanos() / 1_000_000).ok()?;
    let mut all: Vec<(SeriesDef, Option<f64>)> = [
        ("cpu.percent", snapshot.cpu.usage_percent),
        ("memory.percent", snapshot.memory.used_percent),
        ("swap.percent", snapshot.swap.used_percent),
        ("load.percent", load_percent(snapshot)),
        ("load.1m", snapshot.load.one),
        ("load.5m", snapshot.load.five),
        ("load.15m", snapshot.load.fifteen),
    ]
    .map(|(key, value)| (main_series(key), Some(value)))
    .into();
    if let Some(disk) = &snapshot.disk_io {
        all.push((main_series("disk.read"), Some(disk.read_bytes_per_sec)));
        all.push((main_series("disk.write"), Some(disk.write_bytes_per_sec)));
    }
    if let Some(network) = &snapshot.network_io {
        all.push((
            main_series("network.received"),
            Some(network.rx_bytes_per_sec),
        ));
        all.push((main_series("network.sent"), Some(network.tx_bytes_per_sec)));
    }
    for (key, pressure) in [
        ("pressure.cpu", &snapshot.pressure.cpu),
        ("pressure.memory", &snapshot.pressure.memory),
        ("pressure.io", &snapshot.pressure.io),
    ] {
        if let Some(line) = &pressure.some {
            all.push((main_series(key), Some(line.avg10)));
        }
    }
    all.extend(snapshot.sensors.iter().map(|sensor| {
        let description = SensorDescription {
            stable_id: sensor.stable_id.clone(),
            chip: sensor.chip.clone(),
            kind: kind_name(sensor.kind).to_string(),
            label: sensor.label.clone(),
            max: sensor.max,
            critical: sensor.crit,
        };
        (sensor_series(&description), Some(sensor.value))
    }));
    for gpu in &snapshot.gpus {
        let memory = gpu
            .memory_used_bytes
            .zip(gpu.memory_total_bytes)
            .and_then(|(used, total)| share(used, total));
        for (metric, value) in [
            (MinuteMetric::GpuBusy, gpu.busy_percent),
            (MinuteMetric::GpuMemory, memory),
            (MinuteMetric::GpuTemperature, gpu.temperature_c),
        ] {
            all.extend(gpu_series(metric, &gpu.id, &gpu.name).map(|series| (series, value)));
        }
    }
    Some(Reading {
        captured_at_ms,
        uptime_seconds: snapshot.identity.uptime_seconds,
        series: all,
        processes: snapshot
            .processes
            .iter()
            .map(|process| ProcessLine {
                name: program_name(process.name.as_deref()),
                cpu_percent: process.cpu_percent,
                memory_percent: process.memory_percent,
                rss_bytes: process.rss_bytes,
            })
            .collect(),
    })
}

/// The executable's name as the system gives it. The command line is not a
/// substitute: it can hold paths, names and secrets, and nothing marks where the
/// program ends in it.
fn program_name(name: Option<&str>) -> String {
    name.map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("unknown")
        .chars()
        .take(NAME_CHARS)
        .collect()
}

fn facts(snapshot: &SystemSnapshot) -> Facts {
    let identity = &snapshot.identity;
    Facts {
        hostname: identity.hostname.clone(),
        platform: identity.platform.clone(),
        arch: identity.arch.clone(),
        distro: identity.distro.clone(),
        kernel: identity.kernel.clone(),
        runtime: identity.runtime.kind.as_str().to_string(),
        cores: u32::try_from(snapshot.cpu.cores).unwrap_or(u32::MAX),
        memory_total_bytes: snapshot.memory.total_bytes,
        swap_total_bytes: snapshot.swap.total_bytes,
        gpus: snapshot
            .gpus
            .iter()
            .map(|gpu| GpuFacts {
                id: gpu.id.clone(),
                vendor: gpu.vendor.clone(),
                name: gpu.name.clone(),
                driver: gpu.driver.clone(),
                memory_total_bytes: gpu.memory_total_bytes,
            })
            .collect(),
        filesystems: snapshot
            .filesystems
            .iter()
            .map(|filesystem| FilesystemFacts {
                mount: filesystem.mount.clone(),
                fs_type: filesystem.fs_type.clone(),
                size_bytes: filesystem.size_bytes,
                used_bytes: filesystem.used_bytes,
                available_bytes: filesystem.available_bytes,
                used_percent: filesystem.used_percent,
                inode_used_percent: filesystem.inode_used_percent,
            })
            .collect(),
    }
}

/// tinytop's own latest sample and its database.
pub(crate) struct DaemonSource {
    store: SqliteHistoryStore,
    latest: Latest,
    capture: Capture,
    completed_captures: Completions,
    /// See [`DISK_ROWS`].
    disk_rows: i64,
    replay_commit: Option<CommitBarrier>,
}

#[derive(Clone, Copy)]
enum CommitBarrier {
    NeedsBaseline,
    After(u64),
}

fn disk_series(mount: &str) -> SeriesDef {
    series(format!("disk.percent:{mount}"), Unit::Percent, mount)
}

fn count(samples: i64) -> u32 {
    u32::try_from(samples).unwrap_or(u32::MAX)
}

impl DaemonSource {
    fn arm_commit_barrier(&mut self) {
        // try_lock keeps live reports moving while an earlier capture drains.
        // Hold the same guard as capture+insert while reading the generation:
        // no old daemon capture can commit after this baseline is established.
        let Ok(_capture) = self.capture.try_lock() else {
            return;
        };
        self.replay_commit = Some(CommitBarrier::After(
            self.completed_captures
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .sequence,
        ));
    }

    async fn block(
        &mut self,
        from_ms: i64,
        to_ms: i64,
        most: usize,
    ) -> Result<MinuteBlock, StoreError> {
        self.block_at(from_ms, to_ms, most, self.now_ms()).await
    }

    async fn block_at(
        &mut self,
        from_ms: i64,
        to_ms: i64,
        most: usize,
        now_ms: i64,
    ) -> Result<MinuteBlock, StoreError> {
        let most = i64::try_from(most.min(MAX_MINUTES_PER_BATCH)).unwrap_or(i64::MAX / MINUTE_MS);
        if matches!(self.replay_commit, Some(CommitBarrier::NeedsBaseline)) {
            self.arm_commit_barrier();
            return Ok(MinuteBuilder::default().build(from_ms, from_ms));
        }
        // On a busy computer a sample can be stored seconds after its minute ended.
        // Commit order matters after rollback, including replacement of an old
        // timestamp. A still-future watermark predates the correction: wait for
        // its first committed sample without advancing the replay cursor.
        // Snapshot completion before the DB read. A commit becoming visible
        // between these reads must not pair an old DB row with a fresh signal.
        let completed = *self
            .completed_captures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match self.replay_commit {
            Some(CommitBarrier::After(sequence)) if completed.sequence == sequence => {
                return Ok(MinuteBuilder::default().build(from_ms, from_ms));
            }
            _ => {}
        }
        let Some(committed_ms) = self.store.last_committed_sample_ms().await? else {
            return Ok(MinuteBuilder::default().build(from_ms, from_ms));
        };
        // Other CLI/store writers cannot make the daemon's current minute
        // complete; clamp their scalar watermark to its own completed capture.
        let committed_ms = completed
            .captured_at_ms
            .map_or(committed_ms, |daemon_ms| committed_ms.min(daemon_ms));
        if committed_ms > now_ms {
            return Ok(MinuteBuilder::default().build(from_ms, from_ms));
        }
        self.replay_commit = None;
        let to_ms = to_ms
            .min(committed_ms - committed_ms.rem_euclid(MINUTE_MS))
            .max(from_ms);
        // Long stretches without data, like a holiday, are skipped in one step.
        let first_ms = self
            .store
            .next_minute_with_history(from_ms)
            .await?
            .unwrap_or(to_ms);
        if first_ms >= to_ms {
            return Ok(MinuteBuilder::default().build(from_ms, to_ms));
        }
        let end_ms = to_ms.min(first_ms.saturating_add(most * MINUTE_MS));
        let mut builder = MinuteBuilder::default();
        for bucket in self
            .store
            .read_tier_buckets(Tier::L2, first_ms, end_ms)
            .await?
        {
            let mut add = |series: &SeriesDef, stat: &Stat, samples| {
                let at_ms = bucket.bucket_start_ms;
                builder.add_summary(at_ms, series, stat.min, stat.avg, stat.max, samples);
            };
            let samples = count(bucket.sample_count);
            add(&main_series("cpu.percent"), &bucket.cpu, samples);
            add(&main_series("memory.percent"), &bucket.memory, samples);
            add(&main_series("swap.percent"), &bucket.swap, samples);
            add(&main_series("load.percent"), &bucket.load, samples);
            let minute = bucket.bucket_start_ms / MINUTE_MS;
            if minute % DISK_SUMMARY_MINUTES == 0
                && let Some(root) = &bucket.root_used
            {
                add(&disk_series(ROOT), root, samples);
            }
        }
        let sensors: HashMap<String, SeriesDef> = self
            .store
            .read_sensor_descriptions()
            .await?
            .iter()
            .map(|sensor| (sensor.stable_id.clone(), sensor_series(sensor)))
            .collect();
        let gpus: HashMap<String, String> =
            self.store.read_gpu_names().await?.into_iter().collect();
        for row in self.store.read_minute_rows(first_ms, end_ms).await? {
            let device = row.device.as_deref();
            let series = match row.metric {
                MinuteMetric::LoadOne => Some(main_series("load.1m")),
                MinuteMetric::LoadFive => Some(main_series("load.5m")),
                MinuteMetric::LoadFifteen => Some(main_series("load.15m")),
                MinuteMetric::DiskRead => Some(main_series("disk.read")),
                MinuteMetric::DiskWrite => Some(main_series("disk.write")),
                MinuteMetric::NetworkReceived => Some(main_series("network.received")),
                MinuteMetric::NetworkSent => Some(main_series("network.sent")),
                MinuteMetric::Sensor => device.and_then(|id| sensors.get(id)).cloned(),
                metric => device
                    .and_then(|id| Some((id, gpus.get(id)?)))
                    .and_then(|(id, name)| gpu_series(metric, id, name)),
            };
            if let Some(series) = series {
                builder.add_summary(
                    row.minute_ms,
                    &series,
                    row.min,
                    row.average,
                    row.max,
                    count(row.samples),
                );
            }
        }
        self.add_disks(&mut builder, first_ms, end_ms).await?;
        Ok(builder.build(from_ms, end_ms))
    }
}

impl DaemonSource {
    /// Disks other than the root one. They are stored when they change, and at
    /// least now and then.
    async fn add_disks(
        &self,
        builder: &mut MinuteBuilder,
        first_ms: i64,
        end_ms: i64,
    ) -> Result<(), StoreError> {
        let mut until_ms = end_ms - 1;
        while until_ms >= first_ms {
            let query = HistoryQuery {
                since_ms: Some(first_ms),
                until_ms: Some(until_ms),
                limit: Some(self.disk_rows),
            };
            // The newest rows, oldest first.
            let rows = self.store.read_history_filesystems(query, None).await?;
            let is_all = i64::try_from(rows.len()).unwrap_or(i64::MAX) < self.disk_rows;
            let oldest_ms = rows.first().map_or(first_ms, |row| row.captured_at_ms);
            // The limit can cut through the disks of one moment. Those are read
            // again, unless there is nothing else in this read.
            let is_one_moment = rows
                .last()
                .is_none_or(|row| row.captured_at_ms == oldest_ms);
            let is_cut = !is_all && !is_one_moment;
            for disk in &rows {
                if disk.mount != ROOT && !(is_cut && disk.captured_at_ms == oldest_ms) {
                    builder.add(
                        disk.captured_at_ms,
                        &disk_series(&disk.mount),
                        disk.used_percent,
                    );
                }
            }
            if is_all {
                break;
            }
            until_ms = if is_cut { oldest_ms } else { oldest_ms - 1 };
        }
        Ok(())
    }
}

impl Source for DaemonSource {
    fn now_ms(&self) -> i64 {
        now_ms()
    }

    async fn clock_rolled_back(&mut self) -> Result<(), String> {
        // Arm before the read: a failed baseline must never release replay.
        self.replay_commit = Some(CommitBarrier::NeedsBaseline);
        self.arm_commit_barrier();
        Ok(())
    }

    async fn reading(&mut self) -> Option<Reading> {
        let snapshot = self.latest.borrow().clone();
        reading(&*snapshot?)
    }

    async fn facts(&mut self) -> Option<Facts> {
        self.latest.borrow().as_deref().map(facts)
    }

    async fn minutes(&mut self, from_ms: i64, to_ms: i64) -> Result<MinuteBlock, String> {
        self.minutes_at_most(from_ms, to_ms, MAX_MINUTES_PER_BATCH)
            .await
    }

    async fn minutes_at_most(
        &mut self,
        from_ms: i64,
        to_ms: i64,
        most: usize,
    ) -> Result<MinuteBlock, String> {
        self.block(from_ms, to_ms, most)
            .await
            .map_err(|error| error.to_string())
    }
}

/// A sending loop that is running now.
struct Running {
    link: LinkState,
    path: PathBuf,
    status: watch::Receiver<LinkStatus>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Running {
    fn start(
        link: LinkState,
        path: &Path,
        store: &SqliteHistoryStore,
        latest: &Latest,
        capture: &Capture,
        completed_captures: &Completions,
    ) -> Self {
        let source = DaemonSource {
            store: store.clone(),
            latest: latest.clone(),
            capture: capture.clone(),
            completed_captures: completed_captures.clone(),
            disk_rows: DISK_ROWS,
            replay_commit: None,
        };
        let sender = Sender::new(
            source,
            link.clone(),
            Some(path.to_path_buf()),
            env!("CARGO_PKG_VERSION"),
        );
        let (stop, stopped) = watch::channel(false);
        Self {
            link,
            path: path.to_path_buf(),
            status: sender.status(),
            stop,
            task: tokio::spawn(sender.run(stopped)),
        }
    }

    /// The hub's address and certificate can change by themselves, which the
    /// loop does on its own. The rest only changes by the owner's hand.
    fn is_same(&self, link: &LinkState, path: &Path) -> bool {
        // A loop that ended by itself is started again.
        !self.task.is_finished()
            && self.path == path
            && self.link.token == link.token
            && self.link.send_processes == link.send_processes
            && self.link.hide_mounts == link.hide_mounts
            && self.link.floor == link.floor
    }

    async fn end(self) {
        // An error means that it has already ended.
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

struct StatusWriter {
    path: PathBuf,
    last: Option<(LinkStatus, Instant)>,
}

impl StatusWriter {
    /// Writes at once when something changed that a person would want to know.
    fn write(&mut self, running: &Running) {
        let status = running.status.borrow().clone();
        let is_news = self.last.as_ref().is_none_or(|(last, at)| {
            last.connected != status.connected
                || last.revoked != status.revoked
                || last.last_error != status.last_error
                || last.history_error != status.history_error
                || last.minutes_left_out != status.minutes_left_out
                || at.elapsed() >= WRITE_STATUS_EVERY
        });
        if !is_news {
            return;
        }
        let saved = SavedStatus {
            machine_id: running.link.machine_id.clone(),
            written_at_ms: now_ms(),
            connected: status.connected,
            revoked: status.revoked,
            last_success_ms: status.last_success_ms,
            last_error: status.last_error.clone(),
            minutes_behind: status.minutes_behind,
            history_error: status.history_error.clone(),
            minutes_left_out: status.minutes_left_out,
            fast_seconds: status.pace.fast_seconds,
            slow_seconds: status.pace.slow_seconds,
        };
        let written = serde_json::to_vec_pretty(&saved)
            .map_err(std::io::Error::other)
            .and_then(|text| replace_file(&self.path, &text));
        if let Err(error) = written {
            eprintln!("hub link warning: its status can't be written: {error}");
        }
        let changed = self.last.as_ref().is_none_or(|(last, _)| {
            (last.connected, &last.last_error) != (status.connected, &status.last_error)
        });
        if changed && let Some(error) = &status.last_error {
            eprintln!("hub link: {error}");
        }
        let last_history_error = self
            .last
            .as_ref()
            .and_then(|(last, _)| last.history_error.as_ref());
        if let Some(error) = &status.history_error
            && last_history_error != Some(error)
        {
            eprintln!("hub link: history waits: {error}");
        }
        if status.minutes_left_out
            > self
                .last
                .as_ref()
                .map_or(0, |(last, _)| last.minutes_left_out)
        {
            eprintln!(
                "hub link: the hub refused {} minutes; those minutes remain in local history",
                status.minutes_left_out
            );
        }
        self.last = Some((status, Instant::now()));
    }
}

/// Follows the link file for as long as the daemon runs.
#[cfg(test)]
fn spawn(
    store: SqliteHistoryStore,
    latest: Latest,
    shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    spawn_with_collector(
        store,
        latest,
        Arc::new(Mutex::new(NativeCollector::default())),
        Arc::new(std::sync::Mutex::new(CaptureCompletion::default())),
        shutdown,
    )
}

pub(crate) fn spawn_with_collector(
    store: SqliteHistoryStore,
    latest: Latest,
    capture: Capture,
    completed_captures: Completions,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let configured_database = store.database_path();
        // A database in memory has no folder that a link could be in. Its path is
        // only a name, and the file beside it would be one in the current folder.
        if !configured_database.is_file() {
            return;
        }
        let database = match HubPaths::new(configured_database) {
            Ok(database) => database,
            Err(error) => {
                eprintln!("hub link: cannot resolve the history database path: {error}");
                return;
            }
        };
        let mut writer = StatusWriter {
            path: status_path(&database),
            last: None,
        };
        let mut running: Option<Running> = None;
        let mut warned = false;
        loop {
            let link_path = link_path(&database);
            writer.path = status_path(&database);
            match load_link(&link_path, &database) {
                Ok(link) => {
                    warned = false;
                    let is_same = match (&running, &link) {
                        (Some(running), Some(link)) => running.is_same(link, &link_path),
                        (None, None) => true,
                        _ => false,
                    };
                    if !is_same {
                        if let Some(old) = running.take() {
                            old.end().await;
                        }
                        writer.last = None;
                        running = link.map(|link| {
                            Running::start(
                                link,
                                &link_path,
                                &store,
                                &latest,
                                &capture,
                                &completed_captures,
                            )
                        });
                    }
                }
                // Keep what runs: a damaged file is no reason to stop sending.
                Err(error) => {
                    // A malformed replacement of the same file can recover;
                    // an explicit path change must never keep the old link.
                    if running
                        .as_ref()
                        .is_some_and(|running| running.path != link_path)
                    {
                        if let Some(old) = running.take() {
                            old.end().await;
                        }
                        writer.last = None;
                    }
                    if !warned {
                        warned = true;
                        eprintln!("hub link warning: {}: {error}", link_path.display());
                    }
                }
            }
            if let Some(running) = &running {
                writer.write(running);
            }
            tokio::select! {
                () = tokio::time::sleep(LOOK_EVERY) => {}
                _ = shutdown.wait_for(|stop| *stop) => break,
            }
        }
        if let Some(running) = running {
            running.end().await;
        }
    })
}

#[cfg(test)]
mod tests {
    use tinytop_types::FilesystemSnapshot;

    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_daemon_keeps_the_legacy_hub_beside_its_configured_database_symlink() {
        let folder = tempfile::tempdir().expect("folder");
        let actual = folder.path().join("actual");
        let configured = folder.path().join("configured");
        std::fs::create_dir(&actual).expect("actual folder");
        std::fs::create_dir(&configured).expect("configured folder");
        let actual_store = SqliteHistoryStore::connect(&format!(
            "sqlite://{}",
            actual.join("history.sqlite").display()
        ))
        .await
        .expect("actual store");
        let actual_database =
            std::fs::canonicalize(actual_store.database_path()).expect("real database");
        let alias = configured.join("alias.sqlite");
        std::os::unix::fs::symlink(&actual_database, &alias).expect("database symlink");
        let store = SqliteHistoryStore::connect(&format!("sqlite://{}", alias.display()))
            .await
            .expect("configured store");
        let original: LinkState = serde_json::from_value(serde_json::json!({
            "host": "127.0.0.1", "port": 9, "authorities": [],
            "machineId": "configured-identity", "machineName": "original", "token": "test-token",
            "nameSalt": "salt"
        }))
        .expect("fixture");
        original
            .save(&configured.join(LINK_FILE))
            .expect("original link");
        let mut unrelated = original.clone();
        unrelated.machine_id = "unrelated-target-identity".to_string();
        unrelated.token = "different-token".to_string();
        unrelated
            .save(&actual.join(LINK_FILE))
            .expect("unrelated target link");
        let (_latest, latest) = watch::channel(None);
        let (stop, shutdown) = watch::channel(false);
        let task = spawn(store, latest, shutdown);
        let expected_status = configured.join(STATUS_FILE);
        let appeared = tokio::time::timeout(Duration::from_secs(5), async {
            while !expected_status.is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        stop.send(true).expect("stop");
        task.await.expect("daemon link task");
        appeared.expect("configured legacy status written");
        let saved: SavedStatus =
            serde_json::from_slice(&std::fs::read(expected_status).expect("status"))
                .expect("status JSON");
        assert_eq!(saved.machine_id, "configured-identity");
        assert!(
            !actual.join(STATUS_FILE).exists(),
            "the unrelated target hub was never selected"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_daemon_using_a_database_symlink_reads_and_updates_the_canonical_link() {
        let folder = tempfile::tempdir().expect("folder");
        let actual = folder.path().join("actual");
        let aliases = folder.path().join("aliases");
        std::fs::create_dir(&actual).expect("actual folder");
        std::fs::create_dir(&aliases).expect("aliases folder");
        let canonical_store = SqliteHistoryStore::connect(&format!(
            "sqlite://{}",
            actual.join("history.sqlite").display()
        ))
        .await
        .expect("canonical store");
        let database =
            std::fs::canonicalize(canonical_store.database_path()).expect("canonical database");
        let alias = aliases.join("different.sqlite");
        std::os::unix::fs::symlink(&database, &alias).expect("database symlink");
        let paths = HubPaths::new(&alias).expect("hub paths");
        let store = SqliteHistoryStore::connect(&format!("sqlite://{}", alias.display()))
            .await
            .expect("store through alias");
        assert_eq!(
            resolve_database_path(store.database_path()).expect("same resolver as CLI"),
            database
        );
        let link: LinkState = serde_json::from_value(serde_json::json!({
            "host": "127.0.0.1", "port": 9, "authorities": [],
            "machineId": "m-1", "machineName": "canonical", "token": "test-token",
            "nameSalt": "salt"
        }))
        .expect("link fixture");
        link.save(&scoped_link_path(&paths))
            .expect("canonical link");
        let (_latest, latest) = watch::channel(None);
        let (stop, shutdown) = watch::channel(false);
        let task = spawn(store, latest, shutdown);
        let expected_status = status_path(&paths);
        let appeared = tokio::time::timeout(Duration::from_secs(5), async {
            while !expected_status.is_file() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        stop.send(true).expect("stop");
        task.await.expect("daemon link task");
        appeared.expect("canonical status written by daemon");
        assert!(
            !aliases
                .join("different.sqlite.hub-link-status.json")
                .exists()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_new_database_through_a_symlinked_parent_has_one_resolved_identity() {
        let folder = tempfile::tempdir().expect("folder");
        let actual = folder.path().join("actual");
        std::fs::create_dir(&actual).expect("actual");
        let alias = folder.path().join("alias");
        std::os::unix::fs::symlink(&actual, &alias).expect("folder alias");
        let through_alias = resolve_database_path(&alias.join("nested/history.sqlite"))
            .expect("resolve new database");
        let through_actual = resolve_database_path(&actual.join("nested/history.sqlite"))
            .expect("resolve actual database");
        assert_eq!(through_alias, through_actual);
    }

    fn snapshot(timestamp: &str) -> SystemSnapshot {
        serde_json::from_value(serde_json::json!({
            "timestamp": timestamp,
            "identity": {
                "hostname": "box", "platform": "linux", "arch": "x86_64",
                "distro": "Fixture Linux", "kernel": "6.8.0",
                "runtime": { "kind": "WSL", "confidence": "high", "reason": "fixture" },
                "uptimeSeconds": 60
            },
            "cpu": { "usagePercent": 12.5, "cores": 4 },
            "memory": { "totalBytes": 100, "availableBytes": 40, "usedBytes": 60, "usedPercent": 60.0 },
            "swap": { "totalBytes": 10, "freeBytes": 10, "usedBytes": 0, "usedPercent": 0.0 },
            "load": { "one": 1.0, "five": 0.5, "fifteen": 0.25 },
            "pressure": {
                "cpu": { "some": { "avg10": 1.5, "avg60": 0.0, "avg300": 0.0, "total": 1 } },
                "memory": {}, "io": {}
            },
            "filesystems": [
                { "filesystem": "/dev/sda1", "type": "ext4", "sizeBytes": 100, "usedBytes": 73,
                  "availableBytes": 27, "usedPercent": 73.0, "mount": "/",
                  "inodeUsedPercent": null, "inodeUsed": null, "inodeTotal": null },
                { "filesystem": "/dev/sdb1", "type": "ext4", "sizeBytes": 100, "usedBytes": 10,
                  "availableBytes": 90, "usedPercent": 10.0, "mount": "/srv",
                  "inodeUsedPercent": null, "inodeUsed": null, "inodeTotal": null }
            ],
            "processes": [
                { "pid": 1, "name": "server",
                  "command": "/opt/app/server --password hunter2 /home/me/secret.txt",
                  "cpuPercent": 3.0, "memoryPercent": 1.0, "rssBytes": 10 }
            ],
            "gpus": [
                { "id": "pci-1", "vendor": "amd", "name": "RX", "driver": "amdgpu",
                  "busyPercent": 37.0, "memoryUsedBytes": 25, "memoryTotalBytes": 100 }
            ],
            "sensors": [
                { "stableId": "hwmon-coretemp-0-temp1", "chip": "coretemp", "kind": "temp",
                  "label": "Package id 0", "value": 54.0, "max": 90.0, "crit": 100.0 }
            ],
            "diskIo": { "readBytesPerSec": 5.0, "writeBytesPerSec": 6.0, "readIops": 0.0, "writeIops": 0.0 }
        }))
        .expect("a snapshot")
    }

    fn values(reading: &Reading) -> HashMap<&str, f64> {
        reading
            .series
            .iter()
            .filter_map(|(series, value)| Some((series.key.as_str(), (*value)?)))
            .collect()
    }

    #[test]
    fn a_reading_has_every_number_once_and_no_arguments() {
        let reading = reading(&snapshot("2026-12-24T10:00:01.500Z")).expect("a reading");
        assert_eq!(reading.captured_at_ms, 1_798_106_401_500);
        let values = values(&reading);
        assert_eq!(values["cpu.percent"], 12.5);
        assert_eq!(values["load.percent"], 25.0);
        assert_eq!(values["pressure.cpu"], 1.5);
        assert_eq!(values["temp:hwmon-coretemp-0-temp1"], 54.0);
        assert_eq!(values["gpu.busy:pci-1"], 37.0);
        assert_eq!(values["gpu.memory:pci-1"], 25.0);
        assert!(!values.contains_key("gpu.temp:pci-1"));
        assert!(!values.contains_key("network.sent"));
        assert_eq!(reading.processes[0].name, "server");
        let text = format!("{reading:?} {:?}", facts(&snapshot("2026-12-24T10:00:00Z")));
        assert!(!text.contains("hunter2") && !text.contains("secret.txt"));
    }

    #[test]
    fn a_command_line_never_becomes_a_program_name() {
        // What the collectors make of `"C:\Users\Jane Doe\…\Code.exe" --type=renderer`:
        // Windows has already taken the quotes away.
        for (name, command, expected) in [
            (
                Some("Code.exe"),
                r"C:\Users\Jane Doe\AppData\Local\Programs\Microsoft VS Code\Code.exe --type=renderer",
                "Code.exe",
            ),
            (
                Some("app.exe"),
                r"C:\Program Files\App\app.exe --token abc",
                "app.exe",
            ),
            (
                Some("Google Chrome"),
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --flag",
                "Google Chrome",
            ),
            (Some("kworker/0:1"), "kworker/0:1", "kworker/0:1"),
            (None, r"C:\Users\Jane Doe\secret.exe", "unknown"),
            (Some(" "), "secret", "unknown"),
        ] {
            let mut sample = snapshot("2026-12-24T10:00:00Z");
            sample.processes[0].name = name.map(str::to_string);
            sample.processes[0].command = command.to_string();
            let reading = reading(&sample).expect("a reading");
            assert_eq!(reading.processes[0].name, expected, "{command}");
        }
        assert_eq!(program_name(Some(&"n".repeat(200))).len(), NAME_CHARS);
    }

    async fn store_in(folder: &tempfile::TempDir) -> SqliteHistoryStore {
        let database = folder.path().join("history.sqlite");
        SqliteHistoryStore::connect(&format!("sqlite://{}", database.display()))
            .await
            .expect("connect")
    }

    async fn insert(store: &SqliteHistoryStore, at_ms: i64, change: impl Fn(&mut SystemSnapshot)) {
        let time = OffsetDateTime::from_unix_timestamp(at_ms / 1_000).expect("time");
        let mut sample = snapshot(&time.format(&Rfc3339).expect("text"));
        change(&mut sample);
        store.insert_snapshot(at_ms, &sample).await.expect("insert");
    }

    fn source(store: &SqliteHistoryStore) -> DaemonSource {
        DaemonSource {
            store: store.clone(),
            latest: watch::channel(None).1,
            capture: Arc::new(Mutex::new(NativeCollector::default())),
            completed_captures: Arc::new(std::sync::Mutex::new(CaptureCompletion::default())),
            disk_rows: DISK_ROWS,
            replay_commit: None,
        }
    }

    const START_MS: i64 = 1_798_106_400_000;

    fn complete_capture(history: &DaemonSource, captured_at_ms: i64) {
        let mut completed = history.completed_captures.lock().expect("completion state");
        completed.sequence = completed.sequence.wrapping_add(1);
        completed.captured_at_ms = Some(captured_at_ms);
    }

    #[tokio::test]
    async fn history_replay_drains_pre_rollback_capture_before_baseline() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        insert(&store, START_MS + 1_000, |_| {}).await;
        let mut history = source(&store);
        // A 12:01:01 capture still owns the daemon guard when the clock rolls
        // back to 12:00:58. Its eventual commit must become part of the baseline.
        let old_capture = history.capture.clone().lock_owned().await;
        tokio::time::timeout(Duration::from_millis(100), history.clock_rolled_back())
            .await
            .expect("rollback must not stall live reports")
            .expect("rollback");
        insert(&store, START_MS + 61_000, |_| {}).await;
        complete_capture(&history, START_MS + 61_000);
        drop(old_capture);
        let waits = history
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 63_000,
            )
            .await
            .expect("drained capture baseline");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));

        let correction = history.capture.clone().lock_owned().await;
        // A separate writer can commit while 12:00:59 is still pending; it is
        // not a completed daemon capture and must not release replay.
        insert(&store, START_MS + 63_000, |_| {}).await;
        let waits = history
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 64_000,
            )
            .await
            .expect("external commit is not daemon completion");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));
        insert(&store, START_MS + 59_000, |sample| {
            sample.cpu.usage_percent = 99.0
        })
        .await;
        complete_capture(&history, START_MS + 59_000);
        drop(correction);
        insert(&store, START_MS + 64_000, |_| {}).await;
        let waits = history
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 65_000,
            )
            .await
            .expect("external commit cannot complete the daemon minute");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));

        let next_capture = history.capture.clone().lock_owned().await;
        insert(&store, START_MS + 61_000, |_| {}).await;
        complete_capture(&history, START_MS + 61_000);
        drop(next_capture);
        let complete = history
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 65_000,
            )
            .await
            .expect("corrected minute");
        assert_eq!(
            (complete.to_ms, complete.minutes.len()),
            (START_MS + MINUTE_MS, 1)
        );
        let cpu = complete
            .series
            .iter()
            .position(|series| series.key == "cpu.percent")
            .unwrap();
        let row = complete.minutes[0]
            .rows
            .iter()
            .find(|row| row.series() == cpu)
            .unwrap();
        assert_eq!(row.3, 99.0);
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn a_minute_is_sent_only_when_a_later_sample_shows_that_it_is_complete() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        let mut source = source(&store);
        // The clock says that the minute ended long ago, but its last sample is
        // still on its way to the database.
        let to_ms = START_MS + 5 * MINUTE_MS;
        let nothing = source.minutes(START_MS, to_ms).await.expect("minutes");
        assert_eq!((nothing.to_ms, nothing.minutes.len()), (START_MS, 0));
        insert(&store, START_MS + 1_000, |_| {}).await;
        let waits = source.minutes(START_MS, to_ms).await.expect("minutes");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));

        insert(&store, START_MS + 59_000, |sample| {
            sample.cpu.usage_percent = 99.0;
        })
        .await;
        insert(&store, START_MS + 61_000, |_| {}).await;
        let block = source.minutes(START_MS, to_ms).await.expect("minutes");
        assert_eq!(block.to_ms, START_MS + MINUTE_MS);
        assert_eq!(block.minutes.len(), 1);
        let cpu = block.series.iter().position(|s| s.key == "cpu.percent");
        let row = block.minutes[0]
            .rows
            .iter()
            .find(|row| Some(row.series()) == cpu)
            .expect("CPU");
        assert_eq!((row.3, row.4), (99.0, 2));
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn history_replay_waits_for_a_new_commit_even_after_the_clock_catches_up() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        for offset_ms in [1_000, 59_000, 301_000] {
            insert(&store, START_MS + offset_ms, |_| {}).await;
        }
        let mut history = source(&store);
        history
            .clock_rolled_back()
            .await
            .expect("rollback baseline");
        let held_writer = store.acquire_writer_for_test().await.expect("hold writer");
        let pending_store = store.clone();
        let (started, waiting) = tokio::sync::oneshot::channel();
        let pending = tokio::spawn(async move {
            started.send(()).expect("started");
            insert(&pending_store, START_MS + 59_000, |sample| {
                sample.cpu.usage_percent = 99.0;
            })
            .await;
            insert(&pending_store, START_MS + 61_000, |_| {}).await;
        });
        waiting.await.expect("pending correction started");
        for now_ms in [START_MS + 301_000, START_MS + 361_000] {
            let waits = history
                .block_at(
                    START_MS,
                    START_MS + MINUTE_MS,
                    MAX_MINUTES_PER_BATCH,
                    now_ms,
                )
                .await
                .expect("clock catch-up must not release uncommitted history");
            assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));
        }
        drop(held_writer);
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .expect("corrected samples commit")
            .expect("insert task");
        complete_capture(&history, START_MS + 61_000);
        let complete = history
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 361_000,
            )
            .await
            .expect("freshly committed correction");
        assert_eq!(
            (complete.to_ms, complete.minutes.len()),
            (START_MS + MINUTE_MS, 1)
        );
        let cpu = complete
            .series
            .iter()
            .position(|series| series.key == "cpu.percent")
            .unwrap();
        let cpu_row = complete.minutes[0]
            .rows
            .iter()
            .find(|row| row.series() == cpu)
            .unwrap();
        assert_eq!(cpu_row.3, 99.0);

        history
            .clock_rolled_back()
            .await
            .expect("second rollback baseline");
        let waits = history
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 361_000,
            )
            .await
            .expect("second rollback needs another commit");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn history_replay_waits_for_corrected_commits_and_survives_reopen() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        for offset_ms in [1_000, 59_000, 61_000, 301_000] {
            insert(&store, START_MS + offset_ms, |_| {}).await;
        }
        let mut history = source(&store);
        let to_ms = START_MS + MINUTE_MS;
        let corrected_now = START_MS + 61_000;

        // The old minute exists, but the first corrected sample has not committed.
        let waits = history
            .block_at(START_MS, to_ms, MAX_MINUTES_PER_BATCH, corrected_now)
            .await
            .expect("minutes");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));

        // Correct an exact old timestamp: its sample_id and raw maximum stay put.
        insert(&store, START_MS + 59_000, |sample| {
            sample.cpu.usage_percent = 99.0;
        })
        .await;
        assert_eq!(
            store.last_committed_sample_ms().await.expect("watermark"),
            Some(START_MS + 59_000)
        );
        let held_writer = store.acquire_writer_for_test().await.expect("hold writer");
        let pending_store = store.clone();
        let (started, waiting) = tokio::sync::oneshot::channel();
        let pending = tokio::spawn(async move {
            started.send(()).expect("started");
            insert(&pending_store, START_MS + 61_000, |_| {}).await;
        });
        waiting.await.expect("pending insert started");
        let waits = history
            .block_at(START_MS, to_ms, MAX_MINUTES_PER_BATCH, corrected_now)
            .await
            .expect("minutes while corrected insert is pending");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));
        drop(held_writer);
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .expect("corrected sample commits")
            .expect("insert task");
        assert_eq!(
            store.newest_sample_ms().await.expect("raw maximum"),
            Some(START_MS + 301_000)
        );
        store.close().await.expect("close");

        // Readiness follows the committed correction even in a new store handle.
        let reopened = store_in(&folder).await;
        let complete = source(&reopened)
            .block_at(START_MS, to_ms, MAX_MINUTES_PER_BATCH, corrected_now)
            .await
            .expect("corrected minute");
        assert_eq!((complete.to_ms, complete.minutes.len()), (to_ms, 1));
        let cpu = complete
            .series
            .iter()
            .position(|series| series.key == "cpu.percent")
            .expect("CPU series");
        let row = complete.minutes[0]
            .rows
            .iter()
            .find(|row| row.series() == cpu)
            .expect("CPU summary");
        assert_eq!((row.3, row.4), (99.0, 2));
        reopened.close().await.expect("close");
    }

    #[tokio::test]
    async fn history_replay_preserves_retained_rollups_and_empty_gaps() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        for offset_ms in [1_000, 181_000] {
            insert(&store, START_MS + offset_ms, |_| {}).await;
        }
        store
            .prune_raw_history(START_MS + 182_000)
            .await
            .expect("expire fixture raw rows");
        assert_eq!(store.newest_sample_ms().await.expect("raw maximum"), None);
        let mut history = source(&store);
        let complete = history
            .block_at(
                START_MS,
                START_MS + 3 * MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 182_000,
            )
            .await
            .expect("retained minute");
        assert_eq!(complete.to_ms, START_MS + 3 * MINUTE_MS);
        assert_eq!(complete.minutes.len(), 1);
        assert_eq!(complete.minutes[0].start_ms, START_MS);
        let gap = history
            .block_at(
                START_MS + MINUTE_MS,
                START_MS + 3 * MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 182_000,
            )
            .await
            .expect("empty gap");
        assert_eq!(gap.to_ms, START_MS + 3 * MINUTE_MS);
        assert!(gap.minutes.is_empty());
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn history_replay_reads_old_databases_without_writing_a_watermark() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        for offset_ms in [1_000, 61_000] {
            insert(&store, START_MS + offset_ms, |_| {}).await;
        }
        let mut connection = store.acquire_writer_for_test().await.expect("writer");
        sqlx::query("DELETE FROM history_state WHERE state_key = 'lastCommittedSampleMs'")
            .execute(&mut *connection)
            .await
            .expect("simulate a database written before the watermark");
        drop(connection);
        let block = source(&store)
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 61_000,
            )
            .await
            .expect("legacy minute");
        assert_eq!(
            (block.to_ms, block.minutes.len()),
            (START_MS + MINUTE_MS, 1)
        );
        assert_eq!(
            store
                .history_state_get::<i64>("lastCommittedSampleMs")
                .await
                .expect("legacy watermark"),
            None,
            "reading an old database must not introduce a state write"
        );
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn history_replay_keeps_the_watermark_when_the_sample_transaction_fails() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        insert(&store, START_MS + 1_000, |_| {}).await;
        let mut connection = store.acquire_writer_for_test().await.expect("writer");
        sqlx::query(
            "CREATE TRIGGER reject_fixture_watermark BEFORE UPDATE ON history_state
             WHEN NEW.state_key = 'lastCommittedSampleMs'
             BEGIN SELECT RAISE(ABORT, 'fixture commit failure'); END",
        )
        .execute(&mut *connection)
        .await
        .expect("reject fixture watermark writes");
        drop(connection);
        let sample = snapshot("2026-12-24T10:01:01Z");
        assert!(
            store
                .insert_snapshot(START_MS + 61_000, &sample)
                .await
                .is_err()
        );
        assert_eq!(store.stats().await.expect("stats").sample_count, 1);
        assert_eq!(
            store.last_committed_sample_ms().await.expect("watermark"),
            Some(START_MS + 1_000)
        );
        let waits = source(&store)
            .block_at(
                START_MS,
                START_MS + MINUTE_MS,
                MAX_MINUTES_PER_BATCH,
                START_MS + 61_000,
            )
            .await
            .expect("wait for committed data");
        assert_eq!((waits.to_ms, waits.minutes.len()), (START_MS, 0));
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn no_disk_is_missing_when_the_history_has_more_rows_than_one_read() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        for minute in 0..6_i32 {
            insert(&store, START_MS + i64::from(minute) * MINUTE_MS, |sample| {
                let disk = sample.filesystems[1].clone();
                sample
                    .filesystems
                    .extend((0..3_u32).map(|number| FilesystemSnapshot {
                        filesystem: format!("/dev/sd{number}"),
                        mount: format!("/mnt/{number}"),
                        ..disk.clone()
                    }));
                for (number, disk) in sample.filesystems.iter_mut().enumerate() {
                    // Enough of a change to be stored every time.
                    disk.size_bytes = 1 << 50;
                    disk.used_bytes = (1 << 40) * (1 + minute as u64 * 3 + number as u64);
                    disk.used_percent = f64::from(minute);
                }
            })
            .await;
        }
        let to_ms = START_MS + 5 * MINUTE_MS;
        let mut all = source(&store);
        let expected = all.minutes(START_MS, to_ms).await.expect("minutes");
        let disks = |block: &MinuteBlock| {
            let mut found = Vec::new();
            for minute in &block.minutes {
                for row in &minute.rows {
                    let key = &block.series[row.series()].key;
                    if key.starts_with("disk.percent:/") && key != "disk.percent:/" {
                        found.push((minute.start_ms, key.clone(), row.2, row.4));
                    }
                }
            }
            found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            found
        };
        assert_eq!(disks(&expected).len(), 5 * 4);
        // Reads that end in the middle of a moment, on its edge, and inside every one.
        for rows in [1, 2, 3, 5, 6, 7, 10] {
            let mut few = source(&store);
            few.disk_rows = rows;
            let block = few.minutes(START_MS, to_ms).await.expect("minutes");
            if rows > 5 {
                assert_eq!(disks(&block), disks(&expected), "{rows} rows at a time");
            } else {
                // Fewer than one moment has: some are lost, but it ends.
                assert!(disks(&block).len() >= 5, "{rows} rows at a time");
            }
        }
        let first = all
            .minutes_at_most(START_MS, to_ms, 2)
            .await
            .expect("minutes");
        assert_eq!(
            (first.minutes.len(), first.to_ms),
            (2, START_MS + 2 * MINUTE_MS)
        );
        store.close().await.expect("close");
    }

    #[tokio::test]
    async fn a_database_in_memory_never_reads_a_link_from_the_current_folder() {
        let store = SqliteHistoryStore::connect("sqlite::memory:")
            .await
            .expect("connect");
        let (_keep, latest) = watch::channel(None);
        let (_stop, shutdown) = watch::channel(false);
        // It ends by itself instead of following a file until the daemon stops.
        tokio::time::timeout(Duration::from_secs(5), spawn(store, latest, shutdown))
            .await
            .expect("nothing to follow")
            .expect("no panic");
    }

    #[tokio::test]
    async fn history_and_live_readings_use_the_same_series() {
        let folder = tempfile::tempdir().expect("folder");
        let store = store_in(&folder).await;
        let start_ms = START_MS;
        // Two minutes, then nothing for a while, then one more and the present.
        for offset_ms in [0, 30_000, 60_000, 3_600_000, 3_660_000] {
            insert(&store, start_ms + offset_ms, |_| {}).await;
        }
        let mut source = source(&store);
        let to_ms = start_ms + 3_660_000;
        let block = source
            .minutes(start_ms - 86_400_000, to_ms)
            .await
            .expect("minutes");
        assert_eq!((block.from_ms, block.to_ms), (start_ms - 86_400_000, to_ms));
        let starts: Vec<i64> = block.minutes.iter().map(|minute| minute.start_ms).collect();
        assert_eq!(starts, [start_ms, start_ms + 60_000, start_ms + 3_600_000]);

        let live = reading(&snapshot("2026-12-24T10:00:01Z")).expect("a reading");
        let find = |key: &str| block.series.iter().find(|series| series.key == key);
        for (series, value) in &live.series {
            // Pressure is live only: tinytop's database does not keep it.
            if value.is_some() && !series.key.starts_with("pressure.") {
                assert_eq!(find(&series.key), Some(series), "{}", series.key);
            }
        }
        assert!(find("disk.percent:/").is_some());
        assert!(find("disk.percent:/srv").is_some());

        // A stretch without data is skipped in one step: one empty block says so.
        let gap = source
            .minutes(start_ms + 120_000, start_ms + 1_200_000)
            .await
            .expect("minutes");
        assert_eq!((gap.to_ms, gap.minutes.len()), (start_ms + 1_200_000, 0));
        store.close().await.expect("close");
    }
}
