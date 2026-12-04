# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) and other AI coding assistants when working in this repository.

## What this is

TinyTop is a standalone local workstation monitoring dashboard for **Linux, WSL2, macOS (Apple Silicon & Intel), and Windows (`x86_64`)**. It ships as a **single Rust daemon (`tinytop-agent`)** that serves an embedded browser dashboard, collects native host telemetry (CPU, RAM, swap, load, Disk/Network I/O, GPU, filesystems, processes, PSI pressure, opt-in thermals), stores multi-tier history in SQLite (schema v8), exposes HTTP JSON APIs and a stateless **MCP `2026-07-28`** server (`/mcp` + stdio `tinytop-agent mcp`) over loopback (`127.0.0.1:4274`, Windows `4275`), and optionally dispatches threshold webhooks or OTLP metrics.

`main` is **pure Rust** — the archived legacy Bun/TypeScript runtime lives on the `legacy/bun` git branch and is no longer maintained on `main`. Read `ARCHITECTURE.md` for topology, data flow, and API contracts.

### Embedded dashboard assets

`agent/assets/dashboard/` is the single dashboard source (`index.html`, `styles.css`, `app.js`, `ladder-rules.js`, `favicon.svg`, `vendor/echarts.min.js`). The Rust agent embeds all 6 assets at compile time (`include_bytes!`), tracked by `agent/crates/tinytop-agent/build.rs` (`cargo:rerun-if-changed` + `dashboardAssetsSha256` on `/api/version`). Rebuild `tinytop-agent` after editing dashboard assets (or pass `--public-dir` during development).

## Commands

### Build / run / test

```bash
# Rust workspace (authoritative runtime + backend tests)
cargo test --manifest-path agent/Cargo.toml --workspace
cargo clippy --manifest-path agent/Cargo.toml --workspace --all-targets -- -D warnings
cargo fmt --manifest-path agent/Cargo.toml --all -- --check
cargo run  --manifest-path agent/Cargo.toml -p tinytop-agent -- collect --json
cargo run  --manifest-path agent/Cargo.toml -p tinytop-agent -- serve
cargo run  --manifest-path agent/Cargo.toml -p tinytop-agent -- mcp

# Dashboard UI, CLI wrapper, installer, packaging & version tests (Node 22+ native, zero deps)
node --test tests/*.test.ts

# Cross-platform runtime QA smoke suite against a compiled binary
python3 scripts/ci-runtime-qa.py agent/target/release/tinytop-agent
```

### Operator commands

```bash
./tinytop help | doctor | status | logs
./tinytop start | stop | restart
./tinytop mcp
./tinytop rust build | install-binary | collect | serve
./tinytop systemd install --now | start | stop    # Linux / WSL
./tinytop launchd install --now | start | stop    # macOS
./tinytop db stats | backup | check
```

Windows uses `.\tinytop.cmd` / `.\tinytop.ps1` (per-user Scheduled Task, port `4275`). Changes to `tinytop`, `tinytop.ps1`, or `install.sh` should be verified with `node --test tests/*.test.ts`.

## Crate / module map

| Path | Role |
| --- | --- |
| `agent/crates/tinytop-types` | Shared snapshot structs matching the dashboard JSON contract |
| `agent/crates/tinytop-collectors` | Native OS collectors (`linux-collector` default; `windows-collector` DXGI+PDH; `macos-collector` IOKit) |
| `agent/crates/tinytop-store` | SQLx SQLite v8 store (L1–L4 retention ladder, rollups, archives, settings, alerts/OTel config) |
| `agent/crates/tinytop-agent` | CLI + daemon: sampler, HTTP API, embedded dashboard, MCP `2026-07-28` (`mcp.rs`), alerts (`alerts.rs`), OTLP (`otel.rs`), port check |
| `agent/assets/dashboard/` | Embedded web dashboard (ECharts, 5 themes, Settings dialog) |
| `skills/tinytop/SKILL.md` | Agent Skill teaching AI harnesses how to query TinyTop via MCP, HTTP API, or CLI |

## Conventions specific to this repo

- **Dependencies are pinned to exact versions** in `agent/Cargo.toml` (`=x.y.z`). Vet new dependencies in `docs/reports/`.
- **Architecture decisions are recorded as ADRs** in `docs/adr/`. Supersede, never edit, an existing ADR.
- **Loopback-only by default**: `serve` refuses non-loopback binds unless `--allow-remote` or `TINYTOP_ALLOW_REMOTE=1` is explicitly passed; `/mcp` enforces loopback `Origin` checks.
- **Version single source of truth**: `VERSION` must match all four `agent/crates/*/Cargo.toml`, `tinytop`, `tinytop.ps1`, `packaging/`, and the newest `CHANGELOG.md` entry (`tests/version-consistency.test.ts` enforces this).
