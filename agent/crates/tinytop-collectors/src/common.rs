use std::{env, ffi::OsStr, path::Path, thread, time::Instant};

use sysinfo::{
    Components, CpuRefreshKind, DiskRefreshKind, Disks, MINIMUM_CPU_UPDATE_INTERVAL, Networks,
    ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tinytop_types::{
    CpuSnapshot, DiskIoSnapshot, FilesystemSnapshot, IdentitySnapshot, LoadSnapshot,
    MemorySnapshot, NetworkIoSnapshot, PressureGroup, PressureSnapshot, ProcessSnapshot,
    RuntimeConfidence, RuntimeDetection, RuntimeKind, SensorReading, SwapSnapshot, SystemSnapshot,
};

use crate::{
    CollectorConfig, CollectorError, CollectorResult,
    container_mounts::is_container_runtime_mount,
    gpu::{self, GpuAdapter, GpuBackend},
    process_rank::rank_processes,
    sysinfo_helpers::{
        compute_rate_per_sec, executable_name, is_loopback_interface, normalize_component_sensor,
        sanitize_command_line,
    },
};

struct SysinfoSlowCache {
    taken_at: Instant,
    captured_at_ms: i64,
    filesystems: Vec<FilesystemSnapshot>,
    hostname: String,
    distro: String,
    kernel: String,
}

pub struct SysinfoCollector {
    system: System,
    io_disks: Disks,
    networks: Networks,
    components: Option<Components>,
    gpu_backend: Option<Box<dyn GpuBackend>>,
    gpu_initialized: bool,
    gpu_adapters: Vec<GpuAdapter>,
    initialized: bool,
    last_process_refresh: Option<Instant>,
    last_io_at: Option<Instant>,
    config: CollectorConfig,
    slow_cache: Option<SysinfoSlowCache>,
}

impl Default for SysinfoCollector {
    fn default() -> Self {
        Self {
            system: System::new(),
            io_disks: Disks::new(),
            networks: Networks::new(),
            components: None,
            gpu_backend: None,
            gpu_initialized: false,
            gpu_adapters: Vec::new(),
            initialized: false,
            last_process_refresh: None,
            last_io_at: None,
            config: CollectorConfig::default(),
            slow_cache: None,
        }
    }
}

impl SysinfoCollector {
    pub fn configure(&mut self, config: CollectorConfig) {
        // A change in which mounts the sample keeps applies on the next
        // collection, not when the filesystem interval next runs out (ADR 0031).
        if self.config.include_container_mounts != config.include_container_mounts {
            self.slow_cache = None;
        }
        if !config.thermal_enabled {
            self.components = None;
        }
        if self.config != config {
            self.config = config;
        }
    }

    pub fn collect(
        &mut self,
        runtime_kind: RuntimeKind,
        platform: &'static str,
        default_name: &'static str,
        reason: &'static str,
    ) -> CollectorResult<SystemSnapshot> {
        let (disk_io, network_io) = self.refresh();
        let now = Instant::now();
        let slow_due = self.slow_cache.as_ref().is_none_or(|cache| {
            now.duration_since(cache.taken_at) >= self.config.filesystems_interval
        });
        if slow_due {
            let disks = Disks::new_with_refreshed_list_specifics(
                DiskRefreshKind::nothing().with_kind().with_storage(),
            );
            self.slow_cache = Some(SysinfoSlowCache {
                taken_at: now,
                captured_at_ms: now_unix_ms()?,
                filesystems: native_filesystems(&disks, self.config.include_container_mounts),
                hostname: System::host_name().unwrap_or_else(|| "unknown".to_string()),
                distro: System::long_os_version()
                    .or_else(System::name)
                    .unwrap_or_else(|| default_name.to_string()),
                kernel: System::kernel_version().unwrap_or_else(|| platform.to_string()),
            });
        }
        let sensors = self.collect_thermals(platform);
        let slow = self
            .slow_cache
            .as_ref()
            .expect("the first collection always populates the slow cache");
        let processes = native_processes(&self.system, self.config.top_process_count);
        let load = System::load_average();
        let total_memory = self.system.total_memory();
        let used_memory = self.system.used_memory();
        let total_swap = self.system.total_swap();
        let used_swap = self.system.used_swap();

        let mut snapshot = SystemSnapshot {
            timestamp: now_rfc3339()?,
            filesystems_captured_at_ms: Some(slow.captured_at_ms),
            identity: IdentitySnapshot {
                hostname: slow.hostname.clone(),
                platform: platform.to_string(),
                arch: env::consts::ARCH.to_string(),
                distro: slow.distro.clone(),
                kernel: slow.kernel.clone(),
                runtime: RuntimeDetection {
                    kind: runtime_kind,
                    confidence: RuntimeConfidence::Medium,
                    reason: reason.to_string(),
                },
                uptime_seconds: System::uptime(),
            },
            cpu: CpuSnapshot {
                usage_percent: round_percent(self.system.global_cpu_usage() as f64),
                cores: self.system.cpus().len().max(1),
                // sysinfo exposes aggregate usage but no platform CPU tick breakdown.
                times: None,
            },
            memory: MemorySnapshot {
                total_bytes: total_memory,
                available_bytes: self.system.available_memory(),
                used_bytes: used_memory,
                used_percent: percent(used_memory, total_memory),
            },
            swap: SwapSnapshot {
                total_bytes: total_swap,
                free_bytes: total_swap.saturating_sub(used_swap),
                used_bytes: used_swap,
                used_percent: percent(used_swap, total_swap),
            },
            load: LoadSnapshot {
                one: load.one,
                five: load.five,
                fifteen: load.fifteen,
                runnable: None,
                total_threads: None,
                last_pid: None,
            },
            pressure: PressureGroup {
                cpu: PressureSnapshot::default(),
                memory: PressureSnapshot::default(),
                io: PressureSnapshot::default(),
            },
            filesystems: slow.filesystems.clone(),
            processes,
            gpus: Vec::new(),
            sensors,
            disk_io,
            network_io,
        };
        self.attach_gpu(&mut snapshot);
        Ok(snapshot)
    }

    fn attach_gpu(&mut self, snapshot: &mut SystemSnapshot) {
        if !self.gpu_initialized {
            self.gpu_initialized = true;
            if let Some(mut backend) = gpu::detect_backend() {
                self.gpu_adapters = backend.detect();
                self.gpu_backend = Some(backend);
            }
        }
        if let Some(backend) = self.gpu_backend.as_mut() {
            let samples = backend.sample();
            let busy = backend.process_busy();
            gpu::attach_gpu(snapshot, &self.gpu_adapters, &samples, &busy);
        }
    }

    fn refresh(&mut self) -> (Option<DiskIoSnapshot>, Option<NetworkIoSnapshot>) {
        let process_kind = ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .without_tasks();
        let disk_io_kind = DiskRefreshKind::nothing().with_io_usage();

        if !self.initialized {
            // Seed CPU list once (never rebuild every tick: B8 / A-HIGH2), plus
            // initial process, disk I/O, and network baselines before waiting
            // `MINIMUM_CPU_UPDATE_INTERVAL` (200 ms) so tick 1 already has real deltas.
            self.system
                .refresh_cpu_list(CpuRefreshKind::nothing().with_cpu_usage());
            self.system
                .refresh_processes_specifics(ProcessesToUpdate::All, true, process_kind);
            self.io_disks.refresh_specifics(true, disk_io_kind);
            self.networks.refresh(true);
            self.last_io_at = Some(Instant::now());
            thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
            self.initialized = true;
        } else if let Some(last) = self.last_process_refresh
            && let Some(remaining) = MINIMUM_CPU_UPDATE_INTERVAL.checked_sub(last.elapsed())
        {
            thread::sleep(remaining);
        }

        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, process_kind);

        let now = Instant::now();
        self.last_process_refresh = Some(now);
        let elapsed_secs = self
            .last_io_at
            .map(|previous| now.saturating_duration_since(previous).as_secs_f64())
            .unwrap_or(0.0);
        self.io_disks.refresh_specifics(true, disk_io_kind);
        self.networks.refresh(true);
        self.last_io_at = Some(now);

        let disk_io = compute_disk_io(&self.io_disks, elapsed_secs);
        let network_io = compute_network_io(&self.networks, elapsed_secs);
        (disk_io, network_io)
    }

    fn collect_thermals(&mut self, platform: &'static str) -> Vec<SensorReading> {
        if !self.config.thermal_enabled {
            return Vec::new();
        }
        let chip = match platform {
            "macos" => "macos_sensors",
            "windows" => "windows_sensors",
            other => other,
        };
        let components = self
            .components
            .get_or_insert_with(Components::new_with_refreshed_list);
        components.refresh(true);

        let mut readings = components
            .list()
            .iter()
            .filter_map(|component| {
                normalize_component_sensor(
                    chip,
                    component.id(),
                    component.label(),
                    component.temperature(),
                    component.max(),
                    component.critical(),
                )
            })
            .collect::<Vec<_>>();
        readings.sort_by(|left, right| left.stable_id.cmp(&right.stable_id));
        readings.dedup_by(|left, right| left.stable_id == right.stable_id);
        readings
    }
}

