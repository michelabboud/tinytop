//! Pure cross-platform parsers and normalizers for Windows PDH GPU counters
//! and macOS IOKit `IOAccelerator` properties (ADR 0042). Compiled on all
//! targets so Linux CI exercises them on every run.

use std::collections::HashMap;

use super::GpuVendor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdhGpuEngineKey {
    pub pid: u32,
    pub luid_key: String,
    pub engine_type: String,
}

fn round_one_decimal(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        return 0.0;
    }
    (value.clamp(0.0, 100.0) * 10.0).round() / 10.0
}

/// Format a DXGI LUID (`HighPart`, `LowPart`) into the lowercase key used both
/// in adapter IDs (`dxgi:luid_<key>`) and PDH instance matching.
pub(crate) fn format_luid_key(high_part: i32, low_part: u32) -> String {
    format!("0x{:08x}_0x{:08x}", high_part as u32, low_part)
}

/// Parse a Windows PDH `\GPU Engine(*)\Utilization Percentage` instance name:
/// `pid_<N>_luid_0x<HIGH>_0x<LOW>_phys_<P>_eng_<E>_engtype_<TYPE>`
pub(crate) fn parse_pdh_gpu_instance_name(instance: &str) -> Option<PdhGpuEngineKey> {
    let lower = instance.to_ascii_lowercase();
    let rest = lower.strip_prefix("pid_")?;
    let (pid_str, after_pid) = rest.split_once("_luid_")?;
    let pid = pid_str.parse::<u32>().ok()?;

    let (luid_part, after_luid) = after_pid.split_once("_phys_")?;
    let (high_str, low_str) = luid_part.split_once('_')?;
    let high = u32::from_str_radix(high_str.strip_prefix("0x")?, 16).ok()?;
    let low = u32::from_str_radix(low_str.strip_prefix("0x")?, 16).ok()?;
    let luid_key = format!("0x{high:08x}_0x{low:08x}");

    let engine_type = after_luid
        .split_once("_engtype_")
        .map(|(_, eng)| eng.trim().to_string())
        .filter(|eng| !eng.is_empty())
        .unwrap_or_else(|| "other".to_string());

    Some(PdhGpuEngineKey {
        pid,
        luid_key,
        engine_type,
    })
}

/// Aggregate raw `(instance_name, utilization_percent)` rows from PDH into:
/// - `per_adapter_busy`: keyed by `luid_key` (`0x..._0x...`), picking the
///   busiest engine type sum (clamped `0..=100`, matching Linux fdinfo).
/// - `per_pid_busy`: keyed by PID, picking the busiest engine type per PID
///   (clamped `0..=100`).
pub(crate) fn aggregate_pdh_gpu_samples(
    entries: &[(String, f64)],
) -> (HashMap<String, f64>, HashMap<u32, f64>) {
    let mut adapter_engines: HashMap<(String, String), f64> = HashMap::new();
    let mut pid_engines: HashMap<(u32, String), f64> = HashMap::new();

    for (instance, value) in entries {
        if !value.is_finite() || *value < 0.0 {
            continue;
        }
        let Some(parsed) = parse_pdh_gpu_instance_name(instance) else {
            continue;
        };
        *adapter_engines
            .entry((parsed.luid_key.clone(), parsed.engine_type.clone()))
            .or_insert(0.0) += *value;
        if parsed.pid > 0 {
            *pid_engines
                .entry((parsed.pid, parsed.engine_type))
                .or_insert(0.0) += *value;
        }
    }

    let mut per_adapter: HashMap<String, f64> = HashMap::new();
    for ((luid_key, _engine_type), total) in adapter_engines {
        let clamped = round_one_decimal(total);
        per_adapter
            .entry(luid_key)
            .and_modify(|current| {
                if clamped > *current {
                    *current = clamped;
                }
            })
            .or_insert(clamped);
    }

    let mut per_pid: HashMap<u32, f64> = HashMap::new();
    for ((pid, _engine_type), total) in pid_engines {
        let clamped = round_one_decimal(total);
        if clamped <= 0.0 {
            continue;
        }
        per_pid
            .entry(pid)
            .and_modify(|current| {
                if clamped > *current {
                    *current = clamped;
                }
            })
            .or_insert(clamped);
    }

    (per_adapter, per_pid)
}

