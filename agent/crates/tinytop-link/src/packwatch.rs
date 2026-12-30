//! Explicit opt-in, independently versioned PackWatch snapshot protocol.
//! Unlike the extensible telemetry format, every level is a closed allowlist.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub const CAPABILITY: &str = "packwatch.snapshot.v1";
pub const CAPABILITIES_PATH: &str = "/ingest/v1/capabilities";
pub const SNAPSHOT_PATH: &str = "/ingest/v1/packwatch";
/// Largest integer a browser can represent precisely.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;
pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub watermark: u64,
    pub capability: String,
    pub window: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub capability: String,
    pub window: String,
    pub sequence: u64,
    pub revision: u64,
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub label: String,
    pub state: String,
    pub reason: String,
    pub age_ms: u64,
    /// Total allowed age, including time spent uploading.
    pub ttl_ms: u64,
    #[serde(deserialize_with = "explicit_incident")]
    pub incident: Option<Incident>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Incident {
    pub id: u64,
    pub sequence: u64,
    pub state: String,
    pub delivery: String,
}

// The field is mandatory even when its value is null. This keeps a truncated
// or incompatible report from silently dropping the incident field.
fn explicit_incident<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Incident>, D::Error> {
    Option::deserialize(deserializer)
}

impl Snapshot {
    /// Body length is checked separately before decoding.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.capability != CAPABILITY
            || self.window.len() != 64
            || !self.window.bytes().all(|b| b.is_ascii_hexdigit())
            || self.sequence == 0
            || self.sequence > MAX_NUMBER
            || self.revision > MAX_NUMBER
            || self.checks.len() > 64
        {
            return Err("invalid PackWatch envelope");
        }
        let mut seen = HashSet::new();
        for check in &self.checks {
            if check.label.is_empty()
                || check.label.len() > 48
                || !check
                    .label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                || !seen.insert(&check.label)
                || !matches!(
                    check.state.as_str(),
                    "healthy" | "unhealthy" | "unknown" | "stale"
                )
                || !valid_reason(&check.reason)
                || check.age_ms > MAX_NUMBER
                || !(1..=3_600_000).contains(&check.ttl_ms)
            {
                return Err("invalid PackWatch check");
            }
            if let Some(i) = &check.incident
                && (i.id == 0
                    || i.id > MAX_NUMBER
                    || !matches!(
                        (i.state.as_str(), i.sequence),
                        ("open", 1) | ("recovered", 2)
                    )
                    || !matches!(
                        i.delivery.as_str(),
                        "pending" | "delivered" | "failed" | "suppressed" | "disabled" | "unknown"
                    ))
            {
                return Err("invalid PackWatch incident");
            }
        }
        Ok(())
    }
}

/// Reject private error strings, peer evidence and reasons from newer protocols.
pub fn valid_reason(reason: &str) -> bool {
    matches!(
        reason,
        "scheduler_alive"
            | "capacity_skipped"
            | "observation_expired"
            | "session_restart"
            | "check_changed"
            | "unavailable"
            | "not_observed"
            | "invalid_probe_configuration"
            | "probe_timeout"
            | "unsupported_probe_kind"
            | "invalid_http_url"
            | "http_client_unavailable"
            | "http_credential_unavailable"
            | "http_expected_status"
            | "http_request_failed"
            | "http_request_invalid"
            | "http_timeout"
            | "http_unexpected_status"
            | "invalid_process_selector"
            | "process_ambiguous"
            | "process_inaccessible"
            | "process_missing"
            | "process_not_running"
            | "process_present"
            | "process_timeout"
            | "process_unsupported"
            | "process_worker_failed"
            | "process_worker_unavailable"
            | "service_manager_failed"
            | "service_manager_inaccessible"
            | "service_manager_unavailable"
            | "service_missing"
            | "service_not_running"
            | "service_output_invalid"
            | "service_output_limit"
            | "service_output_unavailable"
            | "service_running"
            | "service_state_unavailable"
            | "service_transitioning"
            | "service_unsupported"
            | "service_worker_failed"
            | "service_worker_unavailable"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_contract_rejects_extras_duplicates_peer_reports_and_invalid_incidents() {
        let mut fixture = serde_json::json!({
            "capability": "packwatch.snapshot.v1", "window": "a".repeat(64),
            "sequence": 1, "revision": 5, "checks": [{
                "label": "ready", "state": "unhealthy", "reason": "http_timeout",
                "age_ms": 1000, "ttl_ms": 15000,
                "incident": {"id": 4, "sequence": 1, "state": "open", "delivery": "pending"}
            }]
        });
        let mut snapshot: Snapshot = serde_json::from_value(fixture.clone()).unwrap();
        snapshot.validate().unwrap();
        assert_eq!(serde_json::to_value(&snapshot).unwrap(), fixture);
        snapshot.checks.push(snapshot.checks[0].clone());
        assert!(snapshot.validate().is_err());
        snapshot.checks.pop();
        snapshot.checks[0].reason = "peer_path_unknown".into();
        assert!(snapshot.validate().is_err());
        snapshot.checks[0].reason = "http_timeout".into();
        snapshot.checks[0].incident.as_mut().unwrap().sequence = 2;
        assert!(snapshot.validate().is_err());
        fixture["checks"][0]["incident"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Snapshot>(fixture.clone()).is_ok());
        let mut missing = fixture.clone();
        missing["checks"][0]
            .as_object_mut()
            .unwrap()
            .remove("incident");
        assert!(serde_json::from_value::<Snapshot>(missing).is_err());
        fixture["checks"][0]["url"] = "private".into();
        assert!(serde_json::from_value::<Snapshot>(fixture).is_err());
    }
}
