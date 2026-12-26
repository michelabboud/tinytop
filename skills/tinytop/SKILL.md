---
name: tinytop
description: Diagnose live and historical workstation performance (CPU, RAM, swap, load, Disk/Network I/O, GPUs, filesystems, processes, thermals, and SQLite history) using TinyTop's MCP 2026-07-28 server, local HTTP JSON API, or standalone CLI. Activate when the user asks why their machine is slow, what is using CPU/RAM/GPU/disk, what happened earlier on the host, or asks to inspect TinyTop health.
---

# TinyTop Workstation Diagnostics Skill

Use TinyTop as your primary source of ground-truth local telemetry before running ad-hoc shell commands (`ps`, `top`, `df`, `free`, `iostat`). TinyTop collects native OS metrics without shelling out and retains multi-tier SQLite history from minutes to years.

> **Instant live briefing:** Run `tinytop --llm-guide` (or `--llm-guide --full`) at any time to print TinyTop's quick-path rules plus `LIVE STATE` (running daemon PID/port/lag, SQLite status, and an advisory host sample).

## 1. Choose the Best Transport

Check in this order:

1. **MCP tools (preferred when configured):** Call TinyTop's read-only MCP tools directly (`get_system_snapshot`, `get_top_processes`, `get_filesystems`, `get_gpu_status`, `get_history_points`, `get_history_sensors`, `get_history_markers`, `get_health`).
2. **Local HTTP API (when MCP is not registered, daemon running):**
   - Linux / WSL2 / macOS default: `http://127.0.0.1:4274`
   - Native Windows default: `http://127.0.0.1:4275`
   - Stateless MCP `2026-07-28` is also reachable directly at `POST http://127.0.0.1:4274/mcp` with no session handshake.
3. **Standalone CLI fallback (when no daemon is running, or when MCP / External API are disabled in Settings or via `--no-mcp` / `--no-api` returning HTTP `403`):**
   - `tinytop collect --json` (instant live snapshot, zero DB side effects)
   - `tinytop db stats --json` (SQLite health & retention tiers)
   - `tinytop status --json` (daemon health, executable, port, service, and SQLite DB)

## 2. Diagnostic Playbooks

### A. "Why is my machine slow / hot / loud?"
1. Call `get_system_snapshot` (or `GET /api/snapshot`) to inspect `cpu.usagePercent`, `memory.usedPercent`, `swap.usedPercent`, `load`, `diskIo`, `networkIo`, `pressure` (Linux PSI), and `sensors` (if thermals enabled).
2. Call `get_top_processes` twice:
   - `{"sortBy": "cpu", "limit": 10, "grouped": true}`
   - `{"sortBy": "memory", "limit": 10, "grouped": true}`
   *(Memory ranking includes RSS + swap, so swapped-out memory hogs still show up.)*
3. Call `get_gpu_status` if GPUs may be involved (Linux DRM/fdinfo, Windows DXGI+PDH, macOS IOKit).
4. Call `get_history_points` (`{"windowMinutes": 60, "source": "auto"}`) to see whether the spike is transient or sustained.
5. For heat, call `get_history_sensors` (`{"windowMinutes": 60}`, optional `sensor` = a `stableId` from `sensors`) to see how temperatures moved.

### B. "Am I running out of disk space?"
1. Call `get_filesystems` (`{"includeSystemMounts": false}`) to inspect capacity (`usedPercent`, `availableBytes`) and inode exhaustion (`inodeUsedPercent`).
2. Call `get_health` (or `GET /api/history/coverage`) to check `disk.pressure` and `disk.freeBytes`.
3. Call `get_history_markers` (`{"windowHours": 168}`) to spot recent `diskPressure` / `diskRecovered` events.

### C. "What happened earlier today or overnight?"
1. Call `get_history_points` with the matching lookback (`windowMinutes`: `360` for 6h, `1440` for 24h, `10080` for 7d, `source: "auto"`).
2. Call `get_history_markers` (`windowHours`: `24` or `168`) to identify restarts (`daemonStart`), config changes (`settingsChange`), coverage gaps, or disk pressure.
3. For per-process history over HTTP: `GET /api/history/processes?sinceMs=<ms>&untilMs=<ms>&limit=60`.

### D. "Is TinyTop healthy?"
- Call `get_health` (or `GET /api/version` + `GET /api/history/coverage`).
- Check `version`, `daemon.os`, `daemon.bind.port`, `sampler.lastTickDurationMs`, `sampler.lagMs` (should be near `0`), `sampleCount`, `alerts.enabled`, and `otel.failures`.

## 3. Quick HTTP & MCP `2026-07-28` Reference

```sh
# Health & version (shows port, OS, capabilities, sampler lag)
curl -fsS http://127.0.0.1:4274/api/version

# Live snapshot
curl -fsS http://127.0.0.1:4274/api/snapshot

# Auto-tiered history points (last 24h)
curl -fsS "http://127.0.0.1:4274/api/history/points?source=auto&windowSeconds=86400&limit=500"

# Stateless MCP 2026-07-28 tool call (no initialize handshake needed)
curl -fsS http://127.0.0.1:4274/mcp \
  -H 'Content-Type: application/json' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/call' \
  -H 'Mcp-Name: get_top_processes' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_top_processes","arguments":{"sortBy":"cpu","limit":8,"grouped":true},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}'
```

*(On native Windows, replace port `4274` with `4275`.)*

### E. Is this machine reporting to a hub?

With TinyTop 0.33.0 or newer, run `tinytop hub status --json` on the monitored machine. Use the same `--sqlite PATH` as the daemon. Check the link, last delivery and reported error before changing anything. A local dashboard can work while the hub is offline.

Joining sends live telemetry and stored history when the daemon runs. Only join, change sharing or leave on explicit instruction. Use `tinytop hub join - --mounts hide --processes off` with a non-echoing, unrecorded input source. Standard input avoids shell history and process arguments but does not disable terminal echo. The operator enters only the one-time payload starting with `tth1,` on standard input, then signals end of input. Never ask for it in chat or put it in logs. See `tinytop hub --help` for sharing controls.

## 4. Safety & Reporting Rules

- **Read-only by default:** Never modify daemon settings (`PUT /api/settings`, `POST /api/settings/import`), kill processes, or reset/vacuum SQLite unless the user explicitly asks you to.
- **No secret leakage:** Never read or print webhook/OTel secret environment variable values (`TINYTOP_OTEL_HEADERS`, alert secret headers).
- **Report facts clearly:** State the exact host/OS/runtime (`Linux`, `WSL`, `macOS`, `Windows`), timestamp/window inspected, concrete numbers (CPU %, RAM/swap GiB, top grouped app names & PIDs), and note clearly when a host has no GPU or disabled thermals.
