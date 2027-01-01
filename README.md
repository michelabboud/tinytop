<div align="center">

![TinyTop — Fast, local system monitor in a single Rust binary](https://raw.githubusercontent.com/michelabboud/tinytop/main/docs/assets/tinytop-hero.png)

# TinyTop

**A fast, private, local system monitor for Linux, WSL, macOS, and Windows — shipped as a single Rust binary with an embedded web dashboard and built-in SQLite history.**

[![Release](https://img.shields.io/github/v/release/michelabboud/tinytop?color=3dd6c6&label=release)](https://github.com/michelabboud/tinytop/releases/latest)
[![crates.io](https://img.shields.io/crates/v/tinytop?color=f59e0b)](https://crates.io/crates/tinytop)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20WSL%20%7C%20macOS%20%7C%20Windows-0f172a)](#install-tinytop)
[![License](https://img.shields.io/badge/license-Apache--2.0-ff8a3d)](https://github.com/michelabboud/tinytop/blob/main/LICENSE)

[Install](#install-tinytop) · [What You Get](#what-you-get) · [AI & MCP](#ai--mcp-integration) · [Live Screenshots](#live-screenshots) · [Everyday Commands](#everyday-commands) · [Configuration](#configuration) · [Docs](#documentation)

</div>

---

TinyTop runs quietly on your own machine (`127.0.0.1`) so you can inspect live CPU, memory, swap, load, Disk & Network I/O, GPU, filesystems, processes, and multi-day history in your browser — with **no cloud account, no Docker stack, no external database, and no Node/Bun runtime required**.

[Release checks](https://github.com/michelabboud/tinytop/blob/main/docs/guides/UPDATES.md) are off by default. Run `tinytop update check` to contact GitHub once, or choose daily checks in Settings → General → Daemon. Checks never install software.

---

## Install TinyTop

TinyTop ships prebuilt, SHA-256 verified Rust binaries for every major desktop platform on [GitHub Releases](https://github.com/michelabboud/tinytop/releases/latest).

| Platform | Default Dashboard URL | Background Service | Release Binary |
| --- | --- | --- | --- |
| **Linux & WSL2** (`x86_64` & `ARM64`) | `http://127.0.0.1:4274` | `tinytop service install --now` (`systemd --user`) | `tinytop-linux-x86_64` · `tinytop-linux-aarch64` |
| **macOS** (`Apple Silicon` & `Intel`) | `http://127.0.0.1:4274` | `tinytop service install --now` (`launchd`) / Homebrew | `tinytop-macos-aarch64` · `tinytop-macos-x86_64` |
| **Windows** (`x86_64`) | `http://127.0.0.1:4275` | `tinytop service install --now` (per-user Scheduled Task) / Scoop | `tinytop-windows-x86_64.exe` |

> **Port already in use?** `install.sh` checks whether port `4274` is already occupied: if an existing TinyTop daemon is there it upgrades in place, and if another app owns `4274` it automatically selects the next free port (`4277+`) and prints the exact URL. You can also start the daemon with `tinytop serve --auto-port` or inspect conflicts with `tinytop port check --pick-free`.

> **Using Windows + WSL2 together?** Native Windows defaults to port `4275` and WSL/Linux defaults to `4274`, so you can run both side by side without port collisions.

### Linux, WSL2 & macOS — One-Line Installer

Works on **Linux (`x86_64` & `aarch64`)**, **WSL2**, and **macOS (Apple Silicon & Intel)** with automatic SHA-256 verification and no `git clone` needed:

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh
```

Want TinyTop to also **start immediately and auto-start at login** (`systemd --user` on Linux/WSL, `launchd` LaunchAgent on macOS)?

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh -s -- --service
```

Then open **http://127.0.0.1:4274** in your browser.

*(Pin a specific release with `sh -s -- --version v0.34.0` or inspect the script directly at [install.sh](https://github.com/michelabboud/tinytop/blob/main/install.sh).)*

### macOS — Homebrew

```bash
brew tap michelabboud/tinytop https://github.com/michelabboud/tinytop
brew install michelabboud/tinytop/tinytop
brew services start tinytop
```

Open **http://127.0.0.1:4274**. *(If macOS Gatekeeper flags an unsigned binary downloaded manually, `install.sh` clears quarantine automatically; otherwise run `xattr -d com.apple.quarantine ~/.local/bin/tinytop`.)*

### Windows (`x86_64`)

**Option 1 — WinGet** *(initial submission live at [microsoft/winget-pkgs#498533](https://github.com/microsoft/winget-pkgs/pull/498533)):*

```powershell
winget install MichelAbboud.TinyTop
tinytop service install --now          # zero-admin per-user startup task (port 4275)
```

**Option 2 — Scoop:**

```powershell
scoop install https://raw.githubusercontent.com/michelabboud/tinytop/main/packaging/scoop/tinytop.json
tinytop service install --now          # zero-admin per-user startup task (port 4275)
```

Open **http://127.0.0.1:4275** in your browser.

**Option 3 — Direct binary download:**

Download `tinytop-windows-x86_64.exe` and its `.sha256` from [GitHub Releases](https://github.com/michelabboud/tinytop/releases/latest), rename to `tinytop.exe`, and run:

```powershell
.\tinytop.exe serve                    # foreground on http://127.0.0.1:4275
# or install as a zero-admin per-user login task:
.\tinytop.exe service install --now
```

### Cargo (crates.io — Linux, macOS, Windows)

Requires **Rust 1.95.0+** and a C compiler:

```bash
cargo install tinytop
tinytop serve                          # http://127.0.0.1:4274 (Windows: 4275)
```

<details>
<summary><strong>Build from source (optional — if you prefer compiling from a git clone)</strong></summary>

Requires **Rust 1.95.0+** and a C compiler (`build-essential` on Debian/Ubuntu, Xcode Command Line Tools on macOS, or Visual Studio C++ Build Tools on Windows):

```bash
# Linux / WSL / macOS (default features auto-select the native OS collector)
cargo build --release --manifest-path agent/Cargo.toml -p tinytop
./agent/target/release/tinytop serve
```

```powershell
# Windows
cargo build --release --manifest-path agent/Cargo.toml -p tinytop
.\agent\target\release\tinytop.exe serve
```

See [INSTALL.md](https://github.com/michelabboud/tinytop/blob/main/INSTALL.md) for full build prerequisites. *(The archived legacy Bun runtime and Bash/PowerShell wrappers are preserved on the [`legacy/bun`](https://github.com/michelabboud/tinytop/tree/legacy/bun) branch; `main` is pure Rust.)*

</details>

---

## What You Get

**Development preview** · [PackWatch](https://github.com/michelabboud/tinytop/blob/main/docs/guides/PACKWATCH.md) lets paired agents monitor named services and HTTP endpoints independently of the Hub. It is off by default. TCP 4290 is reserved for an explicitly enabled private mesh listener.

- **Native OS telemetry (zero shell-outs):**
  - **Core metrics:** CPU utilization & cores, RAM & swap, load averages, uptime, and automatic WSL vs. native Linux detection.
  - **Disk & Network I/O:** Live read/write throughput, IOPS, and non-loopback RX/TX traffic rates.
  - **Native GPU monitoring:** Linux DRM/fdinfo (busy %, VRAM, temp, per-PID usage), Windows DXGI + PDH (adapter VRAM + per-PID utilization), and macOS IOKit `IOAccelerator` (Apple Silicon & Intel/AMD).
  - **Processes & Filesystems:** Dual **By CPU / By memory** (RSS + swap) and **Grouped by app** process views with search, sort, and detail drawer; filesystem capacity, inode usage, per-volume growth sparklines, and collapsed system/container mounts.
  - **Linux PSI & Opt-in Thermals v2:** CPU/memory/IO pressure (`/proc/pressure/*`) on Linux, plus opt-in hardware temperature sensors (off by default) with 5 interactive views (`Cards`, `Grouped` + compact core heatmap strip, `Trends`, `Arcs`, `LEDs`), per-subsystem headroom limits, 60s sparklines, and a dedicated **Thermal (FLIR)** infrared dashboard theme (6 built-in themes total).
- **Rich local history powered by SQLite:**
  - Single embedded SQLite file (schema v8) with a 4-tier retention ladder (**raw → 1m → 5m → 1h**), disk-space guard, optional queryable/cold archive, and online WAL-safe backups (`VACUUM INTO`).
  - Scrub seamlessly from **Live**, **15m**, **1h**, **6h**, **24h**, **7d**, **30d**, **90d**, **1y**, up to **All** with daemon-start, settings-change, and disk-pressure timeline markers.
- **Fast, dense browser dashboard:**
  - Apache ECharts history views (**Line, Area, Bar, Heatmap, Treemap**), **5 themes** (*Midnight, Matrix, Aurora, Solar, Ember*), operator health strip (*Healthy / Warning / Critical / Stale*), live sampler health telemetry, and an iframe-friendly `/embed?theme=dark` view.
- **Headless mode, instant mode switching & file/remote auto-export:**
  - Switch any install between `full`, `dashboard-only`, `api-only`, and true `headless` (zero TCP listener bound) with `tinytop mode <mode>` — preserving your SQLite history and automatically restarting the installed service.
  - Manage all persisted SQLite settings directly from the CLI (`tinytop config show|get|set|export --format json|toml`) with zero competing config files.
  - Export snapshots or rolling windows on demand (`tinytop export --format jsonl|json|toml|csv --compress gzip`) or on a background schedule to a **local directory**, **S3-compatible object storage** (AWS S3, Cloudflare R2, MinIO, Backblaze B2 via built-in SigV4), **Azure Blob Storage** (SAS token), or **SCP** (host SSH key / `ssh-agent`) — with secrets kept strictly in environment variables.
- **Private & secure by default:**
  - Binds to loopback (`127.0.0.1` / `::1`) only; refuses non-loopback binds (`0.0.0.0`, LAN IPs) unless you explicitly pass `--allow-remote` or `TINYTOP_ALLOW_REMOTE=1`.
  - Release binary downloads verify `.sha256` sidecar checksums before installing.
  - Built-in read-only **MCP (`2026-07-28`)** server over Streamable HTTP (`/mcp`) and stdio (`tinytop mcp`), toggleable live in **Settings → General → Daemon → Interfaces & API** or disabled per run with `--no-mcp`.
  - **Dashboard-only mode** via **Settings → General → Daemon → Interfaces & API** (`interfaces.externalApiEnabled = false`) or `--no-api`: keeps the embedded dashboard and Settings working while returning HTTP `403` to direct external API requests.
  - Optional **local threshold webhook alerts** and **OpenTelemetry (OTLP/HTTP) export** are both **off by default**, with secret headers kept strictly in environment variables (never saved in SQLite or config exports).

---

## AI & MCP Integration

TinyTop ships a built-in, read-only **Model Context Protocol (MCP)** server implementing the **stateless `2026-07-28` specification** (with backwards compatibility for `2025-11-25` / `2025-06-18` / `2025-03-26`) so AI assistants (Claude Code, Codex, Cursor, Antigravity, etc.) can inspect your live workstation metrics and SQLite history:

- **Streamable HTTP (zero setup when TinyTop is running):** `http://127.0.0.1:4274/mcp` (Windows: `4275`)
- **Stdio CLI:** `tinytop mcp` (automatically proxies to your running daemon, or runs standalone with a local collector)
- **Built-in agent briefing:** `tinytop --llm-guide` (or `--full`) prints concise rules + live daemon/host state for any AI harness

```json
{
  "mcpServers": {
    "tinytop": {
      "url": "http://127.0.0.1:4274/mcp"
    }
  }
}
```

Exposes 8 read-only tools (`get_system_snapshot`, `get_top_processes`, `get_filesystems`, `get_gpu_status`, `get_history_points`, `get_history_sensors`, `get_history_markers`, `get_health`), 3 JSON resources (`tinytop://snapshot`, `tinytop://health`, `tinytop://settings`), and 2 diagnostic prompts.

**Install the Agent Skill (`SKILL.md`)** directly from the CLI so Claude Code, Codex, Antigravity, Cursor, Grok, OpenCode, or Copilot automatically know how to query TinyTop via MCP, HTTP API, or CLI:

```sh
# Check status across detected AI harnesses (alias: `tinytop integration status`)
tinytop skill status

# Install into all detected harnesses (or pick one: agents, claude, codex, antigravity, cursor, grok, opencode, copilot)
tinytop skill install all
tinytop skill install claude
```

See [docs/guides/MCP.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/MCP.md) and [skills/tinytop/SKILL.md](https://github.com/michelabboud/tinytop/blob/main/skills/tinytop/SKILL.md).

---

## Live Screenshots

**Zero-scroll Cockpit Mode (`Bento` layout, `Thermal (FLIR)` theme)** with the multi-column **`BE AWARE OF →`** priority alert carousel, compact KPI rings, live history, Thermals v2, processes, and filesystems fitting on one screen:

![TinyTop Cockpit Mode (Bento layout, Thermal FLIR theme)](https://raw.githubusercontent.com/michelabboud/tinytop/main/docs/assets/tinytop-cockpit-v0.31.0.png)

<details>
<summary><strong>View Standard dashboard screenshots (Midnight &amp; Thermal FLIR) &amp; sample <code>/api/snapshot</code> JSON</strong></summary>

![TinyTop live dashboard (Midnight theme)](https://raw.githubusercontent.com/michelabboud/tinytop/main/docs/assets/tinytop-dashboard-v0.30.0.png)

![TinyTop full dashboard view (Thermal FLIR theme)](https://raw.githubusercontent.com/michelabboud/tinytop/main/docs/assets/tinytop-dashboard-full-v0.30.0.png)

Trimmed real response from `curl http://127.0.0.1:4274/api/snapshot`:

```json
{
  "timestamp": "2026-12-04T05:03:02.245067498Z",
  "identity": {
    "hostname": "WizAI",
    "platform": "linux",
    "arch": "x86_64",
    "distro": "Linux (Ubuntu 24.04)",
    "runtime": { "kind": "WSL", "confidence": "high" },
    "uptimeSeconds": 1440637
  },
  "cpu": { "usagePercent": 19.7, "cores": 28 },
  "memory": { "totalBytes": 101246300160, "usedBytes": 45375873024, "usedPercent": 44.8 },
  "swap": { "totalBytes": 34359738368, "usedBytes": 24828231680, "usedPercent": 72.3 },
  "load": { "one": 23.28, "five": 22.55, "fifteen": 19.99, "runnable": 5, "totalThreads": 10583 },
  "filesystems": [
    { "filesystem": "/dev/sdd", "type": "ext4", "mount": "/", "usedPercent": 89.6, "inodeUsedPercent": 3.4 }
  ],
  "processes": [
    { "pid": 1432601, "command": "agy", "cpuPercent": 54.9, "memoryPercent": 0.5, "rssBytes": 495607808, "swapBytes": 28180480, "cpuRank": 1, "memoryRank": 7 }
  ],
  "sampler": { "lastTickDurationMs": 51, "lastMaintenanceDurationMs": 12, "pollIntervalMs": 1500, "lagMs": 0 }
}
```

</details>

---

## Everyday Commands

One identical CLI across Linux, WSL, macOS, and Windows:

| Action | Command |
| --- | --- |
| Start foreground daemon | `tinytop serve` (`--headless`, `--auto-port`, `--no-mcp`, `--no-api`, `--no-dashboard`) |
| Switch runtime mode | `tinytop mode [full\|dashboard-only\|api-only\|headless]` (persists in SQLite & restarts service) |
| Print the token for settings and forced HTTP collection | `tinytop token` (the dashboard keeps it only for the current page; reloading asks again) |
| Install & start login service | `tinytop service install --now [--headless]` (`systemd` / `launchd` / Scheduled Task) |
| Service control & logs | `tinytop service start \| stop \| restart \| status \| logs \| uninstall` |
| Check health & version | `tinytop status [--json]` · `tinytop --version [--json]` |
| Built-in AI agent briefing | `tinytop --llm-guide [--full] [--json]` |
| Manage AI harness skills | `tinytop skill status \| install <target\|all> \| uninstall <target\|all>` (`integration` alias) |
| Run MCP stdio server | `tinytop mcp` |
| One-shot JSON telemetry | `tinytop collect --json` |
| Export telemetry / remote push | `tinytop export --format jsonl\|json\|toml\|csv [--compress gzip] [--window 1h] [--out FILE \| --push]` |
| Manage SQLite config via CLI | `tinytop config show [--format toml] \| get <key> \| set <key> <val> \| export \| import <file>` |
| Check port availability | `tinytop port check --pick-free --json` |
| Inspect SQLite stats | `tinytop db stats --json` |
| Online WAL-safe backup | `tinytop db backup backup.sqlite` |
| Plain/machine CLI output | `--machine`, `--no-ansi-colors`, `--color <auto\|always\|never>`, `--help --json` |

---

## Configuration

Most settings can be changed live in the dashboard under **Settings** (*General · History · Metrics · Thermals · Advanced · Info*). Daemon settings are saved in SQLite; browser theme, chart mode, and table preferences stay in `localStorage`.

| Environment Variable | Default | Purpose |
| --- | --- | --- |
| `HOST` | `127.0.0.1` | Bind address (`localhost`, IPv4, `::1`, or `[::1]`) |
| `PORT` | `4274` (Linux/WSL/macOS), `4275` (Windows) | Dashboard HTTP port |
| `TINYTOP_ALLOW_REMOTE` | unset | Set to `1` (or pass `--allow-remote`) to allow non-loopback binds |
| `TINYTOP_ALLOWED_HOSTS` | unset | Extra host names the loopback listener answers to, comma-separated (or repeat `--allowed-host NAME`); needed behind a reverse proxy to change settings, and for everything if it forwards its own `Host` |
| `TINYTOP_AUTO_PORT` | unset | Set to `1` (or pass `--auto-port`) to automatically pick a free port if `PORT` is in use |
| `TINYTOP_DISABLE_MCP` | unset | Set to `1` (or pass `--no-mcp`) to hard-disable `/mcp` for the current run |
| `TINYTOP_DISABLE_API` | unset | Set to `1` (or pass `--no-api`) to hard-disable External JSON API (dashboard-only mode) |
| `TINYTOP_DISABLE_DASHBOARD` | unset | Set to `1` (or pass `--no-dashboard`) to disable embedded dashboard HTML/assets |
| `TINYTOP_HEADLESS` | unset | Set to `1` (or pass `--headless`) to run collector + SQLite + auto-export with zero TCP port bound |
| `TINYTOP_OUTPUT` | `auto` | Set to `plain` or `human` to override TTY/agent ANSI color auto-detection |
| `TINYTOP_HISTORY_DB` | `~/.local/share/tinytop/history.sqlite` (Unix)<br>`%LOCALAPPDATA%\TinyTop\state\history.sqlite` (Windows) | SQLite database file path |
| `HISTORY_POLL_MS` | `1500` | Default collection interval in milliseconds |
| `TINYTOP_EMBED_FRAME_ANCESTORS` | `'self'` | CSP `frame-ancestors` allowlist for `/embed` iframes |
| `TINYTOP_PUBLIC_DIR` | unset | Serve dashboard assets from disk instead of the embedded bundle |

<details>
<summary><strong>History retention ladder, opt-in thermals, webhook alerts &amp; OpenTelemetry export</strong></summary>

### Multi-Tier SQLite Retention Ladder
Configured in **Settings → History** (or `retentionLadder` in `/api/settings`):
- **L1 raw samples:** `3` days (range `3–3,650` days, always on)
- **L2 1-minute rollups & typed detail:** `30` days (range `7–3,650` days, always on)
- **L3 5-minute rollups:** `90` days (optional)
- **L4 hourly rollups:** `730` days (`0` = keep forever, optional)
- **Fast process cadence:** `24` hours (`1–72` hours) before falling back to 1-minute rows
- **Disk-space guard:** checks every `60` minutes against `5 GiB` minimum free space; pauses retention growth on breach without ever deleting existing history
- **Optional archive:** moves expired L4 rows to `history-archive.sqlite` and optionally exports verified monthly `.csv.gz` + `.sha256` cold archives

### Opt-In Thermals
Disabled by default (`thermal.enabled = false`). Enable under **Settings → Thermals** to collect CPU/hardware temperatures (Linux `coretemp`/`k10temp` + `extraChips` via `/sys/class/hwmon`, Windows WMI, macOS SMC/HID) without root or external `sensors` tools.

### Optional Local Threshold Webhook Alerts
Disabled by default (`alerts.enabled = false`). Configure under **Settings → General → Alerts** with consecutive-tick gating, cooldown, recovery notifications, an environment-variable-only secret header (`headersEnvVar`), and a live **Send test alert** button (`POST /api/alerts/test`). Alerts watch CPU, RAM, load and pressure, every disk (`alerts.disks`, on by default), and if you turn on `alerts.temperature`, GPU temperature and with thermals on the hottest sensor of each chip.

[Linux drive and cooling settings](https://github.com/michelabboud/tinytop/blob/main/docs/guides/SENSORS.md)
let you enable NVMe, SATA and selected fan chips independently. They default
to off. Reading a SATA sensor can keep a disk awake.

### Optional OpenTelemetry (OTLP/HTTP) Export
Disabled by default (`otel.enabled = false`). Pushes `METRIC_REGISTRY` gauges (including CPU, memory, swap, load, filesystems, pressure, Disk I/O, and Network I/O) over OTLP HTTP/protobuf. Supply auth headers via a service environment variable such as `TINYTOP_OTEL_HEADERS="authorization=Bearer <token>"` (never stored in SQLite or config exports).

Enabled exporters also send the following hardware gauges when readings exist.
Disable individual names in Metrics. By default TinyTop reports the hottest
temperature per chip or drive slot. Select individual channels in settings
to report each one. Either mode exports up to 32 sensor readings plus up
to eight GPUs in stable device order, at most 64 additional points per export.

| Gauge | Unit | Reading |
| --- | --- | --- |
| `hw.temperature` | Cel | Chip, channel, drive or GPU temperature |
| `hw.gpu.utilization` | 1 | Busy fraction |
| `hw.gpu.memory.utilization` | 1 | Used fraction of known capacity |
| `hw.gpu.memory.usage` | By | Current bytes in use |


### Headless Mode & Scheduled File / Remote Auto-Export
Run `tinytop mode headless` (or `tinytop serve --headless`) to collect into SQLite with **zero TCP port bound**. Configure scheduled or one-shot exports directly in SQLite via `tinytop config set`:

```sh
# Switch an existing install to true headless mode (preserves SQLite history)
tinytop mode headless

# Configure gzipped JSONL auto-export to S3 / Cloudflare R2 / MinIO (credentials stay in env vars)
tinytop config set export.destination s3
tinytop config set export.s3Endpoint https://s3.us-east-1.amazonaws.com
tinytop config set export.s3Region us-east-1
tinytop config set export.s3Bucket my-telemetry-bucket
tinytop config set export.format jsonl
tinytop config set export.compression gzip
tinytop config set export.intervalSec 300
tinytop config set export.enabled true

# Test an immediate upload or export locally to TOML/CSV/JSONL
tinytop export --push --json
tinytop export --format toml --compress gzip --window 1h --out ./telemetry.toml.gz
```

Supported destinations: `local` (atomic partitioned directory), `s3` (AWS SigV4 via `TINYTOP_S3_ACCESS_KEY_ID` + `TINYTOP_S3_SECRET_ACCESS_KEY`), `azure` (Azure Blob `BlockBlob` PUT via `TINYTOP_AZURE_BLOB_SAS`), and `scp` (native host `scp` in batch mode with host SSH keys / `ssh-agent`).

</details>

---

## Documentation

| Guide | What's Inside |
| --- | --- |
| [INSTALL.md](https://github.com/michelabboud/tinytop/blob/main/INSTALL.md) | Detailed setup, prerequisites, environment variables, upgrades, and uninstall |
| [GUIDE.md](https://github.com/michelabboud/tinytop/blob/main/GUIDE.md) | Day-to-day dashboard walkthrough, chart modes, timeline scrubbing, and themes |
| [docs/guides/MACOS.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/MACOS.md) | macOS `launchd` lifecycle, Homebrew formula, IOKit GPU, and Gatekeeper notes |
| [docs/guides/WINDOWS.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/WINDOWS.md) | Native Windows `tinytop.exe`, per-user Scheduled Tasks, Scoop, DXGI/PDH GPU, and WSL side-by-side |
| [docs/guides/API.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/API.md) | HTTP endpoints (`/api/version`, `/api/snapshot`, `/api/history/*`, `/api/settings`) |
| [docs/guides/HUB.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/HUB.md) | Sending telemetry to a hub that collects from several machines: joining, what is sent, leaving |
| [docs/guides/MCP.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/MCP.md) | Model Context Protocol (`2026-07-28`) Streamable HTTP `/mcp` & stdio server guide |
| [skills/tinytop/SKILL.md](https://github.com/michelabboud/tinytop/blob/main/skills/tinytop/SKILL.md) | Agent Skill teaching Claude Code, Codex & AI harnesses how to query TinyTop |
| [docs/guides/OPERATIONS.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/OPERATIONS.md) | Diagnostics, SQLite maintenance, backups, and troubleshooting |
| [docs/INTEGRATION.md](https://github.com/michelabboud/tinytop/blob/main/docs/INTEGRATION.md) | Embedding `/embed` in host dashboards and reverse-proxy setups |
| [ARCHITECTURE.md](https://github.com/michelabboud/tinytop/blob/main/ARCHITECTURE.md) | Process model, module layout, and safety boundaries |
| [docs/sqlite-history-architecture.md](https://github.com/michelabboud/tinytop/blob/main/docs/sqlite-history-architecture.md) | SQLite schema v8, rollup promotion, pruning, and archive design |
| [docs/guides/RELEASE_BUILDS.md](https://github.com/michelabboud/tinytop/blob/main/docs/guides/RELEASE_BUILDS.md) | Cross-platform GitHub Actions release builds and runtime/setup QA |
| [CHANGELOG.md](https://github.com/michelabboud/tinytop/blob/main/CHANGELOG.md) | Versioned release history |
| [docs/adr/README.md](https://github.com/michelabboud/tinytop/blob/main/docs/adr/README.md) | Architecture Decision Records |

---

## License

TinyTop is licensed under the **Apache License, Version 2.0**. See [LICENSE](https://github.com/michelabboud/tinytop/blob/main/LICENSE) and [NOTICE](https://github.com/michelabboud/tinytop/blob/main/NOTICE).
