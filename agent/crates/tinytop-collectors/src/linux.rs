use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use procfs::{
    CpuPressure, IoPressure, KernelStats, LoadAverage, Meminfo, MemoryPressure, Uptime, prelude::*,
};
use sysinfo::{
    DiskRefreshKind, Disks, MINIMUM_CPU_UPDATE_INTERVAL, ProcessRefreshKind, ProcessesToUpdate,
    System, UpdateKind,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use tinytop_types::{
    CpuSnapshot, CpuTimes, DiskIoSnapshot, FilesystemSnapshot, IdentitySnapshot, LoadSnapshot,
    MemorySnapshot, NetworkIoSnapshot, PressureGroup, PressureLine, PressureSnapshot,
    ProcessSnapshot, RuntimeConfidence, RuntimeDetection, RuntimeKind, SwapSnapshot,
    SystemSnapshot,
};

use crate::{
    Collector, CollectorConfig, CollectorError, CollectorResult,
    container_mounts::is_container_runtime_mount,
    gpu::{GpuAdapter, GpuBackend, GpuScanStats, attach_gpu, detect_backend},
    process_rank::rank_processes,
    sysinfo_helpers::{executable_name, may_be_cut},
    thermal::{self, ThermalSensor},
};

#[derive(Debug, Clone)]
pub struct LinuxSnapshotSources {
    pub timestamp: String,
    pub filesystems_captured_at_ms: i64,
    pub hostname: String,
    pub platform: String,
    pub arch: String,
    pub cpu_count: usize,
    pub os_release_text: String,
    pub proc_version: String,
    pub kernel_release: String,
    pub wsl_distro_name: Option<String>,
    pub wsl_interop: Option<String>,
    pub uptime_text: String,
    pub meminfo_text: String,
    pub loadavg_text: String,
    pub previous_proc_stat_text: String,
    pub current_proc_stat_text: String,
    pub cpu_pressure_text: String,
    pub memory_pressure_text: String,
    pub io_pressure_text: String,
    pub df_blocks_text: String,
    pub df_inodes_text: String,
    /// One process per line, already reduced to the set the sample keeps. See
    /// [`parse_processes`] for the two line formats.
    pub ps_text: String,
}

#[derive(Debug, Clone)]
pub struct LinuxFastSources {
    pub timestamp: String,
    pub cpu_count: usize,
    pub uptime_text: String,
    pub meminfo_text: String,
    pub loadavg_text: String,
    pub previous_proc_stat_text: String,
    pub current_proc_stat_text: String,
    pub cpu_pressure_text: String,
    pub memory_pressure_text: String,
    pub io_pressure_text: String,
    pub ps_text: String,
    /// What this tick's per-process swap read cost and covered.
    pub swap_scan: SwapScanStats,
}

#[derive(Debug, Clone)]
pub struct LinuxSlowSources {
    pub captured_at_ms: i64,
    pub hostname: String,
    pub platform: String,
    pub arch: String,
    pub os_release_text: String,
    pub proc_version: String,
    pub kernel_release: String,
    pub wsl_distro_name: Option<String>,
    pub wsl_interop: Option<String>,
    pub df_blocks_text: String,
    pub df_inodes_text: String,
}

/// One mounted filesystem as the slow tick enumerates it, before it becomes
/// tab-delimited text. This is the seam a test uses to give the collector a
/// disk list of its own ([`LinuxCollector::with_disk_source`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskEntry {
    pub name: String,
    pub fs_type: String,
    pub mount: PathBuf,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub read_only: bool,
}

type DiskSource = Arc<Mutex<Box<dyn FnMut() -> Vec<DiskEntry> + Send>>>;

/// Wall-clock timeout for slow filesystem enumeration (`sysinfo::Disks` + `statvfs`)
/// so a hung NFS/9p/FUSE mount cannot stall `LinuxCollector::collect()` indefinitely.
pub const DISK_ENUMERATION_TIMEOUT: Duration = Duration::from_secs(3);

/// Minimum interval between repeated disk-timeout warnings from one collector.
pub const DISK_TIMEOUT_WARNING_INTERVAL: Duration = Duration::from_secs(60 * 5);

struct LinuxSlowCache {
    taken_at: Instant,
    captured_at_ms: i64,
    sources: LinuxSlowSources,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedMeminfo {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub available_bytes: u64,
    pub buffers_bytes: u64,
    pub cached_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
    pub swap_total_bytes: u64,
    pub swap_free_bytes: u64,
    pub swap_used_bytes: u64,
    pub swap_used_percent: f64,
}

type GpuDetector = Box<dyn FnMut() -> Option<Box<dyn GpuBackend>> + Send>;
const DEFAULT_THERMAL_ROOT: &str = "/sys/class/hwmon";
const PROC_ROOT: &str = "/proc";

/// How long the per-process swap read may take on one collection tick.
///
/// Ranking by memory needs the swap of *every* process, not only of the ones
/// already in the sample — a swapped-out process is exactly the one whose
/// resident memory would never have put it there — so each tick opens and
/// reads `/proc/<pid>/status` once per process.
///
/// **The budget is 2 % of one core at the default 1.5 s collection interval.**
/// At the 250 ms minimum interval the same read is 12 % of one core.
///
/// **Measured 2026-10-09** on the development host (WSL2, 28 logical CPUs,
/// load average 6–8, 782–796 processes, release build), over six runs of 25
/// ticks each: the median tick cost 12.1, 12.6, 14.7, 14.7, 17.4 and 18.7 ms,
/// and the slowest single tick 26.7 ms. That is 15–24 µs per process. Opening
/// and closing the files alone is about 5 ms of it; the rest is the kernel
/// producing the text, so there is little left to save on this side.
///
/// **The cost is linear in the process count, and this budget is not.** At the
/// per-process cost above, the read reaches 30 ms somewhere between 1,250 and
/// 2,000 processes, so a host with several thousand processes will exceed it.
/// Nothing shortens or skips the read when that happens: the alternative that
/// was considered, reading swap only on the minute tier, would leave the
/// per-tick memory list ranking by resident memory alone and miss the
/// swapped-out process, which is the reason the list exists.
///
/// **An overrun is reported to the operator.** When a tick's read takes longer
/// than this ([`SwapScanStats::within_budget`] is false), the collector writes
/// one warning line to standard error naming the measured duration, this
/// budget and the number of processes read, and then stays quiet for
/// [`SWAP_BUDGET_WARNING_INTERVAL`] however many more ticks overrun. The
/// ignored test `live_swap_read_cost_on_this_host` repeats the measurement.
///
/// It is a design limit to measure against, not an operator setting.
pub const SWAP_READ_BUDGET_PER_TICK: Duration = Duration::from_millis(30);

/// The shortest time between two over-budget warnings from one collector.
///
/// A host with several thousand processes is over the budget on every tick,
/// not now and then, and at the default 1.5 s interval an unlimited warning
/// would write 57,600 lines a day into the service log. One line an hour says
/// the condition is still there without burying everything else.
pub const SWAP_BUDGET_WARNING_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// The cost and coverage of one tick's per-process swap read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SwapScanStats {
    pub duration: Duration,
    /// Processes whose `/proc/<pid>/status` was asked for.
    pub pids_scanned: usize,
    /// Of those, the ones whose swap is unknown: gone before the read, not
    /// readable, a kernel thread (no `VmSwap` line), or a malformed line.
    pub pids_unknown: usize,
}

impl SwapScanStats {
    pub fn within_budget(&self) -> bool {
        self.duration <= SWAP_READ_BUDGET_PER_TICK
    }
}

/// Minimum interval between full `/proc/<pid>/status` swap scans across all
/// user-space processes. Intermediate ticks refresh the hot set (top RSS,
/// top cached RSS+swap, top CPU, and any newly spawned or recycled PIDs) while
/// reusing the `(pid, start_time)`-keyed cache for quiet processes.
pub const FULL_SWAP_SCAN_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Debug, Default)]
struct ProcessSwapCache {
    entries: HashMap<u32, (u64, Option<u64>)>,
    last_full_scan: Option<Instant>,
}

impl ProcessSwapCache {
    fn full_scan_due(&self, now: Instant) -> bool {
        self.last_full_scan
            .is_none_or(|last| now.saturating_duration_since(last) >= FULL_SWAP_SCAN_INTERVAL)
    }

