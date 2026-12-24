//! Limits both sides agree on. The hub refuses anything above them, and the
//! sending side stays below them, so they are part of the protocol.

/// Largest request body as sent, compressed.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Largest request body once unpacked. Stops a small gzip from filling memory.
pub const MAX_UNPACKED_BYTES: usize = 8 * 1024 * 1024;
/// Most series one machine may have.
pub const MAX_SERIES: usize = 500;
/// Most minutes in one batch.
pub const MAX_MINUTES_PER_BATCH: usize = 120;
/// Most rows in one batch: one series in one minute is one row. Keeps the time
/// short in which the hub can't save anything else.
pub const MAX_ROWS_PER_BATCH: usize = 12_000;
/// Most file systems, processes and GPUs in one report.
pub const MAX_FILESYSTEMS: usize = 128;
pub const MAX_PROCESSES: usize = 100;
pub const MAX_GPUS: usize = 32;
/// Longest text in any field, in bytes.
pub const MAX_TEXT_BYTES: usize = 256;
/// Most certificate pins a machine may report as trusted.
pub const MAX_PINS: usize = 4;

/// The fastest a machine agrees to send, whatever a hub suggests.
pub const MIN_FAST_SECONDS: u32 = 2;
pub const MAX_FAST_SECONDS: u32 = 3_600;
pub const MIN_SLOW_SECONDS: u32 = 30;
pub const MAX_SLOW_SECONDS: u32 = 86_400;

pub const DEFAULT_FAST_SECONDS: u32 = 5;
pub const DEFAULT_SLOW_SECONDS: u32 = 300;

pub const MINUTE_MS: i64 = 60_000;
/// Disk series are summarised once per this many minutes, because disks change
/// slowly and are only sent in the slow tier.
pub const DISK_SUMMARY_MINUTES: i64 = 5;
