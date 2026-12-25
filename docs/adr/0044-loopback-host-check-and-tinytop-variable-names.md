# ADR 0044: Loopback host check and TinyTop-only variable names

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amends:** [0041](0041-optional-local-threshold-webhook-alerts.md) (the `headersEnvVar` rule), [0015](0015-opentelemetry-metrics-push-export.md) (the `headersEnvVar` rule)

## Context

The daemon listens on loopback and answers without a login, so two of its inputs need a narrower contract.

- `Host` was only checked indirectly, through the `Origin` check on `/mcp`. The other routes accepted any name.
- Five settings hold the name of an environment variable that carries a credential, and any upper-case name was accepted. The settings also hold the address the credential is sent to, so a single settings document described both ends.

## Decision

1. **Host check on every route.** One middleware answers `403` unless `Host` is `localhost`, a loopback address, or a name the operator listed. Every `Host` value must pass. A request without `Host` passes, because browsers always send one.
2. **Origin check on writes.** A request other than `GET`, `HEAD` or `OPTIONS` that carries an `Origin` must come from an allowed host, and the refusal names that origin. `/mcp` keeps its own, stricter check as well. The check compares host names and ignores the port, so a page from another program on `localhost` passes it. That is acceptable because this check only has to keep other websites out: changing settings also needs the settings token (ADR 0046), `/mcp` is read-only, and `localhost` ports are not names that a website can take.
3. **An explicit list for proxies.** `--allowed-host NAME` (repeatable) and `TINYTOP_ALLOWED_HOSTS` (comma-separated) add host names. They take plain names, never URLs, ports or wildcards. `--allow-remote` skips both checks, because the operator has then chosen to answer under any name.
4. **`TINYTOP_*` only.** `alerts.headersEnvVar`, `otel.headersEnvVar`, `export.s3AccessKeyEnv`, `export.s3SigningKeyEnv` and `export.azureSasEnv` must match `^TINYTOP_[A-Z0-9_]+$`. All defaults already do. The rule lives in `tinytop-store/src/env_names.rs` and is mirrored in `ladder-rules.js`.
5. **Old documents still load.** A stored name outside the prefix is replaced by the default when settings are read, and the daemon logs the field, the old name and the name in use at startup. The next save stores the accepted name. An import that carries such a name is refused with the field's message.

## Alternatives rejected

- **Reject stored names on read.** Settings are read at startup and on every tick, so an older document would keep the daemon from starting.
- **Keep honouring stored names and refuse only new ones.** The daemon would still read a variable outside its prefix, and nothing would prompt the operator to move it.
- **Trust `X-Forwarded-Host`.** Any client can send it.
- **Reuse `--allow-remote` for proxies.** It also permits non-loopback binds and turns the check off for every name.

## Consequences

- Anyone who saved a custom variable name has to move the value to a `TINYTOP_` variable. Until then, S3 and Azure exports fail with a message that names the variable that is not set. Alerts and OpenTelemetry metrics are still sent, but without their headers, because a receiver that needs none is a normal setup; a receiver that does need them refuses them. While a stored name is replaced and the replacement is not set, the `alerts` and `otel` blocks of `/api/history/coverage` say so in `headersNote`, and Settings shows it. The note ends with the next save, which stores the accepted name.
- A reverse proxy in front of a dashboard that changes settings needs its public name listed, whatever `Host` it sends, because the browser's `Origin` carries that name. A proxy that sends the upstream address as `Host`, which is nginx's default, works without the list for reading only.
- No new dependency.
