use serde::{Deserialize, Serialize};

fn default_true() -> bool {
    true
}

/// Persisted toggles for TinyTop's local network interfaces:
///
/// - `mcp_enabled` (default `true`): enables the Streamable HTTP MCP 2026-07-28
///   endpoint at `/mcp`.
/// - `external_api_enabled` (default `true`): when `false`, enters dashboard-only
///   mode — the embedded web dashboard and Settings dialog continue to function
///   using their per-process UI token header, while external direct requests to
///   `/api/*`, `/snapshot/*`, and `/history` are rejected with HTTP 403.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceSettings {
    #[serde(default = "default_true")]
    pub mcp_enabled: bool,
    #[serde(default = "default_true")]
    pub external_api_enabled: bool,
}

impl Default for InterfaceSettings {
    fn default() -> Self {
        Self {
            mcp_enabled: true,
            external_api_enabled: true,
        }
    }
}

impl InterfaceSettings {
    pub fn default_for_serde() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        DashboardSettings, StoreError, interface_settings::InterfaceSettings,
        settings_transfer::export_document,
    };

    #[test]
    fn default_interfaces_enable_mcp_and_external_api() {
        let settings = DashboardSettings::default();
        assert!(settings.interfaces.mcp_enabled);
        assert!(settings.interfaces.external_api_enabled);
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn absent_interfaces_key_preserves_persisted_block() {
        let persisted = DashboardSettings {
            interfaces: InterfaceSettings {
                mcp_enabled: false,
                external_api_enabled: false,
            },
            ..DashboardSettings::default()
        };
        let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
        document.as_object_mut().unwrap().remove("interfaces");
        let decoded = DashboardSettings::from_document(document, Some(&persisted)).unwrap();
        assert_eq!(decoded.interfaces, persisted.interfaces);
    }

    #[test]
    fn non_object_interfaces_is_rejected() {
        let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
        document["interfaces"] = json!("invalid");
        let err = DashboardSettings::from_document(document, None).unwrap_err();
        assert!(matches!(err, StoreError::Validation(_)));
    }

    #[test]
    fn changed_keys_and_export_round_trip_interfaces() {
        let previous = DashboardSettings::default();
        let mut next = previous.clone();
        next.interfaces.mcp_enabled = false;
        next.interfaces.external_api_enabled = false;
        assert_eq!(
            DashboardSettings::changed_keys(&previous, &next),
            vec!["interfaces"]
        );

        let exported = export_document(&next, 0, "test");
        let value = serde_json::to_value(&exported).unwrap();
        assert_eq!(value["settings"]["interfaces"]["mcpEnabled"], json!(false));
        assert_eq!(
            value["settings"]["interfaces"]["externalApiEnabled"],
            json!(false)
        );
    }
}
