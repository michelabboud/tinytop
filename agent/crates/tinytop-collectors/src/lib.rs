#[cfg(any(
    all(feature = "macos-collector", target_os = "macos"),
    all(feature = "windows-collector", target_os = "windows"),
))]
mod common;
pub mod container_mounts;
pub mod gpu;
#[cfg(all(feature = "linux-collector", target_os = "linux"))]
pub mod linux;
#[cfg(all(feature = "macos-collector", target_os = "macos"))]
pub mod macos;
pub mod process_check;
pub mod process_rank;
#[cfg_attr(
    not(any(
        all(feature = "macos-collector", target_os = "macos"),
        all(feature = "windows-collector", target_os = "windows"),
    )),
    allow(dead_code)
)]
pub(crate) mod sysinfo_helpers;
#[doc(hidden)]
#[cfg_attr(
    not(all(feature = "linux-collector", target_os = "linux")),
    allow(dead_code)
)]
pub mod thermal;
#[cfg(all(feature = "windows-collector", target_os = "windows"))]
pub mod windows;
#[cfg(all(feature = "windows-collector", target_os = "windows"))]
pub mod windows_service;

use std::{fmt, time::Duration};

use tinytop_types::SystemSnapshot;

pub type CollectorResult<T> = Result<T, CollectorError>;

/// How many processes a sample keeps when the collector is not configured.
/// Must equal the store's `DEFAULT_TOP_PROCESS_COUNT`; the two crates do not
/// depend on each other, so a `tinytop-agent` test compares them.
pub const DEFAULT_TOP_PROCESS_COUNT: usize = 12;

/// Runtime collector settings. These defaults mirror the store's
/// `topProcessCount`, `retentionLadder.detailIntervalSec` and
/// `filesystems.includeContainerMounts` defaults. The
/// daemon configures its collector before the first sample, so they govern only
/// `tinytop-agent collect --json` and direct collector tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectorConfig {
    pub top_process_count: usize,
    pub filesystems_interval: Duration,
    pub thermal_enabled: bool,
    pub thermal_extra_chips: Vec<String>,
    pub drive_nvme: bool,
    pub drive_sata: bool,
    /// Empty means no fan or PWM reads.
    pub fan_chips: Vec<String>,
    /// Keep mounts under a container-runtime root (see
    /// [`container_mounts::CONTAINER_RUNTIME_MOUNT_PREFIXES`]) in the sample.
    /// Off by default: one container host can add thousands of aliased mounts
    /// (ADR 0038).
    pub include_container_mounts: bool,
}

impl Default for CollectorConfig {
    fn default() -> Self {
        Self {
            top_process_count: DEFAULT_TOP_PROCESS_COUNT,
            filesystems_interval: Duration::from_secs(60),
            thermal_enabled: false,
            thermal_extra_chips: Vec::new(),
            drive_nvme: false,
            drive_sata: false,
            fan_chips: Vec::new(),
            include_container_mounts: false,
        }
    }
}

pub trait Collector {
    fn configure(&mut self, config: CollectorConfig);
    fn collect(&mut self) -> CollectorResult<SystemSnapshot>;
}

/// The name this computer calls itself, the same as in a snapshot.
pub fn host_name() -> Option<String> {
    sysinfo::System::host_name()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
}

#[cfg(all(feature = "linux-collector", target_os = "linux"))]
pub type NativeCollector = linux::LinuxCollector;

#[cfg(all(feature = "macos-collector", target_os = "macos"))]
pub type NativeCollector = macos::MacOsCollector;

#[cfg(all(feature = "windows-collector", target_os = "windows"))]
pub type NativeCollector = windows::WindowsCollector;

#[cfg(not(any(
    all(feature = "linux-collector", target_os = "linux"),
    all(feature = "macos-collector", target_os = "macos"),
    all(feature = "windows-collector", target_os = "windows"),
)))]
#[derive(Debug, Default)]
pub struct NativeCollector;

#[cfg(not(any(
    all(feature = "linux-collector", target_os = "linux"),
    all(feature = "macos-collector", target_os = "macos"),
    all(feature = "windows-collector", target_os = "windows"),
)))]
impl Collector for NativeCollector {
    fn configure(&mut self, _config: CollectorConfig) {}

    fn collect(&mut self) -> CollectorResult<SystemSnapshot> {
        Self::collect(self)
    }
}

#[cfg(not(any(
    all(feature = "linux-collector", target_os = "linux"),
    all(feature = "macos-collector", target_os = "macos"),
    all(feature = "windows-collector", target_os = "windows"),
)))]
impl NativeCollector {
    pub fn collect(&mut self) -> CollectorResult<SystemSnapshot> {
        Err(CollectorError::UnsupportedPlatform {
            platform: std::env::consts::OS,
        })
    }
}

#[derive(Debug)]
pub enum CollectorError {
    Io {
        context: &'static str,
        source: std::io::Error,
    },
    #[cfg(all(feature = "linux-collector", target_os = "linux"))]
    Procfs(procfs::ProcError),
    Parse {
        context: &'static str,
        message: String,
    },
    UnsupportedPlatform {
        platform: &'static str,
    },
}

impl CollectorError {
    pub fn parse(context: &'static str, message: impl Into<String>) -> Self {
        Self::Parse {
            context,
            message: message.into(),
        }
    }
}

impl fmt::Display for CollectorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { context, source } => write!(formatter, "{context}: {source}"),
            #[cfg(all(feature = "linux-collector", target_os = "linux"))]
            Self::Procfs(error) => write!(formatter, "{error}"),
            Self::Parse { context, message } => write!(formatter, "{context}: {message}"),
            Self::UnsupportedPlatform { platform } => {
                write!(formatter, "collector is not supported on {platform}")
            }
        }
    }
}

impl std::error::Error for CollectorError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            #[cfg(all(feature = "linux-collector", target_os = "linux"))]
            Self::Procfs(error) => Some(error),
            Self::Parse { .. } | Self::UnsupportedPlatform { .. } => None,
        }
    }
}

#[cfg(all(feature = "linux-collector", target_os = "linux"))]
impl From<procfs::ProcError> for CollectorError {
    fn from(error: procfs::ProcError) -> Self {
        Self::Procfs(error)
    }
}
