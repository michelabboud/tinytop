//! Optional local threshold webhook alerts (ADR 0041).
//!
//! Off by default. The evaluator is a pure state machine over the readings that
//! `alert_readings` takes from a snapshot; delivery is a bounded, non-blocking HTTP POST that can never stall
//! the collection tick. Secret header values come only from the daemon
//! environment and are never stored, exported, logged or echoed in errors.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value as JsonValue, json};
use tinytop_store::{AlertSettings, DashboardSettings, HistoryAlertCoverage, SystemSnapshot};
use tokio::sync::Semaphore;

use crate::{
    alert_readings::{Reading, is_watched, readings_from},
    otel::parse_otlp_headers,
};

pub(crate) const MAX_IN_FLIGHT_DELIVERIES: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ERROR_CHARS: usize = 200;
const MS_PER_SEC: i64 = 1_000;
/// How long a disk or sensor that is gone keeps its state, so that one that
/// comes back soon is still seen as the same.
const ABSENT_STATE_MS: i64 = 60 * 60 * MS_PER_SEC;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlertKind {
    Critical,
    Recovery,
    Test,
}

impl AlertKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Recovery => "recovery",
            Self::Test => "test",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AlertEvent {
    pub kind: AlertKind,
    pub metric: &'static str,
    pub resource: Option<String>,
    pub sensor: Option<String>,
    pub unit: &'static str,
    pub value: f64,
    pub threshold: f64,
    pub at_ms: i64,
}

impl AlertEvent {
    fn new(kind: AlertKind, reading: &Reading, value: f64, at_ms: i64) -> Self {
        Self {
            kind,
            metric: reading.metric,
            resource: reading.resource.clone(),
            sensor: reading.sensor.clone(),
            unit: reading.unit,
            value,
            threshold: reading.critical,
            at_ms,
        }
    }
}

#[derive(Debug, Default, Clone)]
struct MetricState {
    consecutive: i64,
    firing: bool,
    last_fired_ms: Option<i64>,
    last_seen_ms: i64,
}

