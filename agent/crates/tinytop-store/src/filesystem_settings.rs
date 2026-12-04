use serde::{Deserialize, Serialize};

use crate::StoreError;

/// Default minimum byte delta in `used_bytes` before writing a new
/// `fs_volume_samples` row (1 GiB, ADR 0039).
pub const DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES: i64 = 1_073_741_824;
pub const MIN_FS_SAMPLE_CHANGE_THRESHOLD_BYTES: i64 = 0;
/// Upper bound on the change threshold (100 GiB).
pub const MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES: i64 = 100 * 1_073_741_824;

/// Default maximum interval between stored `fs_volume_samples` rows for a
/// steady volume (15 minutes, ADR 0039).
pub const DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES: i64 = 15;
pub const MIN_FS_SAMPLE_HEARTBEAT_MINUTES: i64 = 1;
pub const MAX_FS_SAMPLE_HEARTBEAT_MINUTES: i64 = 1_440;

fn default_sample_change_threshold_bytes() -> i64 {
    DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES
}

fn default_sample_heartbeat_minutes() -> i64 {
    DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES
}

/// Filesystem collection and history storage settings.
///
/// Container-runtime mounts are excluded by default because a single container
/// host can expose thousands of aliased bind mounts of one disk (ADR 0038).
/// Volume sample writes are gated by `sample_change_threshold_bytes` and
/// `sample_heartbeat_minutes` (ADR 0039).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesystemSettings {
    #[serde(default)]
    pub include_container_mounts: bool,
    #[serde(default = "default_sample_change_threshold_bytes")]
    pub sample_change_threshold_bytes: i64,
    #[serde(default = "default_sample_heartbeat_minutes")]
    pub sample_heartbeat_minutes: i64,
}

impl Default for FilesystemSettings {
    fn default() -> Self {
        Self {
            include_container_mounts: false,
            sample_change_threshold_bytes: DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES,
            sample_heartbeat_minutes: DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES,
        }
    }
}

impl FilesystemSettings {
    pub fn default_for_serde() -> Self {
        Self::default()
    }