/// Resolve a macOS `IOAccelerator` vendor from its PCI `vendor-id` bytes,
/// `IOClass`, or `model` string.
pub(crate) fn normalize_macos_vendor(
    io_class: &str,
    model: &str,
    pci_vendor_le: Option<&[u8]>,
) -> GpuVendor {
    if let Some(bytes) = pci_vendor_le
        && bytes.len() >= 2
    {
        let id = u16::from_le_bytes([bytes[0], bytes[1]]);
        if id != 0 {
            return GpuVendor::from_pci_vendor(id);
        }
    }
    let combined = format!("{io_class} {model}").to_ascii_lowercase();
    if combined.contains("agx") || combined.contains("apple") {
        GpuVendor::Apple
    } else if combined.contains("amd") || combined.contains("radeon") {
        GpuVendor::Amd
    } else if combined.contains("intel") {
        GpuVendor::Intel
    } else if combined.contains("nvidia") || combined.contains("geforce") {
        GpuVendor::Nvidia
    } else {
        GpuVendor::Other(0)
    }
}

/// Normalize macOS `PerformanceStatistics` fields into `(busy, used, total, temp_c)`.
pub(crate) fn normalize_macos_perf_stats(
    device_util_pct: Option<f64>,
    vram_used_bytes: Option<u64>,
    in_use_sys_mem: Option<u64>,
    vram_total_bytes: Option<u64>,
    alloc_sys_mem: Option<u64>,
    temperature_c: Option<f64>,
) -> (Option<f64>, Option<u64>, Option<u64>, Option<f64>) {
    let busy = device_util_pct
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(round_one_decimal);
    let used = vram_used_bytes.or(in_use_sys_mem);
    let total = vram_total_bytes
        .filter(|v| *v > 0)
        .or_else(|| alloc_sys_mem.filter(|v| *v > 0));
    let temp = temperature_c
        .filter(|v| v.is_finite() && (0.0..=150.0).contains(v))
        .map(|v| (v * 10.0).round() / 10.0);
    (busy, used, total, temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_pdh_gpu_instance_names() {
        let parsed = parse_pdh_gpu_instance_name(
            "pid_4820_luid_0x00000000_0x00012A4F_phys_0_eng_0_engtype_3D",
        )
        .expect("valid PDH instance");
        assert_eq!(parsed.pid, 4820);
        assert_eq!(parsed.luid_key, "0x00000000_0x00012a4f");
        assert_eq!(parsed.engine_type, "3d");

        assert!(parse_pdh_gpu_instance_name("_Total").is_none());
        assert!(parse_pdh_gpu_instance_name("pid_abc_luid_0x0_0x1_phys_0").is_none());
    }

    #[test]
    fn aggregates_pdh_samples_picking_busiest_engine_and_clamping() {
        let luid = format_luid_key(0, 0x12a4f);
        let entries = vec![
            (format!("pid_100_luid_{luid}_phys_0_eng_0_engtype_3D"), 35.4),
            (format!("pid_200_luid_{luid}_phys_0_eng_0_engtype_3D"), 24.6),
            (
                format!("pid_100_luid_{luid}_phys_0_eng_1_engtype_VideoDecode"),
                12.0,
            ),
            (format!("pid_0_luid_{luid}_phys_0_eng_2_engtype_Copy"), 5.0),
        ];

        let (per_adapter, per_pid) = aggregate_pdh_gpu_samples(&entries);
        assert_eq!(per_adapter.get(&luid), Some(&60.0));
        assert_eq!(per_pid.get(&100), Some(&35.4));
        assert_eq!(per_pid.get(&200), Some(&24.6));
        assert!(!per_pid.contains_key(&0));
    }

    #[test]
    fn normalizes_macos_vendors_and_perf_stats() {
        assert_eq!(
            normalize_macos_vendor("AGXAccelerator", "Apple M3 Pro", None),
            GpuVendor::Apple
        );
        assert_eq!(
            normalize_macos_vendor("AMDRadeonX6000", "Radeon Pro", Some(&[0x02, 0x10, 0, 0])),
            GpuVendor::Amd
        );
        assert_eq!(
            normalize_macos_vendor("IntelAccelerator", "Intel Iris", Some(&[0x86, 0x80, 0, 0])),
            GpuVendor::Intel
        );

        let (busy, used, total, temp) = normalize_macos_perf_stats(
            Some(42.36),
            None,
            Some(512 * 1024 * 1024),
            None,
            Some(2 * 1024 * 1024 * 1024),
            Some(58.4),
        );
        assert_eq!(busy, Some(42.4));
        assert_eq!(used, Some(512 * 1024 * 1024));
        assert_eq!(total, Some(2 * 1024 * 1024 * 1024));
        assert_eq!(temp, Some(58.4));

        // Out-of-range temperature and negative utilization are dropped cleanly.
        let (busy, used, total, temp) =
            normalize_macos_perf_stats(Some(-5.0), None, None, Some(0), None, Some(250.0));
        assert_eq!((busy, used, total, temp), (None, None, None, None));
    }
}
