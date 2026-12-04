<div align="center">

![TinyTop — Fast, local system monitor in a single Rust binary](docs/assets/tinytop-hero.png)

# TinyTop

**A fast, private, local system monitor for Linux, WSL, macOS, and Windows — shipped as a single Rust binary with an embedded web dashboard and built-in SQLite history.**

[![Release](https://img.shields.io/github/v/release/michelabboud/tinytop?color=3dd6c6&label=release)](https://github.com/michelabboud/tinytop/releases/latest)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20WSL%20%7C%20macOS%20%7C%20Windows-0f172a)](#install-tinytop)
[![License](https://img.shields.io/badge/license-Apache--2.0-ff8a3d)](LICENSE)

[Install](#install-tinytop) · [What You Get](#what-you-get) · [AI & MCP](#ai--mcp-integration) · [Live Screenshots](#live-screenshots) · [Everyday Commands](#everyday-commands) · [Configuration](#configuration) · [Docs](#documentation)

</div>

---

TinyTop runs quietly on your own machine (`127.0.0.1`) so you can inspect live CPU, memory, swap, load, Disk & Network I/O, GPU, filesystems, processes, and multi-day history in your browser — with **no cloud account, no Docker stack, no external database, and no Node/Bun runtime required**.

---

## Install TinyTop

TinyTop ships prebuilt, SHA-256 verified Rust binaries for every major desktop platform on [GitHub Releases](https://github.com/michelabboud/tinytop/releases/latest).

| Platform | Default Dashboard URL | Background Service | Release Binary |
| --- | --- | --- | --- |
| **Linux & WSL2** (`x86_64`) | `http://127.0.0.1:4274` | `systemd --user` | `tinytop-agent-linux-x86_64` |
| **macOS** (`Apple Silicon` & `Intel`) | `http://127.0.0.1:4274` | `launchd` LaunchAgent / Homebrew | `tinytop-agent-macos-aarch64` · `tinytop-agent-macos-x86_64` |
| **Windows** (`x86_64`) | `http://127.0.0.1:4275` | Per-user Scheduled Task (no admin) / Scoop | `tinytop-agent-windows-x86_64.exe` |

> **Port already in use?** `install.sh` checks whether port `4274` is already occupied: if an existing TinyTop daemon is there it upgrades in place, and if another app owns `4274` it automatically selects the next free port (`4277+`) and prints the exact URL. You can also start the daemon with `tinytop-agent serve --auto-port` or inspect conflicts with `tinytop-agent port check --pick-free`.

> **Using Windows + WSL2 together?** Native Windows defaults to port `4275` and WSL/Linux defaults to `4274`, so you can run both side by side without port collisions.

### Linux, WSL2 & macOS — One-Line Installer

Works on **Linux (`x86_64`)**, **WSL2**, and **macOS (Apple Silicon & Intel)** with automatic SHA-256 verification and no `git clone` needed:

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh
```

Want TinyTop to also **start immediately and auto-start at login** (`systemd --user` on Linux/WSL, `launchd` LaunchAgent on macOS)?

```sh
curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh -s -- --service
```

Then open **http://127.0.0.1:4274** in your browser.

*(Pin a specific release with `sh -s -- --version v0.27.0` or inspect the script directly at [install.sh](install.sh).)*

### Linux & WSL2 (From Repository)

```bash
git clone https://github.com/michelabboud/tinytop.git
cd tinytop
./tinytop rust install-binary          # downloads & verifies SHA-256 checksum
./tinytop systemd install --rust       # installs user-level systemd service
./tinytop systemd start
```

Open **http://127.0.0.1:4274** in your browser. *(Prefer foreground mode? Run `./tinytop start`.)*

### macOS (Apple Silicon & Intel — Homebrew or Repo)

**Homebrew:**

```bash
brew install --formula ./packaging/homebrew/tinytop.rb
brew services start tinytop
```

**Or from the repository (`launchd` LaunchAgent):**

```bash
git clone https://github.com/michelabboud/tinytop.git
cd tinytop
./tinytop rust install-binary          # downloads & verifies SHA-256 checksum
./tinytop launchd install --now        # starts now & runs automatically at login
```

Open **http://127.0.0.1:4274**. *(If macOS Gatekeeper flags an unsigned binary, `install.sh` clears quarantine automatically; for manual installs, run `xattr -d com.apple.quarantine ~/.local/bin/tinytop-agent`.)*

See [docs/guides/MACOS.md](docs/guides/MACOS.md) for all `launchd` commands and log paths.

### Windows (`x86_64`)

**Option 1 — Native Windows command center (no Administrator elevation required):**

```powershell
git clone https://github.com/michelabboud/tinytop.git
cd tinytop
.\tinytop.cmd rust install-binary      # downloads & verifies SHA-256 checksum
.\tinytop.cmd start                    # runs in the background right away
```

Open **http://127.0.0.1:4275** in your browser.

To have TinyTop start automatically when you sign in (registers a per-user Windows Scheduled Task — **no Admin prompt needed**):

```powershell
.\tinytop.cmd service install
.\tinytop.cmd service start
```

**Option 2 — Scoop:**

```powershell
scoop install .\packaging\scoop\tinytop.json
tinytop-agent serve --host 127.0.0.1 --port 4275
```

*(Using `.\tinytop.cmd` works even when PowerShell script execution is restricted. See [docs/guides/WINDOWS.md](docs/guides/WINDOWS.md) for details.)*

### Standalone Binary (No `git clone` Needed)

Want just the single executable without cloning the repo? Download the binary and its `.sha256` file for your OS from [GitHub Releases](https://github.com/michelabboud/tinytop/releases/latest), verify the checksum, and run:

```bash
# Linux / macOS
tinytop-agent serve --host 127.0.0.1 --port 4274
```

```powershell
# Windows
.\tinytop-agent.exe serve --host 127.0.0.1 --port 4275
```

<details>
<summary><strong>Build from source (optional — if you prefer compiling locally with Rust)</strong></summary>

Requires **Rust 1.95.0+** and a C compiler (`build-essential` on Debian/Ubuntu, Xcode Command Line Tools on macOS, or Visual Studio C++ Build Tools on Windows):

```bash
# Linux / WSL / macOS
./tinytop rust build
./tinytop start
```

```powershell
# Windows
.\tinytop.cmd rust build
.\tinytop.cmd start
```

See [INSTALL.md](INSTALL.md) for full build prerequisites. *(The archived legacy Bun runtime is preserved on the [`legacy/bun`](https://github.com/michelabboud/tinytop/tree/legacy/bun) branch; `main` is pure Rust.)*

</details>

---

## What You Get

- **Native OS telemetry (zero shell-outs):**
  - **Core metrics:** CPU utilization & cores, RAM & swap, load averages, uptime, and automatic WSL vs. native Linux detection.
  - **Disk & Network I/O:** Live read/write throughput, IOPS, and non-loopback RX/TX traffic rates.
  - **Native GPU monitoring:** Linux DRM/fdinfo (busy %, VRAM, temp, per-PID usage), Windows DXGI + PDH (adapter VRAM + per-PID utilization), and macOS IOKit `IOAccelerator` (Apple Silicon & Intel/AMD).
  - **Processes & Filesystems:** Dual **By CPU / By memory** (RSS + swap) and **Grouped by app** process views with search, sort, and detail drawer; filesystem capacity, inode usage, per-volume growth sparklines, and collapsed system/container mounts.
  - **Linux PSI & Opt-in Thermals:** CPU/memory/IO pressure (`/proc/pressure/*`) on Linux, plus opt-in hardware temperature sensors (off by default).
- **Rich local history powered by SQLite:**
  - Single embedded SQLite file (schema v8) with a 4-tier retention ladder (**raw → 1m → 5m → 1h**), disk-space guard, optional queryable/cold archive, and online WAL-safe backups (`VACUUM INTO`).
  - Scrub seamlessly from **Live**, **15m**, **1h**, **6h**, **24h**, **7d**, **30d**, **90d**, **1y**, up to **All** with daemon-start, settings-change, and disk-pressure timeline markers.
- **Fast, dense browser dashboard:**
  - Apache ECharts history views (**Line, Area, Bar, Heatmap, Treemap**), **5 themes** (*Midnight, Matrix, Aurora, Solar, Ember*), operator health strip (*Healthy / Warning / Critical / Stale*), live sampler health telemetry, and an iframe-friendly `/embed?theme=dark` view.
- **Private & secure by default:**
  - Binds to loopback (`127.0.0.1` / `::1`) only; refuses non-loopback binds (`0.0.0.0`, LAN IPs) unless you explicitly pass `--allow-remote` or `TINYTOP_ALLOW_REMOTE=1`.
  - Release binary downloads verify `.sha256` sidecar checksums before installing.
  - Built-in read-only **MCP (`2026-07-28`)** server over Streamable HTTP (`/mcp`) and stdio (`tinytop-agent mcp`).
  - Optional **local threshold webhook alerts** and **OpenTelemetry (OTLP/HTTP) export** are both **off by default**, with secret headers kept strictly in environment variables (never saved in SQLite or config exports).

---

## AI & MCP Integration

TinyTop ships a built-in, read-only **Model Context Protocol (MCP)** server implementing the **stateless `2026-07-28` specification** (with backwards compatibility for `2025-11-25` / `2025-06-18` / `2025-03-26`) so AI assistants (Claude Code, Codex, Cursor, Antigravity, etc.) can inspect your live workstation metrics and SQLite history:

- **Streamable HTTP (zero setup when TinyTop is running):** `http://127.0.0.1:4274/mcp` (Windows: `4275`)
- **Stdio CLI:** `tinytop-agent mcp` (automatically proxies to your running daemon, or runs standalone with a local collector)
- **Built-in agent briefing:** `tinytop-agent --llm-guide` (or `--full`) prints concise rules + live daemon/host state for any AI harness

```json
{
  "mcpServers": {
    "tinytop": {
      "url": "http://127.0.0.1:4274/mcp"
    }
  }
}
```

Exposes 7 read-only tools (`get_system_snapshot`, `get_top_processes`, `get_filesystems`, `get_gpu_status`, `get_history_points`, `get_history_markers`, `get_health`), 3 JSON resources (`tinytop://snapshot`, `tinytop://health`, `tinytop://settings`), and 2 diagnostic prompts.

**Install the Agent Skill (`SKILL.md`)** so Claude Code, Codex, or Antigravity automatically know how to query TinyTop via MCP, HTTP API, or CLI:

```sh
# Codex / Antigravity (~/.agents/skills)
mkdir -p ~/.agents/skills/tinytop && curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/skills/tinytop/SKILL.md -o ~/.agents/skills/tinytop/SKILL.md

# Claude Code (~/.claude/skills)
mkdir -p ~/.claude/skills/tinytop && curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/skills/tinytop/SKILL.md -o ~/.claude/skills/tinytop/SKILL.md
```

See [docs/guides/MCP.md](docs/guides/MCP.md) and [skills/tinytop/SKILL.md](skills/tinytop/SKILL.md).

---

## Live Screenshots

Captured directly from a running `tinytop-agent` daemon on Ubuntu 24.04 (WSL2, 28 cores):

![TinyTop live dashboard](docs/assets/tinytop-dashboard-v0.17.0.png)

<details>
<summary><strong>View full dashboard screenshot &amp; sample <code>/api/snapshot</code> JSON</strong></summary>

![TinyTop full dashboard view](docs/assets/tinytop-dashboard-full-v0.17.0.png)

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

| Action | Linux & WSL | macOS | Windows |
| --- | --- | --- | --- |
| Check health & version | `./tinytop status` | `./tinytop status` | `.\tinytop.cmd status` |
| Run diagnostics | `./tinytop doctor` | `./tinytop doctor` | `.\tinytop.cmd doctor` |
| View live logs | `./tinytop logs` | `./tinytop launchd logs` | `.\tinytop.cmd logs` |
| Install background service | `./tinytop systemd install --rust` | `./tinytop launchd install --now` | `.\tinytop.cmd service install` |
| Start / stop service | `./tinytop systemd start \| stop` | `./tinytop launchd start \| stop` | `.\tinytop.cmd service start \| stop` |
| Inspect SQLite stats | `./tinytop db stats` | `tinytop-agent db stats --json` | `tinytop-agent.exe db stats --json` |
| Online WAL-safe backup | `./tinytop db backup` | `tinytop-agent db backup out.sqlite` | `tinytop-agent.exe db backup out.sqlite` |
| Export / import settings | `tinytop-agent config export` | `tinytop-agent config export` | `tinytop-agent.exe config export` |

---

## Configuration

Most settings can be changed live in the dashboard under **Settings** (*General · History · Metrics · Thermals · Advanced · Info*). Daemon settings are saved in SQLite; browser theme, chart mode, and table preferences stay in `localStorage`.

| Environment Variable | Default | Purpose |
| --- | --- | --- |
| `HOST` | `127.0.0.1` | Bind address (`localhost`, IPv4, `::1`, or `[::1]`) |
| `PORT` | `4274` (Linux/WSL/macOS), `4275` (Windows) | Dashboard HTTP port |
| `TINYTOP_ALLOW_REMOTE` | unset | Set to `1` (or pass `--allow-remote`) to allow non-loopback binds |
| `TINYTOP_AUTO_PORT` | unset | Set to `1` (or pass `--auto-port`) to automatically pick a free port if `PORT` is in use |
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
Disabled by default (`alerts.enabled = false`). Configure under **Settings → General → Alerts** with CPU/RAM/swap/disk thresholds, consecutive-tick gating, cooldown, recovery notifications, an environment-variable-only secret header (`headersEnvVar`), and a live **Send test alert** button (`POST /api/alerts/test`).

### Optional OpenTelemetry (OTLP/HTTP) Export
Disabled by default (`otel.enabled = false`). Pushes `METRIC_REGISTRY` gauges (including CPU, memory, swap, load, filesystems, pressure, Disk I/O, and Network I/O) over OTLP HTTP/protobuf. Supply auth headers via a service environment variable such as `TINYTOP_OTEL_HEADERS="authorization=Bearer <token>"` (never stored in SQLite or config exports).

</details>

---

## Documentation

| Guide | What's Inside |
| --- | --- |
| [INSTALL.md](INSTALL.md) | Detailed setup, prerequisites, environment variables, upgrades, and uninstall |
| [GUIDE.md](GUIDE.md) | Day-to-day dashboard walkthrough, chart modes, timeline scrubbing, and themes |
| [docs/guides/MACOS.md](docs/guides/MACOS.md) | macOS `launchd` lifecycle, Homebrew formula, IOKit GPU, and Gatekeeper notes |
| [docs/guides/WINDOWS.md](docs/guides/WINDOWS.md) | Windows `tinytop.cmd` / `tinytop.ps1`, per-user Scheduled Tasks, Scoop, and WSL side-by-side |
| [docs/guides/API.md](docs/guides/API.md) | HTTP endpoints (`/api/version`, `/api/snapshot`, `/api/history/*`, `/api/settings`) |
| [docs/guides/MCP.md](docs/guides/MCP.md) | Model Context Protocol (`2026-07-28`) Streamable HTTP `/mcp` & stdio server guide |
| [skills/tinytop/SKILL.md](skills/tinytop/SKILL.md) | Agent Skill teaching Claude Code, Codex & AI harnesses how to query TinyTop |
| [docs/guides/OPERATIONS.md](docs/guides/OPERATIONS.md) | Diagnostics, SQLite maintenance, backups, and troubleshooting |
| [docs/INTEGRATION.md](docs/INTEGRATION.md) | Embedding `/embed` in host dashboards and reverse-proxy setups |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Process model, module layout, and safety boundaries |
| [docs/sqlite-history-architecture.md](docs/sqlite-history-architecture.md) | SQLite schema v8, rollup promotion, pruning, and archive design |
| [docs/guides/RELEASE_BUILDS.md](docs/guides/RELEASE_BUILDS.md) | Cross-platform GitHub Actions release builds and runtime/setup QA |
| [CHANGELOG.md](CHANGELOG.md) | Versioned release history |
| [docs/adr/README.md](docs/adr/README.md) | Architecture Decision Records |

---

## License

TinyTop is licensed under the **Apache License, Version 2.0**. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