    fn cached_swap(&self, pid: u32, start_time: u64) -> Option<Option<u64>> {
        self.entries
            .get(&pid)
            .filter(|(cached_start, _)| *cached_start == start_time)
            .map(|(_, swap)| *swap)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiskIoCounters {
    pub reads_completed: u64,
    pub bytes_read: u64,
    pub writes_completed: u64,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NetworkIoCounters {
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
}

/// Decides which over-budget swap reads are worth a warning line.
///
/// It takes the time as a parameter and returns the text instead of writing
/// it, so the rate limit is tested without waiting and without capturing
/// standard error; [`LinuxCollector::collect`] passes its own clock's reading
/// and prints what comes back.
#[derive(Debug, Default)]
struct SwapBudgetWarning {
    last_warned_at: Option<Instant>,
}

impl SwapBudgetWarning {
    /// The warning to print for this tick's read, if any: `None` when the
    /// read was within the budget, or when a warning was already returned
    /// less than [`SWAP_BUDGET_WARNING_INTERVAL`] before `now`.
    fn check(&mut self, scan: SwapScanStats, now: Instant) -> Option<String> {
        if scan.within_budget() {
            return None;
        }
        // A clock that stepped backwards reads as no time passed: stay quiet.
        if self
            .last_warned_at
            .is_some_and(|last| now.saturating_duration_since(last) < SWAP_BUDGET_WARNING_INTERVAL)
        {
            return None;
        }
        self.last_warned_at = Some(now);
        Some(format!(
            "process collector warning: per-process swap read took {:.1} ms for {} processes, over the {} ms per-tick budget; the read is not shortened, and this warning repeats at most once every {} minutes",
            scan.duration.as_secs_f64() * 1000.0,
            scan.pids_scanned,
            SWAP_READ_BUDGET_PER_TICK.as_millis(),
            SWAP_BUDGET_WARNING_INTERVAL.as_secs() / 60,
        ))
    }
}

pub struct LinuxCollector {
    previous_proc_stat_text: Option<String>,
    system: System,
    config: CollectorConfig,
    slow_cache: Option<LinuxSlowCache>,
    clock: Box<dyn FnMut() -> Instant + Send>,
    slow_enumerations: u64,
    configure_calls: u64,
    gpu: Option<Box<dyn GpuBackend>>,
    gpu_adapters: Vec<GpuAdapter>,
    gpu_detector: Option<GpuDetector>,
    disk_source: DiskSource,
    disk_enumeration_timeout: Duration,
    pending_slow_probe: Option<Receiver<CollectorResult<LinuxSlowSources>>>,
    last_disk_timeout_warn: Option<Instant>,
    /// Set when a configuration change alters which mounts the sample keeps,
    /// so the next collection enumerates filesystems again instead of serving
    /// the cached list until the filesystem interval runs out (ADR 0031).
    slow_refresh_pending: bool,
    thermal_sensors: Vec<ThermalSensor>,
    thermal_root: PathBuf,
    last_drive_scan: Option<Instant>,
    last_swap_scan: Option<SwapScanStats>,
    swap_cache: ProcessSwapCache,
    swap_budget_warning: SwapBudgetWarning,
    /// When the process table was last refreshed, on the real clock (not
    /// `clock`, which tests replace): the interval it guards is one `sysinfo`
    /// measures with the real clock. See [`PROCESS_REFRESH_MIN_INTERVAL`].
    last_process_refresh: Option<Instant>,
    previous_io_counters: Option<(Instant, Option<DiskIoCounters>, Option<NetworkIoCounters>)>,
    #[cfg(test)]
    thermal_scan_calls: u64,
}

impl Default for LinuxCollector {
    fn default() -> Self {
        Self {
            previous_proc_stat_text: None,
            system: System::new(),
            config: CollectorConfig::default(),
            slow_cache: None,
            clock: Box::new(Instant::now),
            slow_enumerations: 0,
            configure_calls: 0,
            gpu: detect_backend(),
            gpu_adapters: Vec::new(),
            gpu_detector: Some(Box::new(detect_backend)),
            disk_source: Arc::new(Mutex::new(Box::new(read_disk_entries))),
            disk_enumeration_timeout: DISK_ENUMERATION_TIMEOUT,
            pending_slow_probe: None,
            last_disk_timeout_warn: None,
            slow_refresh_pending: false,
            thermal_sensors: Vec::new(),
            thermal_root: PathBuf::from(DEFAULT_THERMAL_ROOT),
            last_drive_scan: None,
            last_swap_scan: None,
            swap_cache: ProcessSwapCache::default(),
            swap_budget_warning: SwapBudgetWarning::default(),
            last_process_refresh: None,
            previous_io_counters: None,
            #[cfg(test)]
            thermal_scan_calls: 0,
        }
    }
}

impl LinuxCollector {
    fn without_gpu(clock: Box<dyn FnMut() -> Instant + Send>) -> Self {
        Self {
            previous_proc_stat_text: None,
            system: System::new(),
            config: CollectorConfig::default(),
            slow_cache: None,
            clock,
            slow_enumerations: 0,
            configure_calls: 0,
            gpu: None,
            gpu_adapters: Vec::new(),
            gpu_detector: None,
            disk_source: Arc::new(Mutex::new(Box::new(read_disk_entries))),
            disk_enumeration_timeout: DISK_ENUMERATION_TIMEOUT,
            pending_slow_probe: None,
            last_disk_timeout_warn: None,
            slow_refresh_pending: false,
            thermal_sensors: Vec::new(),
            thermal_root: PathBuf::from(DEFAULT_THERMAL_ROOT),
            last_drive_scan: None,
            last_swap_scan: None,
            swap_cache: ProcessSwapCache::default(),
            swap_budget_warning: SwapBudgetWarning::default(),
            last_process_refresh: None,
            previous_io_counters: None,
            #[cfg(test)]
            thermal_scan_calls: 0,
        }
    }

    #[doc(hidden)]
    pub fn with_clock(clock: impl FnMut() -> Instant + Send + 'static) -> Self {
        Self::without_gpu(Box::new(clock))
    }

    #[doc(hidden)]
    pub fn with_gpu_backend(backend: Box<dyn GpuBackend>) -> Self {
        let mut collector = Self::without_gpu(Box::new(Instant::now));
        collector.gpu = Some(backend);
        collector
    }

    /// Replace the filesystem enumeration with `source`, called once per slow
    /// tick in place of the `sysinfo` disk list. Everything after it — the
    /// container-mount filter, the inode reads, the snapshot — runs unchanged.
    #[doc(hidden)]
    #[must_use]
    pub fn with_disk_source(
        mut self,
        source: impl FnMut() -> Vec<DiskEntry> + Send + 'static,
    ) -> Self {
        self.disk_source = Arc::new(Mutex::new(Box::new(source)));
        self
    }

    /// Override the slow disk-enumeration timeout (intended for deterministic tests).
    #[doc(hidden)]
    #[must_use]
    pub fn with_disk_timeout(mut self, timeout: Duration) -> Self {
        self.disk_enumeration_timeout = timeout;
        self
    }

    #[doc(hidden)]
    pub fn last_gpu_scan(&self) -> Option<GpuScanStats> {
        self.gpu.as_ref().and_then(|backend| backend.last_scan())
    }

    /// The per-process swap read of the most recent collection; `None` before
    /// the first one.
    #[doc(hidden)]
    pub fn last_swap_scan(&self) -> Option<SwapScanStats> {
        self.last_swap_scan
    }

    #[doc(hidden)]
    pub fn slow_enumerations(&self) -> u64 {
        self.slow_enumerations
    }

    #[doc(hidden)]
    pub fn configure_calls(&self) -> u64 {
        self.configure_calls
    }

    pub fn collect(&mut self) -> CollectorResult<SystemSnapshot> {
        if env::consts::OS != "linux" {
            return Err(CollectorError::UnsupportedPlatform {
                platform: env::consts::OS,
            });
        }

        let now = (self.clock)();
        let first_slow_tick = self.slow_cache.is_none();
        let slow_due = self.slow_refresh_pending
            || self.slow_cache.as_ref().is_none_or(|cache| {
                now.duration_since(cache.taken_at) >= self.config.filesystems_interval
            });
        if slow_due {
            if let Some(sources) = self.refresh_slow_sources_bounded(now)? {
                self.slow_refresh_pending = false;
                self.slow_enumerations = self.slow_enumerations.saturating_add(1);
                self.slow_cache = Some(LinuxSlowCache {
                    taken_at: now,
                    captured_at_ms: sources.captured_at_ms,
                    sources,
                });
            } else if self.slow_cache.is_none() {
                let fallback = empty_slow_sources()?;
                self.slow_cache = Some(LinuxSlowCache {
                    taken_at: now,
                    captured_at_ms: fallback.captured_at_ms,
                    sources: fallback,
                });
            }
            if let Some(gpu) = &mut self.gpu {
                self.gpu_adapters = gpu.detect();
            } else if !first_slow_tick && let Some(detector) = &mut self.gpu_detector {
                self.gpu = detector();
                if let Some(gpu) = &mut self.gpu {
                    self.gpu_adapters = gpu.detect();
                }
            }
            if self.config.thermal_enabled || !self.config.fan_chips.is_empty() {
                #[cfg(test)]
                {
                    self.thermal_scan_calls = self.thermal_scan_calls.saturating_add(1);
                }
                let scan = thermal::scan_selected(
                    &self.thermal_root,
                    self.config.thermal_enabled,
                    &self.config.thermal_extra_chips,
                    &self.config.fan_chips,
                    self.config.drive_sata,
                );
                self.thermal_sensors = scan.sensors;
            } else {
                self.thermal_sensors.clear();
            }
        }

        // Seed initial I/O counters before the first collection's CPU window
        // sleep so even the first snapshot reports live Disk/Network I/O rates.
        if self.previous_io_counters.is_none() {
            self.previous_io_counters = Some((
                Instant::now(),
                read_disk_io_counters(),
                read_network_io_counters(),
            ));
        }

        let fast = collect_fast_sources_with(
            &mut self.system,
            self.previous_proc_stat_text.as_deref(),
            self.config.top_process_count,
            &mut self.last_process_refresh,
            Some((&mut self.swap_cache, now)),
        )?;
        let io_now = Instant::now();
        let current_disk_io = read_disk_io_counters();
        let current_network_io = read_network_io_counters();
        let (disk_io, network_io) = match self.previous_io_counters {
            Some((prev_at, prev_disk, prev_net)) => {
                let elapsed = io_now.saturating_duration_since(prev_at);
                let disk = match (prev_disk, current_disk_io) {
                    (Some(prev), Some(curr)) => Some(calculate_disk_io_rate(prev, curr, elapsed)),
                    _ => None,
                };
                let net = match (prev_net, current_network_io) {
                    (Some(prev), Some(curr)) => {
                        Some(calculate_network_io_rate(prev, curr, elapsed))
                    }
                    _ => None,
                };
                (disk, net)
            }
            None => (None, None),
        };
        self.previous_io_counters = Some((io_now, current_disk_io, current_network_io));
        let gpu_tick = self.gpu.as_mut().map(|gpu| {
            let samples = gpu.sample();
            let busy = gpu.process_busy();
            (samples, busy)
        });
        let mut sensors = thermal::read_values(&self.thermal_root, &self.thermal_sensors);
        // Slow-source retries or an unrelated settings refresh must not wake SATA disks.
        if (self.config.drive_nvme || self.config.drive_sata)
            && self
                .last_drive_scan
                .is_none_or(|last| now.duration_since(last) >= self.config.filesystems_interval)
        {
            sensors.extend(thermal::read_drives(
                &self.thermal_root,
                self.config.drive_nvme,
                self.config.drive_sata,
            ));
            self.last_drive_scan = Some(now);
        }
        self.previous_proc_stat_text = Some(fast.current_proc_stat_text.clone());
        self.last_swap_scan = Some(fast.swap_scan);
        if let Some(warning) = self.swap_budget_warning.check(fast.swap_scan, now) {
            eprintln!("{warning}");
        }
        let cache = self
            .slow_cache
            .as_ref()
            .expect("the first collection always populates the slow cache");
        let sources = merge_sources(fast, cache.sources.clone(), cache.captured_at_ms);
        let mut snapshot = build_linux_snapshot_from_sources(sources)?;
        if let Some((samples, busy)) = gpu_tick {
            attach_gpu(&mut snapshot, &self.gpu_adapters, &samples, &busy);
        }
        snapshot.sensors = sensors;
        snapshot.disk_io = disk_io;
        snapshot.network_io = network_io;
        Ok(snapshot)
    }

    fn refresh_slow_sources_bounded(
        &mut self,
        now: Instant,
    ) -> CollectorResult<Option<LinuxSlowSources>> {
        if let Some(receiver) = self.pending_slow_probe.take() {
            match receiver.try_recv() {
                Ok(result) => return Ok(Some(result?)),
                Err(TryRecvError::Empty) => {
                    self.pending_slow_probe = Some(receiver);
                    self.warn_disk_timeout(now);
                    return Ok(None);
                }
                Err(TryRecvError::Disconnected) => {
                    // Prior worker ended unexpectedly; fall through to start a fresh probe.
                }
            }
        }

        let disk_source = Arc::clone(&self.disk_source);
        let include_container_mounts = self.config.include_container_mounts;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let disks = {
                let mut guard = disk_source
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                (guard)()
            };
            let result = collect_slow_sources_from(disks, include_container_mounts);
            let _ = tx.send(result);
        });

        match rx.recv_timeout(self.disk_enumeration_timeout) {
            Ok(result) => Ok(Some(result?)),
            Err(RecvTimeoutError::Timeout) => {
                self.pending_slow_probe = Some(rx);
                self.warn_disk_timeout(now);
                Ok(None)
            }
            Err(RecvTimeoutError::Disconnected) => Err(CollectorError::parse(
                "enumerate filesystems",
                "filesystem probe thread exited without returning a result",
            )),
        }
    }

    fn warn_disk_timeout(&mut self, now: Instant) {
        if self
            .last_disk_timeout_warn
            .is_some_and(|last| now.saturating_duration_since(last) < DISK_TIMEOUT_WARNING_INTERVAL)
        {
            return;
        }
        self.last_disk_timeout_warn = Some(now);
        eprintln!(
            "filesystem collector warning: disk/statvfs enumeration exceeded {} ms timeout; keeping cached filesystems and retrying without spawning duplicate probes (repeats at most once every {} minutes)",
            self.disk_enumeration_timeout.as_millis(),
            DISK_TIMEOUT_WARNING_INTERVAL.as_secs() / 60,
        );
    }
}

fn empty_slow_sources() -> CollectorResult<LinuxSlowSources> {
    Ok(LinuxSlowSources {
        captured_at_ms: now_unix_ms()?,
        hostname: System::host_name().unwrap_or_else(|| "unknown".to_string()),
        platform: "linux".to_string(),
        arch: env::consts::ARCH.to_string(),
        os_release_text: sysinfo_os_release_text(),
        proc_version: System::kernel_version().unwrap_or_default(),
        kernel_release: System::kernel_version().unwrap_or_else(|| env::consts::OS.to_string()),
        wsl_distro_name: env::var("WSL_DISTRO_NAME").ok(),
        wsl_interop: env::var("WSL_INTEROP").ok(),
        df_blocks_text: String::new(),
        df_inodes_text: String::new(),
    })
}

impl Collector for LinuxCollector {
    fn configure(&mut self, config: CollectorConfig) {
        self.configure_calls = self.configure_calls.saturating_add(1);
        if self.config.drive_nvme != config.drive_nvme
            || self.config.drive_sata != config.drive_sata
        {
            self.last_drive_scan = None;
        }
        if self.config.include_container_mounts != config.include_container_mounts
            || self.config.thermal_enabled != config.thermal_enabled
            || self.config.thermal_extra_chips != config.thermal_extra_chips
            || self.config.fan_chips != config.fan_chips
            || self.config.drive_sata != config.drive_sata
        {
            self.slow_refresh_pending = true;
        }
        if self.config != config {
            self.config = config;
        }
    }

