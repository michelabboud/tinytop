//! Built-in `--llm-guide [--full]` briefing for AI agents and CLI harnesses.
//!
//! Prints a concise, high-signal operational guide (or the complete manual
//! with `--full`) followed by a `LIVE STATE (read at invocation)` section
//! reporting compiled identity, live daemon reachability, SQLite path/status,
//! and an advisory host telemetry sample without creating or mutating any DB.

use std::{
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::Value as JsonValue;
use tinytop_collectors::NativeCollector;
use tinytop_store::database_path_from_url;

use crate::{mcp, writer};

#[derive(Debug, Clone)]
pub struct LlmGuideOptions {
    pub full: bool,
    pub host: String,
    pub port: u16,
    pub daemon_url: String,
    pub sqlite_url: String,
}

const COMPACT_GUIDE: &str = r#"# tinytop for agents

## Quick path: check live daemon → query MCP or HTTP → fall back to CLI

Examples use a root installation. For a prefixed daemon, append each path to
the Default URL under LIVE STATE, including any configured base path.
Use the listed MCP Streamable HTTP endpoint in place of the sample address.

1. Prefer **MCP (`2026-07-28`, stateless)** when configured or over HTTP:
   `POST http://127.0.0.1:4274/mcp` (Windows: `4275`) — no `initialize` handshake or session ID required.
   Send headers `MCP-Protocol-Version: 2026-07-28`, `Mcp-Method`, and `Mcp-Name`, plus
   `params._meta["io.modelcontextprotocol/protocolVersion"] = "2026-07-28"`.
   Or spawn stdio: `tinytop mcp` (auto-proxies to live daemon; falls back to standalone collector offline).
2. Or query the **local HTTP JSON API** directly (loopback only, read-only `GET`):
   - `GET /api/version` — daemon version, OS/arch, PID, bound port, capabilities, `sampler` lag
   - `GET /api/snapshot` — live CPU, RAM, swap, load, Disk/Net I/O, GPUs, PSI, thermals, filesystems, top processes
   - `GET /api/history/points?source=auto&windowSeconds=3600&limit=240` — multi-tier SQLite history
   - `GET /api/history/coverage` — DB tiers, disk-budget pressure, alerts & OTel status
   - `GET /api/history/markers?windowSeconds=86400` — restarts, settings changes, disk pressure, gaps
3. If no daemon is running (or if HTTP `/mcp` / External API are turned off in Settings or via `--no-mcp` / `--no-api` returning `403`), use the **hermetic CLI** (creates no DB, modifies nothing):
   - `tinytop collect --json` — one-shot live telemetry snapshot
   - `tinytop db stats --json` — SQLite schema version (`userVersion`), tier row counts, disk pressure
   - `tinytop status --json` — daemon health, executable, port, SQLite DB, and service status
   - `tinytop port check --port 4274 --pick-free --json` — check `available` | `tinytop` | `in_use`
   - `tinytop hub status --json` — check reporting and delivery errors. Match the daemon's `--sqlite PATH`. Only join, change sharing or leave on explicit instruction. Use `tinytop hub join -` with non-echoing, unrecorded input. The terminal may echo pasted text. Supply only the tth1 payload. Never log the join line. A running daemon sends current and stored metrics.
   - `tinytop skill status [--json]` / `tinytop skill install <target|all>` — manage embedded `SKILL.md` across 18 AI harnesses

## Core rules for agents

- **Read-only by default:** Never call `PUT /api/settings`, `POST /api/settings/import`, `db reset`, `db vacuum`, or kill processes unless the owner explicitly asks.
- **Check for updates:** `tinytop update check --json` contacts GitHub once when explicitly requested. It never installs anything. Daily checks are disabled by default.
- **No secret leakage:** Never read or print webhook/OTel secret env vars (`TINYTOP_OTEL_HEADERS`, alert header secrets). Settings/exports store env-var names only.
- **Loopback safety & interface switches:** `serve` refuses non-loopback binds (`0.0.0.0`, LAN IPs) unless `--allow-remote` or `TINYTOP_ALLOW_REMOTE=1` is explicitly passed. `/mcp` rejects non-loopback browser `Origin` headers with `403`. MCP (`interfaces.mcpEnabled`) and External JSON API (`interfaces.externalApiEnabled`, dashboard-only mode when off) can be toggled live in Settings or hard-disabled via `--no-mcp`, `--no-api`, and `--no-dashboard`.
- **Port collisions:** Default ports are `4274` (Linux/WSL/macOS) and `4275` (Windows). Use `port check --pick-free` or `serve --auto-port` (`4277..4324`) when occupied by another process; keep `4274` when `status == "tinytop"`.
- **Backups:** Always use `tinytop db backup <out.sqlite>` (online WAL-safe `VACUUM INTO`, never overwrites existing files).
- **MCP tools (all `readOnlyHint: true`, return `content` + `structuredContent`):**
  `get_system_snapshot`, `get_top_processes` (`sortBy`: `cpu|memory`, `grouped: true`), `get_filesystems`, `get_gpu_status`, `get_history_points`, `get_history_sensors`, `get_history_markers`, `get_health`.
- **MCP resources:** `tinytop://snapshot`, `tinytop://health`, `tinytop://settings`.
- **MCP prompts:** `diagnose_performance`, `check_disk_health`.

`tinytop --llm-guide --full` prints the complete manual and LIVE STATE."#;

const FULL_MANUAL_EXTRA: &str = r#"

## Full MCP (`2026-07-28`) reference

### Supported protocol versions
- Latest (default, stateless): `2026-07-28`
- Backwards-compatible (`initialize` handshake): `2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`

### Streamable HTTP transport (`/mcp`)
- `POST /mcp` — JSON-RPC 2.0 request (`200 OK` JSON) or notification (`202 Accepted` empty)
  - Headers: `Content-Type: application/json`, `MCP-Protocol-Version: 2026-07-28`, optional `Mcp-Method` & `Mcp-Name` (validated against body; mismatch returns `400`)
  - Caching: `tools/list`, `resources/list`, and `prompts/list` emit `ETag`; matching `If-None-Match` returns `304 Not Modified`
  - Security: foreign `Origin` header returns `403 Forbidden` unless `--allow-remote`
- `GET /mcp` — returns `405 Method Not Allowed` (`Allow: POST, DELETE`; stateless server)
- `DELETE /mcp` — returns `204 No Content`

### Stateless `2026-07-28` curl example
```sh
curl -fsS http://127.0.0.1:4274/mcp \
  -H 'Content-Type: application/json' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/call' \
  -H 'Mcp-Name: get_top_processes' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_top_processes","arguments":{"sortBy":"cpu","limit":8,"grouped":true},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}'
```

### Tool argument schemas
- `get_system_snapshot`: `{ includeProcesses?: bool, includeFilesystems?: bool }`
- `get_top_processes`: `{ sortBy?: "cpu"|"memory", limit?: 1..50, filter?: string, grouped?: bool }`
- `get_filesystems`: `{ includeSystemMounts?: bool }`
- `get_gpu_status`: `{}`
- `get_history_points`: `{ windowMinutes?: 1..525600, source?: "auto"|"raw"|"rollup"|"5m"|"1h"|"archive", limit?: 1..2000 }`
- `get_history_sensors`: `{ windowMinutes?: 1..525600, sensor?: string, limit?: 1..2000 }`
- `get_history_markers`: `{ windowHours?: 1..8760, limit?: 1..500 }`
- `get_health`: `{}`

## Full HTTP JSON API reference

| Endpoint | Method | Purpose |
| --- | --- | --- |
| `/health` | `GET` | Liveness, version, capabilities, daemon bind/storage metadata |
| `/api/version` | `GET` | Runtime identity, `dashboardAssetsSha256`, `sampler` health (`lastTickDurationMs`, `lagMs`) |
| `/api/snapshot` | `GET` | Latest in-memory `SystemSnapshot` + `sampler` health (`503` only before first tick) |
| `/api/history` | `GET` | Read-only snapshots (`includeSensors=false` to omit sensors, `sinceMs`, `untilMs`, `windowSeconds`, `limit` 1..10000) |
| `/snapshot/collect` | `GET` | Writes a sample. Requires explicit permission and `X-TinyTop-Token`. Use `/api/snapshot` to read. |
| `/api/history/points` | `GET` | Tiered chart series (`source=auto|raw|rollup|5m|1h|archive`) |
| `/api/history/coverage` | `GET` | L1–L4 retention tiers, disk-budget state, archive, alerts & OTel coverage |
| `/api/history/markers` | `GET` | Persisted events (`daemonStart`, `settingsChange`, `diskPressure`, `diskRecovered`, gaps) |
| `/api/history/filesystems` | `GET` | Typed filesystem history (`mount`, `sinceMs`, `untilMs`, `limit`) |
| `/api/history/gpus` | `GET` | Typed GPU history (`adapter`, `sinceMs`, `untilMs`, `limit`) |
| `/api/history/sensors` | `GET` | Stored sensor readings (`sensor`, `sinceMs`, `untilMs`, `limit`) |
| `/api/history/processes` | `GET` | Typed process captures (`fast` or `minute` source, includes `swapBytes`, `cpuRank`, `memoryRank`) |
| `/api/settings` | `GET`/`PUT` | SQLite-backed daemon defaults (thresholds, ladder, thermals, alerts, OTel); every settings write and test route needs `X-TinyTop-Token` (`tinytop token`) |
| `/api/settings/export` | `GET` | Versioned secret-free JSON settings export |
| `/api/settings/import` | `POST` | Validate/apply settings envelope (`?dryRun=true` previews exact `wouldDelete` counts) |
| `/api/alerts/test` | `POST` | Send one test webhook using the saved `alerts.webhookUrl` |
| `/api/otel/metrics` | `GET` | Full `METRIC_REGISTRY` descriptors with enabled/disabled state |
| `/mcp` | `POST` | Stateless MCP `2026-07-28` Streamable HTTP endpoint |

## CLI subcommands

- `tinytop serve [--host <h>] [--port <p>] [--auto-port] [--headless] [--sqlite <url>] [--poll-ms <ms>] [--public-dir <dir>] [--allowed-host <name>] [--allow-remote]`
- `tinytop mode [full|dashboard-only|api-only|headless] [--no-restart] [--sqlite <url>] [--json]`
- `tinytop token [--header] [--sqlite <url>] [--json]` (`tinytop token --header | curl -H @- …` keeps the token out of the process list)
- `tinytop service render|install|uninstall|start|stop|restart|status|logs [--now] [--no-start] [--headless]`
- `tinytop status | doctor`
- `tinytop mcp [--url <daemon-url>] [--sqlite <url>] [--standalone]`
- `tinytop collect [--json] [--sqlite <url>]`
- `tinytop export [--format jsonl|json|toml|csv] [--compress none|gzip] [--window 1h] [--latest] [--out <file>] [--push] [--sqlite <url>]`
- `tinytop port check [--host <h>] [--port <p>] [--pick-free] [--print-port] [--json]`
- `tinytop db stats|check|vacuum|backup <out> [--sqlite <url>] [--json]`
- `tinytop db pre-image status|remove --yes [--sqlite <url>]`
- `tinytop db archive status|export-now [--sqlite <url>]`
- `tinytop config show|get <key>|set <key> <val>|export [--format json|toml] [--out <file>]|import <file> [--dry-run]`
- `tinytop --llm-guide [--full]`
- `tinytop --version`

## Diagnostic playbooks

- **Slow / hot machine:** `get_system_snapshot` → `get_top_processes(sortBy="cpu", grouped=true)` + `get_top_processes(sortBy="memory", grouped=true)` → `get_gpu_status` → `get_history_points(windowMinutes=60)`.
- **Disk space / pressure:** `get_filesystems(includeSystemMounts=false)` → `get_health` → `get_history_markers(windowHours=168)`.
- **What happened earlier:** `get_history_points(windowMinutes=1440, source="auto")` + `get_history_markers(windowHours=24)`."#;

pub async fn render(options: &LlmGuideOptions) -> String {
    let mut out = String::with_capacity(4096);
    out.push_str(COMPACT_GUIDE);
    if options.full {
        out.push_str(FULL_MANUAL_EXTRA);
    }
    out.push_str("\n\n---\n\n## LIVE STATE (read at invocation)\n\n");

    let version = writer::product_version();
    let observed_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);

    out.push_str(&format!(
        "Binary: tinytop v{version} ({}/{})\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    out.push_str(&format!(
        "MCP protocol: {} (supported: {})\n",
        mcp::LATEST_PROTOCOL_VERSION,
        mcp::SUPPORTED_PROTOCOL_VERSIONS.join(", ")
    ));
    out.push_str(&format!("Default URL: {}\n", options.daemon_url));
    out.push_str(&format!(
        "MCP Streamable HTTP: {}/mcp\n",
        options.daemon_url.trim_end_matches('/')
    ));

    // Probe live daemon (read-only GET /api/version, 600ms timeout)
    let daemon_info = probe_daemon(&options.daemon_url).await;
    match &daemon_info {
        Some(info) => {
            let ver = info
                .get("version")
                .and_then(JsonValue::as_str)
                .unwrap_or("unknown");
            let pid = info
                .pointer("/daemon/pid")
                .and_then(JsonValue::as_u64)
                .map(|p| p.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            let caps = info
                .get("capabilities")
                .and_then(JsonValue::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(JsonValue::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let tick_ms = info
                .pointer("/sampler/lastTickDurationMs")
                .and_then(JsonValue::as_u64)
                .map(|v| format!("{v}ms"))
                .unwrap_or_else(|| "n/a".to_string());
            let lag_ms = info
                .pointer("/sampler/lagMs")
                .and_then(JsonValue::as_u64)
                .map(|v| format!("{v}ms"))
                .unwrap_or_else(|| "n/a".to_string());
            out.push_str(&format!(
                "Daemon: running (v{ver}, pid={pid}, capabilities=[{caps}], tick={tick_ms}, lag={lag_ms})\n"
            ));
        }
        None => {
            let port_state = probe_port_state(&options.host, options.port);
            out.push_str(&format!(
                "Daemon: not reachable at {} (port {} is {port_state})\n",
                options.daemon_url, options.port
            ));
        }
    }

    // SQLite DB path inspection (strictly stat-only, never creates a missing file)
    let db_path = database_path_from_url(&options.sqlite_url);
    match db_path {
        Ok(path) => {
            out.push_str(&format!("SQLite DB: {}", describe_db_file(&path)));
        }
        Err(_) => {
            out.push_str(&format!("SQLite DB: {}\n", options.sqlite_url));
        }
    }

    // Advisory live host sample (prefer daemon /api/snapshot if running, else local collect)
    out.push_str(&format!(
        "\nHost sample (advisory), observed_at={observed_at_ms} ms since Unix epoch\n"
    ));
    if let Some(snap_json) = fetch_daemon_snapshot(&options.daemon_url).await {
        append_json_snapshot_summary(&mut out, &snap_json);
    } else {
        let mut collector = NativeCollector::default();
        match collector.collect() {
            Ok(snap) => {
                if let Ok(val) = serde_json::to_value(&snap) {
                    append_json_snapshot_summary(&mut out, &val);
                }
            }
            Err(err) => {
                out.push_str(&format!("- collection error: {err}\n"));
            }
        }
    }

    out.push_str("\nHealth check: tinytop status | tinytop db stats --json | curl -fsS ");
    out.push_str(&options.daemon_url);
    out.push_str("/api/version\n");
    out.push_str("More depth: docs/guides/MCP.md, docs/guides/API.md, and skills/tinytop/SKILL.md in the source repository.\n");

    out
}

fn describe_db_file(path: &Path) -> String {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let mib = (meta.len() as f64) / (1024.0 * 1024.0);
            format!("{} (present, {:.1} MiB)\n", path.display(), mib)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            format!("{} (not created yet)\n", path.display())
        }
        Err(err) => format!("{} (unreadable: {err})\n", path.display()),
    }
}

fn probe_port_state(host: &str, port: u16) -> &'static str {
    let Ok(addr) = writer::resolve_bind_addr(host, port, true) else {
        return "invalid";
    };
    match std::net::TcpListener::bind(addr) {
        Ok(_) => "available",
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => "in_use_by_other_process",
        Err(_) => "unknown",
    }
}