/// A metric, and the disk, chip or adapter where it has several.
type ReadingKey = (&'static str, Option<String>);

/// Consecutive-tick, cooldown and recovery gating. Pure: no clock, no I/O.
#[derive(Debug, Default)]
pub(crate) struct AlertEvaluator {
    metrics: HashMap<ReadingKey, MetricState>,
}

impl AlertEvaluator {
    pub(crate) fn reset(&mut self) {
        self.metrics.clear();
    }

    /// Fast ticks without a drive sample do not constitute either a recovery
    /// or a breach. Forget an old streak after an entire missed detail cycle,
    /// including across a suspend where no intervening ticks ran.
    fn expire_drives(&mut self, settings: &DashboardSettings, now_ms: i64, poll_ms: u64) {
        let stale_after_ms = settings
            .retention_ladder
            .detail_interval_sec
            .saturating_mul(MS_PER_SEC)
            .max(i64::try_from(poll_ms).unwrap_or(i64::MAX))
            .saturating_mul(2);
        self.metrics.retain(|(metric, resource), state| {
            if *metric != "temperature" {
                return true;
            }
            let enabled = match resource.as_deref() {
                Some(id) if id.starts_with("drive-sata-") => settings.drive_temps.sata,
                Some(id) if id.starts_with("drive-nvme-") => settings.drive_temps.nvme,
                _ => return true,
            };
            enabled && now_ms.saturating_sub(state.last_seen_ms) < stale_after_ms
        });
    }

    pub(crate) fn evaluate(
        &mut self,
        settings: &AlertSettings,
        readings: &[Reading],
        now_ms: i64,
    ) -> Vec<AlertEvent> {
        if !settings.enabled {
            self.reset();
            return Vec::new();
        }
        let cooldown_ms = settings.cooldown_sec.saturating_mul(MS_PER_SEC);
        let mut events = Vec::new();
        for reading in readings {
            let key = (reading.metric, reading.resource.clone());
            let state = self.metrics.entry(key).or_default();
            state.last_seen_ms = now_ms;
            // A reading that is unavailable this tick neither confirms nor
            // clears a breach: it must not fabricate a recovery.
            let Some(value) = reading.value else {
                continue;
            };
            if value >= reading.critical {
                state.consecutive = state.consecutive.saturating_add(1);
                let cooled = state
                    .last_fired_ms
                    .is_none_or(|fired| now_ms.saturating_sub(fired) >= cooldown_ms);
                if state.consecutive >= settings.consecutive_ticks && cooled {
                    state.firing = true;
                    state.last_fired_ms = Some(now_ms);
                    events.push(AlertEvent::new(AlertKind::Critical, reading, value, now_ms));
                }
            } else {
                state.consecutive = 0;
                if state.firing {
                    state.firing = false;
                    if settings.notify_recovery {
                        events.push(AlertEvent::new(AlertKind::Recovery, reading, value, now_ms));
                    }
                }
            }
        }
        let keep_ms = cooldown_ms.max(ABSENT_STATE_MS);
        // A metric that was switched off starts afresh when it is switched on
        // again, instead of reporting a recovery from long ago.
        self.metrics.retain(|(metric, resource), state| {
            // Drive freshness has its own deadline based on actual collection cadence.
            let drive = *metric == "temperature"
                && resource
                    .as_deref()
                    .is_some_and(|r| r.starts_with("drive-nvme-") || r.starts_with("drive-sata-"));
            is_watched(settings, metric)
                && (drive || now_ms.saturating_sub(state.last_seen_ms) <= keep_ms)
        });
        events
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct AlertStatus {
    pub last_sent_ms: Option<i64>,
    pub last_failure_ms: Option<i64>,
    pub sent_count: u64,
    pub failure_count: u64,
    pub last_error: Option<String>,
}

pub(crate) struct AlertRuntime {
    evaluator: StdMutex<AlertEvaluator>,
    status: StdMutex<AlertStatus>,
    in_flight: Arc<Semaphore>,
}

impl AlertRuntime {
    pub(crate) fn new() -> Self {
        Self {
            evaluator: StdMutex::new(AlertEvaluator::default()),
            status: StdMutex::new(AlertStatus::default()),
            in_flight: Arc::new(Semaphore::new(MAX_IN_FLIGHT_DELIVERIES)),
        }
    }

    fn lock_status(&self) -> std::sync::MutexGuard<'_, AlertStatus> {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn record_success(&self, now_ms: i64) {
        let mut status = self.lock_status();
        status.sent_count = status.sent_count.saturating_add(1);
        status.last_sent_ms = Some(now_ms);
    }

    pub(crate) fn record_failure(&self, now_ms: i64, error: &str) {
        let mut status = self.lock_status();
        status.failure_count = status.failure_count.saturating_add(1);
        status.last_failure_ms = Some(now_ms);
        status.last_error = Some(error.to_string());
    }

    pub(crate) fn coverage(&self, settings: &AlertSettings) -> HistoryAlertCoverage {
        let status = self.lock_status().clone();
        HistoryAlertCoverage {
            enabled: settings.enabled,
            webhook_target: redacted_target(&settings.webhook_url),
            consecutive_ticks: settings.consecutive_ticks,
            cooldown_sec: settings.cooldown_sec,
            last_sent_ms: status.last_sent_ms,
            last_failure_ms: status.last_failure_ms,
            sent_count: status.sent_count,
            failure_count: status.failure_count,
            last_error: status.last_error,
            headers_note: None,
        }
    }

    /// Evaluate one tick and hand any events to bounded background delivery.
    /// Never awaits the network: a hung receiver cannot delay collection.
    pub(crate) fn process_snapshot(
        self: &Arc<Self>,
        settings: &DashboardSettings,
        snapshot: &SystemSnapshot,
        now_ms: i64,
        poll_ms: u64,
    ) {
        let events = {
            let mut evaluator = self
                .evaluator
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            evaluator.expire_drives(settings, now_ms, poll_ms);
            let readings = readings_from(snapshot, &settings.thresholds, &settings.alerts);
            evaluator.evaluate(&settings.alerts, &readings, now_ms)
        };
        if events.is_empty() {
            return;
        }
        let Ok(permit) = Arc::clone(&self.in_flight).try_acquire_owned() else {
            for _ in &events {
                self.record_failure(now_ms, "alert dropped: too many deliveries in flight");
            }
            return;
        };
        let runtime = Arc::clone(self);
        let url = settings.alerts.webhook_url.clone();
        let env_var = settings.alerts.headers_env_var.clone();
        let hostname = snapshot.identity.hostname.clone();
        // One task for the tick, not one per event: many disks or sensors can
        // cross their limits together, and none of those messages may be lost
        // to the bound on deliveries.
        tokio::spawn(async move {
            let _permit = permit;
            let headers = load_headers(&env_var, |name| std::env::var(name).ok());
            for event in &events {
                let result = match &headers {
                    Ok(headers) => deliver(&url, headers, &alert_payload(event, &hostname)).await,
                    Err(error) => Err(error.clone()),
                };
                match result {
                    Ok(_) => runtime.record_success(event.at_ms),
                    Err(error) => {
                        eprintln!("tinytop: alert delivery failed: {error}");
                        runtime.record_failure(event.at_ms, &error);
                    }
                }
            }
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeliveryOutcome {
    pub http_status: u16,
    pub duration_ms: u64,
}

pub(crate) fn alert_payload(event: &AlertEvent, hostname: &str) -> JsonValue {
    let AlertEvent {
        metric,
        unit,
        value,
        threshold,
        ..
    } = event;
    let subject = match (&event.resource, &event.sensor) {
        (Some(resource), Some(sensor)) => format!("{metric} {resource} ({sensor})"),
        (Some(resource), None) => format!("{metric} {resource}"),
        _ => (*metric).to_string(),
    };
    let message = match event.kind {
        AlertKind::Critical => format!(
            "TinyTop {hostname}: {subject} is critical at {value:.1}{unit} (threshold {threshold:.0}{unit})"
        ),
        AlertKind::Recovery => format!(
            "TinyTop {hostname}: {subject} recovered to {value:.1}{unit} (threshold {threshold:.0}{unit})"
        ),
        AlertKind::Test => format!("TinyTop {hostname}: test alert"),
    };
    let mut payload = json!({
        "source": "tinytop",
        "kind": event.kind.as_str(),
        "metric": metric,
        "value": value,
        "threshold": threshold,
        "host": hostname,
        "timestampMs": event.at_ms,
        "message": message,
        "text": message,
    });
    if !unit.is_empty() {
        payload["unit"] = json!(unit);
    }
    for (key, part) in [("resource", &event.resource), ("sensor", &event.sensor)] {
        if let Some(part) = part {
            payload[key] = json!(part);
        }
    }
    payload
}

pub(crate) fn test_event(now_ms: i64) -> AlertEvent {
    AlertEvent::new(
        AlertKind::Test,
        // A test measures nothing, so its message has no unit.
        &Reading {
            unit: "",
            ..Reading::percent("test", None, 0)
        },
        0.0,
        now_ms,
    )
}

/// Read webhook headers from the named environment variable. Errors never
/// contain the variable's value.
pub(crate) fn load_headers(
    env_var: &str,
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<HashMap<String, String>, String> {
    parse_otlp_headers(lookup(env_var).as_deref())
        .map_err(|reason| format!("{env_var} is not usable: {reason}"))
}

fn sanitize_error(error: &(impl std::fmt::Display + ?Sized)) -> String {
    error
        .to_string()
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_ERROR_CHARS)
        .collect()
}

/// `scheme://authority` only: the path and query of a webhook URL commonly
/// carry a secret (ntfy topic, Slack token), so they never leave the daemon.
pub(crate) fn redacted_target(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() {
        return String::new();
    }
    format!("{scheme}://{authority}")
}

pub(crate) async fn deliver(
    url: &str,
    headers: &HashMap<String, String>,
    payload: &JsonValue,
) -> Result<DeliveryOutcome, String> {
    let mut header_map = HeaderMap::new();
    for (index, (name, value)) in headers.iter().enumerate() {
        let position = index + 1;
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| format!("webhook header {position} has an invalid name"))?;
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| format!("webhook header {position} has an invalid value"))?;
        value.set_sensitive(true);
        header_map.insert(name, value);
    }
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| sanitize_error(&error.without_url()))?;
    let started = Instant::now();
    let response = client
        .post(url)
        .headers(header_map)
        .header(CONTENT_TYPE, "application/json")
        .body(payload.to_string())
        .send()
        .await
        .map_err(|error| sanitize_error(&error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("webhook returned HTTP {}", status.as_u16()));
    }
    Ok(DeliveryOutcome {
        http_status: status.as_u16(),
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn settings(ticks: i64, cooldown_sec: i64, recovery: bool) -> AlertSettings {
        AlertSettings {
            enabled: true,
            webhook_url: "http://127.0.0.1:1/hook".to_string(),
            consecutive_ticks: ticks,
            cooldown_sec,
            notify_recovery: recovery,
            ..AlertSettings::default()
        }
    }

    fn cpu(value: Option<f64>) -> Vec<Reading> {
        vec![Reading::percent("cpu", value, 90)]
    }

    #[test]
    fn overnight_drive_gap_never_reports_a_false_recovery() {
        let mut config = DashboardSettings {
            alerts: settings(2, 60, true),
            ..Default::default()
        };
        config.alerts.temperature = true;
        config.drive_temps.nvme = true;
        config.retention_ladder.detail_interval_sec = 15;
        let actual_poll_ms = 60_000;
        let mut evaluator = AlertEvaluator::default();
        let drive = |value| {
            [Reading {
                metric: "temperature",
                resource: Some("drive-nvme-1".into()),
                sensor: None,
                unit: "°C",
                critical: 80.,
                value: Some(value),
            }]
        };
        assert!(
            evaluator
                .evaluate(&config.alerts, &drive(81.), 0)
                .is_empty()
        );
        evaluator.expire_drives(&config, 30_000, actual_poll_ms);
        assert!(evaluator.evaluate(&config.alerts, &[], 30_000).is_empty());
        evaluator.expire_drives(&config, 60_000, actual_poll_ms);
        assert_eq!(
            evaluator
                .evaluate(&config.alerts, &drive(83.), 60_000)
                .len(),
            1
        );
        evaluator.expire_drives(&config, 8 * ABSENT_STATE_MS, actual_poll_ms);
        assert!(
            evaluator
                .evaluate(&config.alerts, &drive(46.), 8 * ABSENT_STATE_MS)
                .is_empty()
        );
        config.drive_temps.nvme = false;
        evaluator.expire_drives(&config, 8 * ABSENT_STATE_MS + 1, actual_poll_ms);
        assert!(evaluator.metrics.is_empty());
    }

    #[test]
    fn fires_only_after_n_consecutive_critical_ticks() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(3, 60, true);
        assert!(evaluator.evaluate(&s, &cpu(Some(95.0)), 0).is_empty());
        assert!(evaluator.evaluate(&s, &cpu(Some(95.0)), 1_000).is_empty());
        let events = evaluator.evaluate(&s, &cpu(Some(95.0)), 2_000);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, AlertKind::Critical);
        assert_eq!(events[0].metric, "cpu");
    }

    #[test]
    fn a_dip_below_critical_resets_the_streak() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(3, 60, true);
        evaluator.evaluate(&s, &cpu(Some(95.0)), 0);
        evaluator.evaluate(&s, &cpu(Some(95.0)), 1_000);
        evaluator.evaluate(&s, &cpu(Some(10.0)), 2_000);
        assert!(evaluator.evaluate(&s, &cpu(Some(95.0)), 3_000).is_empty());
        assert!(evaluator.evaluate(&s, &cpu(Some(95.0)), 4_000).is_empty());
        assert_eq!(evaluator.evaluate(&s, &cpu(Some(95.0)), 5_000).len(), 1);
    }

    #[test]
    fn cooldown_suppresses_repeats_then_renotifies() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(1, 30, true);
        assert_eq!(evaluator.evaluate(&s, &cpu(Some(95.0)), 0).len(), 1);
        assert!(evaluator.evaluate(&s, &cpu(Some(95.0)), 29_999).is_empty());
        assert_eq!(evaluator.evaluate(&s, &cpu(Some(95.0)), 30_000).len(), 1);
    }

    #[test]
    fn recovery_fires_once_after_a_firing_metric_clears() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(1, 30, true);
        evaluator.evaluate(&s, &cpu(Some(95.0)), 0);
        let events = evaluator.evaluate(&s, &cpu(Some(20.0)), 1_000);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, AlertKind::Recovery);
        assert!(evaluator.evaluate(&s, &cpu(Some(20.0)), 2_000).is_empty());
    }

    #[test]
    fn recovery_is_silent_when_disabled_or_never_fired() {
        let mut evaluator = AlertEvaluator::default();
        let quiet = settings(1, 30, false);
        evaluator.evaluate(&quiet, &cpu(Some(95.0)), 0);
        assert!(
            evaluator
                .evaluate(&quiet, &cpu(Some(20.0)), 1_000)
                .is_empty()
        );

        let mut fresh = AlertEvaluator::default();
        let s = settings(5, 30, true);
        fresh.evaluate(&s, &cpu(Some(95.0)), 0);
        assert!(fresh.evaluate(&s, &cpu(Some(20.0)), 1_000).is_empty());
    }

    #[test]
    fn a_missing_reading_neither_fires_nor_fabricates_a_recovery() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(1, 30, true);
        evaluator.evaluate(&s, &cpu(Some(95.0)), 0);
        assert!(evaluator.evaluate(&s, &cpu(None), 1_000).is_empty());
        let events = evaluator.evaluate(&s, &cpu(Some(10.0)), 2_000);
        assert_eq!(events[0].kind, AlertKind::Recovery);
    }

    #[test]
    fn disabled_alerts_emit_nothing_and_forget_state() {
        let mut evaluator = AlertEvaluator::default();
        let on = settings(1, 30, true);
        evaluator.evaluate(&on, &cpu(Some(95.0)), 0);
        let off = AlertSettings {
            enabled: false,
            ..on.clone()
        };
        assert!(evaluator.evaluate(&off, &cpu(Some(95.0)), 1_000).is_empty());
        // Re-enabling starts from a clean slate: no stale recovery.
        assert!(evaluator.evaluate(&on, &cpu(Some(10.0)), 2_000).is_empty());
    }

    #[test]
    fn metrics_are_tracked_independently() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(1, 30, true);
        let readings = vec![
            Reading::percent("cpu", Some(95.0), 90),
            Reading::percent("memory", Some(10.0), 90),
        ];
        let events = evaluator.evaluate(&s, &readings, 0);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].metric, "cpu");
    }

    fn disk(mount: &str, value: f64) -> Reading {
        Reading {
            resource: Some(mount.to_string()),
            ..Reading::percent("disk", Some(value), 90)
        }
    }

    #[test]
    fn each_disk_fires_and_recovers_on_its_own() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(1, 60, true);
        let summary = |events: Vec<AlertEvent>| {
            events
                .into_iter()
                .map(|event| (event.kind, event.resource.unwrap_or_default()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            summary(evaluator.evaluate(&s, &[disk("/", 95.0), disk("/data", 50.0)], 0)),
            [(AlertKind::Critical, "/".to_string())]
        );
        // The cooldown of one disk must not silence the other.
        assert_eq!(
            summary(evaluator.evaluate(&s, &[disk("/", 95.0), disk("/data", 95.0)], 1_000)),
            [(AlertKind::Critical, "/data".to_string())]
        );
        assert_eq!(
            summary(evaluator.evaluate(&s, &[disk("/", 50.0), disk("/data", 95.0)], 2_000)),
            [(AlertKind::Recovery, "/".to_string())]
        );
    }

    #[test]
    fn a_disk_that_is_gone_stays_quiet_and_is_forgotten_later() {
        let mut evaluator = AlertEvaluator::default();
        let s = settings(1, 60, true);
        evaluator.evaluate(&s, &[disk("/usb", 95.0)], 0);
        assert!(evaluator.evaluate(&s, &[], 1_000).is_empty());
        assert_eq!(evaluator.metrics.len(), 1);
        assert!(evaluator.evaluate(&s, &[], ABSENT_STATE_MS + 1).is_empty());
        assert!(evaluator.metrics.is_empty());
    }

    #[test]
    fn a_metric_that_is_switched_off_forgets_its_state() {
        let mut evaluator = AlertEvaluator::default();
        let on = settings(1, 60, true);
        assert_eq!(evaluator.evaluate(&on, &[disk("/", 95.0)], 0).len(), 1);
        let off = AlertSettings {
            disks: false,
            ..on.clone()
        };
        assert!(evaluator.evaluate(&off, &[], 1_000).is_empty());
        assert!(
            evaluator
                .evaluate(&on, &[disk("/", 10.0)], 2_000)
                .is_empty()
        );
    }

    #[test]
    fn messages_name_the_resource_and_use_its_unit() {
        let event = AlertEvent::new(AlertKind::Critical, &disk("/data", 95.0), 95.0, 7);
        let payload = alert_payload(&event, "wiz");
        assert_eq!(
            payload["message"],
            "TinyTop wiz: disk /data is critical at 95.0% (threshold 90%)"
        );
        assert_eq!(payload["metric"], "disk");
        assert_eq!(payload["resource"], "/data");
        assert_eq!(payload["unit"], "%");
        assert!(payload.get("sensor").is_none());

        let hot = Reading {
            metric: "temperature",
            resource: Some("coretemp".to_string()),
            sensor: Some("Core 1".to_string()),
            unit: "°C",
            value: Some(97.0),
            critical: 95.0,
        };
        let payload = alert_payload(&AlertEvent::new(AlertKind::Critical, &hot, 97.0, 7), "wiz");
        assert_eq!(
            payload["message"],
            "TinyTop wiz: temperature coretemp (Core 1) is critical at 97.0°C (threshold 95°C)"
        );
        assert_eq!(payload["sensor"], "Core 1");

        // Host-wide metrics keep the message they had.
        let cpu = Reading::percent("cpu", Some(99.0), 90);
        let payload = alert_payload(&AlertEvent::new(AlertKind::Recovery, &cpu, 20.0, 7), "wiz");
        assert_eq!(
            payload["message"],
            "TinyTop wiz: cpu recovered to 20.0% (threshold 90%)"
        );
        assert!(payload.get("resource").is_none());
    }

    #[test]
    fn a_test_message_carries_no_unit() {
        let payload = alert_payload(&test_event(7), "wiz");
        assert_eq!(payload["message"], "TinyTop wiz: test alert");
        assert!(payload.get("unit").is_none(), "{payload}");
    }

    #[test]
    fn webhook_target_never_reveals_path_or_query() {
        assert_eq!(
            redacted_target("https://ntfy.example:8443/secret-topic?auth=abc"),
            "https://ntfy.example:8443"
        );
        assert_eq!(redacted_target(""), "");
        assert_eq!(redacted_target("not a url"), "");
    }

    #[test]
    fn header_errors_never_contain_the_value() {
        let result = load_headers("TINYTOP_ALERT_WEBHOOK_HEADERS", |_| {
            Some("authorization=sekrit-value,not-a-pair".to_string())
        });
        let error = result.expect_err("malformed header must be refused");
        assert!(!error.contains("sekrit-value"));
        assert!(error.contains("TINYTOP_ALERT_WEBHOOK_HEADERS"));

        let ok = load_headers("TINYTOP_ALERT_WEBHOOK_HEADERS", |_| {
            Some("authorization=Bearer%20abc".to_string())
        })
        .expect("valid header");
        assert_eq!(ok["authorization"], "Bearer abc");
        assert!(
            load_headers("X", |_| None)
                .expect("absent is empty")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn an_invalid_header_value_is_refused_without_echoing_it() {
        let headers = HashMap::from([("x-token".to_string(), "bad\nvalue-sekrit".to_string())]);
        let error = deliver("http://127.0.0.1:1/hook", &headers, &json!({}))
            .await
            .expect_err("control characters must be refused");
        assert!(!error.contains("sekrit"));
    }

    async fn serve_once(status_line: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut received = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let read = socket.read(&mut chunk).await.expect("read");
                received.extend_from_slice(&chunk[..read]);
                let text = String::from_utf8_lossy(&received).to_string();
                if let Some(split) = text.find("\r\n\r\n") {
                    let length = text
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if received.len() >= split + 4 + length {
                        break;
                    }
                }
                if read == 0 {
                    break;
                }
            }
            let response =
                format!("{status_line}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            socket.write_all(response.as_bytes()).await.expect("write");
            String::from_utf8_lossy(&received).to_string()
        });
        (format!("http://{address}/hook"), handle)
    }

    #[tokio::test]
    async fn delivers_json_with_env_headers_to_a_local_receiver() {
        let (url, server) = serve_once("HTTP/1.1 200 OK").await;
        let headers = HashMap::from([("x-api-key".to_string(), "k-123".to_string())]);
        let payload = alert_payload(&test_event(42), "wiz");
        let outcome = deliver(&url, &headers, &payload).await.expect("delivered");
        assert_eq!(outcome.http_status, 200);
        let request = server.await.expect("server");
        assert!(request.starts_with("POST /hook"));
        assert!(request.to_ascii_lowercase().contains("x-api-key: k-123"));
        assert!(request.contains("\"kind\":\"test\""));
        assert!(request.contains("\"host\":\"wiz\""));
    }

    #[tokio::test]
    async fn every_event_of_one_tick_is_delivered() {
        const DISKS: usize = MAX_IN_FLIGHT_DELIVERIES + 3;
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            for _ in 0..DISKS {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut chunk = [0_u8; 4096];
                let _ = socket.read(&mut chunk).await.expect("read");
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await
                    .expect("write");
            }
        });
        let mut snapshot = tinytop_collectors::Collector::collect(
            &mut tinytop_collectors::NativeCollector::default(),
        )
        .expect("snapshot");
        let template = snapshot.filesystems.first().expect("a filesystem").clone();
        snapshot.filesystems = (0..DISKS)
            .map(|index| tinytop_store::FilesystemSnapshot {
                filesystem: format!("/dev/sd{index}"),
                fs_type: "ext4".to_string(),
                size_bytes: 1_000,
                used_percent: 100.0,
                mount: format!("/data/{index}"),
                read_only: false,
                ..template.clone()
            })
            .collect();
        snapshot.sensors.clear();
        snapshot.gpus.clear();
        let mut settings = DashboardSettings {
            alerts: AlertSettings {
                webhook_url: format!("http://{address}/hook"),
                ..settings(1, 60, true)
            },
            ..DashboardSettings::default()
        };
        // Only the disks may fire, whatever the test machine is doing.
        snapshot.cpu.usage_percent = 0.0;
        snapshot.memory.used_percent = 0.0;
        snapshot.load.one = 0.0;
        settings.thresholds.pressure_critical = 101;
        settings.thresholds.disk_critical = 95;

        let runtime = Arc::new(AlertRuntime::new());
        runtime.process_snapshot(&settings, &snapshot, 1_000, 1_000);
        tokio::time::timeout(Duration::from_secs(10), async {
            while runtime.lock_status().sent_count < DISKS as u64 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("every disk should be reported");
        assert_eq!(runtime.lock_status().failure_count, 0);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn a_non_success_status_is_a_failure_without_the_url() {
        let (url, server) = serve_once("HTTP/1.1 500 Internal Server Error").await;
        let error = deliver(&url, &HashMap::new(), &json!({}))
            .await
            .expect_err("500 must fail");
        let _ = server.await;
        assert_eq!(error, "webhook returned HTTP 500");
    }

    #[tokio::test]
    async fn an_unreachable_receiver_fails_fast_without_leaking_the_url() {
        let error = deliver(
            "http://127.0.0.1:1/secret-path",
            &HashMap::new(),
            &json!({}),
        )
        .await
        .expect_err("connection refused");
        assert!(!error.contains("secret-path"));
    }
}