    fn collect(&mut self) -> CollectorResult<SystemSnapshot> {
        Self::collect(self)
    }
}

pub fn build_linux_snapshot_from_sources(
    sources: LinuxSnapshotSources,
) -> CollectorResult<SystemSnapshot> {
    let memory = parse_meminfo(&sources.meminfo_text)?;
    let previous_cpu = parse_proc_stat(&sources.previous_proc_stat_text)?;
    let current_cpu = parse_proc_stat(&sources.current_proc_stat_text)?;
    let filesystems = merge_filesystems(
        parse_df_blocks(&sources.df_blocks_text)?,
        &sources.df_inodes_text,
    )?;
    let runtime = detect_linux_runtime(
        &sources.kernel_release,
        &sources.proc_version,
        sources.wsl_distro_name.as_deref(),
        sources.wsl_interop.as_deref(),
    );

    Ok(SystemSnapshot {
        timestamp: sources.timestamp,
        filesystems_captured_at_ms: Some(sources.filesystems_captured_at_ms),
        identity: IdentitySnapshot {
            hostname: sources.hostname,
            platform: sources.platform,
            arch: sources.arch,
            distro: parse_pretty_name(&sources.os_release_text),
            kernel: sources.kernel_release,
            runtime,
            uptime_seconds: parse_uptime(&sources.uptime_text),
        },
        cpu: CpuSnapshot {
            usage_percent: calculate_cpu_usage(&previous_cpu, &current_cpu),
            cores: sources.cpu_count,
            times: Some(current_cpu),
        },
        memory: MemorySnapshot {
            total_bytes: memory.total_bytes,
            available_bytes: memory.available_bytes,
            used_bytes: memory.used_bytes,
            used_percent: memory.used_percent,
        },
        swap: SwapSnapshot {
            total_bytes: memory.swap_total_bytes,
            free_bytes: memory.swap_free_bytes,
            used_bytes: memory.swap_used_bytes,
            used_percent: memory.swap_used_percent,
        },
        load: parse_loadavg(&sources.loadavg_text)?,
        pressure: PressureGroup {
            cpu: parse_pressure(&sources.cpu_pressure_text)?,
            memory: parse_pressure(&sources.memory_pressure_text)?,
            io: parse_pressure(&sources.io_pressure_text)?,
        },
        filesystems,
        processes: parse_processes(&sources.ps_text),
        gpus: Vec::new(),
        sensors: Vec::new(),
        disk_io: None,
        network_io: None,
    })
}

pub fn collect_fast_sources(
    system: &mut System,
    previous_proc_stat_text: Option<&str>,
    top_process_count: usize,
) -> CollectorResult<LinuxFastSources> {
    collect_fast_sources_with(
        system,
        previous_proc_stat_text,
        top_process_count,
        &mut None,
        None,
    )
}

fn collect_fast_sources_with(
    system: &mut System,
    previous_proc_stat_text: Option<&str>,
    top_process_count: usize,
    last_process_refresh: &mut Option<Instant>,
    swap_cache: Option<(&mut ProcessSwapCache, Instant)>,
) -> CollectorResult<LinuxFastSources> {
    let first_proc_stat = match previous_proc_stat_text {
        Some(text) => text.to_string(),
        None => proc_stat_text()?,
    };

    let meminfo = Meminfo::current()?;
    let first_collection = previous_proc_stat_text.is_none();
    if first_collection {
        refresh_system(system);
        thread::sleep(FIRST_COLLECTION_CPU_WINDOW);
    } else if let Some(last) = last_process_refresh {
        // A manual collect may race the next tick. Wait only the remaining
        // CPU window rather than returning stale processes or a bad delta.
        if let Some(remaining) = PROCESS_REFRESH_MIN_INTERVAL.checked_sub(last.elapsed()) {
            thread::sleep(remaining);
        }
    }
    // sysinfo exposes whole seconds. A PID born in the current second
    // could be replaced with an indistinguishable start before status is read.
    let boot = System::boot_time();
    let refresh_second = boot.saturating_add(System::uptime());
    refresh_system(system);
    *last_process_refresh = Some(Instant::now());
    let current_proc_stat = proc_stat_text()?;

    // Store validation guarantees at least one process; retain the invariant at
    // the collector boundary if a future caller bypasses validated settings.
    let top_process_count = top_process_count.max(1);
    let (ps_text, swap_scan) = sysinfo_process_text(
        system,
        meminfo.mem_total,
        top_process_count,
        swap_cache,
        boot,
        refresh_second,
    );
    Ok(LinuxFastSources {
        timestamp: OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .map_err(|error| CollectorError::parse("format timestamp", error.to_string()))?,
        cpu_count: system.cpus().len().max(1),
        uptime_text: procfs_uptime_text()?,
        meminfo_text: procfs_meminfo_text(&meminfo),
        loadavg_text: procfs_loadavg_text()?,
        previous_proc_stat_text: first_proc_stat,
        current_proc_stat_text: current_proc_stat,
        cpu_pressure_text: cpu_pressure_text(),
        memory_pressure_text: memory_pressure_text(),
        io_pressure_text: io_pressure_text(),
        ps_text,
        swap_scan,
    })
}

/// The slow sources with a fresh filesystem enumeration, keeping the default
/// set of mounts (container-runtime mounts left out; ADR 0038).
pub fn collect_slow_sources() -> CollectorResult<LinuxSlowSources> {
    collect_slow_sources_from(
        read_disk_entries(),
        CollectorConfig::default().include_container_mounts,
    )
}

/// The slow sources for an already enumerated disk list. Mounts under a
/// container-runtime root are dropped here, before their inodes are read and
/// before they reach the snapshot, unless `include_container_mounts` is set.
pub fn collect_slow_sources_from(
    disks: Vec<DiskEntry>,
    include_container_mounts: bool,
) -> CollectorResult<LinuxSlowSources> {
    let disks = keep_mounts(disks, include_container_mounts);
    Ok(LinuxSlowSources {
        captured_at_ms: now_unix_ms()?,
        hostname: System::host_name().unwrap_or_else(|| "unknown".to_string()),
        platform: "linux".to_string(),
        arch: env::consts::ARCH.to_string(),
        os_release_text: sysinfo_os_release_text(),
        proc_version: System::kernel_version().unwrap_or_default(),
        kernel_release: System::kernel_version().unwrap_or_else(|| env::consts::OS.to_string()),
        wsl_distro_name: env::var("WSL_DISTRO_NAME").ok(),
        wsl_interop: env::var("WSL_INTEROP").ok(),
        df_blocks_text: df_blocks_text(&disks),
        df_inodes_text: statvfs_inodes_text(&disks),
    })
}

/// The mounts a sample keeps: all of them when `include_container_mounts` is
/// set, otherwise every mount that is not under a container-runtime root.
fn keep_mounts(disks: Vec<DiskEntry>, include_container_mounts: bool) -> Vec<DiskEntry> {
    if include_container_mounts {
        return disks;
    }
    disks
        .into_iter()
        .filter(|disk| !is_container_runtime_mount(&path_to_string(&disk.mount)))
        .collect()
}

/// Enumerate mounted filesystems through `sysinfo`.
pub fn read_disk_entries() -> Vec<DiskEntry> {
    let disks = Disks::new_with_refreshed_list_specifics(
        DiskRefreshKind::nothing().with_kind().with_storage(),
    );
    disks
        .list()
        .iter()
        .map(|disk| DiskEntry {
            name: os_str_to_string(disk.name()),
            fs_type: os_str_to_string(disk.file_system()),
            mount: disk.mount_point().to_path_buf(),
            total_bytes: disk.total_space(),
            available_bytes: disk.available_space(),
            read_only: disk.is_read_only(),
        })
        .collect()
}

/// Collect every source in one shot, including a fresh filesystem enumeration.
/// This convenience is intentionally uncached; `LinuxCollector` owns cadence.
pub fn collect_sources(
    system: &mut System,
    previous_proc_stat_text: Option<&str>,
) -> CollectorResult<LinuxSnapshotSources> {
    let fast = collect_fast_sources(
        system,
        previous_proc_stat_text,
        CollectorConfig::default().top_process_count,
    )?;
    let slow = collect_slow_sources()?;
    let captured_at_ms = slow.captured_at_ms;
    Ok(merge_sources(fast, slow, captured_at_ms))
}

fn merge_sources(
    fast: LinuxFastSources,
    slow: LinuxSlowSources,
    filesystems_captured_at_ms: i64,
) -> LinuxSnapshotSources {
    LinuxSnapshotSources {
        timestamp: fast.timestamp,
        filesystems_captured_at_ms,
        hostname: slow.hostname,
        platform: slow.platform,
        arch: slow.arch,
        cpu_count: fast.cpu_count,
        os_release_text: slow.os_release_text,
        proc_version: slow.proc_version,
        kernel_release: slow.kernel_release,
        wsl_distro_name: slow.wsl_distro_name,
        wsl_interop: slow.wsl_interop,
        uptime_text: fast.uptime_text,
        meminfo_text: fast.meminfo_text,
        loadavg_text: fast.loadavg_text,
        previous_proc_stat_text: fast.previous_proc_stat_text,
        current_proc_stat_text: fast.current_proc_stat_text,
        cpu_pressure_text: fast.cpu_pressure_text,
        memory_pressure_text: fast.memory_pressure_text,
        io_pressure_text: fast.io_pressure_text,
        df_blocks_text: slow.df_blocks_text,
        df_inodes_text: slow.df_inodes_text,
        ps_text: fast.ps_text,
    }
}

fn now_unix_ms() -> CollectorResult<i64> {
    i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
        .map_err(|_| CollectorError::parse("read timestamp", "milliseconds exceed i64"))
}

pub fn parse_meminfo(text: &str) -> CollectorResult<ParsedMeminfo> {
    let mut values = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(value) = parts.next() else {
            continue;
        };
        let key = key.trim_end_matches(':');
        if let Ok(kib) = value.parse::<u64>() {
            values.insert(key.to_string(), kib.saturating_mul(1024));
        }
    }

    let total_bytes = *values.get("MemTotal").unwrap_or(&0);
    if total_bytes == 0 {
        return Err(CollectorError::parse(
            "parse /proc/meminfo",
            "MemTotal missing or zero",
        ));
    }

    let free_bytes = *values.get("MemFree").unwrap_or(&0);
    let available_bytes = *values.get("MemAvailable").unwrap_or(&free_bytes);
    let buffers_bytes = *values.get("Buffers").unwrap_or(&0);
    let cached_bytes = *values.get("Cached").unwrap_or(&0);
    let used_bytes = total_bytes.saturating_sub(available_bytes);
    let swap_total_bytes = *values.get("SwapTotal").unwrap_or(&0);
    let swap_free_bytes = *values.get("SwapFree").unwrap_or(&0);
    let swap_used_bytes = swap_total_bytes.saturating_sub(swap_free_bytes);

    Ok(ParsedMeminfo {
        total_bytes,
        free_bytes,
        available_bytes,
        buffers_bytes,
        cached_bytes,
        used_bytes,
        used_percent: percent(used_bytes, total_bytes),
        swap_total_bytes,
        swap_free_bytes,
        swap_used_bytes,
        swap_used_percent: percent(swap_used_bytes, swap_total_bytes),
    })
}

pub fn parse_loadavg(text: &str) -> CollectorResult<LoadSnapshot> {
    let parts = text.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 5 {
        return Err(CollectorError::parse(
            "parse /proc/loadavg",
            "expected five fields",
        ));
    }
    let thread_counts = parts[3].split('/').collect::<Vec<_>>();

    Ok(LoadSnapshot {
        one: parse_f64(parts[0], "load one")?,
        five: parse_f64(parts[1], "load five")?,
        fifteen: parse_f64(parts[2], "load fifteen")?,
        runnable: Some(parse_u64(
            thread_counts.first().copied().unwrap_or("0"),
            "runnable",
        )?),
        total_threads: Some(parse_u64(
            thread_counts.get(1).copied().unwrap_or("0"),
            "total threads",
        )?),
        last_pid: Some(parse_u64(parts[4], "last pid")?),
    })
}

pub fn parse_proc_stat(text: &str) -> CollectorResult<CpuTimes> {
    let line = text
        .lines()
        .find(|candidate| candidate.starts_with("cpu "))
        .ok_or_else(|| CollectorError::parse("parse /proc/stat", "aggregate cpu line missing"))?;
    let mut values = line
        .split_whitespace()
        .skip(1)
        .map(|value| parse_u64(value, "cpu time"));

    let user = values.next().transpose()?.unwrap_or(0);
    let nice = values.next().transpose()?.unwrap_or(0);
    let system = values.next().transpose()?.unwrap_or(0);
    let idle = values.next().transpose()?.unwrap_or(0);
    let iowait = values.next().transpose()?.unwrap_or(0);
    let irq = values.next().transpose()?.unwrap_or(0);
    let softirq = values.next().transpose()?.unwrap_or(0);
    let steal = values.next().transpose()?.unwrap_or(0);
    let guest = values.next().transpose()?.unwrap_or(0);
    let guest_nice = values.next().transpose()?.unwrap_or(0);
    let idle_total = idle.saturating_add(iowait);
    // Per Linux proc(5), `user` already includes `guest` and `nice` already
    // includes `guest_nice`. Adding them again double-counts guest VM time.
    let total = user
        .saturating_add(nice)
        .saturating_add(system)
        .saturating_add(idle)
        .saturating_add(iowait)
        .saturating_add(irq)
        .saturating_add(softirq)
        .saturating_add(steal);

    Ok(CpuTimes {
        user,
        nice,
        system,
        idle,
        iowait,
        irq,
        softirq,
        steal,
        guest,
        guest_nice,
        total,
        idle_total,
    })
}

pub fn calculate_cpu_usage(previous: &CpuTimes, current: &CpuTimes) -> f64 {
    let total_delta = current.total.saturating_sub(previous.total);
    let idle_delta = current.idle_total.saturating_sub(previous.idle_total);
    if total_delta == 0 {
        return 0.0;
    }
    round_percent(((total_delta.saturating_sub(idle_delta)) as f64 / total_delta as f64) * 100.0)
}

pub fn parse_pressure(text: &str) -> CollectorResult<PressureSnapshot> {
    let mut snapshot = PressureSnapshot::default();

    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let mut parts = line.split_whitespace();
        let Some(label) = parts.next() else {
            continue;
        };
        if label != "some" && label != "full" {
            continue;
        }

        let mut values = HashMap::new();
        for pair in parts {
            let Some((key, value)) = pair.split_once('=') else {
                continue;
            };
            values.insert(key, value);
        }

        let pressure_line = PressureLine {
            avg10: parse_f64(
                values.get("avg10").copied().unwrap_or("0"),
                "pressure avg10",
            )?,
            avg60: parse_f64(
                values.get("avg60").copied().unwrap_or("0"),
                "pressure avg60",
            )?,
            avg300: parse_f64(
                values.get("avg300").copied().unwrap_or("0"),
                "pressure avg300",
            )?,
            total: parse_u64(
                values.get("total").copied().unwrap_or("0"),
                "pressure total",
            )?,
        };

        match label {
            "some" => snapshot.some = Some(pressure_line),
            "full" => snapshot.full = Some(pressure_line),
            _ => {}
        }
    }

    Ok(snapshot)
}

