# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) and other AI coding assistants when working in this repository.

## What this is

TinyTop is a standalone local workstation monitoring dashboard for **Linux, WSL2, macOS (Apple Silicon & Intel), and Windows (`x86_64`)**. It ships as a **single Rust binary (`tinytop`)** that serves an embedded browser dashboard, collects native host telemetry (CPU, RAM, swap, load, Disk/Network I/O, GPU, filesystems, processes, PSI pressure, opt-in thermals), stores multi-tier history in SQLite (schema v8), manages OS login services (`systemd` / `launchd` / Windows Scheduled Task), exposes HTTP JSON APIs and a stateless **MCP `2026-07-28`** server (`/mcp` + stdio `tinytop mcp`) over loopback (`127.0.0.1:4274`, Windows `4275`), and optionally dispatches threshold webhooks or OTLP metrics.

`main` is **pure Rust** with zero Bash or PowerShell wrappers — the archived legacy Bun/TypeScript runtime and shell wrappers live on the `legacy/bun` git branch. Read `ARCHITECTURE.md` for topology, data flow, and API contracts.

### Embedded dashboard assets

`agent/assets/dashboard/` is the single dashboard source (`index.html`, `styles.css`, `app.js`, `ladder-rules.js`, `favicon.svg`, `vendor/echarts.min.js`). The Rust agent embeds all 6 assets at compile time (`include_bytes!`), tracked by `agent/crates/tinytop-agent/build.rs` (`cargo:rerun-if-changed` + `dashboardAssetsSha256` on `/api/version`). Rebuild `tinytop` after editing dashboard assets (or pass `--public-dir` during development).

## Commands

### Build / run / test

```bash
# Rust workspace (authoritative runtime + backend tests)
cargo test --manifest-path agent/Cargo.toml --workspace
cargo clippy --manifest-path agent/Cargo.toml --workspace --all-targets -- -D warnings
cargo fmt --manifest-path agent/Cargo.toml --all -- --check
cargo run  --manifest-path agent/Cargo.toml -p tinytop -- collect --json
cargo run  --manifest-path agent/Cargo.toml -p tinytop -- serve
cargo run  --manifest-path agent/Cargo.toml -p tinytop -- mcp

# Dashboard UI, CLI wrapper, installer, packaging & version tests (Node 22+ native, zero deps)
node --test tests/*.test.ts

# Cross-platform runtime QA smoke suite against a compiled binary
python3 scripts/ci-runtime-qa.py agent/target/release/tinytop
```

### Native CLI commands

```bash
tinytop serve [--auto-port] [--no-mcp] [--no-api] [--no-dashboard]
tinytop service render|install|uninstall|start|stop|restart|status|logs [--now]
tinytop status | doctor [--json]
tinytop --llm-guide [--full] [--json]
tinytop skill status | install <target|all> | uninstall <target|all> | print
tinytop mcp
tinytop collect --json
tinytop port check --pick-free --json
tinytop db stats | backup | check
```

## Crate / module map

| Path | Role |
| --- | --- |
| `agent/crates/tinytop-types` | Shared snapshot structs matching the dashboard JSON contract |
| `agent/crates/tinytop-collectors` | Native OS collectors (`linux-collector` default; `windows-collector` DXGI+PDH; `macos-collector` IOKit) |
| `agent/crates/tinytop-store` | SQLx SQLite v8 store (L1–L4 retention ladder, rollups, archives, settings, `interface_settings.rs`, alerts/OTel config) |
| `agent/crates/tinytop-link` | Protocol and sending loop for reporting to a hub (`tinytop hub`, ADR 0048). Has its own version |
| `agent/crates/tinytop-agent` | CLI + daemon: sampler, HTTP API + dashboard-only gate (`writer.rs`), MCP `2026-07-28` (`mcp.rs`), native service manager (`service.rs`), skill installer (`skill.rs`), ANSI/plain help (`help.rs`), `--llm-guide` (`llm_guide.rs`), alerts (`alerts.rs`), OTLP (`otel.rs`) |
| `agent/assets/dashboard/` | Embedded web dashboard (ECharts, 6 themes including Thermal FLIR, 5-mode Thermals suite, Settings dialog) |
| `skills/tinytop/SKILL.md` | Agent Skill teaching AI harnesses how to query TinyTop via MCP, HTTP API, or CLI |

## Conventions specific to this repo

- **Dependencies are pinned to exact versions** in `agent/Cargo.toml` (`=x.y.z`). The one exception is `agent/crates/tinytop-link`, whose own `Cargo.toml` states ranges: it is a library that a hub uses too, and two different exact pins of one crate can't be in the same program (ADR 0048). Vet new dependencies in `docs/reports/`.
- **Architecture decisions are recorded as ADRs** in `docs/adr/`. Supersede, never edit, an existing ADR.
- **Loopback-only by default**: `serve` refuses non-loopback binds unless `--allow-remote` or `TINYTOP_ALLOW_REMOTE=1` is explicitly passed; every route checks `Host` against loopback names plus `--allowed-host` / `TINYTOP_ALLOWED_HOSTS` (ADR 0044), and `/mcp` enforces loopback `Origin` checks.
- **Settings changes over HTTP need a token**: routes that write settings or send test messages sit behind `require_settings_token` (`X-TinyTop-Token`, printed by `tinytop token`, ADR 0046); a new write route needs the same layer
- **Version single source of truth**: `VERSION` must match `agent/Cargo.toml` (`tinytop`), `tinytop-types`, `tinytop-collectors` and `tinytop-store` under `agent/crates/`, `package.json`, `packaging/`, and the newest `CHANGELOG.md` entry (`tests/version-consistency.test.ts` enforces this, along with `agent/assets/SKILL.md` matching `skills/tinytop/SKILL.md`). `tinytop-link` has its own version: raise it, and the `=x.y.z` for it in `agent/Cargo.toml`, when its source or manifest changes after a release. `scripts/publish-crates.sh` publishes the crates in order, skips versions that are already on crates.io, and stops if a skipped one differs from this checkout.
