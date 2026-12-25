use serde::{Deserialize, Serialize};

use crate::{StoreError, env_names::validate_env_var_name};

pub const DEFAULT_ALERT_HEADERS_ENV_VAR: &str = "TINYTOP_ALERT_WEBHOOK_HEADERS";
pub const DEFAULT_ALERT_CONSECUTIVE_TICKS: i64 = 3;
pub const MIN_ALERT_CONSECUTIVE_TICKS: i64 = 1;
pub const MAX_ALERT_CONSECUTIVE_TICKS: i64 = 60;
pub const DEFAULT_ALERT_COOLDOWN_SEC: i64 = 300;
pub const MIN_ALERT_COOLDOWN_SEC: i64 = 30;
pub const MAX_ALERT_COOLDOWN_SEC: i64 = 86_400;

fn default_headers_env_var() -> String {
    DEFAULT_ALERT_HEADERS_ENV_VAR.to_string()
}

fn default_consecutive_ticks() -> i64 {
    DEFAULT_ALERT_CONSECUTIVE_TICKS
}

fn default_cooldown_sec() -> i64 {
    DEFAULT_ALERT_COOLDOWN_SEC
}

fn default_notify_recovery() -> bool {
    true
}

fn default_disks() -> bool {
    true
}

/// Optional local threshold webhook alert settings (ADR 0041).
///
/// Disabled by default (`enabled = false`). Auth/custom headers are read only
/// from the daemon environment variable named by `headers_env_var`, so secret
/// values are never written to SQLite or included in settings exports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default = "default_headers_env_var")]
    pub headers_env_var: String,
    #[serde(default = "default_consecutive_ticks")]
    pub consecutive_ticks: i64,
    #[serde(default = "default_cooldown_sec")]
    pub cooldown_sec: i64,
    #[serde(default = "default_notify_recovery")]
    pub notify_recovery: bool,
    /// Watch every disk.
    #[serde(default = "default_disks")]
    pub disks: bool,
    /// Watch chip and GPU temperatures. Off by default: some machines run at
    /// their limit by design, and the limits cannot be changed (ADR 0047).
    #[serde(default)]
    pub temperature: bool,
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            webhook_url: String::new(),
            headers_env_var: default_headers_env_var(),
            consecutive_ticks: DEFAULT_ALERT_CONSECUTIVE_TICKS,
            cooldown_sec: DEFAULT_ALERT_COOLDOWN_SEC,
            notify_recovery: true,
            disks: default_disks(),
            temperature: false,
        }
    }
}

impl AlertSettings {
    pub fn default_for_serde() -> Self {
        Self::default()
    }

    pub fn validate(&self) -> Result<(), StoreError> {
        let trimmed_url = self.webhook_url.trim();
        if (self.enabled || !trimmed_url.is_empty()) && !is_valid_webhook_url(&self.webhook_url) {
            return Err(StoreError::Validation(
                "alerts.webhookUrl must be an http:// or https:// URL with a host and without credentials".to_string(),
            ));
        }

        validate_env_var_name("alerts.headersEnvVar", &self.headers_env_var)?;

        if !(MIN_ALERT_CONSECUTIVE_TICKS..=MAX_ALERT_CONSECUTIVE_TICKS)
            .contains(&self.consecutive_ticks)
        {
            return Err(StoreError::Validation(format!(
                "alerts.consecutiveTicks must be between {MIN_ALERT_CONSECUTIVE_TICKS} and {MAX_ALERT_CONSECUTIVE_TICKS}; observed {}",
                self.consecutive_ticks
            )));
        }

        if !(MIN_ALERT_COOLDOWN_SEC..=MAX_ALERT_COOLDOWN_SEC).contains(&self.cooldown_sec) {
            return Err(StoreError::Validation(format!(
                "alerts.cooldownSec must be between {MIN_ALERT_COOLDOWN_SEC} and {MAX_ALERT_COOLDOWN_SEC}; observed {}",
                self.cooldown_sec
            )));
        }

        Ok(())
    }
}

