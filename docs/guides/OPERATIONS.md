# Operations Guide

This guide covers day-to-day runtime checks, process management, SQLite inspection, backup, reset, and troubleshooting.

## Command Center

Use the single `tinytop` CLI across Linux, WSL, macOS, and Windows:

```bash
tinytop --help
tinytop status              # or: tinytop doctor [--json]
tinytop service status
tinytop service logs
tinytop --llm-guide
tinytop skill status        # or: tinytop integration status
tinytop db stats --json
```

Native OS login services (`systemd --user` on Linux/WSL, `launchd` LaunchAgent on macOS, zero-admin per-user Scheduled Task on Windows) are managed directly by `tinytop service render|install|uninstall|start|stop|restart|status|logs` without any Bash or PowerShell wrapper scripts.

## Runtime Processes

TinyTop runs as one Rust daemon binary (`tinytop` / `tinytop.exe`):

- Linux / WSL / macOS daemon: `tinytop serve` on `127.0.0.1:4274`
- Native Windows daemon: `tinytop.exe serve` on `127.0.0.1:4275`
- Headless / restricted runs: pass `--no-mcp`, `--no-api` (dashboard-only mode), and/or `--no-dashboard` (or set `TINYTOP_DISABLE_MCP=1`, `TINYTOP_DISABLE_API=1`, `TINYTOP_DISABLE_DASHBOARD=1`).

Check listeners:

```bash
ss -ltnp '( sport = :4274 or sport = :4276 )'
```

Check health:

```bash
curl -fsS http://127.0.0.1:4274/health
```

The health and version responses include daemon OS, executable path, bind host/port, SQLite path, and active `interfaces` flags (`mcpEnabled`, `externalApiEnabled`, `dashboardEnabled`, `cliDisableMcp`, `cliDisableApi`). Check the exact running runtime and product version:

```bash
tinytop status
curl -fsS http://127.0.0.1:4274/api/version
```

## Start And Stop

Start the foreground runtime. The command center auto-selects the Rust collector/dashboard daemon when a Rust binary or Cargo is available:

```bash
./tinytop start
```

Force Rust or legacy Bun explicitly:

```bash
TINYTOP_RUNTIME=rust ./tinytop start
TINYTOP_RUNTIME=legacy ./tinytop start
```

Start Bun split mode:

```bash
./tinytop start:split
```

Stop foreground processes:

```bash
./tinytop stop
```

`Ctrl-C` in the foreground terminal still works for interactive runs.

Stop systemd services when installed:

```bash
./tinytop systemd stop
```

On Windows:

```powershell
.\tinytop.cmd start
.\tinytop.cmd status
.\tinytop.cmd stop
```

Windows service commands:

```powershell
.\tinytop.cmd service install
.\tinytop.cmd service start
.\tinytop.cmd service status
.\tinytop.cmd service stop
```

`service install` and `service uninstall` require PowerShell running as Administrator.

## Verification Commands

```bash
./tinytop check
git diff --check
```

Expected `./tinytop check` behavior:

1. Runs `bun run check`, which runs `bun run check:bun` and `bun run check:rust`.
2. Builds the browser dashboard bundle.

Runtime-specific setup verification:

- `bun run check:bun` runs Bun tests plus `src/server.ts --check` and `legacy/bun-collector.ts --check`.
- `bun run check:rust` runs Rust formatting and workspace tests through Cargo.
- Rust release-binary setup uses `./tinytop rust collect` as a binary smoke check after installing the release asset.

## SQLite Path

Default:

```text
~/.local/share/tinytop/history.sqlite
```

Sidecar files while WAL is active:

```text
history.sqlite-wal
history.sqlite-shm
```

Override:

```bash
TINYTOP_HISTORY_DB=/path/to/history.sqlite ./tinytop rust serve
```

## Inspect SQLite

Using the command center:

```bash
./tinytop db stats
```

Integrity check:

```bash
./tinytop db check
```

`./tinytop db stats|check|vacuum` uses the Rust collector binary first, falls back to Cargo
when a release binary is unavailable, and uses Bun only as the final fallback.

## Backup History

Create a consistent, standalone SQLite backup (safe even while the daemon is running in WAL mode) using:

```bash
tinytop db backup /path/to/history-backup.sqlite --json
```

`tinytop db backup` uses SQLite's online `VACUUM INTO`, verifies the written copy with `PRAGMA integrity_check`, and refuses to overwrite an existing file.

New Unix data directories request mode `0700`. New databases, backups and local exports request `0600`. Review existing permissions separately. Upgrading leaves existing files, parent directories and database sidecars under their current access policy.

