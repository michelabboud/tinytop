//! Pure cross-platform helpers shared by the Windows and macOS `sysinfo`-based
//! collectors (`common.rs`), compiled on all platforms so Linux CI exercises
//! their normalization and rate-calculation logic directly.

use tinytop_types::{SensorKind, SensorReading};

const MIN_VALID_TEMP_C: f64 = -50.0;
const MAX_VALID_TEMP_C: f64 = 200.0;

pub(crate) fn round_one_decimal(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        return 0.0;
    }
    (value * 10.0).round() / 10.0
}

pub(crate) fn compute_rate_per_sec(delta: u64, elapsed_secs: f64) -> f64 {
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return 0.0;
    }
    round_one_decimal(delta as f64 / elapsed_secs)
}

pub(crate) fn sanitize_command_line(raw: &str) -> String {
    raw.chars()
        .map(|ch| match ch {
            '\r' | '\n' | '\0' => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Skip loopback interfaces across Linux (`lo`), macOS (`lo0`), and Windows
/// (`Loopback Pseudo-Interface 1`, `vEthernet (Loopback)`, etc.).
pub(crate) fn is_loopback_interface(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower == "lo"
        || lower == "lo0"
        || lower.starts_with("loopback")
        || lower.contains("loopback pseudo-interface")
}

fn usable_threshold_c(value: Option<f32>) -> Option<f64> {
    let value = f64::from(value?);
    if value.is_finite() && value > 0.0 && value <= MAX_VALID_TEMP_C {
        Some(round_one_decimal(value))
    } else {
        None
    }
}

fn sanitize_sensor_key(raw: &str) -> String {
    let folded: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = folded.trim_matches('_');
    if trimmed.is_empty() {
        "sensor".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

/// Normalize a `sysinfo::Component` reading into TinyTop's `SensorReading`
/// contract, dropping NaN / implausible values and bogus thresholds.
pub(crate) fn normalize_component_sensor(
    platform_chip: &str,
    id: Option<&str>,
    label: &str,
    temperature_c: Option<f32>,
    max_c: Option<f32>,
    critical_c: Option<f32>,
) -> Option<SensorReading> {
    let temp = f64::from(temperature_c?);
    if !temp.is_finite() || !(MIN_VALID_TEMP_C..=MAX_VALID_TEMP_C).contains(&temp) {
        return None;
    }
    let label = sanitize_command_line(label);
    if label.is_empty() {
        return None;
    }
    let key_source = id
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&label);
    let stable_id = format!("{platform_chip}:{}", sanitize_sensor_key(key_source));
    Some(SensorReading {
        stable_id,
        chip: platform_chip.to_string(),
        kind: SensorKind::Temp,
        label,
        value: (temp * 10.0).round() / 10.0,
        max: usable_threshold_c(max_c),
        crit: usable_threshold_c(critical_c),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_rates_and_rejects_zero_or_non_finite_elapsed() {
        assert_eq!(compute_rate_per_sec(1_500, 1.5), 1_000.0);
        assert_eq!(compute_rate_per_sec(1_500, 0.0), 0.0);
        assert_eq!(compute_rate_per_sec(1_500, -1.0), 0.0);
        assert_eq!(compute_rate_per_sec(1_500, f64::NAN), 0.0);
    }

    #[test]
    fn sanitizes_control_newlines_from_process_commands() {
        assert_eq!(
            sanitize_command_line("app.exe\r\n--flag\nvalue\0"),
            "app.exe  --flag value"
        );
    }

    #[test]
    fn identifies_loopback_interfaces_across_os_conventions() {
        for loopback in [
            "lo",
            "lo0",
            "LO0",
            "Loopback Pseudo-Interface 1",
            "loopback0",
            "  ",
        ] {
            assert!(
                is_loopback_interface(loopback),
                "expected loopback: {loopback}"
            );
        }
        for real in ["en0", "en1", "Ethernet", "Wi-Fi", "eth0", "utun0"] {
            assert!(!is_loopback_interface(real), "unexpected loopback: {real}");
        }
    }

    #[test]
    fn normalizes_component_sensor_and_drops_bogus_readings() {
        let reading = normalize_component_sensor(
            "apple_smc",
            Some("TC0P"),
            "CPU Die",
            Some(54.34),
            Some(95.0),
            Some(105.0),
        )
        .expect("valid temperature");
        assert_eq!(reading.stable_id, "apple_smc:tc0p");
        assert_eq!(reading.chip, "apple_smc");
        assert_eq!(reading.label, "CPU Die");
        assert_eq!(reading.value, 54.3);
        assert_eq!(reading.max, Some(95.0));
        assert_eq!(reading.crit, Some(105.0));

        // Bogus threshold (e.g. 0 or 500°C) is dropped cleanly while keeping the reading.
        let reading = normalize_component_sensor(
            "windows_wmi",
            None,
            "ACPI Thermal Zone",
            Some(42.0),
            Some(0.0),
            Some(999.0),
        )
        .expect("valid reading with bogus thresholds");
        assert_eq!(reading.stable_id, "windows_wmi:acpi_thermal_zone");
        assert_eq!(reading.max, None);
        assert_eq!(reading.crit, None);

        // Out-of-range or NaN readings are dropped completely.
        assert!(normalize_component_sensor("x", None, "CPU", Some(f32::NAN), None, None).is_none());
        assert!(normalize_component_sensor("x", None, "CPU", Some(250.0), None, None).is_none());
        assert!(normalize_component_sensor("x", None, "", Some(45.0), None, None).is_none());
    }
}
