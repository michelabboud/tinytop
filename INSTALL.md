# Install

This guide covers local installation, configuration, startup, verification, upgrade, and uninstall for TinyTop.

## Recommended Install

### One-Line Installer (Linux, WSL2 & macOS)

Install the latest SHA-256 verified Rust binary directly from GitHub Releases without cloning the repository:

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh
```

To also install and start the user-level background service (`systemd --user` on Linux/WSL, `launchd` LaunchAgent on macOS):

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh -s -- --service
```

### Repository Command Center

Use the root command center first:

```bash
./tinytop help
./tinytop doctor
./tinytop setup
```

For the default no-Bun persistent runtime, install a Rust collector binary and then install the Rust collector/dashboard user service:

```bash
./tinytop rust install-binary
./tinytop systemd install --rust
./tinytop systemd start
```

If a release binary is not available for your platform, compile locally:

```bash
./tinytop install-rust --print-only
./tinytop rust build
./tinytop systemd install --rust
```

`./tinytop setup` is still available for source/development installs after Bun is installed. It launches the Bun setup wizard with `bun run setup`, asks whether to install the Rust collector or the legacy Bun collector, and asks Rust users whether to use a GitHub release binary or a local Cargo compile.

Wizard verification follows the selected collector. Rust release-binary installs run a Rust binary smoke check, Rust compile installs run Rust fmt/tests, and legacy Bun installs run only Bun dashboard/collector checks.

## Requirements

- Linux or WSL2 for the default verified Bash/systemd path
- Windows for the native PowerShell/Rust preview path
- A shell with access to `/proc` when using the Linux/WSL collector
- Loopback ports `4274` and `4276` available unless overridden
- Rust collector binary from a TinyTop GitHub release, or Rust `1.95.0` or newer to compile locally
- Optional for development and the Bun wizard: Bun matching the repo package manager line, `bun@1.3.11`

If Bun is missing, TinyTop can print or run the official installer:

```bash
./tinytop install-bun --print-only
./tinytop install-bun --yes
```

Official Bun install docs:

```text
https://bun.sh/docs/installation
```

## Clone The Repo

Replace `<repo-url>` with the published repository URL:

```bash
git clone <repo-url> tinytop
cd tinytop
```

For an existing local checkout:

```bash
cd /path/to/tinytop
```

## Windows Install

Windows uses `tinytop.cmd` or `tinytop.ps1` instead of the Bash command center. Prefer the `.cmd` wrapper on systems where PowerShell scripts are disabled:

```powershell
.\tinytop.cmd help
.\tinytop.cmd doctor
.\tinytop.cmd rust install-binary
```

If you call the PowerShell script directly and script execution is disabled, use a process-scoped bypass for only the current shell:

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
.\tinytop.ps1 help
```

If the release does not contain a Windows `.exe` yet, compile locally:

```powershell
.\tinytop.cmd rust build
```

Start the Rust collector/dashboard daemon:

```powershell
.\tinytop.cmd start
.\tinytop.cmd status
.\tinytop.cmd logs
```

Install as a Windows service from an elevated PowerShell session:

```powershell
.\tinytop.cmd service install
.\tinytop.cmd service start
```

The PowerShell command center checks elevation before `service install`, `start`, `stop`, `restart`, and `uninstall`. If the shell is interactive but not elevated, it asks for confirmation before attempting the service action; non-interactive non-elevated service mutations fail with Administrator guidance.

Native Windows defaults to `http://127.0.0.1:4275` so it can run beside a WSL/Linux TinyTop daemon on `http://127.0.0.1:4274`. `/health` and `/api/version` report the daemon OS, executable path, bind port, and SQLite path so you can tell which side is serving the dashboard.

See [docs/guides/WINDOWS.md](docs/guides/WINDOWS.md) for Windows paths, service behavior, and the package-manager roadmap.

## On-Demand Release Binaries

Maintainers can build release binaries from GitHub Actions without a local platform machine:

```text
Actions -> Build release binaries -> Run workflow
```

Choose `all`, `linux`, `windows`, or `macos`. The workflow builds on native hosted runners and uploads binaries plus `.sha256` checksums as artifacts. To attach them to an existing release, provide `release_tag` and enable `upload_to_release`.

See [docs/guides/RELEASE_BUILDS.md](docs/guides/RELEASE_BUILDS.md) for asset names, inputs, and release-upload behavior.

## Install Development Dependencies

```bash
./tinytop deps
```

This is only required for Bun/TypeScript development. Apache ECharts is vendored under `agent/assets/dashboard/vendor/` (the single dashboard tree); the Rust no-Bun runtime embeds the dashboard assets into the collector binary.

The Rust daemon has its own Cargo workspace under `agent/`.

## Check Ports

The default local ports are:

