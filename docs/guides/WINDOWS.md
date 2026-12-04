# Windows Guide

TinyTop has a native Windows command center for the Rust collector/dashboard daemon. Windows support includes release `.exe` installation, local Rust builds, foreground lifecycle commands, Windows service commands, and runtime metadata that identifies whether the browser is connected to native Windows or WSL/Linux.

## Current Support

- Entry point: `.\tinytop.cmd` or `.\tinytop.ps1`
- Runtime: Rust `tinytop-agent.exe`
- Dashboard: `http://127.0.0.1:4275` by default on native Windows
- WSL/Linux dashboard default: `http://127.0.0.1:4274`
- Local install path: `%LOCALAPPDATA%\TinyTop\bin\tinytop-agent.exe`
- State path: `%LOCALAPPDATA%\TinyTop\state`
- Log paths: `%LOCALAPPDATA%\TinyTop\logs\tinytop.log` and `%LOCALAPPDATA%\TinyTop\logs\tinytop.err.log`
- SQLite path: `%LOCALAPPDATA%\TinyTop\state\history.sqlite` unless `TINYTOP_HISTORY_DB` is set
- Telemetry: CPU, Memory, Swap, Load, Disk I/O, Network I/O, native DXGI + PDH GPU (adapter VRAM + per-PID utilization, ADR 0042), and opt-in WMI thermals
- Startup task path: Per-user Windows Scheduled Task (`TinyTop`, no Administrator elevation required, ADR 0043) through `.\tinytop.cmd service ...` or `.\tinytop.cmd task ...`
- Scoop manifest: [`packaging/scoop/tinytop.json`](../../packaging/scoop/tinytop.json)

## Install From Release Asset

When a Windows release asset exists, install it with:

```powershell
.\tinytop.cmd rust install-binary
```

The expected release asset name is:

```text
tinytop-agent-windows-x86_64.exe
```

If the release does not contain that asset yet, the command fails with a local compile fallback.

## Build Locally

Install Rust from <https://rustup.rs>, then run:

```powershell
.\tinytop.cmd rust build
```

The PowerShell command center builds with the Windows collector feature:

```powershell
cargo build --release --manifest-path agent/Cargo.toml -p tinytop-agent --no-default-features --features windows-collector
```

## Run Foreground Or Background Process

Start:

```powershell
.\tinytop.cmd start
```

Status:

```powershell
.\tinytop.cmd status
```

Logs:

```powershell
.\tinytop.cmd logs
```

Stop:

```powershell
.\tinytop.cmd stop
```

## Windows Startup Task (No Admin Required, ADR 0043)

TinyTop registers a per-user Windows Scheduled Task (`TinyTop`) at logon (`-LogonType Interactive -RunLevel Limited`, hidden window, restart-on-failure). Unlike a Session 0 Windows SCM service, it requires **no Administrator elevation**, keeps SQLite inside your user `%LOCALAPPDATA%\TinyTop\state`, and runs in your interactive session where DXGI + PDH GPU counters are accessible:

```powershell
.\tinytop.cmd service install   # or: .\tinytop.cmd task install
.\tinytop.cmd service start
.\tinytop.cmd service status
.\tinytop.cmd service stop
.\tinytop.cmd service uninstall
```

The task runs `tinytop-agent.exe serve --host 127.0.0.1 --port 4275 --sqlite <path>`.

## Windows And WSL Running Together

Native Windows defaults to `127.0.0.1:4275` so it does not collide with a WSL/Linux TinyTop daemon on `127.0.0.1:4274`. The Windows command center checks the WSL/Linux default port and warns when another TinyTop daemon is already visible there.

The dashboard also shows a runtime-origin notice when it is served by native Windows or by WSL/Linux. `GET /health` and `GET /api/version` include:

- daemon OS and architecture
- daemon executable path and working directory
- bind host and port
- SQLite URL/path

## Package Manager Support

- **Scoop (included):** [`packaging/scoop/tinytop.json`](../../packaging/scoop/tinytop.json) installs `tinytop-agent-windows-x86_64.exe` as `tinytop-agent.exe` with automatic `.sha256` verification.
- **Future:** winget manifest and signed MSI/MSIX once code signing is configured.

## Verification

Linux-side checks that do not spend GitHub Actions minutes:

```bash
bun test tests/tinytop-powershell.test.ts
cargo check --manifest-path agent/Cargo.toml -p tinytop-collectors --target x86_64-pc-windows-gnu --no-default-features --features windows-collector
```

Remaining Windows-host checks:

- build `tinytop-agent.exe` on Windows
- run `.\tinytop.cmd start`
- verify `http://127.0.0.1:4275/health`
- verify `http://127.0.0.1:4275/api/version`
- install/start/stop/uninstall the Windows service from elevated PowerShell
If you call `tinytop.ps1` directly and PowerShell scripts are disabled, use a process-scoped bypass for only the current shell:

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
.\tinytop.ps1 rust install-binary
```

The `.\tinytop.cmd` wrapper does this for the launched PowerShell process without changing user or machine policy.