const NATIVE_DF_BLOCKS_HEADER: &str =
    "Filesystem\tType\t1-blocks\tUsed\tAvailable\tUse%\tMounted on\tRead-only";

pub fn parse_df_blocks(text: &str) -> CollectorResult<Vec<FilesystemSnapshot>> {
    let mut filesystems = Vec::new();
    let mut lines = text.lines();
    let has_read_only_column = lines.next() == Some(NATIVE_DF_BLOCKS_HEADER);

    for line in lines.filter(|line| !line.trim().is_empty()) {
        let (line, read_only) = if has_read_only_column {
            let (line, flag) = line
                .rsplit_once('\t')
                .ok_or_else(|| CollectorError::parse("parse df", "missing read-only column"))?;
            let read_only = flag.parse::<bool>().map_err(|error| {
                CollectorError::parse("parse df read-only flag", error.to_string())
            })?;
            (line, read_only)
        } else {
            (line, false)
        };
        let Some(columns) = DfColumns::parse_line(line)? else {
            continue;
        };

        filesystems.push(FilesystemSnapshot {
            filesystem: columns.filesystem,
            fs_type: columns.fs_type,
            size_bytes: parse_u64(columns.total, "filesystem size")?,
            used_bytes: parse_u64(columns.used, "filesystem used")?,
            available_bytes: parse_u64(columns.available, "filesystem available")?,
            used_percent: parse_percent_text(columns.percent, "filesystem percent")?,
            mount: columns.mount,
            read_only,
            inode_used_percent: None,
            inode_used: None,
            inode_total: None,
        });
    }

    Ok(filesystems)
}

pub fn detect_linux_runtime(
    os_release: &str,
    proc_version: &str,
    wsl_distro_name: Option<&str>,
    wsl_interop: Option<&str>,
) -> RuntimeDetection {
    let release = os_release.to_lowercase();
    let version = proc_version.to_lowercase();

    if release.contains("microsoft")
        || release.contains("wsl")
        || version.contains("microsoft")
        || version.contains("wsl")
    {
        return RuntimeDetection {
            kind: RuntimeKind::Wsl,
            confidence: RuntimeConfidence::High,
            reason: "kernel release/version contains Microsoft WSL markers".to_string(),
        };
    }

    if wsl_distro_name.is_some() || wsl_interop.is_some() {
        return RuntimeDetection {
            kind: RuntimeKind::Wsl,
            confidence: RuntimeConfidence::Medium,
            reason: "WSL environment variables are present".to_string(),
        };
    }

    if !release.is_empty() || !version.is_empty() {
        return RuntimeDetection {
            kind: RuntimeKind::Linux,
            confidence: RuntimeConfidence::High,
            reason: "no WSL kernel or environment markers detected".to_string(),
        };
    }

    RuntimeDetection {
        kind: RuntimeKind::Unknown,
        confidence: RuntimeConfidence::Low,
        reason: "kernel release and version were unavailable".to_string(),
    }
}

fn merge_filesystems(
    mut filesystems: Vec<FilesystemSnapshot>,
    inode_text: &str,
) -> CollectorResult<Vec<FilesystemSnapshot>> {
    let inodes = parse_inodes(inode_text)?;
    for filesystem in &mut filesystems {
        if let Some(inode) = inodes.get(&filesystem.mount) {
            filesystem.inode_total = Some(inode.inode_total);
            filesystem.inode_used = Some(inode.inode_used);
            filesystem.inode_used_percent = Some(inode.inode_used_percent);
        }
    }
    Ok(filesystems)
}

#[derive(Debug, Clone)]
struct InodeSnapshot {
    inode_total: u64,
    inode_used: u64,
    inode_used_percent: f64,
}

fn parse_inodes(text: &str) -> CollectorResult<HashMap<String, InodeSnapshot>> {
    let mut inodes = HashMap::new();

    for line in text.lines().skip(1).filter(|line| !line.trim().is_empty()) {
        let Some(columns) = DfColumns::parse_line(line)? else {
            continue;
        };
        let Ok(inode_total) = parse_u64(columns.total, "inode total") else {
            continue;
        };
        let Ok(inode_used) = parse_u64(columns.used, "inode used") else {
            continue;
        };
        let Ok(inode_used_percent) = parse_percent_text(columns.percent, "inode percent") else {
            continue;
        };

        inodes.insert(
            columns.mount,
            InodeSnapshot {
                inode_total,
                inode_used,
                inode_used_percent,
            },
        );
    }

    Ok(inodes)
}

struct DfColumns<'a> {
    filesystem: String,
    fs_type: String,
    total: &'a str,
    used: &'a str,
    available: &'a str,
    percent: &'a str,
    mount: String,
}

impl<'a> DfColumns<'a> {
    fn parse_line(line: &'a str) -> CollectorResult<Option<Self>> {
        if line.contains('\t') {
            let parts = line.splitn(7, '\t').collect::<Vec<_>>();
            if parts.len() < 7 {
                return Ok(None);
            }
            return Ok(Some(Self {
                filesystem: parts[0].to_string(),
                fs_type: parts[1].to_string(),
                total: parts[2],
                used: parts[3],
                available: parts[4],
                percent: parts[5],
                mount: parts[6].to_string(),
            }));
        }

        let parts = line.split_whitespace().collect::<Vec<_>>();
        if parts.len() < 7 {
            return Ok(None);
        }
        Self::from_whitespace(&parts).map(Some)
    }

    fn from_whitespace(parts: &[&'a str]) -> CollectorResult<Self> {
        if parts.len() < 7 {
            return Err(CollectorError::parse(
                "parse df",
                "expected at least seven columns",
            ));
        }

        // Locate the `(total, used, available, percent)` numeric block so both
        // filesystem names with spaces and mount points with spaces parse intact.
        for total_idx in 2..=parts.len() - 5 {
            if is_df_count(parts[total_idx])
                && is_df_count(parts[total_idx + 1])
                && is_df_count(parts[total_idx + 2])
                && is_df_percent(parts[total_idx + 3])
            {
                return Ok(Self {
                    filesystem: parts[..total_idx - 1].join(" "),
                    fs_type: parts[total_idx - 1].to_string(),
                    total: parts[total_idx],
                    used: parts[total_idx + 1],
                    available: parts[total_idx + 2],
                    percent: parts[total_idx + 3],
                    mount: parts[total_idx + 4..].join(" "),
                });
            }
        }

        let split = parts.len() - 6;
        Ok(Self {
            filesystem: parts[..split].join(" "),
            fs_type: parts[split].to_string(),
            total: parts[split + 1],
            used: parts[split + 2],
            available: parts[split + 3],
            percent: parts[split + 4],
            mount: parts[split + 5].to_string(),
        })
    }
}

fn is_df_count(value: &str) -> bool {
    value == "-" || value.parse::<u64>().is_ok()
}

fn is_df_percent(value: &str) -> bool {
    value == "-"
        || value
            .strip_suffix('%')
            .is_some_and(|number| number.parse::<f64>().is_ok())
}

/// Parse the process lines a sample keeps. Two line formats are understood:
///
/// - **Tab-separated, eleven columns** — what [`sysinfo_process_text`] writes and
///   the only thing the live collector produces:
///   `pid`, `cpu %`, `memory %`, `rss KiB`, `parent pid`, `started at`,
///   `swap KiB`, `cpu rank`, `memory rank`, `name`, `command`. An unknown
///   optional value is `-`. The command is last because it is the one column that may
///   itself contain a tab.
/// - **Whitespace-separated, five or more columns** — the `ps` shape of the Bun
///   collector, kept for fixtures: `pid`, `cpu %`, `memory %`, `rss KiB`,
///   `command…`. It carries no swap and no ranks, so those stay unknown.
///
/// The text never leaves this crate: it is written and parsed inside one
/// collection tick, so the tab format has no older shape to stay compatible
/// with. A line that fits neither format is dropped.
fn parse_processes(text: &str) -> Vec<ProcessSnapshot> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            if line.contains('\t') {
                let parts = line.splitn(PROCESS_TEXT_COLUMNS, '\t').collect::<Vec<_>>();
                if parts.len() < PROCESS_TEXT_COLUMNS {
                    return None;
                }

                return Some(ProcessSnapshot {
                    pid: parts[0].parse().ok()?,
                    cpu_percent: parts[1].parse().ok()?,
                    memory_percent: parts[2].parse().ok()?,
                    rss_bytes: parts[3].parse::<u64>().ok()?.saturating_mul(1024),
                    parent_pid: parse_optional_u32(parts[4]),
                    started_at: parse_optional_string(parts[5]),
                    gpu_percent: None,
                    swap_bytes: parse_optional_u64(parts[6]).map(|kib| kib.saturating_mul(1024)),
                    cpu_rank: parse_optional_u32(parts[7]),
                    memory_rank: parse_optional_u32(parts[8]),
                    name: parse_optional_string(parts[9]),
                    command: parts[10].to_string(),
                });
            }

            let parts = line.split_whitespace().collect::<Vec<_>>();
            if parts.len() < 5 {
                return None;
            }

            Some(ProcessSnapshot {
                pid: parts[0].parse().ok()?,
                cpu_percent: parts[1].parse().ok()?,
                memory_percent: parts[2].parse().ok()?,
                rss_bytes: parts[3].parse::<u64>().ok()?.saturating_mul(1024),
                parent_pid: None,
                started_at: None,
                gpu_percent: None,
                swap_bytes: None,
                cpu_rank: None,
                memory_rank: None,
                name: None,
                command: parts[4..].join(" "),
            })
        })
        .collect()
}

fn parse_pretty_name(os_release_text: &str) -> String {
    os_release_text
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key == "PRETTY_NAME").then(|| value.trim_matches('"').to_string())
        })
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Linux".to_string())
}

fn parse_uptime(text: &str) -> u64 {
    text.split_whitespace()
        .next()
        .and_then(|seconds| seconds.parse::<f64>().ok())
        .map(|seconds| seconds.floor().max(0.0) as u64)
        .unwrap_or(0)
}

/// How long a first collection waits between its two samples.
///
/// It is `sysinfo`'s own minimum: a second process refresh sooner than this
/// does not re-read the machine's CPU time, and the per-process figures it
/// then computes are wrong (see [`refresh_system`]). The wait was 120 ms
/// through 0.15.0, which is under that minimum.
const FIRST_COLLECTION_CPU_WINDOW: Duration = MINIMUM_CPU_UPDATE_INTERVAL;

/// The shortest time between two refreshes of the process table.
///
/// `sysinfo` computes a process's CPU as its CPU time since the previous
/// refresh divided by the machine's CPU time since the previous refresh, but
/// it re-reads the machine's time at most once per
/// [`MINIMUM_CPU_UPDATE_INTERVAL`] (200 ms). A refresh inside that window
/// would divide a few milliseconds of process time by the whole previous
/// interval of machine time and report almost nothing. Collections do arrive
/// that close together: an on-demand `/snapshot/collect` just after a timer
/// tick, or the timer firing several times in a row to catch up after a slow
/// tick. Wait out that interval before sampling the table again.
const PROCESS_REFRESH_MIN_INTERVAL: Duration = MINIMUM_CPU_UPDATE_INTERVAL;

/// Refresh the process table, and with it each process's CPU figure.
///
/// **This must not rebuild or refresh the `System`'s CPU list.** The process
/// refresh reads the machine's CPU time itself and keeps the previous reading;
/// a process's CPU is its own CPU time since the last refresh divided by the
/// difference between those two readings, as a percentage of one core.
/// Through 0.15.0 this function called `refresh_cpu_list` first, on every tick.
/// That call replaces the CPU state with a new one whose previous reading is
/// zero, and the process refresh that followed within the same few
/// milliseconds did not read again, so every process's CPU time for one tick
/// was divided by the machine's CPU time since boot: 0.0 % for everything
/// (measured 2026-10-09: 0.002 % for a process using a whole core, 19 hours
/// after boot). When the tick was slow enough for the process refresh to read
/// again (over 200 ms after the rebuild), the divisor was only the time since
/// the rebuild instead, and every process read several times too high.
///
/// The host CPU figure does not come from here: it is computed from two
/// `/proc/stat` reads (see [`calculate_cpu_usage`]). The CPU list is filled
/// by the first process refresh, which is what the core count needs.
fn refresh_system(system: &mut System) {
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_cpu()
            .with_memory()
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .without_tasks(),
    );
}

fn proc_stat_text() -> CollectorResult<String> {
    let stats = KernelStats::current()?;
    Ok(format!(
        "cpu  {} {} {} {} {} {} {} {} {} {}\n",
        stats.total.user,
        stats.total.nice,
        stats.total.system,
        stats.total.idle,
        stats.total.iowait.unwrap_or(0),
        stats.total.irq.unwrap_or(0),
        stats.total.softirq.unwrap_or(0),
        stats.total.steal.unwrap_or(0),
        stats.total.guest.unwrap_or(0),
        stats.total.guest_nice.unwrap_or(0),
    ))
}