    pub fn validate(&self) -> Result<(), StoreError> {
        if !(MIN_FS_SAMPLE_CHANGE_THRESHOLD_BYTES..=MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES)
            .contains(&self.sample_change_threshold_bytes)
        {
            return Err(StoreError::Validation(format!(
                "filesystems.sampleChangeThresholdBytes must be between {MIN_FS_SAMPLE_CHANGE_THRESHOLD_BYTES} and {MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES}; observed {}",
                self.sample_change_threshold_bytes
            )));
        }
        if !(MIN_FS_SAMPLE_HEARTBEAT_MINUTES..=MAX_FS_SAMPLE_HEARTBEAT_MINUTES)
            .contains(&self.sample_heartbeat_minutes)
        {
            return Err(StoreError::Validation(format!(
                "filesystems.sampleHeartbeatMinutes must be between {MIN_FS_SAMPLE_HEARTBEAT_MINUTES} and {MAX_FS_SAMPLE_HEARTBEAT_MINUTES}; observed {}",
                self.sample_heartbeat_minutes
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        DashboardSettings, StoreError,
        filesystem_settings::{
            DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES, DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES,
            FilesystemSettings, MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES,
            MAX_FS_SAMPLE_HEARTBEAT_MINUTES,
        },
        settings_transfer::export_document,
    };

    #[test]
    fn default_settings_exclude_container_mounts_and_set_v7_sampling_defaults() {
        // Break caught: defaults drift from ADR 0038 (off) or ADR 0039 (1 GiB / 15 min).
        let settings = DashboardSettings::default();
        assert!(!settings.filesystems.include_container_mounts);
        assert_eq!(
            settings.filesystems.sample_change_threshold_bytes,
            DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES
        );
        assert_eq!(
            settings.filesystems.sample_heartbeat_minutes,
            DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES
        );
    }

    #[test]
    fn non_boolean_include_container_mounts_is_rejected() {
        // Break caught: string/numeric/null values silently coerce or fall back to false.
        for bad in [
            json!("true"),
            json!("yes"),
            json!(1),
            json!(null),
            json!([]),
        ] {
            let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
            document["filesystems"] = json!({ "includeContainerMounts": bad });
            let err = DashboardSettings::from_document(document, None)
                .expect_err("non-boolean includeContainerMounts must be refused");
            assert!(
                matches!(err, StoreError::Validation(_)),
                "expected Validation error for {bad}, got {err}"
            );
        }
    }

    #[test]
    fn out_of_range_or_wrong_type_threshold_and_heartbeat_are_rejected() {
        // Break caught: negative/oversize threshold or zero/oversize heartbeat accepted.
        for bad_threshold in [
            json!(-1),
            json!(MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES + 1),
            json!("1024"),
            json!(null),
        ] {
            let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
            document["filesystems"]["sampleChangeThresholdBytes"] = bad_threshold.clone();
            let result = DashboardSettings::from_document(document, None)
                .and_then(|settings| settings.validate());
            assert!(
                matches!(result, Err(StoreError::Validation(_))),
                "expected Validation error for threshold {bad_threshold}, got {result:?}"
            );
        }

        for bad_heartbeat in [
            json!(0),
            json!(-5),
            json!(MAX_FS_SAMPLE_HEARTBEAT_MINUTES + 1),
            json!("15"),
            json!(null),
        ] {
            let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
            document["filesystems"]["sampleHeartbeatMinutes"] = bad_heartbeat.clone();
            let result = DashboardSettings::from_document(document, None)
                .and_then(|settings| settings.validate());
            assert!(
                matches!(result, Err(StoreError::Validation(_))),
                "expected Validation error for heartbeat {bad_heartbeat}, got {result:?}"
            );
        }
    }

    #[test]
    fn non_object_filesystems_block_is_rejected() {
        // Break caught: malformed filesystems block decodes into a silent default.
        for bad in [json!(true), json!("off"), json!(null), json!([])] {
            let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
            document["filesystems"] = bad.clone();
            let err = DashboardSettings::from_document(document, None)
                .expect_err("non-object filesystems block must be refused");
            assert!(
                matches!(err, StoreError::Validation(_)),
                "expected Validation error for {bad}, got {err}"
            );
        }
    }

    #[test]
    fn absent_filesystems_key_or_partial_v16_block_keeps_persisted_values() {
        // Break caught: importing an older document silently resets an operator's settings.
        let persisted = DashboardSettings {
            filesystems: FilesystemSettings {
                include_container_mounts: true,
                sample_change_threshold_bytes: 512 * 1_048_576,
                sample_heartbeat_minutes: 30,
            },
            ..DashboardSettings::default()
        };
        let mut without_block = serde_json::to_value(DashboardSettings::default()).unwrap();
        without_block.as_object_mut().unwrap().remove("filesystems");

        let decoded = DashboardSettings::from_document(without_block, Some(&persisted))
            .expect("legacy settings without filesystems should decode");
        assert_eq!(decoded.filesystems, persisted.filesystems);

        let mut partial_v16 = serde_json::to_value(DashboardSettings::default()).unwrap();
        partial_v16["filesystems"] = json!({ "includeContainerMounts": false });
        let decoded_partial = DashboardSettings::from_document(partial_v16, Some(&persisted))
            .expect("v0.16 partial filesystems block should decode");
        assert!(!decoded_partial.filesystems.include_container_mounts);
        assert_eq!(
            decoded_partial.filesystems.sample_change_threshold_bytes,
            512 * 1_048_576
        );
        assert_eq!(decoded_partial.filesystems.sample_heartbeat_minutes, 30);
    }

    #[test]
    fn changed_keys_names_filesystems() {
        // Break caught: a filesystems settings change does not appear in audit markers/diffs.
        let previous = DashboardSettings::default();
        let mut next = previous.clone();
        next.filesystems.sample_heartbeat_minutes = 30;

        assert_eq!(
            DashboardSettings::changed_keys(&previous, &next),
            ["filesystems"]
        );
    }

    #[test]
    fn export_document_round_trips_the_filesystems_block() {
        // Break caught: config export/import drops filesystems threshold/heartbeat fields.
        let settings = DashboardSettings {
            filesystems: FilesystemSettings {
                include_container_mounts: true,
                sample_change_threshold_bytes: 256 * 1_048_576,
                sample_heartbeat_minutes: 10,
            },
            ..DashboardSettings::default()
        };
        let document = export_document(&settings, 1_000, "test");
        let value = serde_json::to_value(&document).expect("export should serialize");
        assert_eq!(
            value["settings"]["filesystems"],
            json!({
                "includeContainerMounts": true,
                "sampleChangeThresholdBytes": 256 * 1_048_576,
                "sampleHeartbeatMinutes": 10
            })
        );

        let decoded = DashboardSettings::from_document(value["settings"].clone(), None)
            .expect("exported settings should decode");
        assert_eq!(decoded.filesystems, settings.filesystems);
    }
}
