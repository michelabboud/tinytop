# Windows Guide

TinyTop ships as a single native Windows binary (`tinytop.exe`) with built-in telemetry collection, embedded dashboard, MCP `2026-07-28` server, zero-admin per-user startup task management, and side-by-side WSL coexistence.

## Current Support

- Binary: `tinytop.exe` (release asset: `tinytop-windows-x86_64.exe`)
- Dashboard: `http://127.0.0.1:4275` by default on native Windows
- WSL/Linux dashboard default: `http://127.0.0.1:4274`
- State path: `%LOCALAPPDATA%\TinyTop\state`
- SQLite path: `%LOCALAPPDATA%\TinyTop\state\history.sqlite` unless `TINYTOP_HISTORY_DB` is set
- Telemetry: CPU, Memory, Swap, Load, Disk I/O, Network I/O, native DXGI + PDH GPU (adapter VRAM + per-PID utilization, ADR 0042), and opt-in WMI thermals
- Startup task path: Per-user Windows Scheduled Task (`TinyTop`, no Administrator elevation required, ADR 0043) through `tinytop.exe service ...` or `tinytop.exe task ...`
- Scoop manifest: [`packaging/scoop/tinytop.json`](../../packaging/scoop/tinytop.json)

## Install From Release Asset Or Scoop

### Option 1: Scoop (recommended)

```powershell
scoop install https://raw.githubusercontent.com/michelabboud/tinytop/main/packaging/scoop/tinytop.json
```

Scoop downloads `tinytop-windows-x86_64.exe`, verifies its SHA-256 checksum, and puts `tinytop.exe` on `PATH`.

### Option 2: Direct download from GitHub Releases

Download `tinytop-windows-x86_64.exe` (and `.sha256`) from [GitHub Releases](https://github.com/michelabboud/tinytop/releases/latest), rename it to `tinytop.exe`, and place it on your `PATH`.

## Build Locally

Install Rust from <https://rustup.rs>, then build with the Windows collector feature:

```powershell
cargo build --release --manifest-path agent/Cargo.toml -p tinytop-agent --no-default-features --features windows-collector
```

This produces `agent\target\release\tinytop.exe`.

## Run Foreground Or Headless

```powershell
tinytop serve                                       # Dashboard + API + MCP on http://127.0.0.1:4275
tinytop serve --no-mcp --no-api                     # Dashboard-only mode, MCP off
tinytop serve --no-dashboard --no-mcp --no-api      # Headless SQLite collector only
tinytop status                                      # Check daemon health, port, SQLite DB, and version
tinytop skill install all                           # Install SKILL.md into detected AI coding harnesses
```

## Windows Startup Task (No Admin Required, ADR 0043)

TinyTop registers a per-user Windows Scheduled Task (`TinyTop`) at logon (`-LogonType Interactive -RunLevel Limited`, hidden window, restart-on-failure). Unlike a Session 0 Windows SCM service, it requires **no Administrator elevation**, keeps SQLite inside your user `%LOCALAPPDATA%\TinyTop\state`, and runs in your interactive session where DXGI + PDH GPU counters are accessible:

```powershell
tinytop service install --now   # or: tinytop task install --now
tinytop service status
tinytop service restart
tinytop service stop
tinytop service uninstall
```

The task runs `tinytop.exe serve --host 127.0.0.1 --port 4275 --sqlite "<path>"`.

## Windows And WSL Running Together

Native Windows defaults to `127.0.0.1:4275` so it does not collide with a WSL/Linux TinyTop daemon on `127.0.0.1:4274`.

The dashboard also shows a runtime-origin notice when it is served by native Windows or by WSL/Linux. `GET /health` and `GET /api/version` include:

- daemon OS and architecture
- daemon executable path and working directory
- bind host and port
- SQLite URL/path
- active `interfaces` flags (`mcpEnabled`, `externalApiEnabled`, `dashboardEnabled`, `cliDisableMcp`, `cliDisableApi`)