fn procfs_uptime_text() -> CollectorResult<String> {
    let uptime = Uptime::current()?;
    Ok(format!("{} {}", uptime.uptime, uptime.idle))
}

fn sysinfo_os_release_text() -> String {
    let pretty = System::long_os_version()
        .or_else(System::name)
        .unwrap_or_else(|| "Linux".to_string());
    format!("PRETTY_NAME=\"{pretty}\"")
}

fn procfs_meminfo_text(meminfo: &Meminfo) -> String {
    format!(
        "MemTotal:       {} kB\nMemFree:        {} kB\nMemAvailable:   {} kB\nBuffers:        {} kB\nCached:         {} kB\nSwapTotal:      {} kB\nSwapFree:       {} kB\n",
        meminfo.mem_total / 1024,
        meminfo.mem_free / 1024,
        meminfo.mem_available.unwrap_or(meminfo.mem_free) / 1024,
        meminfo.buffers / 1024,
        meminfo.cached / 1024,
        meminfo.swap_total / 1024,
        meminfo.swap_free / 1024,
    )
}

fn procfs_loadavg_text() -> CollectorResult<String> {
    let load = LoadAverage::current()?;
    Ok(format!(
        "{} {} {} {}/{} {}",
        load.one, load.five, load.fifteen, load.cur, load.max, load.latest_pid
    ))
}

fn df_blocks_text(disks: &[DiskEntry]) -> String {
    let mut lines = vec![NATIVE_DF_BLOCKS_HEADER.to_string()];
    for disk in disks {
        let size = disk.total_bytes;
        let available = disk.available_bytes;
        let used = size.saturating_sub(available);
        let used_percent = percent(used, size);
        lines.push(format!(
            "{}\t{}\t{}\t{}\t{}\t{}%\t{}\t{}",
            sanitize_tab_field(&disk.name),
            sanitize_tab_field(&disk.fs_type),
            size,
            used,
            available,
            used_percent,
            sanitize_tab_field(&path_to_string(&disk.mount)),
            disk.read_only,
        ));
    }
    lines.join("\n")
}

/// Build `df -Pi -T`-compatible inode text from a `statvfs(2)` call per mount.
///
/// The Bun collector shells out to `df -Pi -T` for inode usage; the Rust
/// collector deliberately avoids subprocesses (ADR 0005/0012 and the
/// `linux_collector_does_not_shell_out_for_host_metrics` guard test), so it reads
/// the same numbers directly via `statvfs`: `f_files` is the total inode count and
/// `f_ffree` the free count. We iterate the *same* filtered [`DiskEntry`] list
/// already used for the block-usage text, so the mount strings match exactly,
/// no excluded container mount is ever stat'ed, and
/// [`merge_filesystems`] can join blocks to inodes by mount. The output is fed
/// through the existing [`parse_inodes`] path unchanged.
///
/// A mount we cannot stat (permission denied, disappeared, or an unresponsive
/// network filesystem) is simply omitted, leaving its inode fields null — the
/// same result the previous `String::new()` placeholder produced.
fn statvfs_inodes_text(disks: &[DiskEntry]) -> String {
    let mut lines = vec!["Filesystem\tType\tInodes\tIUsed\tIFree\tIUse%\tMounted on".to_string()];
    for disk in disks {
        let mount = disk.mount.as_path();
        let Ok(stat) = rustix::fs::statvfs(mount) else {
            continue;
        };
        let total = stat.f_files;
        let free = stat.f_ffree;
        let used = total.saturating_sub(free);
        lines.push(format!(
            "{}\t{}\t{}\t{}\t{}\t{}%\t{}",
            sanitize_tab_field(&disk.name),
            sanitize_tab_field(&disk.fs_type),
            total,
            used,
            free,
            percent(used, total),
            sanitize_tab_field(&path_to_string(mount)),
        ));
    }
    lines.join("\n")
}

fn sanitize_tab_field(value: &str) -> String {
    value
        .chars()
        .map(|ch| match ch {
            '\t' | '\r' | '\n' => ' ',
            other => other,
        })
        .collect()
}

fn sanitize_command_line(value: &str) -> String {
    value
        .chars()
        .map(|ch| match ch {
            '\r' | '\n' => ' ',
            other => other,
        })
        .collect()
}

/// Columns of a tab-separated process line; see [`parse_processes`].
const PROCESS_TEXT_COLUMNS: usize = 11;

fn is_likely_kernel_thread(process: &sysinfo::Process) -> bool {
    process.memory() == 0 && process.virtual_memory() == 0 && process.cmd().is_empty()
}

/// Select the PIDs whose `/proc/<pid>/status` should be read on this tick.
///
/// Full scans (first tick and once every [`FULL_SWAP_SCAN_INTERVAL`]) scan
/// every non-kernel user process. Intermediate ticks scan only the hot set
/// (top `2 * top_process_count` by RSS, by cached RSS+swap, and by CPU) plus
/// any newly spawned or recycled PID not yet present in `swap_cache`.
fn select_swap_scan_pids(
    system: &System,
    top_process_count: usize,
    swap_cache: Option<(&ProcessSwapCache, Instant)>,
) -> (Vec<u32>, bool) {
    let mut user_processes = Vec::with_capacity(system.processes().len());
    for (pid, process) in system.processes() {
        if is_likely_kernel_thread(process) {
            continue;
        }
        user_processes.push((
            pid.as_u32(),
            process.start_time(),
            process.memory(),
            process.cpu_usage(),
        ));
    }

    let Some((cache, now)) = swap_cache else {
        let all = user_processes.into_iter().map(|(pid, ..)| pid).collect();
        return (all, true);
    };

    if cache.full_scan_due(now) {
        let all = user_processes.into_iter().map(|(pid, ..)| pid).collect();
        return (all, true);
    }

    let hot_limit = top_process_count.saturating_mul(2).max(16);
    let mut selected = std::collections::HashSet::with_capacity(hot_limit * 3);

    // Always scan newly appeared or PID-recycled processes immediately.
    for &(pid, start_time, _, _) in &user_processes {
        if cache.cached_swap(pid, start_time).is_none() {
            selected.insert(pid);
        }
    }

    // Top by RSS.
    let mut by_rss = user_processes
        .iter()
        .map(|&(pid, _, rss, _)| (pid, rss))
        .collect::<Vec<_>>();
    by_rss.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));
    for (pid, _) in by_rss.into_iter().take(hot_limit) {
        selected.insert(pid);
    }

    // Top by cached RSS + swap footprint.
    let mut by_footprint = user_processes
        .iter()
        .map(|&(pid, start_time, rss, _)| {
            let cached_swap = cache.cached_swap(pid, start_time).flatten().unwrap_or(0);
            (pid, rss.saturating_add(cached_swap))
        })
        .collect::<Vec<_>>();
    by_footprint.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));
    for (pid, _) in by_footprint.into_iter().take(hot_limit) {
        selected.insert(pid);
    }

    // Top by CPU.
    let mut by_cpu = user_processes
        .iter()
        .map(|&(pid, _, _, cpu)| (pid, cpu))
        .collect::<Vec<_>>();
    by_cpu.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
    for (pid, _) in by_cpu.into_iter().take(hot_limit) {
        selected.insert(pid);
    }

    (selected.into_iter().collect(), false)
}

/// Read the swap of every process (or hot set between full scans), rank the
/// whole process table, and write the set the sample keeps as tab-separated
/// lines for [`parse_processes`].
///
/// Ranking happens here, on the values as read (CPU before it is rounded to
/// one decimal, resident memory in bytes), not on the text.
fn sysinfo_process_text(
    system: &System,
    total_memory: u64,
    top_process_count: usize,
    swap_cache: Option<(&mut ProcessSwapCache, Instant)>,
    boot: u64,
    refresh_second: u64,
) -> (String, SwapScanStats) {
    let (pids_to_scan, is_full_scan) = select_swap_scan_pids(
        system,
        top_process_count,
        swap_cache.as_ref().map(|(cache, now)| (&**cache, *now)),
    );
    let proc_root = Path::new(PROC_ROOT);
    let ticks_per_second = procfs::ticks_per_second();
    let (fresh_swap, swap_scan) =
        scan_process_swap_checked(proc_root, pids_to_scan.iter().copied(), |pid| {
            let Some(process) = system.process(sysinfo::Pid::from_u32(pid)) else {
                return false;
            };
            let expected = process.start_time();
            // Check *after* status. A process that exited during either
            // read is unknown. An old PID cannot return after replacement.
            expected < refresh_second
                && std::fs::read(proc_root.join(format!("{pid}/stat")))
                    .ok()
                    .and_then(|stat| process_start_second(&stat, boot, ticks_per_second))
                    == Some(expected)
        });

    let mut swap_by_pid = fresh_swap;
    if let Some((cache, now)) = swap_cache {
        let live_pids = system
            .processes()
            .keys()
            .map(|pid| pid.as_u32())
            .collect::<std::collections::HashSet<_>>();
        cache.entries.retain(|pid, _| live_pids.contains(pid));

        for &pid in &pids_to_scan {
            if let Some(process) = system.process(sysinfo::Pid::from_u32(pid)) {
                let start_time = process.start_time();
                if start_time >= refresh_second {
                    // Retry next tick once this start second is unambiguous.
                    cache.entries.remove(&pid);
                    continue;
                }
                let swap_val = swap_by_pid.get(&pid).copied();
                cache.entries.insert(pid, (start_time, swap_val));
            }
        }
        if is_full_scan {
            cache.last_full_scan = Some(now);
        }

        // Fill non-scanned user processes from the `(pid, start_time)`-validated cache.
        for (pid_key, process) in system.processes() {
            let pid = pid_key.as_u32();
            if swap_by_pid.contains_key(&pid) || is_likely_kernel_thread(process) {
                continue;
            }
            if let Some(Some(cached_bytes)) = cache.cached_swap(pid, process.start_time()) {
                swap_by_pid.insert(pid, cached_bytes);
            }
        }
    }
    let candidates = system
        .processes()
        .values()
        .map(|process| {
            let memory_percent = if total_memory == 0 {
                0.0
            } else {
                round_percent((process.memory() as f64 / total_memory as f64) * 100.0)
            };
            let pid = process.pid().as_u32();
            ProcessSnapshot {
                pid,
                // Read below, for the processes that are kept.
                name: None,
                command: process_command(process),
                cpu_percent: process.cpu_usage() as f64,
                memory_percent,
                rss_bytes: process.memory(),
                parent_pid: process.parent().map(|pid| pid.as_u32()),
                started_at: process_started_at(process),
                gpu_percent: None,
                swap_bytes: swap_by_pid.get(&pid).copied(),
                cpu_rank: None,
                memory_rank: None,
            }
        })
        .collect::<Vec<_>>();

    let text = rank_processes(candidates, top_process_count)
        .into_iter()
        .map(|process| {
            let name = system
                .process(sysinfo::Pid::from_u32(process.pid))
                .and_then(|process| process_name(Path::new(PROC_ROOT), process));
            format!(
                "{}\t{:.1}\t{:.1}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                process.pid,
                process.cpu_percent,
                process.memory_percent,
                process.rss_bytes / 1024,
                optional_text(process.parent_pid),
                optional_text(process.started_at),
                optional_text(process.swap_bytes.map(|bytes| bytes / 1024)),
                optional_text(process.cpu_rank),
                optional_text(process.memory_rank),
                optional_text(name),
                process.command,
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    (text, swap_scan)
}

fn optional_text(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".to_string(), |value| value.to_string())
}

/// Read `VmSwap` for each pid from `<proc_root>/<pid>/status`.
///
/// The map holds only the processes whose swap is known. Everything else is
/// absent, and no failure here is an error for the sample: a process can exit
/// between the process-table refresh and this read, a kernel thread has no
/// `VmSwap` line at all, and another user's process may refuse the open.
/// `proc_root` is a parameter so tests can point it at a fixture tree.
pub fn scan_process_swap(
    proc_root: &Path,
    pids: impl IntoIterator<Item = u32>,
) -> (HashMap<u32, u64>, SwapScanStats) {
    scan_process_swap_checked(proc_root, pids, |_| true)
}

// The comm field may contain whitespace, closing parentheses and non-UTF8.
// After the final ')' the state is field 3, and starttime is field 22.
fn process_start_second(stat: &[u8], boot: u64, hz: u64) -> Option<u64> {
    let tail = &stat[stat.iter().rposition(|&byte| byte == b')')? + 1..];
    let ticks = std::str::from_utf8(tail)
        .ok()?
        .split_ascii_whitespace()
        .nth(19)?
        .parse::<u64>()
        .ok()?;
    boot.checked_add(ticks.checked_div(hz)?)
}

fn scan_process_swap_checked(
    proc_root: &Path,
    pids: impl IntoIterator<Item = u32>,
    same_process: impl Fn(u32) -> bool,
) -> (HashMap<u32, u64>, SwapScanStats) {
    let started = Instant::now();
    let mut swap_by_pid = HashMap::new();
    let mut stats = SwapScanStats::default();
    // One buffer for the whole pass; it grows only for a status file that
    // does not fit, and is never shrunk or re-zeroed between processes.
    let mut status = vec![0_u8; STATUS_READ_CHUNK_BYTES];
    for pid in pids {
        stats.pids_scanned += 1;
        match read_process_swap(proc_root, pid, &mut status).filter(|_| same_process(pid)) {
            Some(swap_bytes) => {
                swap_by_pid.insert(pid, swap_bytes);
            }
            None => stats.pids_unknown += 1,
        }
    }
    stats.duration = started.elapsed();
    (swap_by_pid, stats)
}

/// How much of a status file one `read` asks for. A status file is about
/// 1.5 KiB, so the first read normally returns all of it.
const STATUS_READ_CHUNK_BYTES: usize = 4096;

/// Read one process's `VmSwap`, stopping as soon as the line has been seen.
///
/// The loop reads until that line is complete rather than up to a fixed size,
/// because `Groups:` comes before `VmSwap:` and has no small bound. It calls
/// `read` directly instead of `read_to_end`, which adds a size query and a
/// final empty read to each file. That is a small gain, not a large one:
/// about 5 % of the pass in an interleaved comparison over 797 processes
/// (2026-10-09). The kernel producing the text is the cost, not this loop.
fn read_process_swap(proc_root: &Path, pid: u32, status: &mut Vec<u8>) -> Option<u64> {
    let mut file = File::open(proc_root.join(format!("{pid}/status"))).ok()?;
    let mut filled = 0;
    loop {
        if filled == status.len() {
            status.resize(filled + STATUS_READ_CHUNK_BYTES, 0);
        }
        let read = match file.read(&mut status[filled..]) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            // The process exited between the open and the read.
            Err(_) => return None,
        };
        if read == 0 {
            // End of file without a terminated `VmSwap` line: whatever is
            // there is judged as it stands.
            return parse_vm_swap(&status[..filled]);
        }
        filled += read;
        // Only whole lines are judged, so a read that stops inside the
        // number cannot be taken for a smaller figure.
        if let Some(end) = status[..filled].iter().rposition(|&byte| byte == b'\n')
            && let Some(value) = vm_swap_value(&status[..end])
        {
            return parse_vm_swap_value(value);
        }
    }
}

/// The `VmSwap` figure of a `/proc/<pid>/status` text, in bytes.
///
/// `None` when the line is missing (a kernel thread, or a kernel built without
/// swap accounting) or is not exactly `VmSwap: <kibibytes> kB`. The text is
/// taken as bytes because the `Name:` line is the process's own, arbitrary,
/// not necessarily UTF-8 name.
pub fn parse_vm_swap(status: &[u8]) -> Option<u64> {
    parse_vm_swap_value(vm_swap_value(status)?)
}

/// What follows `VmSwap:` on its line, if the text has that line.
fn vm_swap_value(status: &[u8]) -> Option<&[u8]> {
    status
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"VmSwap:"))
}

