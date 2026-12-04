# TinyTop Evolution Plan — Tracks 1–3 & Track 4 Readiness Gate

- **Status:** Tracks 1–3 COMPLETE & deployed live at `0.22.0` (2026-12-04); paused at Track 4 talk-first gate
- **Written / approved / last updated:** 2026-12-04 / 2026-12-04 / 2026-12-04
- **Dev mode:** mvp (default for a project without a `Dev mode:` line in `CLAUDE.md`)
- **Execution order:** Sequential, one phase at a time, each phase verified with `bun run check`, version-bumped, committed, tagged `checkpoint/<VERSION>`, and pushed before moving to the next. **Hard stop before Track 4** to review the Windows & macOS feasibility audit with Michel before any Track 4 implementation.

## Threat sketch (rule 14.8)

Mode: `mvp`. TinyTop is a local loopback dashboard (`127.0.0.1:4274`) with no login and no remote data ingestion.
- **What is worth protecting:** the SQLite history database (data loss and silent corruption are on the floor), dashboard availability, and outbound network safety once optional alert webhooks are added in Track 3C.
- **New/changed surfaces:**
  - Track 1: signal-driven shutdown, `VACUUM INTO` backups, unified DB path resolution (`XDG_DATA_HOME` / `TINYTOP_HISTORY_DB`), bounded `statvfs` timeouts, strict route/body limits.
  - Track 2: read-only UI filtering/sparklines and narrowed `/proc` swap scanning (no new network or write surface).
  - Track 3: read-only `/proc/diskstats` and `/proc/net/dev` parsing; schema v8 additive I/O tables; optional **off-by-default** alert webhook (`alerts.enabled = false`) with URL validation (no embedded credentials, secret headers via env var name only — same pattern as OTel ADR 0015), timeout, and failure backoff so a hung alert receiver can never stall sampling.
- **Floor items:** no data-loss path (atomic transactions, online SQLite backups, additive schema v8), no SQL built from input, no secrets persisted in `app_settings` or config exports.

---

## Track 1 — Reliability & Correctness Hardening (`0.18.0` → `0.18.3`)

Closes the verified Critical and High defects from `docs/reports/2026-10-22-full-review-defects.md` and `docs/reports/2026-11-09-full-review-findings.md`.

| Phase | Scope | Key files | Version |
|---|---|---|---|
| **1A** | **Database path parity, systemd env propagation, and WAL-safe `db backup` (`B1`, `B2`, `F-H3`, `B11`).** Make Rust default DB path honor `XDG_DATA_HOME` (matching `./tinytop` and Bun), bake quoted `TINYTOP_HISTORY_DB` / `HOST` / `PORT` into generated systemd units, switch `db backup` to online SQLite `VACUUM INTO` (safe under live WAL writes), and refuse invalid `PORT` / `HISTORY_WRITER_PORT` env vars instead of silently falling back. | `agent/crates/tinytop-agent/src/main.rs`, `tinytop`, `tests/` | `0.18.0` |
| **1B** | **Graceful `SIGTERM` shutdown + HTTP/API parity (`C-HIGH shutdown`, `C-HIGH body`, `B10`).** Handle both `SIGINT` and `SIGTERM` in `tinytop-agent serve`: abort and join background loops cleanly, flush OTel if enabled, close SQLite pools cleanly (checkpointing WAL), and return JSON 404/405 responses + explicit body size limits in both Rust and Bun; serve `/favicon.svg` on Bun (`B10`). | `agent/crates/tinytop-agent/src/writer.rs`, `src/server.ts`, tests | `0.18.1` |
| **1C** | **Collector resilience (`B6`, `B7`/`A-HIGH1`, `B9`, `A-HIGH3`).** Fix double-counted guest CPU time in both Linux Rust and Bun parsers (with non-zero guest fixture); eliminate whitespace parsing fragility for mount paths containing spaces (`B7`) and process commands containing newlines (`B9`); guard `statvfs` / disk enumeration with a wall-clock timeout and hourly warning so a hung NFS/9p mount can never freeze `collect()`. | `agent/crates/tinytop-collectors/src/linux.rs`, `src/parsers.ts`, `src/collector.ts`, tests | `0.18.2` |
| **1D** | **Atomic raw + 1-min rollup commit, promotion serialization, and accurate dry-run counts (`B3`, `B4`, `B5`).** Commit `metric_samples` and its `metric_rollups_1m` update in one transaction (`B4`), serialize rollup promotion against active writes via the writer gate (`B3`), and include `process_samples`, `fs_volume_samples`, and `fs_mount_events` in `WouldDelete` dry-run counts (`B5`). | `agent/crates/tinytop-store/src/lib.rs`, `maintenance.rs`, `settings_transfer.rs`, tests | `0.18.3` |

**Track 1 verification & deploy checkpoint:** Full `bun run check`, deploy `0.18.3` to `tinytop.service`, confirm graceful `SIGTERM` restart leaves a clean WAL and zero errors in `journalctl`.

---

## Track 2 — Live `0.17.0` UI, WSL Polish & Performance (`0.19.0` → `0.19.2`)

Addresses friction and opportunities observed directly on the live `0.17.0` host.

