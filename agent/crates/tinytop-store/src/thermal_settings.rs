use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::StoreError;

/// Chips excluded from the collector's `extraChips` allow-list: `amdgpu` and
/// `i915` already feed `gpus[].temperatureC` (ADR 0022/0025), while `nvme`
/// belongs to the separate drive temperature reader (ADR 0062).
pub const RESERVED_EXTRA_CHIPS: [&str; 3] = ["amdgpu", "i915", "nvme"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThermalSettings {
    pub enabled: bool,
    #[serde(default)]
    pub extra_chips: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DriveTemps {
    pub nvme: bool,
    pub sata: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fans {
    pub enabled: bool,
    pub chips: Vec<String>,
}

impl Fans {
    pub fn validate(&self) -> Result<(), StoreError> {
        if self.enabled && self.chips.is_empty() {
            return Err(StoreError::Validation(
                "fans.chips requires at least one chip when enabled".into(),
            ));
        }
        if self.chips.len() > MAX_CHIPS {
            return Err(StoreError::Validation(
                "fans.chips accepts at most 16 chip names".into(),
            ));
        }
        let mut seen = HashSet::new();
        for chip in &self.chips {
            if !valid_chip(chip) {
                return Err(StoreError::Validation(
                    "fans.chips entries must match ^[a-z0-9_]{1,32}$".into(),
                ));
            }
            if !seen.insert(chip) {
                return Err(StoreError::Validation(format!(
                    "fans.chips contains duplicate chip name {chip:?}"
                )));
            }
        }
        Ok(())
    }
}

const MAX_CHIPS: usize = 16;
const MAX_CHIP_LEN: usize = 32;

fn valid_chip(chip: &str) -> bool {
    (1..=MAX_CHIP_LEN).contains(&chip.len())
        && chip
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl ThermalSettings {
    pub fn default_for_serde() -> Self {
        Self::default()
    }

    pub fn validate(&self) -> Result<(), StoreError> {
        if self.extra_chips.len() > MAX_CHIPS {
            return Err(StoreError::Validation(
                "thermal.extraChips accepts at most 16 chip names".to_string(),
            ));
        }

        let mut seen = HashSet::with_capacity(self.extra_chips.len());
        for chip in &self.extra_chips {
            if !valid_chip(chip) {
                return Err(StoreError::Validation(
                    "thermal.extraChips entries must match ^[a-z0-9_]{1,32}$".to_string(),
                ));
            }
            if chip == "nvme" {
                return Err(StoreError::Validation(
                    "Use driveTemps.nvme instead of thermal.extraChips for nvme".into(),
                ));
            }
            if RESERVED_EXTRA_CHIPS.contains(&chip.as_str()) {
                return Err(StoreError::Validation(
                    "thermal.extraChips must not name a chip already reported elsewhere: amdgpu, i915"
                        .to_string(),
                ));
            }
            if !seen.insert(chip.as_str()) {
                return Err(StoreError::Validation(format!(
                    "thermal.extraChips contains duplicate chip name \"{chip}\""
                )));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        DashboardSettings, StoreError, settings_transfer::export_document,
        thermal_settings::ThermalSettings,
    };

    fn validation_message(settings: &ThermalSettings) -> String {
        match settings.validate().expect_err("settings should be refused") {
            StoreError::Validation(message) => message,
            other => panic!("expected validation error, got {other}"),
        }
    }

    #[test]
    fn extra_chip_names_refuse_uppercase_and_punctuation() {
        // Break caught: unvalidated names escape the sysfs chip-name grammar.
        let message = "thermal.extraChips entries must match ^[a-z0-9_]{1,32}$";
        for value in ["CoreTemp", "cpu-thermal"] {
            let settings = ThermalSettings {
                enabled: true,
                extra_chips: vec![value.to_string()],
            };
            assert_eq!(validation_message(&settings), message, "{value}");
        }
    }

    #[test]
    fn extra_chip_names_refuse_empty_strings() {
        // Break caught: an empty override can opt in the measured unnamed trashcan chip.
        let settings = ThermalSettings {
            enabled: true,
            extra_chips: vec![String::new()],
        };
        assert_eq!(
            validation_message(&settings),
            "thermal.extraChips entries must match ^[a-z0-9_]{1,32}$"
        );
    }

    #[test]
    fn extra_chip_names_refuse_more_than_sixteen_entries() {
        // Break caught: an unbounded settings document expands the discovery allow-list.
        let settings = ThermalSettings {
            enabled: true,
            extra_chips: (0..17).map(|index| format!("cpu_{index}")).collect(),
        };
        assert_eq!(
            validation_message(&settings),
            "thermal.extraChips accepts at most 16 chip names"
        );
    }

    #[test]
    fn extra_chip_names_refuse_duplicates_and_name_the_value() {
        // Break caught: duplicate overrides survive validation and obscure operator intent.
        let settings = ThermalSettings {
            enabled: true,
            extra_chips: vec!["cpu_thermal".to_string(), "cpu_thermal".to_string()],
        };
        assert_eq!(
            validation_message(&settings),
            "thermal.extraChips contains duplicate chip name \"cpu_thermal\""
        );
    }

    #[test]
    fn reserved_extra_chip_names_are_rejected() {
        // Break caught: thermal overrides duplicate temperatures reported by dedicated surfaces.
        let message =
            "thermal.extraChips must not name a chip already reported elsewhere: amdgpu, i915";
        assert_eq!(
            validation_message(&ThermalSettings {
                enabled: true,
                extra_chips: vec!["nvme".into()]
            }),
            "Use driveTemps.nvme instead of thermal.extraChips for nvme"
        );
        for value in ["amdgpu", "i915"] {
            let settings = ThermalSettings {
                enabled: true,
                extra_chips: vec![value.to_string()],
            };
            assert_eq!(validation_message(&settings), message, "{value}");
        }
    }

    #[test]
    fn independent_hardware_options_round_trip_and_survive_old_imports() {
        let previous = DashboardSettings::default();
        let mut settings = previous.clone();
        settings.drive_temps.sata = true;
        settings.fans.enabled = true;
        settings.fans.chips.push("amdgpu".into());
        let wire = serde_json::to_value(export_document(&settings, 1, "test")).unwrap();
        assert_eq!(
            wire["settings"]["driveTemps"],
            json!({"sata":true,"nvme":false})
        );
        assert_eq!(
            DashboardSettings::from_document(wire["settings"].clone(), None).unwrap(),
            settings
        );
        assert_eq!(
            DashboardSettings::changed_keys(&previous, &settings),
            ["driveTemps", "fans"]
        );
        let mut old = serde_json::to_value(&previous).unwrap();
        for key in ["fans", "driveTemps"] {
            old.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(
            DashboardSettings::from_document(old, Some(&settings)).unwrap(),
            settings
        );
        for invalid in [
            vec![],
            vec!["invalid/path"],
            vec!["chip", "chip"],
            vec!["foo"; 17],
        ] {
            settings.fans.chips = invalid.into_iter().map(String::from).collect();
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn normal_extra_chip_name_is_accepted() {
        // Break caught: the reserved-name guard rejects legitimate opt-in CPU drivers.
        let settings = ThermalSettings {
            enabled: true,
            extra_chips: vec!["cpu_thermal".to_string()],
        };
        settings
            .validate()
            .expect("normal chip name should validate");
    }

    #[test]
    fn absent_thermal_key_keeps_the_persisted_block() {
        // Break caught: importing an older document silently disables configured thermals.
        let persisted = DashboardSettings {
            thermal: ThermalSettings {
                enabled: true,
                extra_chips: vec!["cpu_thermal".to_string()],
            },
            ..DashboardSettings::default()
        };
        let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
        document.as_object_mut().unwrap().remove("thermal");

        let decoded = DashboardSettings::from_document(document, Some(&persisted))
            .expect("legacy settings should decode");

        assert_eq!(decoded.thermal, persisted.thermal);
    }

    #[test]
    fn changed_keys_names_thermal() {
        // Break caught: a thermal settings change does not wake and reconfigure the collector.
        let previous = DashboardSettings::default();
        let mut next = previous.clone();
        next.thermal.enabled = true;

        assert_eq!(
            DashboardSettings::changed_keys(&previous, &next),
            ["thermal"]
        );
    }

    #[test]
    fn export_document_round_trips_the_full_thermal_block() {
        // Break caught: config export/import drops the opt-in flag or chip overrides.
        let settings = DashboardSettings {
            thermal: ThermalSettings {
                enabled: true,
                extra_chips: vec!["cpu_thermal".to_string()],
            },
            ..DashboardSettings::default()
        };
        let document = export_document(&settings, 1_000, "test");
        let value = serde_json::to_value(&document).expect("export should serialize");
        assert_eq!(
            value["settings"]["thermal"],
            json!({"enabled": true, "extraChips": ["cpu_thermal"]})
        );

        let decoded = DashboardSettings::from_document(value["settings"].clone(), None)
            .expect("exported settings should decode");
        assert_eq!(decoded.thermal, settings.thermal);
    }

    #[test]
    fn default_settings_have_thermal_disabled() {
        // Break caught: thermals silently become enabled on upgrade or fresh install.
        let settings = DashboardSettings::default();
        assert!(!settings.thermal.enabled);
        assert!(settings.thermal.extra_chips.is_empty());
    }
}