fn compute_disk_io(disks: &Disks, elapsed_secs: f64) -> Option<DiskIoSnapshot> {
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 || disks.list().is_empty() {
        return None;
    }
    let mut read_bytes: u64 = 0;
    let mut written_bytes: u64 = 0;
    for disk in disks.list() {
        let usage = disk.usage();
        read_bytes = read_bytes.saturating_add(usage.read_bytes);
        written_bytes = written_bytes.saturating_add(usage.written_bytes);
    }
    Some(DiskIoSnapshot {
        read_bytes_per_sec: compute_rate_per_sec(read_bytes, elapsed_secs),
        write_bytes_per_sec: compute_rate_per_sec(written_bytes, elapsed_secs),
        read_iops: 0.0,
        write_iops: 0.0,
    })
}

fn compute_network_io(networks: &Networks, elapsed_secs: f64) -> Option<NetworkIoSnapshot> {
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return None;
    }
    let mut rx_bytes: u64 = 0;
    let mut tx_bytes: u64 = 0;
    let mut rx_packets: u64 = 0;
    let mut tx_packets: u64 = 0;
    let mut any_non_loopback = false;

    for (name, data) in networks.list() {
        if is_loopback_interface(name) {
            continue;
        }
        any_non_loopback = true;
        rx_bytes = rx_bytes.saturating_add(data.received());
        tx_bytes = tx_bytes.saturating_add(data.transmitted());
        rx_packets = rx_packets.saturating_add(data.packets_received());
        tx_packets = tx_packets.saturating_add(data.packets_transmitted());
    }

    if !any_non_loopback {
        return None;
    }
    Some(NetworkIoSnapshot {
        rx_bytes_per_sec: compute_rate_per_sec(rx_bytes, elapsed_secs),
        tx_bytes_per_sec: compute_rate_per_sec(tx_bytes, elapsed_secs),
        rx_packets_per_sec: compute_rate_per_sec(rx_packets, elapsed_secs),
        tx_packets_per_sec: compute_rate_per_sec(tx_packets, elapsed_secs),
    })
}