fn parse_vm_swap_value(value: &[u8]) -> Option<u64> {
    let mut parts = std::str::from_utf8(value).ok()?.split_ascii_whitespace();
    let kibibytes = parts.next()?.parse::<u64>().ok()?;
    if parts.next()? != "kB" || parts.next().is_some() {
        return None;
    }
    kibibytes.checked_mul(1024)
}

/// The link to the executable is read only when it can add something, because it
/// costs a system call for each process.
fn process_name(proc_root: &Path, process: &sysinfo::Process) -> Option<String> {
    let name = process.name();
    let path = may_be_cut(name)
        .then(|| std::fs::read_link(proc_root.join(format!("{}/exe", process.pid()))).ok())
        .flatten();
    executable_name(name, path.as_deref())
}

fn process_command(process: &sysinfo::Process) -> String {
    if !process.cmd().is_empty() {
        let joined = process
            .cmd()
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        return sanitize_command_line(&joined);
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

fn parse_optional_u32(value: &str) -> Option<u32> {
    (value != "-").then(|| value.parse().ok()).flatten()
}

fn parse_optional_u64(value: &str) -> Option<u64> {
    (value != "-").then(|| value.parse().ok()).flatten()
}

fn parse_optional_string(value: &str) -> Option<String> {
    (value != "-" && !value.is_empty()).then(|| value.to_string())
}

fn cpu_pressure_text() -> String {
    CpuPressure::current()
        .map(|pressure| pressure_snapshot_text(Some(pressure.some), None))
        .unwrap_or_default()
}

fn memory_pressure_text() -> String {
    MemoryPressure::current()
        .map(|pressure| pressure_snapshot_text(Some(pressure.some), Some(pressure.full)))
        .unwrap_or_default()
}

fn io_pressure_text() -> String {
    IoPressure::current()
        .map(|pressure| pressure_snapshot_text(Some(pressure.some), Some(pressure.full)))
        .unwrap_or_default()
}

fn pressure_snapshot_text(
    some: Option<procfs::PressureRecord>,
    full: Option<procfs::PressureRecord>,
) -> String {
    let mut lines = Vec::new();
    if let Some(record) = some {
        lines.push(pressure_record_text("some", record));
    }
    if let Some(record) = full {
        lines.push(pressure_record_text("full", record));
    }
    lines.join("\n")
}

fn pressure_record_text(label: &str, record: procfs::PressureRecord) -> String {
    format!(
        "{label} avg10={} avg60={} avg300={} total={}",
        record.avg10, record.avg60, record.avg300, record.total,
    )
}

fn os_str_to_string(value: &OsStr) -> String {
    decode_proc_mount_escape(&value.to_string_lossy())
}

fn path_to_string(value: &Path) -> String {
    decode_proc_mount_escape(&value.to_string_lossy())
}

pub fn decode_proc_mount_escape(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = String::with_capacity(value.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 3 < bytes.len() {
            let octal = &bytes[index + 1..index + 4];
            if octal.iter().all(|byte| (b'0'..=b'7').contains(byte)) {
                let value = ((octal[0] - b'0') << 6) | ((octal[1] - b'0') << 3) | (octal[2] - b'0');
                decoded.push(value as char);
                index += 4;
                continue;
            }
        }

        let Some(character) = value[index..].chars().next() else {
            break;
        };
        decoded.push(character);
        index += character.len_utf8();
    }

    decoded
}

fn parse_u64(value: &str, context: &'static str) -> CollectorResult<u64> {
    value
        .parse::<u64>()
        .map_err(|error| CollectorError::parse(context, error.to_string()))
}

fn parse_f64(value: &str, context: &'static str) -> CollectorResult<f64> {
    value
        .parse::<f64>()
        .map_err(|error| CollectorError::parse(context, error.to_string()))
}

fn parse_percent_text(value: &str, context: &'static str) -> CollectorResult<f64> {
    parse_f64(value.trim_end_matches('%'), context)
}

fn percent(used: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        round_percent((used as f64 / total as f64) * 100.0)
    }
}

fn round_percent(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    (value.clamp(0.0, 100.0) * 10.0).round() / 10.0
}

fn round_rate(value: f64) -> f64 {
    if !value.is_finite() || value < 0.0 {
        return 0.0;
    }
    (value * 10.0).round() / 10.0
}

fn is_whole_block_device(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if ["ram", "loop", "zram", "fd", "sr"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
    {
        return false;
    }
    // Skip partitions like sda1, vda2, xvda1 so sectors aren't double-counted.
    for prefix in ["sd", "vd", "xvd", "hd"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_alphabetic());
        }
    }
    // Skip NVMe / MMC partitions like nvme0n1p1, mmcblk0p1.
    if (name.starts_with("nvme") || name.starts_with("mmcblk"))
        && let Some((head, tail)) = name.rsplit_once('p')
        && head.ends_with(|ch: char| ch.is_ascii_digit())
        && !tail.is_empty()
        && tail.chars().all(|ch| ch.is_ascii_digit())
    {
        return false;
    }
    true
}

/// Parse `/proc/diskstats` into aggregate whole-disk read/write counters.
/// Per Linux `Documentation/admin-guide/iostats.rst`, sectors are always 512 bytes.
pub fn parse_proc_diskstats(text: &str) -> DiskIoCounters {
    let mut totals = DiskIoCounters::default();
    for line in text.lines() {
        let parts = line.split_whitespace().collect::<Vec<_>>();
        if parts.len() < 10 {
            continue;
        }
        let device = parts[2];
        if !is_whole_block_device(device) {
            continue;
        }
        let Ok(reads_completed) = parts[3].parse::<u64>() else {
            continue;
        };
        let Ok(sectors_read) = parts[5].parse::<u64>() else {
            continue;
        };
        let Ok(writes_completed) = parts[7].parse::<u64>() else {
            continue;
        };
        let Ok(sectors_written) = parts[9].parse::<u64>() else {
            continue;
        };
        totals.reads_completed = totals.reads_completed.saturating_add(reads_completed);
        totals.bytes_read = totals
            .bytes_read
            .saturating_add(sectors_read.saturating_mul(512));
        totals.writes_completed = totals.writes_completed.saturating_add(writes_completed);
        totals.bytes_written = totals
            .bytes_written
            .saturating_add(sectors_written.saturating_mul(512));
    }
    totals
}

pub fn calculate_disk_io_rate(
    previous: DiskIoCounters,
    current: DiskIoCounters,
    elapsed: Duration,
) -> DiskIoSnapshot {
    let secs = elapsed.as_secs_f64();
    if !secs.is_finite() || secs <= 0.0 {
        return DiskIoSnapshot::default();
    }
    DiskIoSnapshot {
        read_bytes_per_sec: round_rate(
            current.bytes_read.saturating_sub(previous.bytes_read) as f64 / secs,
        ),
        write_bytes_per_sec: round_rate(
            current.bytes_written.saturating_sub(previous.bytes_written) as f64 / secs,
        ),
        read_iops: round_rate(
            current
                .reads_completed
                .saturating_sub(previous.reads_completed) as f64
                / secs,
        ),
        write_iops: round_rate(
            current
                .writes_completed
                .saturating_sub(previous.writes_completed) as f64
                / secs,
        ),
    }
}

/// Parse `/proc/net/dev` into aggregate non-loopback network counters.
pub fn parse_proc_net_dev(text: &str) -> NetworkIoCounters {
    let mut totals = NetworkIoCounters::default();
    for line in text.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let parts = rest.split_whitespace().collect::<Vec<_>>();
        if parts.len() < 10 {
            continue;
        }
        let Ok(rx_bytes) = parts[0].parse::<u64>() else {
            continue;
        };
        let Ok(rx_packets) = parts[1].parse::<u64>() else {
            continue;
        };
        let Ok(tx_bytes) = parts[8].parse::<u64>() else {
            continue;
        };
        let Ok(tx_packets) = parts[9].parse::<u64>() else {
            continue;
        };
        totals.rx_bytes = totals.rx_bytes.saturating_add(rx_bytes);
        totals.rx_packets = totals.rx_packets.saturating_add(rx_packets);
        totals.tx_bytes = totals.tx_bytes.saturating_add(tx_bytes);
        totals.tx_packets = totals.tx_packets.saturating_add(tx_packets);
    }
    totals
}

pub fn calculate_network_io_rate(
    previous: NetworkIoCounters,
    current: NetworkIoCounters,
    elapsed: Duration,
) -> NetworkIoSnapshot {
    let secs = elapsed.as_secs_f64();
    if !secs.is_finite() || secs <= 0.0 {
        return NetworkIoSnapshot::default();
    }
    NetworkIoSnapshot {
        rx_bytes_per_sec: round_rate(
            current.rx_bytes.saturating_sub(previous.rx_bytes) as f64 / secs,
        ),
        tx_bytes_per_sec: round_rate(
            current.tx_bytes.saturating_sub(previous.tx_bytes) as f64 / secs,
        ),
        rx_packets_per_sec: round_rate(
            current.rx_packets.saturating_sub(previous.rx_packets) as f64 / secs,
        ),
        tx_packets_per_sec: round_rate(
            current.tx_packets.saturating_sub(previous.tx_packets) as f64 / secs,
        ),
    }
}

fn read_disk_io_counters() -> Option<DiskIoCounters> {
    std::fs::read_to_string("/proc/diskstats")
        .ok()
        .map(|text| parse_proc_diskstats(&text))
}

fn read_network_io_counters() -> Option<NetworkIoCounters> {
    std::fs::read_to_string("/proc/net/dev")
        .ok()
        .map(|text| parse_proc_net_dev(&text))
}

#[cfg(test)]
mod swap_budget_tests {
    use std::time::{Duration, Instant};

    use super::{
        SWAP_BUDGET_WARNING_INTERVAL, SWAP_READ_BUDGET_PER_TICK, SwapBudgetWarning, SwapScanStats,
    };

    fn scan(duration: Duration, pids_scanned: usize) -> SwapScanStats {
        SwapScanStats {
            duration,
            pids_scanned,
            pids_unknown: 0,
        }
    }

    fn over_budget() -> SwapScanStats {
        scan(Duration::from_micros(41_300), 2_314)
    }