Manual backups and migration pre-images need hard links on their destination filesystem. TinyTop stages each copy privately on that filesystem and verifies it before linking it into place. For a manual backup to a volume without hard links, choose a local destination that supports them and transfer the verified file separately. For a migration failure, keep the original database and any verified pre-image intact. If directory sync fails after publication, the verified file may already exist and its durability is uncertain. Check storage health and preserve that file under a separate name before retrying. Never remove an existing backup just to make a retry pass.

## Reset History

Stop the daemon, dashboard, or collector first. Move current files aside:

```bash
./tinytop db backup
./tinytop db reset --yes
```

Start the app again:

```bash
./tinytop rust serve
```

The Rust daemon or legacy Bun collector will create a fresh database.

## Port Conflicts

Symptom:

```text
Failed to start server
```

Check:

```bash
ss -ltnp '( sport = :4274 or sport = :4276 )'
```

Fix:

- Stop the stale daemon, dashboard, or collector process if it belongs to this project.
- Or run with alternate ports:

```bash
PORT=4284 ./tinytop rust serve
```

If changing standing ports, update `~/.config/fleet/ports/tinytop.toml` and README documentation.

## Dashboard Starts But History Is Empty

Check daemon health:

```bash
curl -fsS http://127.0.0.1:4274/health
curl -fsS http://127.0.0.1:4274/api/version
```

Check public history proxy:

```bash
curl -fsS 'http://127.0.0.1:4274/api/history?limit=3&window_seconds=300'
curl -fsS http://127.0.0.1:4274/api/history/coverage
curl -fsS 'http://127.0.0.1:4274/api/history/points?source=rollup&limit=5'
curl -fsS 'http://127.0.0.1:4274/api/history/markers?limit=5'
```

Check the database:

```bash
./tinytop db stats
```

If the daemon is healthy but the count is zero, wait a few seconds or call:

```bash
./tinytop token --header | curl -fsS http://127.0.0.1:4274/snapshot/collect -H @-
```

Forced collection writes history, so the Rust daemon requires the settings token even though this compatibility route uses GET. A supplied Origin must also pass the write Origin check. Read `/api/snapshot` or `/snapshot/latest` without a settings token when you only need the latest collected sample.

The dashboard asks for the settings token once per loaded page that performs a protected action. Reloading asks again; the token stays in page memory and is never saved to browser storage. Older dashboards cached `tinytop.settingsToken` in local storage. The current page removes only that obsolete entry. If its browser console reports that removal was blocked, clear site data for the exact TinyTop origin in browser settings; this manual step also resets that origin's interface preferences. Other host names or ports are separate origins and need their own cleanup.

## Browser Shows Old UI

The server sends `cache-control: no-store`, but browser state can still preserve settings. The Rust daemon embeds dashboard assets into the `tinytop` binary, so CSS or JavaScript changes require rebuilding (`cargo build --release --manifest-path agent/Cargo.toml -p tinytop-agent`) and restarting the daemon before the browser can receive those embedded assets.

Try:

- hard refresh the page
- switch theme or graph mode to confirm JS is live
- check the sidebar version line or `curl -fsS http://127.0.0.1:4274/api/version`
- check the settings API with `curl -fsS http://127.0.0.1:4274/api/settings`
- inspect `/app.js` response timestamp through browser dev tools if needed

## Daemon Fails To Start

Check:

```bash
./tinytop check
```

Common causes:

- port `4274` already in use
- legacy split mode: port `4276` already in use
- SQLite directory not writable
- invalid `TINYTOP_HISTORY_DB` path

## Data Growth

The Rust daemon prunes raw SQLite rows according to `retentionHours` from `/api/settings` after successful collection or settings updates. It also maintains one-minute rollups in `metric_rollups_1m`, prunes them according to `rollupRetentionDays`, records daemon timeline events in `app_events`, and reports target DB budget usage from `targetDatabaseBytes`.

The dashboard's selected timestamp range and browser rendering cap control what is loaded and drawn; those read windows are separate from database pruning.

Legacy Bun split mode keeps raw SQLite rows until you manually archive or reset the database.

Monitor database size:

```bash
./tinytop db stats
curl -fsS http://127.0.0.1:4274/api/history/coverage
```

Archive or reset history manually when you need to force cleanup outside the configured Rust retention window. SQLite file size may not shrink immediately after pruning until a vacuum runs, so compare `databaseBytes`, `databaseBudgetPercent`, and the configured budget rather than assuming deleted rows instantly return disk space.
