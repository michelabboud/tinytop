# ADR 0041: Optional Local Threshold Webhook Alerts

- **Status:** Accepted
- **Date:** 2026-12-04
- **Related:** `docs/plans/2026-12-04-tinytop-evolution-plan.md` (Track 3C), ADR 0025 (Optional OpenTelemetry export), ADR 0034 (Settings form integrity)

## Context

TinyTop already evaluates warn and critical thresholds for CPU, memory, root filesystem, load, and PSI pressure in `DashboardSettings.thresholds`, and highlights breaches in the dashboard UI. Operators running TinyTop on a local workstation or homelab server sometimes want a lightweight push notification (e.g. local ntfy, Gotify, Discord/Slack bridge, or a local automation hook) when a metric stays critical for several consecutive ticks — without pulling in an external Prometheus/Alertmanager stack.

At the same time, TinyTop's core contract must remain unchanged:
1. Local-first and silent by default (`alerts.enabled = false`).
2. No secrets stored in SQLite, exported in `config export`, or echoed in error messages/logs.
3. A slow, unreachable, or erroring webhook endpoint must never stall the collector tick loop.

## Decision

1. **Settings block (`alerts` in `DashboardSettings`):**
   - `enabled: bool` (default `false`)
   - `webhookUrl: String` (default `""`; when `enabled` is `true` or non-empty, must be an `http://` or `https://` URL with a host and without embedded credentials, whitespace, or control characters)
   - `headersEnvVar: String` (default `"TINYTOP_ALERT_WEBHOOK_HEADERS"`, must match `^[A-Z][A-Z0-9_]*$`; parsed with the same `key=value` percent-decoded format as `otel.headersEnvVar`)
   - `consecutiveTicks: i64` (default `3`, range `1..=60`)
   - `cooldownSec: i64` (default `300`, range `30..=86400`)
   - `notifyRecovery: bool` (default `true`)
   - Older settings documents without `alerts` preserve persisted settings or fall back to defaults.

2. **Threshold evaluation & anti-spam state machine (`tinytop-agent/src/alerts.rs`):**
   - Evaluates CPU %, memory %, root filesystem %, load %, and max PSI `some` avg10 against existing `settings.thresholds.*Critical` values.
   - Emits a `"critical"` event only after `consecutiveTicks` consecutive ticks at or above the critical threshold, then suppresses repeat notifications for that metric for `cooldownSec`.
   - Emits a single `"recovery"` event (when `notifyRecovery` is `true`) once a previously firing metric drops below its critical threshold.

3. **Bounded, non-blocking webhook delivery & test endpoint:**
   - Webhook POSTs run asynchronously off the collection loop with a strict 3 s connect timeout, 5 s total request timeout, and bounded concurrency (`MAX_IN_FLIGHT_ALERT_DELIVERIES = 4`) so an unreachable target cannot stall collection or accumulate unbounded tasks.
   - Secret header values loaded from `alerts.headersEnvVar` are stripped/sanitized before any error is stored in `AlertStatus` or logged.
   - `POST /api/alerts/test` validates the currently saved `alerts` configuration and delivers a `"test"` event synchronously (within the 5 s timeout), returning structured JSON delivery status.
   - Live read-only delivery counters and sanitized `lastError` are exposed under `alerts` in `/api/history/coverage`.

4. **Dashboard UI (`Settings → General → Thresholds`):**
   - Renders a capability-gated **Webhook alerts** fieldset right beneath **Alert thresholds** with all six controls registered in `daemonSettingsControlManifest()` (ADR 0034) plus a **Send test alert** button.

## Dependency Vetting (Rule 1.5)

- **Crate:** `reqwest` pinned to `=0.13.4` (`default-features = false, features = ["rustls"]`) as a direct dependency of `tinytop-agent`.
- **Vetting (2026-12-04):**
  - **Version & lock impact:** `reqwest 0.13.4` is already present in `agent/Cargo.lock` as a transitive dependency of `opentelemetry-otlp = "=0.32.0"` (`reqwest-client`, `reqwest-rustls`). Promoting it to a direct dependency adds **zero** new transitive crates to `agent/Cargo.lock`.
  - **Latest stable & health:** `reqwest` is actively maintained on the `0.13.x` series (latest `0.13.5`) with broad ecosystem adoption.
  - **Security advisories:** Live web check against RustSec (2026-12-04) shows no direct RustSec advisories against `reqwest 0.13.x`; TLS is provided by `rustls` (already used by OTLP export) rather than linking OpenSSL.
  - **Alternatives weighed:** Hand-rolling HTTP/1.1 + TLS over `tokio::net::TcpStream` would either omit HTTPS webhooks or pull in `tokio-rustls` directly; reusing the already-compiled `reqwest` client gives full HTTP/HTTPS + timeout support at zero lockfile cost.

## Consequences

- Operators get optional push notifications with zero new storage tables, zero schema bump (stays v8), and zero new transitive crates.
- Default behavior is completely unchanged (`alerts.enabled = false`, zero outbound network calls).