    #[test]
    fn an_overrun_warns_once_with_the_duration_the_budget_and_the_process_count() {
        let mut warning = SwapBudgetWarning::default();
        assert_eq!(
            warning.check(over_budget(), Instant::now()).as_deref(),
            Some(
                "process collector warning: per-process swap read took 41.3 ms for 2314 processes, over the 30 ms per-tick budget; the read is not shortened, and this warning repeats at most once every 60 minutes"
            )
        );
    }

    #[test]
    fn a_second_overrun_inside_the_interval_is_silent_and_one_after_it_warns_again() {
        // Break caught: a warning on every over-budget tick, which on a host
        // that is always over budget is one line every 1.5 s for ever.
        let base = Instant::now();
        let mut warning = SwapBudgetWarning::default();
        assert!(warning.check(over_budget(), base).is_some());

        for elapsed in [
            Duration::ZERO,
            Duration::from_millis(1_500),
            SWAP_BUDGET_WARNING_INTERVAL - Duration::from_nanos(1),
        ] {
            assert_eq!(
                warning.check(over_budget(), base + elapsed),
                None,
                "{elapsed:?} after the first warning"
            );
        }

        // The interval runs from the last warning printed, not from the last
        // overrun seen: the silent ones above did not push it back.
        let second = base + SWAP_BUDGET_WARNING_INTERVAL;
        assert!(warning.check(over_budget(), second).is_some());
        assert_eq!(
            warning.check(over_budget(), second + Duration::from_secs(1)),
            None
        );
        assert!(
            warning
                .check(over_budget(), second + SWAP_BUDGET_WARNING_INTERVAL)
                .is_some()
        );
    }

    #[test]
    fn a_read_inside_the_budget_never_warns_and_does_not_start_the_interval() {
        let base = Instant::now();
        let mut warning = SwapBudgetWarning::default();
        for (tick, duration) in [
            Duration::ZERO,
            Duration::from_millis(12),
            SWAP_READ_BUDGET_PER_TICK,
        ]
        .into_iter()
        .enumerate()
        {
            let now = base + SWAP_BUDGET_WARNING_INTERVAL * u32::try_from(tick).expect("tick");
            assert_eq!(warning.check(scan(duration, 5_000), now), None);
        }
        // Nothing above counted as a warning, so the first overrun is not
        // held back by it.
        assert!(warning.check(over_budget(), base).is_some());
        // And a quiet tick after a warning does not re-arm it early.
        assert_eq!(
            warning.check(scan(Duration::from_millis(12), 800), base),
            None
        );
        assert_eq!(
            warning.check(over_budget(), base + Duration::from_secs(1)),
            None
        );
    }

    #[test]
    fn one_nanosecond_over_the_budget_is_an_overrun() {
        let mut warning = SwapBudgetWarning::default();
        let barely = scan(SWAP_READ_BUDGET_PER_TICK + Duration::from_nanos(1), 1);
        assert!(warning.check(barely, Instant::now()).is_some());
    }

    #[test]
    fn a_clock_that_steps_backwards_stays_quiet_instead_of_warning_again() {
        let base = Instant::now() + SWAP_BUDGET_WARNING_INTERVAL;
        let mut warning = SwapBudgetWarning::default();
        assert!(warning.check(over_budget(), base).is_some());
        assert_eq!(
            warning.check(over_budget(), base - Duration::from_secs(5)),
            None
        );
    }
}

#[cfg(test)]
mod gpu_tests {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use serde_json::json;

    use super::LinuxCollector;
    use crate::{
        Collector, CollectorConfig,
        gpu::{GpuAdapter, GpuBackend, GpuSample, GpuScanStats, GpuVendor, attach_gpu},
    };

    #[derive(Default)]
    struct Counts {
        detect: usize,
        sample: usize,
    }

    struct FakeBackend {
        counts: Arc<Mutex<Counts>>,
        busy: HashMap<u32, f64>,
    }

    impl GpuBackend for FakeBackend {
        fn detect(&mut self) -> Vec<GpuAdapter> {
            self.counts.lock().expect("counts mutex").detect += 1;
            vec![GpuAdapter {
                id: "pci-0000:02:00.0".to_string(),
                vendor: GpuVendor::Amd,
                name: "fixture GPU".to_string(),
                driver: "amdgpu".to_string(),
            }]
        }

        fn sample(&mut self) -> Vec<GpuSample> {
            self.counts.lock().expect("counts mutex").sample += 1;
            vec![GpuSample {
                adapter_id: "pci-0000:02:00.0".to_string(),
                busy_percent: Some(25.0),
                memory_used_bytes: None,
                memory_total_bytes: None,
                temperature_c: None,
            }]
        }

        fn process_busy(&mut self) -> HashMap<u32, f64> {
            self.busy.clone()
        }

        fn last_scan(&self) -> Option<GpuScanStats> {
            None
        }
    }

    #[test]
    fn gpu_is_redetected_on_the_slow_tick_and_sampled_every_tick() {
        let counts = Arc::new(Mutex::new(Counts::default()));
        let backend = FakeBackend {
            counts: Arc::clone(&counts),
            busy: HashMap::new(),
        };
        let base = Instant::now();
        let offset = Arc::new(Mutex::new(Duration::ZERO));
        let clock_offset = Arc::clone(&offset);
        let clocked =
            LinuxCollector::with_clock(move || base + *clock_offset.lock().expect("clock mutex"));
        let mut collector = LinuxCollector::with_gpu_backend(Box::new(backend));
        collector.clock = clocked.clock;
        collector.configure(CollectorConfig {
            filesystems_interval: Duration::from_secs(60),
            ..CollectorConfig::default()
        });

        collector.collect().expect("first GPU collection");
        assert_eq!(counts.lock().expect("counts mutex").detect, 1);
        assert_eq!(counts.lock().expect("counts mutex").sample, 1);

        *offset.lock().expect("clock mutex") = Duration::from_secs(30);
        collector.collect().expect("fast GPU collection");
        assert_eq!(counts.lock().expect("counts mutex").detect, 1);
        assert_eq!(counts.lock().expect("counts mutex").sample, 2);

        *offset.lock().expect("clock mutex") = Duration::from_secs(61);
        collector.collect().expect("slow GPU collection");
        assert_eq!(counts.lock().expect("counts mutex").detect, 2);
        assert_eq!(counts.lock().expect("counts mutex").sample, 3);
    }

    #[test]
    fn gpu_is_discovered_after_a_cold_empty_start_on_a_later_slow_tick() {
        // Break caught: storing `None` after startup made later hotplug invisible forever.
        let counts = Arc::new(Mutex::new(Counts::default()));
        let detector_calls = Arc::new(Mutex::new(0_usize));
        let detector_count = Arc::clone(&detector_calls);
        let backend_counts = Arc::clone(&counts);
        let base = Instant::now();
        let offset = Arc::new(Mutex::new(Duration::ZERO));
        let clock_offset = Arc::clone(&offset);
        let mut collector =
            LinuxCollector::with_clock(move || base + *clock_offset.lock().expect("clock mutex"));
        collector.gpu_detector = Some(Box::new(move || {
            *detector_count.lock().expect("detector mutex") += 1;
            Some(Box::new(FakeBackend {
                counts: Arc::clone(&backend_counts),
                busy: HashMap::new(),
            }))
        }));

        let first = collector.collect().expect("cold collection");
        assert!(first.gpus.is_empty());
        assert_eq!(*detector_calls.lock().expect("detector mutex"), 0);

        *offset.lock().expect("clock mutex") = Duration::from_secs(61);
        let second = collector.collect().expect("hotplug collection");
        assert_eq!(*detector_calls.lock().expect("detector mutex"), 1);
        assert_eq!(counts.lock().expect("counts mutex").detect, 1);
        assert_eq!(counts.lock().expect("counts mutex").sample, 1);
        assert_eq!(second.gpus.len(), 1);
    }

    #[test]
    fn attach_gpu_maps_busy_by_pid_and_fills_absent_samples_with_none() {
        let mut snapshot = serde_json::from_value(json!({
            "timestamp": "2026-08-29T12:00:00Z",
            "identity": {
                "hostname": "fixture", "platform": "linux", "arch": "x86_64",
                "distro": "Fixture Linux", "kernel": "6.8.0",
                "runtime": { "kind": "Linux", "confidence": "high", "reason": "fixture" },
                "uptimeSeconds": 60
            },
            "cpu": { "usagePercent": 1.0, "cores": 2 },
            "memory": { "totalBytes": 100, "availableBytes": 50, "usedBytes": 50, "usedPercent": 50.0 },
            "swap": { "totalBytes": 0, "freeBytes": 0, "usedBytes": 0, "usedPercent": 0.0 },
            "load": { "one": 0.0, "five": 0.0, "fifteen": 0.0 },
            "pressure": { "cpu": {}, "memory": {}, "io": {} },
            "filesystems": [],
            "processes": [
                { "pid": 1, "command": "one", "cpuPercent": 0.0, "memoryPercent": 0.0, "rssBytes": 1 },
                { "pid": 2, "command": "two", "cpuPercent": 0.0, "memoryPercent": 0.0, "rssBytes": 1 }
            ]
        }))
        .expect("synthetic snapshot");
        let adapters = vec![
            GpuAdapter {
                id: "pci-0000:02:00.0".to_string(),
                vendor: GpuVendor::Amd,
                name: "first".to_string(),
                driver: "amdgpu".to_string(),
            },
            GpuAdapter {
                id: "pci-0000:06:00.0".to_string(),
                vendor: GpuVendor::Other(0x1a03),
                name: "second".to_string(),
                driver: "unknown".to_string(),
            },
        ];
        let samples = vec![GpuSample {
            adapter_id: adapters[0].id.clone(),
            busy_percent: Some(37.0),
            memory_used_bytes: Some(6_000_640),
            memory_total_bytes: Some(2_147_483_648),
            temperature_c: Some(44.0),
        }];
        attach_gpu(
            &mut snapshot,
            &adapters,
            &samples,
            &HashMap::from([(2, 12.5)]),
        );

        assert_eq!(snapshot.processes[0].gpu_percent, None);
        assert_eq!(snapshot.processes[1].gpu_percent, Some(12.5));
        assert_eq!(snapshot.gpus.len(), 2);
        assert_eq!(snapshot.gpus[0].busy_percent, Some(37.0));
        assert_eq!(snapshot.gpus[1].vendor, "0x1a03");
        assert_eq!(snapshot.gpus[1].busy_percent, None);
        assert_eq!(snapshot.gpus[1].memory_used_bytes, None);
        assert_eq!(snapshot.gpus[1].memory_total_bytes, None);
        assert_eq!(snapshot.gpus[1].temperature_c, None);
    }
}

#[cfg(test)]
mod thermal_tests {
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
        time::Instant,
    };

    use super::LinuxCollector;
    use crate::{Collector, CollectorConfig};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let serial = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("hexe-linux-thermal-{name}-{serial}"));
            fs::create_dir_all(&root).expect("create Linux thermal fixture root");
            Self { root }
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.root.join(relative);
            fs::create_dir_all(path.parent().expect("fixture file parent"))
                .expect("create fixture directory");
            fs::write(path, contents).expect("write fixture file");
        }

        fn root(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700));
            fs::remove_dir_all(&self.root).expect("remove Linux thermal fixture root");
        }
    }

    fn sheep_fixture() -> Fixture {
        let fixture = Fixture::new("sheep");
        fixture.write("hwmon0/name", "nvme\n");
        fixture.write("hwmon0/temp1_input", "52850\n");
        fixture.write("hwmon0/temp1_label", "Composite\n");
        fixture.write("hwmon1/name", "coretemp\n");
        for (number, label, input) in [
            (1, "Package id 0", "54000\n"),
            (2, "Core 0", "54000\n"),
            (3, "Core 1", "53000\n"),
            (4, "Core 2", "53000\n"),
            (5, "Core 3", "53000\n"),
        ] {
            fixture.write(&format!("hwmon1/temp{number}_input"), input);
            fixture.write(&format!("hwmon1/temp{number}_label"), label);
            fixture.write(&format!("hwmon1/temp{number}_max"), "105000\n");
            fixture.write(&format!("hwmon1/temp{number}_crit"), "105000\n");
        }
        fixture
    }

    #[test]
    fn disabled_never_touches_the_hwmon_tree() {
        let fixture = Fixture::new("disabled");
        let blocked = fixture.root().join("blocked");
        fs::create_dir_all(&blocked).expect("create blocked fixture path");
        let permission_variant =
            fs::set_permissions(fixture.root(), fs::Permissions::from_mode(0o000)).is_ok();

        let mut collector = LinuxCollector::with_clock(Instant::now);
        collector.thermal_root = if permission_variant {
            blocked
        } else {
            fixture.root().join("does-not-exist")
        };
        collector.configure(CollectorConfig {
            thermal_enabled: false,
            ..CollectorConfig::default()
        });

        let first = collector.collect().expect("first disabled collection");
        let second = collector.collect().expect("second disabled collection");
        assert!(first.sensors.is_empty());
        assert!(second.sensors.is_empty());
        assert_eq!(collector.thermal_scan_calls, 0);
        eprintln!(
            "disabled hwmon test variant: {}",
            if permission_variant {
                "permission-blocked tree"
            } else {
                "non-existent fallback path"
            }
        );
    }

    #[test]
    fn drive_reads_follow_detail_interval_and_clear_on_disable() {
        let tree = Fixture::new("slow-drive");
        tree.write("hwmon0/name", "nvme");
        tree.write("hwmon0/temp1_input", "47000");
        tree.write("0000:04:00.0/nvme/nvme1/model", "Example");
        std::os::unix::fs::symlink(
            tree.root().join("0000:04:00.0/nvme/nvme1"),
            tree.root().join("hwmon0/device"),
        )
        .unwrap();
        let mut collector = LinuxCollector::with_clock(Instant::now);
        collector.thermal_root = tree.root().to_path_buf();
        let mut config = CollectorConfig {
            drive_nvme: true,
            ..Default::default()
        };
        collector.configure(config.clone());
        assert_eq!(collector.collect().unwrap().sensors[0].value, 47.);
        tree.write("hwmon0/temp1_input", "52000");
        assert!(collector.collect().unwrap().sensors.is_empty());
        collector.last_drive_scan = Some(Instant::now() - config.filesystems_interval);
        assert_eq!(collector.collect().unwrap().sensors[0].value, 52.);
        config.drive_nvme = false;
        collector.configure(config);
        assert!(collector.collect().unwrap().sensors.is_empty());
        assert!(collector.last_drive_scan.is_none());
    }

    #[test]
    fn enabled_reads_the_fixture_tree() {
        let fixture = sheep_fixture();
        let mut collector = LinuxCollector::with_clock(Instant::now);
        collector.thermal_root = fixture.root().to_path_buf();
        collector.configure(CollectorConfig {
            thermal_enabled: true,
            ..CollectorConfig::default()
        });

        let snapshot = collector.collect().expect("enabled thermal collection");
        assert_eq!(snapshot.sensors.len(), 5);
    }
}