/// Mounts under a container-runtime root are left out unless
/// `include_container_mounts` is set (ADR 0038).
fn native_filesystems(disks: &Disks, include_container_mounts: bool) -> Vec<FilesystemSnapshot> {
    disks
        .list()
        .iter()
        .filter(|disk| {
            include_container_mounts
                || !is_container_runtime_mount(&path_to_string(disk.mount_point()))
        })
        .map(|disk| {
            let size = disk.total_space();
            let available = disk.available_space();
            let used = size.saturating_sub(available);
            FilesystemSnapshot {
                filesystem: os_str_to_string(disk.name()),
                fs_type: os_str_to_string(disk.file_system()),
                size_bytes: size,
                used_bytes: used,
                available_bytes: available,
                used_percent: percent(used, size),
                mount: path_to_string(disk.mount_point()),
                read_only: disk.is_read_only(),
                inode_used_percent: None,
                inode_used: None,
                inode_total: None,
            }
        })
        .collect()
}

fn native_processes(system: &System, top_process_count: usize) -> Vec<ProcessSnapshot> {
    // Validated settings are at least one; keep that invariant for direct callers.
    let top_process_count = top_process_count.max(1);
    let total_memory = system.total_memory();
    let processes = system
        .processes()
        .values()
        .map(|process| {
            let memory_percent = if total_memory == 0 {
                0.0
            } else {
                round_percent((process.memory() as f64 / total_memory as f64) * 100.0)
            };
            ProcessSnapshot {
                pid: process.pid().as_u32(),
                name: executable_name(process.name(), process.exe()),
                command: process_command(process),
                cpu_percent: round_percent(process.cpu_usage() as f64),
                memory_percent,
                rss_bytes: process.memory(),
                parent_pid: process.parent().map(|pid| pid.as_u32()),
                started_at: process_started_at(process),
                gpu_percent: None,
                // `sysinfo` exposes no per-process swap on macOS or Windows.
                // Unknown stays unknown: the memory list ranks by resident
                // memory alone here, and no value is invented.
                swap_bytes: None,
                cpu_rank: None,
                memory_rank: None,
            }
        })
        .collect::<Vec<_>>();
    rank_processes(processes, top_process_count)
}

fn process_command(process: &sysinfo::Process) -> String {
    if !process.cmd().is_empty() {
        let joined = process
            .cmd()
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        let sanitized = sanitize_command_line(&joined);
        if !sanitized.is_empty() {
            return sanitized;
        }
    }

    sanitize_command_line(&os_str_to_string(process.name()))
}

fn process_started_at(process: &sysinfo::Process) -> Option<String> {
    let start_time = process.start_time();
    if start_time == 0 {
        return None;
    }
    OffsetDateTime::from_unix_timestamp(i64::try_from(start_time).ok()?)
        .ok()
        .and_then(|time| time.format(&Rfc3339).ok())
}

fn now_rfc3339() -> CollectorResult<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|error| CollectorError::parse("format timestamp", error.to_string()))
}

fn now_unix_ms() -> CollectorResult<i64> {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .map_err(|_| CollectorError::parse("read timestamp", "milliseconds exceed i64"))
}

fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    round_percent((used as f64 / total as f64) * 100.0)
}

fn round_percent(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn os_str_to_string(value: &OsStr) -> String {
    value.to_string_lossy().into_owned()
}

fn path_to_string(value: &Path) -> String {
    value.to_string_lossy().into_owned()
}