async fn probe_daemon(base_url: &str) -> Option<JsonValue> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(600))
        .build()
        .ok()?;
    let resp = client
        .get(format!("{}/api/version", base_url.trim_end_matches('/')))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    let body: JsonValue = serde_json::from_slice(&bytes).ok()?;
    (body.get("app").and_then(JsonValue::as_str) == Some("tinytop")).then_some(body)
}

async fn fetch_daemon_snapshot(base_url: &str) -> Option<JsonValue> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(600))
        .build()
        .ok()?;
    let resp = client
        .get(format!("{}/api/snapshot", base_url.trim_end_matches('/')))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    serde_json::from_slice::<JsonValue>(&bytes).ok()
}

fn append_json_snapshot_summary(out: &mut String, snap: &JsonValue) {
    let host = snap
        .pointer("/identity/hostname")
        .and_then(JsonValue::as_str)
        .unwrap_or("unknown");
    let platform = snap
        .pointer("/identity/platform")
        .and_then(JsonValue::as_str)
        .unwrap_or("unknown");
    let runtime = snap
        .pointer("/identity/runtime/kind")
        .and_then(JsonValue::as_str)
        .unwrap_or(platform);
    let cores = snap
        .pointer("/cpu/cores")
        .and_then(JsonValue::as_u64)
        .unwrap_or(0);
    let cpu_pct = snap
        .pointer("/cpu/usagePercent")
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0);
    let ram_pct = snap
        .pointer("/memory/usedPercent")
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0);
    let avail_mib = snap
        .pointer("/memory/availableBytes")
        .and_then(JsonValue::as_u64)
        .map(|b| b / (1024 * 1024))
        .unwrap_or(0);
    let swap_pct = snap
        .pointer("/swap/usedPercent")
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0);
    let load1 = snap
        .pointer("/load/one")
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0);
    let gpus = snap
        .get("gpus")
        .and_then(JsonValue::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let has_disk_io = snap.get("diskIo").is_some_and(|v| !v.is_null());
    let has_net_io = snap.get("networkIo").is_some_and(|v| !v.is_null());
    let root_fs = snap
        .get("filesystems")
        .and_then(JsonValue::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|fs| fs.get("mount").and_then(JsonValue::as_str) == Some("/"))
                .or_else(|| arr.first())
        })
        .and_then(|fs| {
            let mount = fs.get("mount").and_then(JsonValue::as_str)?;
            let pct = fs.get("usedPercent").and_then(JsonValue::as_f64)?;
            let avail_gib = fs
                .get("availableBytes")
                .and_then(JsonValue::as_u64)
                .map(|b| (b as f64) / (1024.0 * 1024.0 * 1024.0))
                .unwrap_or(0.0);
            Some(format!("{mount} {pct:.1}% used ({avail_gib:.1} GiB free)"))
        })
        .unwrap_or_else(|| "unavailable".to_string());

    out.push_str(&format!(
        "- host: {host} ({platform}, runtime={runtime}, cores={cores})\n"
    ));
    out.push_str(&format!(
        "- cpu: {cpu_pct:.1}%, load_1m: {load1:.2}, ram: {ram_pct:.1}% ({avail_mib} MiB available), swap: {swap_pct:.1}%\n"
    ));
    out.push_str(&format!(
        "- io_and_gpu: disk_io={has_disk_io}, network_io={has_net_io}, gpus={gpus}\n"
    ));
    out.push_str(&format!("- primary_fs: {root_fs}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn compact_and_full_llm_guide_include_quick_path_and_live_state() {
        let opts = LlmGuideOptions {
            full: false,
            host: "127.0.0.1".to_string(),
            port: 1,
            daemon_url: "http://127.0.0.1:1".to_string(),
            sqlite_url: "sqlite:///tmp/tinytop-does-not-exist-llm-guide.sqlite".to_string(),
        };
        let compact = render(&opts).await;
        assert!(compact.contains("# tinytop for agents"));
        assert!(compact.contains("2026-07-28"));
        assert!(compact.contains("## LIVE STATE (read at invocation)"));
        assert!(compact.contains("Host sample (advisory)"));
        assert!(compact.contains("--llm-guide --full"));
        assert!(!compact.contains("## Full HTTP JSON API reference"));

        let full = render(&LlmGuideOptions { full: true, ..opts }).await;
        assert!(full.contains("## Full MCP (`2026-07-28`) reference"));
        assert!(full.contains("## Full HTTP JSON API reference"));
        assert!(full.contains("## Diagnostic playbooks"));
        assert!(full.contains("## LIVE STATE (read at invocation)"));
    }
}
