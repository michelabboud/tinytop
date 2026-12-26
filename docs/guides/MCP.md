# Model Context Protocol (MCP) Guide

TinyTop includes a native, read-only **Model Context Protocol (MCP)** server built directly into the `tinytop` binary with **zero extra runtime dependencies**.

It implements the **MCP `2026-07-28` specification** (stateless core, per-request `_meta` protocol version, `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name` routing headers, `ETag` caching on list operations, and `structuredContent` tool outputs) while remaining backwards-compatible with `2025-11-25`, `2025-06-18`, `2025-03-26`, and `2024-11-05` (`initialize` handshake).

---

## Quick Setup

### Option 1 — Streamable HTTP (Recommended, Zero Subprocess)

Every running `tinytop serve` daemon exposes the stateless MCP endpoint (on by default; toggleable live in **Settings → General → Daemon → Interfaces & API** or disabled per run with `--no-mcp` / `TINYTOP_DISABLE_MCP=1`) at:

- **Linux / WSL / macOS:** `http://127.0.0.1:4274/mcp`
- **Windows:** `http://127.0.0.1:4275/mcp`

Example MCP client config:

```json
{
  "mcpServers": {
    "tinytop": {
      "url": "http://127.0.0.1:4274/mcp"
    }
  }
}
```

### Option 2 — Local Stdio (`tinytop mcp`)

Works with Claude Code, Codex, Cursor, Antigravity, and any MCP host that spawns a local command:

```json
{
  "mcpServers": {
    "tinytop": {
      "command": "tinytop",
      "args": ["mcp"]
    }
  }
}
```

**Smart hybrid backend:**
- If a local TinyTop daemon is running (`--url`, default `http://127.0.0.1:4274`, or `4275` on Windows), `tinytop mcp` forwards requests over Streamable HTTP with `MCP-Protocol-Version`, `Mcp-Method`, and `Mcp-Name` headers for instant in-memory snapshots.
- If no daemon is running (or `--standalone` is passed), it falls back cleanly to a direct local collector + SQLite reader (`--sqlite <path>`).

---

## Exposed Primitives (Read-Only)

All tools declare `readOnlyHint: true`, `destructiveHint: false`, `idempotentHint: true`, and `openWorldHint: false`, and return both human-readable `content` and machine-readable `structuredContent`.

### Tools

| Tool | Purpose |
| --- | --- |
| `get_system_snapshot` | Live CPU, RAM, swap, load, Disk/Network I/O, GPUs, Linux PSI pressure, thermals, filesystems, and top processes |
| `get_top_processes` | Top processes ranked by `cpu` or `memory` (RSS + swap), optional substring `filter`, `limit`, and `grouped: true` app rollup. Command lines are redacted while `redactionDefault` is on |
| `get_filesystems` | Mounted filesystems with used/available bytes, usage %, inodes, and optional `includeSystemMounts` toggle |
| `get_gpu_status` | Detected GPU adapters (busy %, VRAM used/total, temperature, per-PID usage when available) |
| `get_history_points` | Multi-tier SQLite historical series (`windowMinutes`, `source`: `auto\|raw\|rollup\|5m\|1h\|archive`, `limit`) |
| `get_history_sensors` | Stored sensor readings (`windowMinutes`, optional `sensor` stable ID, `limit`), empty unless thermals are enabled |
| `get_history_markers` | Timeline events (`daemonStart`, `settingsChange`, `diskPressure`, `diskRecovered`, `migration`, coverage gaps) |
| `get_health` | Daemon version, OS/arch, SQLite coverage, retention tiers, disk-budget pressure, sampler health, alerts, and OTel status |

The three history tools read stored observations and events directly. A history query never collects or stores a new snapshot to fill an empty result; live snapshot collection in standalone mode remains a separate behavior.

### Resources

- `tinytop://snapshot` (`application/json`) — Current live workstation snapshot
- `tinytop://health` (`application/json`) — Daemon health, sampler stats, and SQLite coverage
- `tinytop://settings` (`application/json`) — Active secret-free daemon settings

### Prompts

- `diagnose_performance` — Guided workflow to inspect CPU, RAM/swap, I/O, GPU, top apps, and 60-minute history
- `check_disk_health` — Guided workflow to audit volumes, inode usage, DB disk budget, and recent disk-pressure markers

---

## MCP `2026-07-28` Stateless HTTP Example

No `initialize` handshake or session ID is needed:

```bash
curl -fsS http://127.0.0.1:4274/mcp \
  -H 'Content-Type: application/json' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/call' \
  -H 'Mcp-Name: get_system_snapshot' \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "tools/call",
    "params": {
      "name": "get_system_snapshot",
      "arguments": { "includeProcesses": false },
      "_meta": {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "curl", "version": "1.0" }
      }
    }
  }'
```

---

## Built-In Agent Briefing (`--llm-guide`)

Any CLI harness or agent can run:

```sh
tinytop --llm-guide          # Compact quick path + LIVE STATE
tinytop --llm-guide --full   # Complete MCP/HTTP/CLI manual + LIVE STATE
```

The `LIVE STATE` footer probes the local daemon (`version`, `pid`, `capabilities`, `sampler` lag), inspects the SQLite file status (stat-only, never creates a DB), and prints a live advisory host sample.

---

## AI Harness Skill (`SKILL.md` for Claude Code, Codex & Antigravity)

TinyTop embeds its Agent Skill ([`skills/tinytop/SKILL.md`](../../skills/tinytop/SKILL.md)) directly inside the `tinytop` binary, teaching AI coding assistants when and how to use TinyTop's MCP tools, HTTP JSON API, or CLI fallback (`tinytop collect --json`) for workstation diagnostics.

Manage it directly from the CLI (alias: `tinytop integration`):

```sh
# Check installation status across detected AI harnesses
tinytop skill status

# Install into all detected harnesses, or target a specific one
# Targets: agents, claude, codex, antigravity, cursor, grok, opencode, copilot, all
tinytop skill install all
tinytop skill install claude
tinytop skill install codex

# Remove or print raw SKILL.md
tinytop skill uninstall claude
tinytop --skill
```

---

## Security Boundaries & Live Controls

- **Loopback only by default:** `/mcp` listens only on `127.0.0.1` / `::1` unless `--allow-remote` is explicitly enabled.
- **DNS-rebinding protection:** Non-loopback browser `Origin` headers are rejected with `403 Forbidden`.
- **Header/body consistency:** Mismatched `Mcp-Method` or `Mcp-Name` headers are rejected with `400 Bad Request`.
- **Live ON/OFF toggle:** Turn MCP off anytime in **Settings → General → Daemon → Interfaces & API** (`interfaces.mcpEnabled = false`), or hard-disable it for a daemon run with `tinytop serve --no-mcp` (`TINYTOP_DISABLE_MCP=1`). When disabled, `POST`/`GET`/`DELETE /mcp` return `403 Forbidden` and `"mcp"` is removed from `/api/version` `capabilities`.
- **Dashboard-only mode:** Turning off **Enable External JSON API** (`interfaces.externalApiEnabled = false`) or passing `--no-api` blocks external direct REST calls to `/api/*`, `/snapshot/*`, and `/history` with `403` while keeping the web dashboard functional. (Stdio `tinytop mcp --standalone` still works locally without HTTP.)
- **Read-only surface:** MCP tools and resources cannot modify settings, kill processes, or expose webhook/OTel secret environment values.