- `127.0.0.1:4274` - Linux/WSL dashboard UI
- `127.0.0.1:4275` - native Windows dashboard UI
- `127.0.0.1:4276` - legacy collector API when using split mode

Check live listeners:

```bash
ss -ltnp '( sport = :4274 or sport = :4275 or sport = :4276 )'
```

Check the local fleet claim:

```bash
cat ~/.config/fleet/ports/tinytop.toml
```

## Start The Dashboard

The foreground command auto-selects the Rust collector/dashboard daemon when a Rust binary or Cargo is available:

```bash
./tinytop start
```

Force a runtime explicitly when needed:

```bash
TINYTOP_RUNTIME=rust ./tinytop start
TINYTOP_RUNTIME=legacy ./tinytop start
```

The legacy Bun path starts:

- the legacy Bun dashboard process on `127.0.0.1:4274`
- the internal legacy Bun collector process on `127.0.0.1:4276`

Open:

```text
http://127.0.0.1:4274
```

## Start Processes Separately

Use this when you want the collector and dashboard supervised as separate foreground processes from one wrapper:

```bash
./tinytop start:split
```

Or run the underlying commands manually in two terminals:

```bash
bun run collector
```

```bash
TINYTOP_DISABLE_WRITER_SPAWN=1 bun run dev
```

If the collector is on a non-default URL:

```bash
HISTORY_WRITER_URL=http://127.0.0.1:4276 bun run dev
```

## Environment Variables

| Variable | Default | Applies to | Description |
| --- | --- | --- | --- |
| `HOST` | `127.0.0.1` | dashboard | Dashboard bind host |
| `PORT` | `4274` on Linux/WSL, `4275` on native Windows | dashboard | Dashboard port |
| `HISTORY_WRITER_HOST` | `127.0.0.1` | collector and dashboard spawn env | Collector bind host; env name retained for compatibility |
| `HISTORY_WRITER_PORT` | `4276` | collector and dashboard proxy URL | Collector port; env name retained for compatibility |
| `HISTORY_WRITER_URL` | unset | dashboard | Full URL for an existing collector; disables auto-spawn |
| `HISTORY_POLL_MS` | `1500` | Rust daemon and legacy Bun collector | Collection interval in milliseconds |
| `TINYTOP_RUNTIME` | `auto` | command center | Runtime selection for `./tinytop start`: `auto`, `rust`, `legacy`, or `bun` |
| `TINYTOP_HISTORY_DB` | Linux/WSL `~/.local/share/tinytop/history.sqlite`; Windows `%LOCALAPPDATA%\TinyTop\state\history.sqlite` | Rust daemon and legacy Bun collector | SQLite database path |
| `TINYTOP_SYSTEMD_UNIT_DIR` | `~/.config/systemd/user` | command center | Bash command-center systemd user-unit directory override |
| `TINYTOP_DISABLE_WRITER_SPAWN` | unset | dashboard | Set to `1` to require an already-running legacy Bun collector |
| `TINYTOP_PUBLIC_DIR` | unset | Rust daemon | Optional development override for dashboard assets; unset uses embedded assets |
| `TINYTOP_ALLOWED_HOSTS` | unset | Rust daemon | Extra host names the loopback listener answers to, comma-separated (or repeat `--allowed-host NAME`); list the public name of a reverse proxy here |
| `TINYTOP_OTEL_HEADERS` | unset | Rust daemon | OTLP request headers (`k1=v1,k2=v2`) when `otel.headersEnvVar` names this variable; never stored in settings |
| `XDG_DATA_HOME` | `~/.local/share` | Legacy Bun collector | Base directory for default SQLite path |

## SQLite Location

Default:

```text
~/.local/share/tinytop/history.sqlite
```

Native Windows default:

```text
%LOCALAPPDATA%\TinyTop\state\history.sqlite
```

Override:

```bash
TINYTOP_HISTORY_DB=/path/to/history.sqlite ./tinytop rust serve
```

SQLite may create sidecar files:

```text
history.sqlite-wal
history.sqlite-shm
```

History retention:

- The Rust daemon promotes and prunes history through `retentionLadder`: L1 raw, L2 one-minute, optional L3 five-minute, and optional L4 hourly horizons.
- `retentionHours` and `rollupRetentionDays` remain in `/api/settings` only as derived compatibility mirrors of L1 and L2.
- Schema v3 assembles raw history snapshots from typed rows; filesystem detail is stored on change after each `detailIntervalSec` check, and typed process detail follows its configured horizon.
- From schema v3, the Rust daemon and legacy Bun runtime must not share a database path: Bun expects the legacy payload column that v3 removes, and the Rust daemon does not refuse on Bun's behalf.
- The Rust daemon stores `targetDatabaseBytes` in `/api/settings` and reports current database budget usage through `/api/history/coverage`.
- The dashboard's recent history window limits what it reads and renders; the retention settings control database pruning.
- Legacy Bun split mode keeps raw samples until you manually archive or reset the database.