| Phase | Scope | Key files | Version |
|---|---|---|---|
| **2A** | **System / read-only WSL mount decluttering.** Classify read-only system/WSL internal mounts (`/mnt/wslg/*`, `/usr/lib/wsl/*`, `/usr/lib/modules/*`, `/usr/src/linux-headers-*`, `/Docker/host`, `ro` squashfs/overlay internals) and collapse them by default in the dashboard Filesystems panel behind a subtle **"Show system mounts (N)"** toggle so primary disks (`/`, `/mnt/c`, `/mnt/d`) stand out immediately. | `agent/assets/dashboard/{app.js,index.html,styles.css,ladder-rules.js}`, Bun UI tests | `0.19.0` |
| **2B** | **Per-volume disk-growth sparkline & Sampler health UI.** Add a compact trend sparkline per primary volume in the Filesystems panel (fed by schema v7 `/api/history/filesystems`) showing recent usage trajectory, and display live **Sampler health** (`lastTickDurationMs`, `lastMaintenanceDurationMs`, `lagMs`, `pollIntervalMs`) in **Settings → Info → Coverage**. | `agent/assets/dashboard/{app.js,index.html,styles.css,ladder-rules.js}`, tests | `0.19.1` |
| **2C** | **Faster per-process swap reads & test `/tmp` hygiene.** Trim `/proc/<pid>/status` overhead on busy hosts (today measured at 76 ms for 590 PIDs under load) by avoiding redundant full-table swap scans / bounding work cleanly without losing accuracy on the top-N memory ranking, and clean up `bun test` temporary `/tmp/tinytop-*` directories so tests leave zero `/tmp` clutter. | `agent/crates/tinytop-collectors/src/linux.rs`, `tests/*.test.ts` | `0.19.2` |

**Track 2 verification & deploy checkpoint:** Full `bun run check`, deploy `0.19.2` to `tinytop.service`, inspect live dashboard at `http://127.0.0.1:4274`.

---

## Track 3 — New Monitoring Capabilities (`0.20.0` → `0.22.0`)

Adds the three highest-value workstation signals while preserving TinyTop's lightweight footprint and zero-bloat philosophy.

| Phase | Scope | Key files | Version |
|---|---|---|---|
| **3A** | **Disk I/O & Network throughput (schema v8).** Read `/proc/diskstats` (read/write bytes/s & IOPS per block device) and `/proc/net/dev` (RX/TX bytes/s per non-loopback interface) in the Linux collector (delta-computed across ticks, zero subprocesses). Add additive schema v8 tables (`io_samples` / `net_samples` `WITHOUT ROWID`, pruned with L1), `/api/history` integration, compact dashboard Disk I/O & Network tiles + chart series, and OTel metrics (opt-out via existing `METRIC_REGISTRY`). Write ADR 0040 at decision time. | `tinytop-types`, `tinytop-collectors`, `tinytop-store`, `tinytop-agent`, `agent/assets/dashboard/`, docs | `0.20.0` |
| **3B** | **Grouped process view.** Add a **"Grouped"** view mode alongside **By CPU** and **By memory** in the Processes panel that rolls up processes sharing a command/application name (summing CPU %, RSS, and swap, showing instance count, with click-to-expand individual PIDs) — pure client-side grouping over stored captures plus optional collector top-group summary so live and scrubbed history both work. | `agent/assets/dashboard/{app.js,index.html,styles.css,ladder-rules.js}`, tests | `0.21.0` |
| **3C** | **Optional threshold webhook alerts.** Opt-in (`alerts.enabled = false` by default) in **Settings → Advanced / Alerts**: fires a JSON POST to a user-configured URL (e.g., Mai or a local notifier) only when a critical threshold (CPU, RAM, disk, load, pressure, or sampler lag) stays breached for `N` consecutive ticks, with configurable cooldown, recovery notification, secret header via env var only (never stored in SQLite), strict timeout, and a "Send test alert" button. Write ADR 0041 at decision time. | `tinytop-store`, `tinytop-agent`, `agent/assets/dashboard/`, docs | `0.22.0` |

**Track 3 verification & deploy checkpoint:** Full `bun run check`, deploy `0.22.0` to `tinytop.service`, verify live Disk/Net I/O charts, Grouped process view, and dry-run alert delivery.

---

## Track 4 — Windows & macOS Native Versions (**STOP & DISCUSS FIRST**)

**Hard gate:** Do **not** start implementation or cross-platform code changes for Track 4 until Tracks 1–3 are complete and we have reviewed the feasibility audit together.

When we reach Track 4, Lux will run a read-only readiness audit covering:
1. **What already exists in the repo:** `agent/crates/tinytop-collectors/src/{common.rs,windows.rs,macos.rs,gpu/}`, `tinytop.ps1` + `tinytop.cmd` (ADR 0011), and `.github/workflows/build-binaries.yml` (native Windows & macOS GitHub runners).
2. **Known gaps & bugs to fix first:** `B8` / `A-HIGH2` (`common.rs` `SysinfoCollector` still rebuilds the CPU list every tick and sleeps 120 ms < 200 ms), per-process swap & ranks on Windows/macOS, Disk/Net I/O parity from Track 3A, Windows Service / macOS `launchd` install/upgrade UX, and native packaging (Scoop / winget / Homebrew / signed binaries).
3. **Build & test strategy:** What can be cross-checked locally from Linux (`cargo check --target ...`) vs what requires GitHub Actions runners (`windows-latest`, `macos-14`) or testing directly on your Windows host side of WSL2.

Then we discuss trade-offs and decide whether to proceed and in what scope.