pub fn is_valid_webhook_url(url: &str) -> bool {
    if url.is_empty()
        || url.len() > 2048
        || url.chars().any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return false;
    }
    let rest = if let Some(stripped) = url.strip_prefix("http://") {
        stripped
    } else if let Some(stripped) = url.strip_prefix("https://") {
        stripped
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some(end) = bracketed.find(']') else {
            return false;
        };
        if end == 0 {
            return false;
        }
        let after = &bracketed[end + 1..];
        return after.is_empty()
            || after
                .strip_prefix(':')
                .is_some_and(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if host.is_empty() {
        return false;
    }
    if let Some(port) = port
        && (port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::{
        DashboardSettings, StoreError,
        alert_settings::{
            AlertSettings, DEFAULT_ALERT_CONSECUTIVE_TICKS, DEFAULT_ALERT_COOLDOWN_SEC,
            DEFAULT_ALERT_HEADERS_ENV_VAR, MAX_ALERT_CONSECUTIVE_TICKS, MAX_ALERT_COOLDOWN_SEC,
        },
        settings_transfer::export_document,
    };

    #[test]
    fn default_settings_disable_alerts_with_safe_defaults() {
        let settings = DashboardSettings::default();
        assert!(!settings.alerts.enabled);
        assert_eq!(settings.alerts.webhook_url, "");
        assert_eq!(
            settings.alerts.headers_env_var,
            DEFAULT_ALERT_HEADERS_ENV_VAR
        );
        assert_eq!(
            settings.alerts.consecutive_ticks,
            DEFAULT_ALERT_CONSECUTIVE_TICKS
        );
        assert_eq!(settings.alerts.cooldown_sec, DEFAULT_ALERT_COOLDOWN_SEC);
        assert!(settings.alerts.notify_recovery);
        assert!(settings.alerts.disks);
        assert!(!settings.alerts.temperature);
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn enabled_alerts_require_valid_http_url_without_credentials() {
        for bad_url in [
            "",
            "ftp://example.com/hook",
            "http://user:pass@127.0.0.1:8080/hook",
            "http:///missing-host",
            "https://127.0.0.1:8080/hook with spaces",
        ] {
            let alerts = AlertSettings {
                enabled: true,
                webhook_url: bad_url.to_string(),
                ..AlertSettings::default()
            };
            let err = alerts.validate().expect_err("bad url must be rejected");
            assert!(matches!(err, StoreError::Validation(_)));
        }

        for good_url in [
            "http://127.0.0.1:8080/alerts",
            "https://ntfy.local/tinytop",
            "http://[::1]:9000/hook",
        ] {
            let alerts = AlertSettings {
                enabled: true,
                webhook_url: good_url.to_string(),
                ..AlertSettings::default()
            };
            assert!(alerts.validate().is_ok(), "valid url rejected: {good_url}");
        }
    }

    #[test]
    fn invalid_headers_env_var_and_bounds_are_rejected() {
        for name in ["lower_case", "OTHER_APP_TOKEN"] {
            let bad_env = AlertSettings {
                headers_env_var: name.to_string(),
                ..AlertSettings::default()
            };
            assert!(matches!(bad_env.validate(), Err(StoreError::Validation(_))));
        }

        for bad_ticks in [0, -1, MAX_ALERT_CONSECUTIVE_TICKS + 1] {
            let alerts = AlertSettings {
                consecutive_ticks: bad_ticks,
                ..AlertSettings::default()
            };
            assert!(matches!(alerts.validate(), Err(StoreError::Validation(_))));
        }

        for bad_cooldown in [0, 29, MAX_ALERT_COOLDOWN_SEC + 1] {
            let alerts = AlertSettings {
                cooldown_sec: bad_cooldown,
                ..AlertSettings::default()
            };
            assert!(matches!(alerts.validate(), Err(StoreError::Validation(_))));
        }
    }

    #[test]
    fn absent_alerts_key_keeps_persisted_block() {
        let persisted = DashboardSettings {
            alerts: AlertSettings {
                enabled: true,
                webhook_url: "http://127.0.0.1:9000/hook".to_string(),
                consecutive_ticks: 5,
                cooldown_sec: 120,
                notify_recovery: false,
                ..AlertSettings::default()
            },
            ..DashboardSettings::default()
        };
        let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
        document.as_object_mut().unwrap().remove("alerts");
        let decoded = DashboardSettings::from_document(document, Some(&persisted)).unwrap();
        assert_eq!(decoded.alerts, persisted.alerts);
    }

    #[test]
    fn alerts_saved_by_an_earlier_version_watch_disks_but_not_temperature() {
        // Break caught: an upgrade starts sending temperature alerts unasked.
        let mut document = serde_json::to_value(DashboardSettings::default()).unwrap();
        document["alerts"] = json!({
            "enabled": true,
            "webhookUrl": "http://127.0.0.1:9000/hook",
            "headersEnvVar": "TINYTOP_ALERT_WEBHOOK_HEADERS",
            "consecutiveTicks": 3,
            "cooldownSec": 300,
            "notifyRecovery": true
        });
        let decoded = DashboardSettings::from_document(document, None).unwrap();
        let alerts = serde_json::to_value(&decoded.alerts).unwrap();
        assert_eq!(alerts["enabled"], json!(true));
        assert_eq!(alerts["disks"], json!(true));
        assert_eq!(alerts["temperature"], json!(false));
    }

    #[test]
    fn changed_keys_and_export_round_trip_alerts() {
        let previous = DashboardSettings::default();
        let mut next = previous.clone();
        next.alerts.enabled = true;
        next.alerts.webhook_url = "http://127.0.0.1:8080/alerts".to_string();
        assert_eq!(
            DashboardSettings::changed_keys(&previous, &next),
            vec!["alerts"]
        );

        let exported = export_document(&next, 0, "test");
        let value = serde_json::to_value(&exported).unwrap();
        assert_eq!(value["settings"]["alerts"]["enabled"], json!(true));
        assert_eq!(
            value["settings"]["alerts"]["webhookUrl"],
            json!("http://127.0.0.1:8080/alerts")
        );
    }
}