#[cfg(test)]
mod hardening_1c_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn parse_proc_stat_does_not_double_count_guest_or_guest_nice() {
        // B6: user already includes guest and nice already includes guest_nice.
        // Here 50 ticks of active user/guest work + 50 ticks of idle => 50.0% CPU,
        // NOT 100/(150) = 66.7%.
        let prev = parse_proc_stat("cpu  100 10 0 890 0 0 0 0 40 5").expect("prev");
        let curr = parse_proc_stat("cpu  150 10 0 940 0 0 0 0 90 5").expect("curr");
        assert_eq!(prev.guest, 40);
        assert_eq!(prev.guest_nice, 5);
        assert_eq!(prev.total, 1_000);
        assert_eq!(curr.total, 1_100);
        assert_eq!(calculate_cpu_usage(&prev, &curr), 50.0);
    }

    #[test]
    fn df_and_inode_parsers_preserve_spaces_in_filesystem_and_mount() {
        // B7 / A-HIGH1: both tab-framed output from collect_slow_sources_from
        // and whitespace-separated `df -P -T` output preserve spaces in mount paths.
        let disks = vec![DiskEntry {
            name: "C:\\Program Files".to_string(),
            fs_type: "9p".to_string(),
            mount: PathBuf::from("/mnt/My Drive"),
            total_bytes: 1_000,
            available_bytes: 400,
            read_only: true,
        }];
        let blocks = df_blocks_text(&disks);
        let parsed = parse_df_blocks(&blocks).expect("tab-framed df parses");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].filesystem, "C:\\Program Files");
        assert_eq!(parsed[0].fs_type, "9p");
        assert_eq!(parsed[0].mount, "/mnt/My Drive");
        assert_eq!(parsed[0].used_bytes, 600);
        assert!(parsed[0].read_only);

        let legacy_tab_df = "Filesystem\tType\t1-blocks\tUsed\tAvailable\tUse%\tMounted on\n\
/dev/example\text4\t1000\t600\t400\t60%\t/mnt/My Drive\n";
        let legacy_parsed = parse_df_blocks(legacy_tab_df).expect("legacy tab-framed df parses");
        assert_eq!(legacy_parsed[0].mount, "/mnt/My Drive");
        assert!(!legacy_parsed[0].read_only);

        let whitespace_df = "Filesystem Type 1-blocks Used Available Use% Mounted on\n\
C:\\My Disk 9p 1000 600 400 60% /mnt/My Drive\n";
        let whitespace_parsed = parse_df_blocks(whitespace_df).expect("whitespace df parses");
        assert_eq!(whitespace_parsed.len(), 1);
        assert_eq!(whitespace_parsed[0].filesystem, "C:\\My Disk");
        assert_eq!(whitespace_parsed[0].mount, "/mnt/My Drive");
        assert_eq!(whitespace_parsed[0].used_percent, 60.0);
        assert!(!whitespace_parsed[0].read_only);
    }

    #[test]
    fn sanitize_command_line_prevents_newline_splitting_in_ps_text() {
        // B9: multi-line cmdlines must stay on one tab-delimited row so the
        // following process line is never dropped or corrupted.
        let cmd = sanitize_command_line("python3 -c \"import os\nprint('hi')\r\n\"");
        assert!(!cmd.contains('\n'));
        assert!(!cmd.contains('\r'));
        let ps_text = format!(
            "101\t5.0\t1.0\t1024\t1\t-\t0\t1\t1\tpython3\t{cmd}\n102\t2.0\t0.5\t512\t1\t-\t0\t2\t2\tsleep\tsleep 10"
        );
        let parsed = parse_processes(&ps_text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].pid, 101);
        assert_eq!(parsed[1].pid, 102);
        assert_eq!(parsed[1].command, "sleep 10");
    }

    #[test]
    fn hung_disk_source_times_out_promptly_without_spawning_duplicate_probes() {
        // A-HIGH3: a hung statvfs/disk source must not block collect() beyond
        // the configured timeout and must not leak duplicate worker threads.
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_for_source = Arc::clone(&calls);
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let mut collector = LinuxCollector::with_clock(Instant::now)
            .with_disk_timeout(Duration::from_millis(40))
            .with_disk_source(move || {
                calls_for_source.fetch_add(1, Ordering::SeqCst);
                let _ = release_rx
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .recv_timeout(Duration::from_secs(5));
                vec![DiskEntry {
                    name: "/dev/slow".to_string(),
                    fs_type: "nfs".to_string(),
                    mount: PathBuf::from("/mnt/slow"),
                    total_bytes: 1000,
                    available_bytes: 500,
                    read_only: false,
                }]
            });

        let first = collector
            .collect()
            .expect("first collect should succeed despite hung disk probe");
        assert!(first.filesystems.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let second_started = Instant::now();
        collector.slow_refresh_pending = true;
        let _second = collector
            .collect()
            .expect("second collect should return immediately while probe is in flight");
        assert!(
            second_started.elapsed() < Duration::from_millis(500),
            "second tick should not wait for another probe while one is already in flight"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "must not spawn a duplicate disk probe thread while one is hung"
        );

        // Unblock the slow probe and wait briefly for it to send its result.
        release_tx.send(()).expect("release slow probe");
        let deadline = Instant::now() + Duration::from_secs(2);
        let recovered = loop {
            collector.slow_refresh_pending = true;
            let snapshot = collector
                .collect()
                .expect("collect should harvest finished probe");
            if !snapshot.filesystems.is_empty() || Instant::now() >= deadline {
                break snapshot;
            }
            thread::sleep(Duration::from_millis(15));
        };
        assert_eq!(recovered.filesystems.len(), 1);
        assert_eq!(recovered.filesystems[0].mount, "/mnt/slow");
    }

    #[test]
    fn swap_rejects_recycled_pid_and_reads_stat_start_after_hostile_comm() {
        let stat = b"42 (name ) \xff) S 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 1234 0";
        assert_eq!(process_start_second(stat, 1000, 100), Some(1012));
        assert_eq!(process_start_second(b"42 (short) S", 1000, 100), None);
        let (values, stats) = scan_process_swap_checked(
            Path::new(PROC_ROOT),
            [sysinfo::get_current_pid().expect("current PID").as_u32()],
            |_| false,
        );
        assert!(values.is_empty());
        assert_eq!(stats.pids_unknown, 1);
    }

    #[test]
    fn swap_cache_honors_interval_and_rejects_recycled_pids() {
        let t0 = Instant::now();
        let mut cache = ProcessSwapCache::default();
        assert!(cache.full_scan_due(t0));

        cache.entries.insert(42, (1_000, Some(4096)));
        cache.last_full_scan = Some(t0);

        assert!(!cache.full_scan_due(t0 + Duration::from_secs(5)));
        assert!(cache.full_scan_due(t0 + FULL_SWAP_SCAN_INTERVAL));
        assert_eq!(cache.cached_swap(42, 1_000), Some(Some(4096)));
        // A recycled PID with a different start_time must never inherit cached swap.
        assert_eq!(cache.cached_swap(42, 2_000), None);
    }

    #[test]
    fn intermediate_ticks_scan_fewer_pids_than_full_scan_on_live_host() {
        let base = Instant::now();
        let offset = Arc::new(Mutex::new(Duration::ZERO));
        let clock_offset = Arc::clone(&offset);
        let mut collector =
            LinuxCollector::with_clock(move || base + *clock_offset.lock().expect("clock mutex"));
        collector.configure(CollectorConfig {
            top_process_count: 5,
            ..CollectorConfig::default()
        });

        let _first = collector.collect().expect("first live collect");
        let first_scan = collector.last_swap_scan().expect("first swap scan");

        // Second tick 2s later (within FULL_SWAP_SCAN_INTERVAL) should use hot-set scan.
        *offset.lock().expect("clock mutex") = Duration::from_secs(2);
        let _second = collector.collect().expect("second live collect");
        let second_scan = collector.last_swap_scan().expect("second swap scan");

        if first_scan.pids_scanned > 80 {
            assert!(
                second_scan.pids_scanned < first_scan.pids_scanned,
                "intermediate tick should scan fewer PIDs ({}) than full scan ({})",
                second_scan.pids_scanned,
                first_scan.pids_scanned
            );
        }

        // After FULL_SWAP_SCAN_INTERVAL elapses, a full scan runs again.
        *offset.lock().expect("clock mutex") = FULL_SWAP_SCAN_INTERVAL + Duration::from_secs(2);
        let _third = collector.collect().expect("third live collect");
        let third_scan = collector.last_swap_scan().expect("third swap scan");
        assert!(third_scan.pids_scanned >= second_scan.pids_scanned);
    }

    #[test]
    fn parse_proc_diskstats_aggregates_whole_disks_and_skips_partitions_and_pseudo_devices() {
        let sample = "\
   1       0 ram0 10 0 100 0 10 0 100 0 0 0 0
   7       0 loop0 20 0 200 0 0 0 0 0 0 0 0
   8       0 sda 100 0 2000 0 50 0 1000 0 0 0 0
   8       1 sda1 100 0 2000 0 50 0 1000 0 0 0 0
 259       0 nvme0n1 40 0 800 0 20 0 400 0 0 0 0
 259       1 nvme0n1p1 40 0 800 0 20 0 400 0 0 0 0
";
        let counters = parse_proc_diskstats(sample);
        assert_eq!(counters.reads_completed, 140);
        assert_eq!(counters.bytes_read, 2800 * 512);
        assert_eq!(counters.writes_completed, 70);
        assert_eq!(counters.bytes_written, 1400 * 512);

        let next = DiskIoCounters {
            reads_completed: 240,
            bytes_read: 2800 * 512 + 2_048_000,
            writes_completed: 120,
            bytes_written: 1400 * 512 + 1_024_000,
        };
        let rate = calculate_disk_io_rate(counters, next, Duration::from_secs(2));
        assert_eq!(rate.read_bytes_per_sec, 1_024_000.0);
        assert_eq!(rate.write_bytes_per_sec, 512_000.0);
        assert_eq!(rate.read_iops, 50.0);
        assert_eq!(rate.write_iops, 25.0);
    }

    #[test]
    fn parse_proc_net_dev_skips_loopback_and_aggregates_interfaces() {
        let sample = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 999999 999 0 0 0 0 0 0 999999 999 0 0 0 0 0 0
  eth0: 10000 100 0 0 0 0 0 0 5000 50 0 0 0 0 0 0
 wlan0: 2000 20 0 0 0 0 0 0 1000 10 0 0 0 0 0 0
";
        let prev = parse_proc_net_dev(sample);
        assert_eq!(prev.rx_bytes, 12_000);
        assert_eq!(prev.rx_packets, 120);
        assert_eq!(prev.tx_bytes, 6_000);
        assert_eq!(prev.tx_packets, 60);

        let curr = NetworkIoCounters {
            rx_bytes: 22_000,
            rx_packets: 220,
            tx_bytes: 11_000,
            tx_packets: 110,
        };
        let rate = calculate_network_io_rate(prev, curr, Duration::from_secs(2));
        assert_eq!(rate.rx_bytes_per_sec, 5_000.0);
        assert_eq!(rate.tx_bytes_per_sec, 2_500.0);
        assert_eq!(rate.rx_packets_per_sec, 50.0);
        assert_eq!(rate.tx_packets_per_sec, 25.0);
    }
}
