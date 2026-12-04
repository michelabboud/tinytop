# ADR 0043: Native Background Lifecycle — Windows Scheduled Task & macOS `launchd` LaunchAgent

- **Status:** Accepted (supersedes the `New-Service` clause of ADR 0011)
- **Date:** 2026-12-04
- **Related:** `docs/plans/2026-12-04-track-4-windows-macos-plan.md` (Phase 4C), ADR 0011 (Native Windows PowerShell command center), Track 1A (`B2` systemd env propagation)

## Context

1. **Windows (`tinytop.ps1`):** ADR 0011 initially registered `tinytop-agent.exe serve` directly with `New-Service` (Windows Service Control Manager). That fails on real Windows hosts for three reasons:
   - `tinytop-agent.exe` is a standard console executable and does not implement Win32 `StartServiceCtrlDispatcher`, so SCM terminates startup with **Error 1053** after 30 seconds.
   - A `LocalSystem` Windows Service runs in Session 0, where `%LOCALAPPDATA%` points at the system profile rather than the user's profile and interactive DXGI/PDH GPU sessions are isolated.
   - Installing or starting a Windows Service requires Administrator elevation for a personal loopback workstation monitor.

2. **macOS (`tinytop`):** The Bash command center already detected `Darwin` and passed `--features macos-collector` during `rust build`, but only implemented Linux `systemd --user` unit management. macOS users had no native autostart or background lifecycle commands.

## Decision

1. **Windows per-user Scheduled Task (`tinytop.ps1`):**
   - `.\tinytop.ps1 service install|uninstall|start|stop|restart|status` (and alias `.\tinytop.ps1 task ...`) manages a per-user Windows Scheduled Task named `TinyTop` using `Register-ScheduledTask`, `Unregister-ScheduledTask`, `Start-ScheduledTask`, `Stop-ScheduledTask`, and `Get-ScheduledTask`.
   - Runs as the current interactive user (`LogonType Interactive`, `AtLogOn` trigger, hidden window, `ExecutionTimeLimit ([TimeSpan]::Zero)`, `RestartCount 3`, `RestartInterval 1m`, `AllowStartIfOnBatteries`, `DontStopIfGoingOnBatteries`).
   - Requires **no Administrator elevation**, keeps SQLite inside the user's `%LOCALAPPDATA%\TinyTop\state\history.sqlite`, and runs in the user session where DXGI + PDH GPU counters are available.

2. **macOS per-user `launchd` LaunchAgent (`tinytop`):**
   - Added `./tinytop launchd render|install|uninstall|start|stop|restart|status|logs`.
   - Renders `io.tinytop.agent.plist` into `${TINYTOP_LAUNCHD_DIR:-$HOME/Library/LaunchAgents}/io.tinytop.agent.plist` with `RunAtLoad`, `KeepAlive`, `WorkingDirectory`, log paths in `${TINYTOP_LOG_DIR:-$HOME/Library/Logs/TinyTop}`, and explicit `HOST`, `PORT`, and `TINYTOP_HISTORY_DB` environment variables.
   - All interpolated plist strings pass through `xml_escape_value`, which rejects newline characters (matching systemd `B2` hardening) and escapes `&`, `<`, `>`, `"`, and `'`.
   - Uses modern `launchctl bootstrap gui/<uid>`, `launchctl bootout`, `launchctl kickstart -k`, and `launchctl print`.
   - `./tinytop stop` and `./tinytop restart` automatically delegate to `launchd` when `io.tinytop.agent.plist` is installed on macOS.

## Consequences

- Background autostart works out of the box on all three desktop platforms without root/Administrator elevation: Linux (`systemd --user`), macOS (`launchd` LaunchAgent), and Windows (per-user Scheduled Task).
- `tests/tinytop-powershell.test.ts` and `tests/tinytop-macos-launchd.test.ts` guard both platform lifecycle implementations on every CI run.