When `retentionLadder.archive.queryable` is enabled, expired hourly history moves into `history-archive.sqlite` beside the main database (or the configured archive directory); archive reads remain read-only. See GUIDE.md and README.md for settings and read behavior.

With `retentionLadder.archive.cold`, completed fully moved months are written as `tinytop-1h-YYYY-MM.csv.gz` plus `.sha256`; verify a copy with `sha256sum -c`. Use `tinytop-agent db archive status` to inspect manifest state or `tinytop-agent db archive export-now` for one pass; GUIDE.md and README.md cover the format and retention rules.

`retentionLadder.diskCheck` monitors free space on the database filesystem. Active pressure refuses retention growth and archive/tier enables, but not shrinkage, and records `diskPressure` and `diskRecovered` markers; see GUIDE.md and README.md for the operator workflow.

Dashboard settings:

- Browser-local active theme, graph mode, history range, visible series, process table preferences, filesystem system-mount toggle, and last section are stored in `localStorage`.
- Rust daemon defaults are stored in SQLite through `/api/settings`.
- Saving them from the dashboard or the API needs the settings token. Run `tinytop token` on the machine and paste the result when the dashboard asks; each browser asks once. `tinytop config set` needs no token.
- Ladder retention, derived legacy mirrors, DB budget, warning/critical threshold, and enabled-section defaults are applied by the Rust daemon/dashboard.

## Verify Installation

Run the automated checks:

```bash
./tinytop check
git diff --check
```

Runtime-specific checks are also available:

```bash
bun run check:bun
bun run check:rust
```

If Rust is installed, direct Rust collector checks are:

```bash
cargo test --manifest-path agent/Cargo.toml --workspace
cargo run --manifest-path agent/Cargo.toml -p tinytop -- collect --json
cargo run --manifest-path agent/Cargo.toml -p tinytop -- serve
```

Check HTTP endpoints:

```bash
curl -fsS http://127.0.0.1:4274/health
curl -fsS http://127.0.0.1:4274/api/version
curl -fsS http://127.0.0.1:4274/api/history/coverage
curl -fsS 'http://127.0.0.1:4274/api/history/points?source=rollup&limit=5'
curl -fsS 'http://127.0.0.1:4274/api/history/markers?limit=5'
curl -fsS 'http://127.0.0.1:4274/api/history?limit=3&window_seconds=300'
```

Expected health output:

```text
ok
```

## Upgrade

1. Stop running daemon, dashboard, and collector processes.
2. Pull or apply the new code.
3. Run `./tinytop deps`.
4. Run `./tinytop check`.
5. Start `./tinytop systemd start` or `./tinytop start`.
6. Open the dashboard and confirm the sidebar version line, Settings toggle layout, and History hydration after a browser refresh.

The first Rust-daemon start after upgrading an existing database to 0.3.0 migrates
SQLite to schema v1. Before touching any row, TinyTop creates a complete
`<database>.pre-v0.sqlite` pre-image. This can take minutes for a large database,
and startup refuses unless free space is at least 1.2 times the database size.
Stop every TinyTop writer for the upgrade and leave it stopped until migration
finishes.

TinyTop never deletes or overwrites the pre-image automatically. Inspect it, and
remove it only after schema v1 and the main database have been verified:

If the main database is missing, `db pre-image status` reports `databaseExists: false` and `remove` refuses: the pre-image may be your only copy.

If the first start fails after the pre-image was written but before the schema transaction committed, the main database is still v0 and the pre-image is protected. `db pre-image remove --yes` refuses while `user_version < 1` by design: that pre-image is your data at that moment. Verify it, move it aside by hand, and then retry the migration.

A crash after the post-migration `VACUUM` but before the audit transaction commits leaves schema v1 with an incomplete audit. The next start runs `VACUUM` once more; this is safe but can cost several minutes on a large database.

The first Rust-daemon start after upgrading to 0.5.4 migrates SQLite to schema
v4. In one transaction it rebuilds both process-history tables, converts
`started_at` text to millisecond integers, adds a nullable GPU-percent column to the minute tier,
and creates the GPU adapter/sample tables. The default 24-hour fast-process
window is expected to rebuild in seconds. The `history migration info` line
reports `startedAtUnparsed`; those display-only values are stored as NULL while
their process rows are retained. Any row-count mismatch or other failure rolls
the transaction back, so the database file remains at its previous schema.

