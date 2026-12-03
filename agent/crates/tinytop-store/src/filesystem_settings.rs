use serde::{Deserialize, Serialize};

/// Filesystem collection settings.
///
/// Container-runtime mounts are excluded by default because a single container
/// host can expose thousands of aliased bind mounts of one disk (ADR 0038).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesystemSettings {
    #[serde(default)]
    pub include_container_mounts: bool,
}

impl FilesystemSettings {
    pub fn default_for_serde() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        DashboardSettings, StoreError, filesystem_settings::FilesystemSettings,
        settings_transfer::export_document,
    };

    #[test]
    fn default_settings_exclude_container_mounts() {
        // Break caught: container mounts silently become enabled on upgrade or fresh install.
        let settings = DashboardSettings::default();
        assert!(!settings.filesystems.include_container_mounts);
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
    fn absent_filesystems_key_keeps_the_persisted_block() {
        // Break caught: importing an older document silently resets an operator's opt-in.
        let persisted = DashboardSettings {
            filesystems: FilesystemSettings {
                include_container_mounts: true,
            },
            ..DashboardSettings::default()
        };
        let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
        document.as_object_mut().unwrap().remove("filesystems");

        let decoded = DashboardSettings::from_document(document, Some(&persisted))
            .expect("legacy settings without filesystems should decode");

        assert_eq!(decoded.filesystems, persisted.filesystems);
    }

    #[test]
    fn changed_keys_names_filesystems() {
        // Break caught: a filesystems settings change does not appear in audit markers/diffs.
        let previous = DashboardSettings::default();
        let mut next = previous.clone();
        next.filesystems.include_container_mounts = true;

        assert_eq!(
            DashboardSettings::changed_keys(&previous, &next),
            ["filesystems"]
        );
    }

    #[test]
    fn export_document_round_trips_the_filesystems_block() {
        // Break caught: config export/import drops filesystems.includeContainerMounts.
        let settings = DashboardSettings {
            filesystems: FilesystemSettings {
                include_container_mounts: true,
            },
            ..DashboardSettings::default()
        };
        let document = export_document(&settings, 1_000, "test");
        let value = serde_json::to_value(&document).expect("export should serialize");
        assert_eq!(
            value["settings"]["filesystems"],
            json!({ "includeContainerMounts": true })
        );

        let decoded = DashboardSettings::from_document(value["settings"].clone(), None)
            .expect("exported settings should decode");
        assert_eq!(decoded.filesystems, settings.filesystems);
    }
}
