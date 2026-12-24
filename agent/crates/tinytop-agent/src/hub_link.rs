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
use tinytop_link::{
    FilesystemFacts, GpuFacts, MinuteBlock, ProcessLine, SeriesDef, Unit,
    limits::{DISK_SUMMARY_MINUTES, MAX_MINUTES_PER_BATCH, MINUTE_MS},
    sender::{Facts, LinkStatus, MinuteBuilder, Reading, Sender, Source},
    state::LinkState,
};
use tinytop_store::{
    HistoryQuery, SqliteHistoryStore, StoreError,
    ladder::{Stat, Tier},
    load_percent,
    minute_summaries::{MinuteMetric, SensorDescription},
};
use tinytop_types::{SensorKind, SystemSnapshot};
use tokio::{sync::watch, task::JoinHandle};

const LINK_FILE: &str = "hub-link.json";
const STATUS_FILE: &str = "hub-link-status.json";
const LOOK_EVERY: Duration = Duration::from_secs(5);
const WRITE_STATUS_EVERY: Duration = Duration::from_secs(30);
/// The mount whose use the one-minute tier keeps.
const ROOT: &str = "/";

type Latest = watch::Receiver<Option<Arc<SystemSnapshot>>>;

/// Next to the history database.
pub(crate) fn link_path(database: &Path) -> PathBuf {
    database.with_file_name(LINK_FILE)
}

pub(crate) fn status_path(database: &Path) -> PathBuf {
    database.with_file_name(STATUS_FILE)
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
                name: program_name(&process.command),
                cpu_percent: process.cpu_percent,
                memory_percent: process.memory_percent,
                rss_bytes: process.rss_bytes,
            })
            .collect(),
    })
}

/// `/usr/bin/python3 -m http.server --token abc` becomes `python3`. Arguments
/// often hold paths and secrets, so nothing after the program is ever used.
fn program_name(command: &str) -> String {
    let command = command.trim_start();
    let program = match command.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => command.split_whitespace().next(),
    };
    let program = program.unwrap_or_default();
    // `kworker/0:1` is a name and not a path.
    let is_path = program.starts_with(['/', '.', '~']) || program.contains('\\');
    let name = if is_path {
        program.rsplit(['/', '\\']).next().unwrap_or_default()
    } else {
        program
    }
    .trim_end_matches(':');
    if name.is_empty() {
        "unknown".to_string()
    } else {
        name.chars().take(64).collect()
    }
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
}

fn disk_series(mount: &str) -> SeriesDef {
    series(format!("disk.percent:{mount}"), Unit::Percent, mount)
}

fn count(samples: i64) -> u32 {
    u32::try_from(samples).unwrap_or(u32::MAX)
}

impl DaemonSource {
    async fn block(&self, from_ms: i64, to_ms: i64) -> Result<MinuteBlock, StoreError> {
        let most = i64::try_from(MAX_MINUTES_PER_BATCH).unwrap_or(i64::MAX / MINUTE_MS);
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
        // Other disks are stored when they change, and at least now and then.
        let query = HistoryQuery {
            since_ms: Some(first_ms),
            until_ms: Some(end_ms - 1),
            limit: Some(10_000),
        };
        for disk in self.store.read_history_filesystems(query, None).await? {
            if disk.mount != ROOT {
                builder.add(
                    disk.captured_at_ms,
                    &disk_series(&disk.mount),
                    disk.used_percent,
                );
            }
        }
        Ok(builder.build(from_ms, end_ms))
    }
}

impl Source for DaemonSource {
    fn now_ms(&self) -> i64 {
        now_ms()
    }

    async fn reading(&mut self) -> Option<Reading> {
        let snapshot = self.latest.borrow().clone();
        reading(&*snapshot?)
    }

    async fn facts(&mut self) -> Option<Facts> {
        self.latest.borrow().as_deref().map(facts)
    }

    async fn minutes(&mut self, from_ms: i64, to_ms: i64) -> Result<MinuteBlock, String> {
        self.block(from_ms, to_ms)
            .await
            .map_err(|error| error.to_string())
    }
}

