//! Optional local threshold webhook alerts (ADR 0041).
//!
//! Off by default. The evaluator is a pure state machine over per-metric
//! readings; delivery is a bounded, non-blocking HTTP POST that can never stall
//! the collection tick. Secret header values come only from the daemon
//! environment and are never stored, exported, logged or echoed in errors.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value as JsonValue, json};
use tinytop_store::{
    AlertSettings, DashboardSettings, DashboardThresholds, HistoryAlertCoverage, SystemSnapshot,
    load_percent,
};
use tokio::sync::Semaphore;

use crate::otel::parse_otlp_headers;

pub(crate) const MAX_IN_FLIGHT_DELIVERIES: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_ERROR_CHARS: usize = 200;
const MS_PER_SEC: i64 = 1_000;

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
    pub value: f64,
    pub threshold: f64,
    pub at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Reading {
    pub metric: &'static str,
    pub value: Option<f64>,
    pub critical: f64,
}

/// Critical-level readings for every metric the alert evaluator watches.
pub(crate) fn readings_from(
    snapshot: &SystemSnapshot,
    thresholds: &DashboardThresholds,
) -> Vec<Reading> {
    let root_used = snapshot
        .filesystems
        .iter()
        .find(|filesystem| filesystem.mount == "/")
        .map(|filesystem| filesystem.used_percent);
    let pressure = [
        &snapshot.pressure.cpu,
        &snapshot.pressure.memory,
        &snapshot.pressure.io,
    ]
    .iter()
    .filter_map(|group| group.some.as_ref().map(|line| line.avg10))
    .fold(None, |best: Option<f64>, value| {
        Some(best.map_or(value, |current| current.max(value)))
    });
    vec![
        Reading {
            metric: "cpu",
            value: Some(snapshot.cpu.usage_percent),
            critical: thresholds.cpu_critical as f64,
        },
        Reading {
            metric: "memory",
            value: Some(snapshot.memory.used_percent),
            critical: thresholds.memory_critical as f64,
        },
        Reading {
            metric: "disk",
            value: root_used,
            critical: thresholds.disk_critical as f64,
        },
        Reading {
            metric: "load",
            value: Some(load_percent(snapshot)),
            critical: thresholds.load_critical as f64,
        },
        Reading {
            metric: "pressure",
            value: pressure,
            critical: thresholds.pressure_critical as f64,
        },
    ]
}

#[derive(Debug, Default, Clone)]
struct MetricState {
    consecutive: i64,
    firing: bool,
    last_fired_ms: Option<i64>,
}

/// Consecutive-tick, cooldown and recovery gating. Pure: no clock, no I/O.
#[derive(Debug, Default)]
pub(crate) struct AlertEvaluator {
    metrics: HashMap<&'static str, MetricState>,
}

impl AlertEvaluator {
    pub(crate) fn reset(&mut self) {
        self.metrics.clear();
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
            let state = self.metrics.entry(reading.metric).or_default();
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
                    events.push(AlertEvent {
                        kind: AlertKind::Critical,
                        metric: reading.metric,
                        value,
                        threshold: reading.critical,
                        at_ms: now_ms,
                    });
                }
            } else {
                state.consecutive = 0;
                if state.firing {
                    state.firing = false;
                    if settings.notify_recovery {
                        events.push(AlertEvent {
                            kind: AlertKind::Recovery,
                            metric: reading.metric,
                            value,
                            threshold: reading.critical,
                            at_ms: now_ms,
                        });
                    }
                }
            }
        }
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
        }
    }

    /// Evaluate one tick and hand any events to bounded background delivery.
    /// Never awaits the network: a hung receiver cannot delay collection.
    pub(crate) fn process_snapshot(
        self: &Arc<Self>,
        settings: &DashboardSettings,
        snapshot: &SystemSnapshot,
        now_ms: i64,
    ) {
        let events = {
            let mut evaluator = self
                .evaluator
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let readings = readings_from(snapshot, &settings.thresholds);
            evaluator.evaluate(&settings.alerts, &readings, now_ms)
        };
        for event in events {
            let Ok(permit) = Arc::clone(&self.in_flight).try_acquire_owned() else {
                self.record_failure(now_ms, "alert dropped: too many deliveries in flight");
                continue;
            };
            let runtime = Arc::clone(self);
            let url = settings.alerts.webhook_url.clone();
            let env_var = settings.alerts.headers_env_var.clone();
            let hostname = snapshot.identity.hostname.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let payload = alert_payload(&event, &hostname);
                let result = match load_headers(&env_var, |name| std::env::var(name).ok()) {
                    Ok(headers) => deliver(&url, &headers, &payload).await,
                    Err(error) => Err(error),
                };
                match result {
                    Ok(_) => runtime.record_success(event.at_ms),
                    Err(error) => {
                        eprintln!("tinytop: alert delivery failed: {error}");
                        runtime.record_failure(event.at_ms, &error);
                    }
                }
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeliveryOutcome {
    pub http_status: u16,
    pub duration_ms: u64,
}

pub(crate) fn alert_payload(event: &AlertEvent, hostname: &str) -> JsonValue {
    let message = match event.kind {
        AlertKind::Critical => format!(
            "TinyTop {hostname}: {} is critical at {:.1}% (threshold {:.0}%)",
            event.metric, event.value, event.threshold
        ),
        AlertKind::Recovery => format!(
            "TinyTop {hostname}: {} recovered to {:.1}% (threshold {:.0}%)",
            event.metric, event.value, event.threshold
        ),
        AlertKind::Test => format!("TinyTop {hostname}: test alert"),
    };
    json!({
        "source": "tinytop",
        "kind": event.kind.as_str(),
        "metric": event.metric,
        "value": event.value,
        "threshold": event.threshold,
        "host": hostname,
        "timestampMs": event.at_ms,
        "message": message,
        "text": message,
    })
}

pub(crate) fn test_event(now_ms: i64) -> AlertEvent {
    AlertEvent {
        kind: AlertKind::Test,
        metric: "test",
        value: 0.0,
        threshold: 0.0,
        at_ms: now_ms,
    }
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
        vec![Reading {
            metric: "cpu",
            value,
            critical: 90.0,
        }]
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
            Reading {
                metric: "cpu",
                value: Some(95.0),
                critical: 90.0,
            },
            Reading {
                metric: "memory",
                value: Some(10.0),
                critical: 90.0,
            },
        ];
        let events = evaluator.evaluate(&s, &readings, 0);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].metric, "cpu");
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