Upgrading a populated schema v6 database to `0.17.0` (schema v7, ADR 0039) first
checks free-space headroom (at least 1.2× database size), refuses to overwrite an
existing `<database>.pre-v6.sqlite`, creates a standalone backup via `VACUUM INTO`,
and verifies the backup (`PRAGMA integrity_check = ok`, `user_version = 6`, matching
`fs_samples` row count) before migrating `fs_samples` into volume-deduplicated
`fs_volumes`, `fs_mounts`, `fs_volume_samples`, and volume-linked `fs_mount_events`
inside one `BEGIN IMMEDIATE` transaction. If an existing v6 file is multi-gigabyte
from historical Docker bind-mount growth, retiring it to quarantine and seeding a
fresh v7 database from the small tables avoids copying gigabytes of duplicate rows.

**Refused schema migration.** `holds snapshot JSON that does not decode` means
that a retained history payload cannot be decoded by this version. The database
is untouched and the daemon exits with status 1. Payloads written by the legacy
Bun collector with negative inode counts are normalised automatically since
0.5.3; affected-row counts appear in the `history migration info` line and the
migration audit. For any payload that remains undecodable, back up the database,
then clear that row's payload (`UPDATE metric_samples SET snapshot_json = NULL
WHERE sample_id = <n>;`) and start again; that row keeps its scalar history and
becomes non-assembleable.

```bash
tinytop-agent db pre-image status
tinytop-agent db pre-image remove --yes
```

## Platform Collector Features

Linux/WSL is the default and verified collector path:

```bash
cargo build --manifest-path agent/Cargo.toml -p tinytop
```

Native macOS and Windows collectors are started as feature-gated Rust modules. They currently collect identity, CPU, memory/swap, load equivalent, disks, and processes through `sysinfo`; Linux remains the reference implementation.

```bash
cargo build --manifest-path agent/Cargo.toml -p tinytop --no-default-features --features macos-collector
cargo build --manifest-path agent/Cargo.toml -p tinytop --no-default-features --features windows-collector
```

The command centers select these features for you:

```bash
TINYTOP_RELEASE_OS=windows ./tinytop rust build --print-command
```

```powershell
.\tinytop.ps1 rust build --print-command
```

Cross-compiling the full daemon can require platform toolchains for SQLite. On Linux, the Windows collector crate can be checked without the daemon's SQLite C toolchain by targeting `tinytop-collectors` directly.

Since 0.5.0, compiling the Rust daemon locally requires a C compiler on Linux, WSL, macOS, and Windows because `aws-lc-sys` builds native code. On Debian or Ubuntu, install `build-essential` (and optionally CMake) with `sudo apt install build-essential cmake`; on macOS with Homebrew, `brew install cmake` is harmless while the Xcode Command Line Tools provide the required compiler; on Windows, install Visual Studio Build Tools with the C++ workload, with CMake optional for normal builds and required only on the fallback paths below. `aws-lc-sys` tries its `cc` builder first when pregenerated bindings are available for the target. CMake is used only when explicitly selected (`AWS_LC_SYS_CMAKE_BUILDER=1`), for FIPS/no-assembly/sanitizer builds, for targets without pregenerated bindings, or after the `cc` builder fails. On Linux with `cc` absent, the real first `cc` 1.x failure line is `error occurred in cc-rs: failed to find tool "cc": No such file or directory (os error 2)`.

## Reset Local History

Stop the dashboard and collector first, then move the database files aside:

```bash
./tinytop db backup
./tinytop db reset --yes
```

Start TinyTop again. The collector will create a fresh database.

## Linux systemd User Services

Install persistent user services:

```bash
./tinytop systemd install --rust
./tinytop systemd start
```

`./tinytop systemd install` defaults to the Rust daemon. Use
`./tinytop systemd install --bun` only when you explicitly want the legacy Bun
dashboard/collector split.

To provide OpenTelemetry authentication headers to the Rust user service, put an `Environment="TINYTOP_OTEL_HEADERS=authorization=Bearer <token>"` entry in a `tinytop.service.d` systemd drop-in. Keep the header value in the service environment, not in the exported settings document; `otel.headersEnvVar` stores only the variable name. The daemon reads the value when it builds the exporter pipeline. After rotating it, restart the daemon, toggle export off and on, or change the `otel` settings block so the pipeline is rebuilt.

Check or follow them:

```bash
./tinytop systemd status
./tinytop systemd logs
```

Remove them:

```bash
./tinytop systemd uninstall
```

## Uninstall

1. Stop running processes.
2. Remove user services if installed: `./tinytop systemd uninstall`.
3. Remove or archive the project directory.
4. Archive the SQLite database if you no longer need history.
5. Remove the port claim only when this project is no longer using those ports:

```bash
mv ~/.config/fleet/ports/tinytop.toml ~/.config/fleet/ports/tinytop.toml.archived
```

## Troubleshooting

See [docs/guides/OPERATIONS.md](docs/guides/OPERATIONS.md).