/// A sending loop that is running now.
struct Running {
    link: LinkState,
    status: watch::Receiver<LinkStatus>,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Running {
    fn start(link: LinkState, path: &Path, store: &SqliteHistoryStore, latest: &Latest) -> Self {
        let source = DaemonSource {
            store: store.clone(),
            latest: latest.clone(),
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
            status: sender.status(),
            stop,
            task: tokio::spawn(sender.run(stopped)),
        }
    }

    /// The hub's address and certificate can change by themselves, which the
    /// loop does on its own. The rest only changes by the owner's hand.
    fn is_same(&self, link: &LinkState) -> bool {
        // A loop that ended by itself is started again.
        !self.task.is_finished()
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
            fast_seconds: status.pace.fast_seconds,
            slow_seconds: status.pace.slow_seconds,
        };
        let written = serde_json::to_vec_pretty(&saved)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&self.path, text));
        if let Err(error) = written {
            eprintln!("hub link warning: its status can't be written: {error}");
        }
        let changed = self.last.as_ref().is_none_or(|(last, _)| {
            (last.connected, &last.last_error) != (status.connected, &status.last_error)
        });
        if changed && let Some(error) = &status.last_error {
            eprintln!("hub link: {error}");
        }
        self.last = Some((status, Instant::now()));
    }
}

/// Follows the link file for as long as the daemon runs.
pub(crate) fn spawn(
    store: SqliteHistoryStore,
    latest: Latest,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let link_path = link_path(store.database_path());
        let mut writer = StatusWriter {
            path: status_path(store.database_path()),
            last: None,
        };
        let mut running: Option<Running> = None;
        let mut warned = false;
        loop {
            match LinkState::load(&link_path) {
                Ok(link) => {
                    warned = false;
                    let is_same = match (&running, &link) {
                        (Some(running), Some(link)) => running.is_same(link),
                        (None, None) => true,
                        _ => false,
                    };
                    if !is_same {
                        if let Some(old) = running.take() {
                            old.end().await;
                        }
                        writer.last = None;
                        running =
                            link.map(|link| Running::start(link, &link_path, &store, &latest));
                    }
                }
                // Keep what runs: a damaged file is no reason to stop sending.
                Err(error) if !warned => {
                    warned = true;
                    eprintln!("hub link warning: {}: {error}", link_path.display());
                }
                Err(_) => {}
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
    use super::*;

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
                { "pid": 1, "command": "/opt/app/server --password hunter2 /home/me/secret.txt",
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
    fn only_the_program_is_named() {
        for (command, name) in [
            ("/usr/bin/python3 -m http.server", "python3"),
            ("\"C:\\Program Files\\App\\app.exe\" --token abc", "app.exe"),
            ("C:\\Windows\\explorer.exe", "explorer.exe"),
            ("sshd: me@pts/0", "sshd"),
            ("kworker/0:1", "kworker/0:1"),
            ("", "unknown"),
        ] {
            assert_eq!(program_name(command), name, "{command}");
        }
    }

    #[tokio::test]
    async fn history_and_live_readings_use_the_same_series() {
        let folder = tempfile::tempdir().expect("folder");
        let url = format!(
            "sqlite://{}",
            folder.path().join("history.sqlite").display()
        );
        let store = SqliteHistoryStore::connect(&url).await.expect("connect");
        let start_ms = 1_798_106_400_000;
        let (_keep, latest) = watch::channel(None);
        // Two minutes, then nothing for a while, then one more.
        for offset_ms in [0, 30_000, 60_000, 3_600_000] {
            let at_ms = start_ms + offset_ms;
            let time = OffsetDateTime::from_unix_timestamp(at_ms / 1_000).expect("time");
            let sample = snapshot(&time.format(&Rfc3339).expect("text"));
            store.insert_snapshot(at_ms, &sample).await.expect("insert");
        }
        let mut source = DaemonSource {
            store: store.clone(),
            latest,
        };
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

        // Nothing left: one empty block says so.
        let empty = source
            .minutes(to_ms, to_ms + 600_000)
            .await
            .expect("minutes");
        assert_eq!((empty.to_ms, empty.minutes.len()), (to_ms + 600_000, 0));
        store.close().await.expect("close");
    }
}
