# API Guide

This guide documents the local HTTP APIs used by TinyTop.

## Base URLs

| Process | URL | Audience |
| --- | --- | --- |
| Rust collector/dashboard daemon on Linux/WSL/macOS | `http://127.0.0.1:4274` | Browser dashboard, local API clients, MCP `2026-07-28` (`/mcp`) |
| Rust collector/dashboard daemon on native Windows | `http://127.0.0.1:4275` | Browser dashboard, local API clients, MCP `2026-07-28` (`/mcp`) |
| Headless writer (`tinytop serve-writer`) | `http://127.0.0.1:4276` | Headless collector/API without embedded dashboard HTML |

Most TinyTop APIs are `GET` requests. `PUT /api/settings`, `POST /api/settings/import`, `POST /api/alerts/test`, `POST /api/export/test`, and `POST /mcp` are the supported write/RPC endpoints. Legacy `GET /snapshot/collect` also writes a sample and uses the write safeguards below. Unsupported methods return JSON errors with HTTP `405`.

Every route checks `Host`: it must be `localhost`, a `127.x` address, `[::1]`, or a name listed with `--allowed-host` / `TINYTOP_ALLOWED_HOSTS`. A write that carries an `Origin`, including legacy `GET /snapshot/collect`, must come from one of those too. Anything else returns HTTP `403`, and the message says which of the two was refused. A browser behind a reverse proxy sends the public name as `Origin`, so changing settings there needs that name listed whatever `Host` the proxy sends. `--allow-remote` skips both checks but still requires the settings token on protected routes (ADRs 0044, 0049).

The five routes that change settings, store a sample or make the daemon send something (`PUT /api/settings`, `POST /api/settings/import`, `POST /api/alerts/test`, `POST /api/export/test`, `GET /snapshot/collect`) need the settings token in an `X-TinyTop-Token` header. `tinytop token` prints it on the machine that runs the daemon. Without it they return HTTP `401`:

```json
{ "error": "This request needs the settings token. …", "code": "settings_token_required" }
```

Never put the token in a command's arguments: every account on the machine can read them in the process list while the command runs. `tinytop token --header` prints the whole header line, and `curl -H @-` (curl 7.55 or newer) reads it from standard input:

```bash
tinytop token --header | curl -fsS -X POST http://127.0.0.1:4274/api/export/test -H @-
```

The token is stored in `<database>.token`, for example `~/.local/share/tinytop/history.sqlite.token`, readable only by its owner, and stays the same across restarts. Delete the file and restart the daemon to get a new one.

The dashboard keeps an entered token only in the current page's memory; reloading or opening another page asks again on its first protected action. It removes the obsolete `tinytop.settingsToken` local-storage entry without reading it, leaving browser preferences intact. If browser policy blocks removal, a fixed browser-console warning asks you to clear that origin's site data (ADR 0049).

When the daemon has no usable token, the five routes return HTTP `503` with `"code": "settings_token_unavailable"` and the reason in `error`, for example that the file could not be created. A database in memory (`--sqlite sqlite::memory:`) has no file to keep a token beside, so these HTTP writes are unavailable; start the daemon with a database file to get a token (ADR 0046). The timer still collects directly, and read-only routes remain available under their usual policy.

## Dashboard-Only Mode & Interface Controls

TinyTop persists two interface switches under `settings.interfaces` (both `true` by default) and supports per-run CLI/env overrides on `tinytop serve`:

- **`interfaces.mcpEnabled`** (`--no-mcp` / `TINYTOP_DISABLE_MCP=1`): when `false`, `POST`/`GET`/`DELETE /mcp` return HTTP `403` JSON-RPC errors and `"mcp"` is omitted from `/api/version` `capabilities`.
- **`interfaces.externalApiEnabled`** (`--no-api` / `TINYTOP_DISABLE_API=1`): when `false`, TinyTop enters **dashboard-only mode**. Direct external calls to `/api/*` (except `/api/version`), `/snapshot/*`, and `/history` return HTTP `403`. The served dashboard HTML (`/`, `/index.html`, `/embed`) receives a per-process `<meta name="tinytop-ui-token">` and sends `X-TinyTop-UI` automatically on local fetches so the UI and Settings modal continue working and can re-enable External API at any time (saving also needs the settings token). `/health` and `/api/version` remain accessible for local diagnostics (`tinytop status`, `tinytop port check`, `install.sh`).
- **`--no-dashboard`** (`TINYTOP_DISABLE_DASHBOARD=1`): disables embedded HTML/static dashboard routes (`/` and `/embed` return `404`).

## Public Dashboard API

### GET /health

Health check for the Rust collector/dashboard daemon or legacy Bun dashboard process.

Response:

```json
{
  "status": "ok",
  "app": "tinytop",
  "version": "0.2.0",
  "daemon": {
    "os": "windows",
    "arch": "x86_64",
    "install": {
      "executable": "C:\\Users\\michel\\scoop\\shims\\tinytop.exe",
      "workingDirectory": "C:\\Users\\michel\\repos\\tinytop"
    },
    "bind": {
      "host": "127.0.0.1",
      "port": 4275
    },
    "storage": {
      "sqliteUrl": "sqlite://C:\\Users\\michel\\AppData\\Local\\TinyTop\\state\\history.sqlite",
      "sqlitePath": "C:\\Users\\michel\\AppData\\Local\\TinyTop\\state\\history.sqlite"
    }
  }
}
```

### GET /api/version

Identifies the dashboard-serving runtime and product version. Use this when checking whether the new Rust collector/dashboard daemon or the legacy Bun dashboard is serving `127.0.0.1:4274`.

Example:

```bash
curl -fsS http://127.0.0.1:4274/api/version
```

Rust response:

```json
{
  "status": "ok",
  "app": "tinytop",
  "version": "0.2.0",
  "runtime": "rust",
  "component": "collector-dashboard-daemon",
  "dashboard": "embedded",
  "capabilities": ["snapshot", "history", "embed", "mcp"],
  "interfaces": {
    "mcpEnabled": true,
    "externalApiEnabled": true,
    "dashboardEnabled": true,
    "cliDisableMcp": false,
    "cliDisableApi": false
  },
  "daemon": {
    "os": "linux",
    "arch": "x86_64",
    "install": {
      "executable": "/home/michel/.local/bin/tinytop",
      "workingDirectory": "/home/michel"
    },
    "bind": {
      "host": "127.0.0.1",
      "port": 4274
    },
    "storage": {
      "sqliteUrl": "sqlite:///home/michel/.local/share/tinytop/history.sqlite",
      "sqlitePath": "/home/michel/.local/share/tinytop/history.sqlite"
    }
  },
  "sampler": {
    "lastTickDurationMs": 24,
    "lastMaintenanceDurationMs": 12,
    "lastSampleAtMs": 1796338474052,
    "pollIntervalMs": 1500,
    "lagMs": 0
  }
}
```

Legacy Bun response:

```json
{
  "status": "ok",
  "app": "tinytop",
  "version": "0.2.0",
  "runtime": "legacy-bun",
  "component": "dashboard",
  "dashboard": "legacy",
  "collector": {
    "status": "ok",
    "app": "tinytop",
    "version": "0.2.0",
    "runtime": "legacy-bun",
    "component": "collector",
    "dashboard": "none",
    "daemon": {
      "os": "linux",
      "arch": "x64",
      "install": {
        "executable": "/home/michel/.bun/bin/bun",
        "workingDirectory": "/home/michel/projects/tinytop"
      },
      "bind": {
        "host": "127.0.0.1",
        "port": 4276
      },
      "storage": {
        "sqlitePath": "/home/michel/.local/share/tinytop/history.sqlite"
      }
    }
  }
}
```

### Release checks

See [update checks](UPDATES.md) for the read-only `GET /api/updates` cache,
the local token-protected `POST /api/updates/check` request and `PUT /api/updates`
preference. Settings import cannot enable daily checks.

### GET /api/snapshot

An optional `driveSample` contains `capturedAtMs` and `sensors`. Use this time
for the slow NVMe and SATA channels. They disappear when disabled or stale.
Fast sensors have kind `temp` (°C), `fan` (RPM) or `pwm` (raw 0 through 255).
A missing channel has no reading. Zero fan speed is a valid observation.


Returns the latest `SystemSnapshot`. The Rust daemon answers from the collection task's latest in-memory value; before the first collection it returns HTTP `503` with `{"error":"no snapshot yet"}` (the daemon normally collects once before binding). In Bun split mode it proxies to collector `/snapshot/latest`.

Example:

```bash
curl -fsS http://127.0.0.1:4274/api/snapshot
```

Response shape:

```json
{
  "timestamp": "2026-06-24T10:15:46.568Z",
  "filesystemsCapturedAtMs": 1782296146568,
  "identity": {
    "hostname": "devbox",
    "platform": "linux",
    "arch": "x64",
    "distro": "Ubuntu 24.04.4 LTS",
    "kernel": "6.18.33.1-microsoft-standard-WSL2",
    "runtime": {
      "kind": "WSL",
      "confidence": "high",
      "reason": "kernel release/version contains Microsoft WSL markers"
    },
    "uptimeSeconds": 246000
  },
  "cpu": {
    "usagePercent": 4.8,
    "cores": 28,
    "times": {}
  },
  "memory": {
    "totalBytes": 0,
    "availableBytes": 0,
    "usedBytes": 0,
    "usedPercent": 0
  },
  "swap": {
    "totalBytes": 0,
    "freeBytes": 0,
    "usedBytes": 0,
    "usedPercent": 0
  },
  "load": {
    "one": 0,
    "five": 0,
    "fifteen": 0,
    "runnable": 0,
    "totalThreads": 0,
    "lastPid": 0
  },
  "pressure": {
    "cpu": {},
    "memory": {},
    "io": {}
  },
  "filesystems": [],
  "gpus": [
    {
      "id": "pci-0000:02:00.0",
      "vendor": "amd",
      "name": "0x1002:0x6810",
      "driver": "amdgpu",
      "busyPercent": 37.0,
      "memoryUsedBytes": 6000640,
      "memoryTotalBytes": 2147483648,
      "temperatureC": 44.0
    }
  ],
  "sensors": [
    {
      "stableId": "hwmon-coretemp-0-temp1",
      "chip": "coretemp",
      "kind": "temp",
      "label": "Package id 0",
      "value": 54.0,
      "max": 105.0,
      "crit": 105.0
    }
  ],
  "processes": [
    {
      "pid": 4242,
      "command": "gpu-worker",
      "cpuPercent": 12.5,
      "memoryPercent": 1.2,
      "rssBytes": 67108864,
      "swapBytes": 0,
      "cpuRank": 0,
      "memoryRank": 7,
      "gpuPercent": 18.5
    }
  ]
}
```

The example above is shortened. The Rust daemon also attaches a `sampler` object (`lastTickDurationMs`, `lastMaintenanceDurationMs`, `lastSampleAtMs`, `pollIntervalMs`, `lagMs`) to `/api/snapshot`, `/snapshot/latest`, `/version`, and `/api/version` computed against the current clock so clients can detect sampler lag immediately even while `/api/snapshot` answers from memory. `filesystemsCapturedAtMs` is Unix time in milliseconds and can be older than `timestamp` between filesystem checks. `cpu.times` is optional: it is present on the Linux collector and absent on the sysinfo-based macOS/Windows collectors. Filesystem rows and pressure data are included when present, `load.runnable`, `load.totalThreads`, and `load.lastPid` are omitted when their collector has no source, and `processes.length` is between `topProcessCount` and twice that (see "The process object" below). `gpus` is absent when no adapter is detected. Each GPU row always carries `id`, `vendor`, `name`, and `driver`; its metric fields are absent when unavailable. `busyPercent` is absent on the first fdinfo tick, on proprietary-NVIDIA identity-only adapters, and whenever the selected source cannot report it. On Linux, fdinfo-derived adapter busy is a lower bound over processes readable by the daemon's user, and `processes[].gpuPercent` covers only those readable processes; `gpuPercent` is absent when no per-process source is available.

#### The process object

Every route that returns processes returns the same object: `/api/snapshot`, `/snapshot/latest` and `/snapshot/collect` (in `processes`), `/api/history` and `/history` (in each sample's `snapshot.processes`), and `/api/history/processes` (in each capture's `processes`, with three more keys described there).

| Key | Type | Present | Meaning |
| --- | --- | --- | --- |
| `pid` | integer | always | Process id |
| `name` | string | live snapshots, when known | The executable's file name, such as `python3` or `Code.exe`, from the operating system. Stored history does not keep it |
| `command` | string | always | Command line. With `redactionDefault` on, values that look like secrets read `[redacted]`: password, token and key flags or assignments, `Authorization` headers, logins in URLs, `user:password` after `-u` or `--user`, and the password options of `mysql`, `redis-cli` and `sshpass`. This is pattern matching, so an unusual form can get through (ADR 0045) |
| `cpuPercent` | number | always | CPU used since the previous collection, as a percentage of **one core**: 100 is one core fully used, and a process running on several cores reads above 100, up to 100 × the core count (the scale `top` and `ps` use). It is not a share of the whole machine. The first sample after the daemon starts, and a one-shot `collect`, measure over 200 ms instead. A process first seen in a sample reads 0 there. The legacy Bun collector reports the `pcpu` figure of `ps` instead: the same unit, averaged over the process's whole lifetime **History recorded before 0.15.1 is not usable for this field:** it is almost always `0` and occasionally several times too high (the collector divided by CPU time since boot), and raw samples and process captures carry `processCpuUnreliable: true` when they predate the earliest known fixed daemon start. Without a recorded boundary the age is unknown. See [ADR 0066](../adr/0066-process-history.md). |
| `memoryPercent` | number | always | Resident memory as a share of total RAM |
| `rssBytes` | integer | always | Resident memory (RSS) in bytes |
| `swapBytes` | integer | when known | Swapped-out memory in bytes. **Absent means unknown, not zero**; a present `0` is a measured zero |
| `cpuRank` | integer | when the process is in the CPU list | Zero-based position in the top N by CPU |
| `memoryRank` | integer | when the process is in the memory list | Zero-based position in the top N by memory, where memory is `rssBytes + swapBytes` |
| `parentPid`, `startedAt` | integer, RFC 3339 string | when the collector has them | Parent process id and start time |
| `gpuPercent` | number | when a per-process GPU source exists | GPU share |

A process can exit between enumeration and the swap read. TinyTop checks
the process start time afterward and omits an uncertain swap value. Very
new processes can therefore lack a swap reading during their first second.
A second collection inside the minimum process CPU sampling interval waits
for the remainder of that interval before refreshing the process table.

**How many rows.** `topProcessCount` (N, `1`–`50`, default `12`) is the length of *each* of two lists: the top N by CPU and the top N by memory (RSS plus swap). A sample carries their union with each process once, so between N and 2N rows, or fewer on a host that runs fewer than N processes: the CPU list first, in CPU order, then the processes that are only in the memory list, in memory order. `processes.length` is therefore between N and 2N. No route takes a parameter to choose a list; a client builds them itself:

- **By CPU:** the rows that have `cpuRank`, sorted by it.
- **By memory:** the rows that have `memoryRank`, sorted by it.

**Three cases a client must handle.**

1. **A capture in which no row has `memoryRank` has no by-memory list.** It was written by a writer older than schema v6 (before the file was migrated, or by an old daemon left running after it), or stored from a snapshot that carried no ranks. Every row of such a capture comes back with `cpuRank` equal to its position (ADR 0037) and without `swapBytes`. Say that there is no memory list for it; do not show an empty one.
2. **A row with neither rank can occur only in a mixed capture**, one where at least one other row has a rank. The Rust collectors never emit one. Put such a row in neither list.
3. **A missing `swapBytes` is unknown**: a platform that does not expose per-process swap, a kernel thread, a process that exited during the read. Show a dash, never `0`.

The legacy Bun collector (`TINYTOP_RUNTIME=legacy`) is the one producer that reports no ranks and no swap at all: its live `processes` are a fixed ten rows in CPU order with only the five always-present keys. Read rows with no rank anywhere as the CPU list, in the order received, with no by-memory list.

`sensors` is present only when non-empty. T17 emits CPU temperature rows with
`kind: "temp"`; `max` and `crit` are absent when the kernel omits them or
reports an implausible threshold. `stableId` is the stable per-sensor key for a
chart series: it remains constant across daemon restarts and kernel relabels,
and never contains the unstable `hwmonN` directory index. Its grammar is
`hwmon-<chip>-<same-name-occurrence>-temp<N>`; the occurrence is the zero-based
count among chips with that trimmed name in sorted hwmon-path order.

### GET /api/settings

Returns dashboard defaults from the Rust daemon's SQLite `app_settings` table. In legacy Bun fallback mode the dashboard exposes the same shape in memory so the UI remains usable, but durable settings are owned by the Rust daemon.

Example:

```bash
curl -fsS http://127.0.0.1:4274/api/settings
```

Response:

```json
{
  "defaultTheme": "midnight",
  "defaultGraphMode": "line",
  "pollIntervalMs": 1500,
  "defaultHistoryWindow": "live",
  "retentionHours": 72,
  "rollupRetentionDays": 30,
  "targetDatabaseBytes": 134217728,
  "topProcessCount": 12,
  "redactionDefault": false,
  "filesystems": {
    "includeContainerMounts": false,
    "sampleChangeThresholdBytes": 1073741824,
    "sampleHeartbeatMinutes": 15
  },
  "thermal": { "enabled": false, "extraChips": [] },
  "driveTemps": { "nvme": false, "sata": false },
  "fans": { "enabled": false, "chips": [] },
  "otel": {
    "enabled": false,
    "endpoint": "http://127.0.0.1:4318/v1/metrics",
    "protocol": "http/protobuf",
    "intervalSec": 60,
    "headersEnvVar": "TINYTOP_OTEL_HEADERS",
    "serviceName": "tinytop",
    "disabledMetrics": [],
    "resourceAttributes": {}
  },
  "retentionLadder": {
    "l1": { "keepDays": 3 },
    "l2": { "keepDays": 30 },
    "l3": { "enabled": true, "keepDays": 90 },
    "l4": { "enabled": true, "keepDays": 730 },
    "detailIntervalSec": 60,
    "processFastKeepHours": 24
  },
  "thresholds": {
    "cpuWarn": 80,
    "cpuCritical": 95,
    "memoryWarn": 85,
    "memoryCritical": 95,
    "diskWarn": 85,
    "diskCritical": 95,
    "loadWarn": 80,
    "loadCritical": 100,
    "pressureWarn": 10,
    "pressureCritical": 25
  },
  "enabledSections": {
    "overview": true,
    "history": true,
    "filesystem": true,
    "pressure": true,
    "processes": true
  }
}
```

`topProcessCount` is the length of each of a sample's two process lists, the top N by CPU and the top N by memory (RSS plus swap), in `/api/snapshot` and in both process history tables; a sample holds between N and 2N processes (see "The process object" under `GET /api/snapshot`). It defaults to `12` and accepts `1`–`50`; a value outside that range is refused with `400 {"error":"topProcessCount must be between 1 and 50"}`, and a non-integer or absent value with `400 {"error":"settings document could not be decoded: …"}`. A stored value is never rewritten by an upgrade. A change saved through the dashboard, `PUT /api/settings`, or `POST /api/settings/import` is effective from the next collection, which begins after the save returns; the tick's settings reload remains a backstop for changes made by other means.

`otel.disabledMetrics` is a list of metric names that the Rust daemon does not record or export. It accepts at most 64 unique entries; each must be 1–128 characters matching `^[a-z][a-z0-9._]*$`. An unknown but well-formed name is accepted and preserved so configuration documents can round-trip between different TinyTop versions. An absent `disabledMetrics` key defaults to an empty list, so all metrics are exported.

Each `thermal.extraChips` entry must match `^[a-z0-9_]{1,32}$`. The reserved
names `amdgpu` and `i915` belong to GPU telemetry. Use `driveTemps.nvme` for NVMe temperatures. Fans can be enabled independently for selected chips.

### GET /api/packwatch

The development build returns a read-only snapshot of local and paired health
checks, recent incidents and notification counts. Requires the settings token
in `X-TinyTop-Token` and the normal dashboard or external API access. Returns
401 without a valid token and 503 if health state cannot be read. Responses
are not cached. No peer certificates, private targets or alert destinations
are returned. Watchdog-only mode does not run the dashboard HTTP server.
See the [operator guide](PACKWATCH.md).

### GET /api/otel/metrics

Returns the Rust daemon's metric registry in registry order. Each entry includes its current persisted `disabled` state. `unknown` contains disabled names that are well-formed but have no matching metric in this build; those names are inert and preserved. The route is read-only, accepts no query parameters, and is not served by the legacy Bun runtime.

Example:

```bash
curl -fsS http://127.0.0.1:4274/api/otel/metrics
```

Hardware gauges identify devices with `hw.id`. Temperatures use the hottest
reading per chip or drive slot. Set `otel.allSensors` to true for individual
channels. Both modes cap sensor readings at 32 and adapters at eight in
stable ID order. The four hardware metrics add at most 64 points per export.
GPU memory usage is an instantaneous byte gauge, unlike the convention's
UpDownCounter. Missing values and undefined ratios produce no point.

Default response:

```json
{
  "metrics": [
    {
      "name": "system.cpu.utilization",
      "unit": "1",
      "family": "cpu",
      "description": "CPU utilization as a fraction of capacity.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.memory.utilization",
      "unit": "1",
      "family": "memory",
      "description": "Used memory as a fraction of total memory.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.memory.usage",
      "unit": "By",
      "family": "memory",
      "description": "Used memory in bytes.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.memory.limit",
      "unit": "By",
      "family": "memory",
      "description": "Total memory limit in bytes.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.paging.utilization",
      "unit": "1",
      "family": "swap",
      "description": "Used swap as a fraction of total swap.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.cpu.load_average.1m",
      "unit": "{thread}",
      "family": "cpu",
      "description": "One-minute system load average.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.cpu.load_average.5m",
      "unit": "{thread}",
      "family": "cpu",
      "description": "Five-minute system load average.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.cpu.load_average.15m",
      "unit": "{thread}",
      "family": "cpu",
      "description": "Fifteen-minute system load average.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.filesystem.utilization",
      "unit": "1",
      "family": "filesystem",
      "description": "Used filesystem capacity as a fraction of total capacity.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "system.filesystem.usage",
      "unit": "By",
      "family": "filesystem",
      "description": "Used and free filesystem capacity in bytes.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "tinytop.load.percent",
      "unit": "%",
      "family": "load",
      "description": "One-minute load average as a percentage of CPU capacity.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "tinytop.pressure.some",
      "unit": "%",
      "family": "pressure",
      "description": "Ten-second Linux PSI some-stall percentage by resource.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "tinytop.pressure.full",
      "unit": "%",
      "family": "pressure",
      "description": "Ten-second Linux PSI full-stall percentage by resource.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "tinytop.disk.io.read_bytes_per_sec",
      "unit": "By/s",
      "family": "disk_io",
      "description": "Aggregate whole-disk read throughput in bytes per second.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "tinytop.disk.io.write_bytes_per_sec",
      "unit": "By/s",
      "family": "disk_io",
      "description": "Aggregate whole-disk write throughput in bytes per second.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "tinytop.network.io.rx_bytes_per_sec",
      "unit": "By/s",
      "family": "network_io",
      "description": "Aggregate non-loopback network receive throughput in bytes per second.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "tinytop.network.io.tx_bytes_per_sec",
      "unit": "By/s",
      "family": "network_io",
      "description": "Aggregate non-loopback network transmit throughput in bytes per second.",
      "semanticConvention": false,
      "disabled": false
    },
    {
      "name": "hw.temperature",
      "unit": "Cel",
      "family": "hardware",
      "description": "Temperature by chip, channel or graphics adapter.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "hw.gpu.utilization",
      "unit": "1",
      "family": "hardware",
      "description": "Fraction of graphics processing capacity in use.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "hw.gpu.memory.utilization",
      "unit": "1",
      "family": "hardware",
      "description": "Fraction of graphics memory in use.",
      "semanticConvention": true,
      "disabled": false
    },
    {
      "name": "hw.gpu.memory.usage",
      "unit": "By",
      "family": "hardware",
      "description": "Graphics memory in use in bytes.",
      "semanticConvention": true,
      "disabled": false
    }
  ],
  "unknown": []
}
```

### PUT /api/settings

Persists daemon dashboard defaults. The payload must use the same shape returned by `GET /api/settings`. Invalid enum values or out-of-range numbers return HTTP `400`.

Example:

```bash
tinytop token --header | curl -fsS -X PUT http://127.0.0.1:4274/api/settings \
  -H @- \
  -H 'content-type: application/json' \
  --data '{"defaultTheme":"aurora","defaultGraphMode":"line","pollIntervalMs":3000,"defaultHistoryWindow":"7d","retentionHours":96,"rollupRetentionDays":45,"targetDatabaseBytes":268435456,"topProcessCount":12,"redactionDefault":false,"thresholds":{"cpuWarn":80,"cpuCritical":95,"memoryWarn":85,"memoryCritical":95,"diskWarn":85,"diskCritical":95,"loadWarn":80,"loadCritical":100,"pressureWarn":10,"pressureCritical":25},"enabledSections":{"overview":true,"history":true,"filesystem":true,"pressure":true,"processes":true}}'
```

The Settings dialog separates browser-local choices from daemon defaults:

| Scope | Storage |
| --- | --- |
| Active theme, graph mode, history window, visible series, process table state, filesystem system-mount toggle, and last section for this browser | `localStorage` |
| Settings token for protected HTTP actions | Current page memory only; never browser storage |
| Default theme, graph mode, refresh interval, retention/rollup defaults, target DB budget, warning/critical thresholds, and enabled sections | SQLite `app_settings` |

### POST /api/settings/import

Validates and applies a versioned settings envelope. With `?dryRun=true`, the endpoint performs no write and returns validation errors, warnings, changed keys, and `wouldDelete`. The deletion preview includes `l1Rows`, each enabled rollup tier, `processFastRows`, archive movement, `gpuSampleRows`, and `sensorSampleRows`; GPU and sensor rows use the candidate L1 horizon. When planning against an existing schema-v3 or schema-v4 database without migrating it, the corresponding absent GPU or sensor sample table is reported as zero rows rather than failing or omitting the field. Either absent field from an older daemon is also equivalent to zero.

### GET /api/history

Returns persisted recent history. The Rust daemon assembles each snapshot from typed tables; the legacy Bun collector remains a separate legacy runtime. The query parameters bound the read result only; they do not prune SQLite history.

On the Rust daemon this route and its `/history` alias only read persisted samples, including when no time bounds are supplied. An empty database or requested window returns HTTP `200` with `{"samples":[]}` without collecting or storing a snapshot. HEAD has the same read-only behavior and returns no body. This replaces the older relative-window fallback that collected on an empty result. The sampler continues collecting on startup and its timer; clients that need an immediate stored observation can use the authorized `GET /snapshot/collect` route.

The dashboard timeline uses explicit `since_ms` and `until_ms` bounds for its Live, 15m, and 1h raw-snapshot presets. The 6h, 24h, 7d, 30d, 90d, 1y, and All presets use one `/api/history/points?source=auto&limit=10000` request so the server selects the finest retained tier that fits the complete range.

Query parameters:

| Parameter | Type | Default | Description |
| --- | --- | --- | --- |
| `limit` | integer | `120` | Maximum number of samples returned by this request; clamped to `1..10000` |
| `window_seconds` | integer | collector default `300` | Relative time window when `since_ms` is absent |
| `since_ms` | integer | derived from `window_seconds` | Inclusive Unix epoch millisecond lower bound |
| `until_ms` | integer | none | Inclusive Unix epoch millisecond upper bound |
| `includeSensors` | boolean | `true` | Rust daemon: explicit `false` omits the `sensors` property from each response snapshot; `include_sensors` is an alias |

Example:

```bash
curl -fsS 'http://127.0.0.1:4274/api/history?limit=3&window_seconds=300'
```

Response:

```json
{
  "samples": [
    {
      "capturedAtMs": 1782296146568,
      "snapshot": {
        "timestamp": "2026-06-24T10:15:46.568Z"
      }
    }
  ]
}
```

Samples are returned oldest first.

The Rust daemon's legacy `/history` alias accepts the same parameters. Omitted or `includeSensors=true` preserves sensor readings and existing response behavior. Use `includeSensors=false` when the client does not need historic thermals; the dashboard keeps its readings for history scrubbing. This controls response bytes only: sensor collection, stored history, database assembly, exports, `/api/history/sensors`, and all other snapshot fields are unchanged. Hosts with no stored sensor readings have no bytes to omit. Boolean values must be exactly `true` or `false`; invalid values or repeated spellings of this parameter return HTTP `400`. The legacy Bun runtime does not implement this opt-out.

```bash
curl -fsS 'http://127.0.0.1:4274/api/history?limit=120&window_seconds=300&includeSensors=false'
```

Retention note: The API default window is 300 seconds when no explicit window is supplied. In Rust, `/api/history` is assembled from typed tables and returns assembleable L1 rows through the ladder horizon; assembled samples carry the GPU rows stored for the same capture. `retentionHours` is only the derived L1 compatibility mirror. Each sample's `snapshot.processes` holds the process objects described under `GET /api/snapshot` ("The process object"), with `swapBytes`, `cpuRank` and `memoryRank` as stored for that capture; a capture written before schema v6 has `cpuRank` on every row and no `memoryRank` or `swapBytes`. History snapshots omit `cpu.times` and every `pressure.*.{some,full}` line. `load.runnable`, `load.totalThreads`, and `load.lastPid` are absent keys—not `null`—when the collector has no source. The legacy Bun split path keeps raw SQLite rows until manual archive/reset.

### GET /api/history/points

Rust daemon endpoint that returns chart-ready metric points from L1 raw, L2 one-minute, L3 five-minute, L4 hourly, or the queryable archive. This is additive; `/api/history` returns recent snapshots assembled from the typed tables (no `cpu.times`, no pressure lines; `load.runnable`/`totalThreads`/`lastPid` are absent when the collector has no source).

Query parameters:

| Parameter | Type | Default | Description |
| --- | --- | --- | --- |
| `limit` | integer | `120` | Maximum number of points, clamped to `1..10000` |
| `window_seconds` | integer | `300` | Relative time window when `since_ms` is absent |
| `since_ms` | integer | derived from `window_seconds` | Inclusive lower bound |
| `until_ms` | integer | none | Inclusive upper bound |
| `source` | enum | `auto` | `auto`, `raw`, `rollup` (one minute), `5m`, `1h`, or `archive` |

Example:

```bash
curl -fsS 'http://127.0.0.1:4274/api/history/points?source=rollup&limit=720'
```

Response:

```json
{
  "points": [
    {
      "capturedAtMs": 1782296146568,
      "source": "rollup",
      "sampleCount": 2,
      "cpuUsagePercent": 20.0,
      "memoryUsedPercent": 40.0,
      "swapUsedPercent": 0.0,
      "loadPercent": 15.0,
      "rootUsedPercent": 73.0
    }
  ],
  "source": "rollup",
  "resolutionMs": 60000,
  "available": true
}
```

`source` reports the selected tier, `resolutionMs` reports its nominal bucket width, and `available:false` marks the intentionally empty archive response until queryable archive reads land.

### GET /api/history/filesystems

Rust daemon endpoint for typed filesystem history. Since schema v3, it returns the rows stored on change rather than one row per enumeration; `/api/history` separately uses those rows and mount-presence events to assemble each snapshot. It accepts inclusive `sinceMs` / `untilMs`, optional exact `mount`, and `limit` clamped to `1..10000`; snake_case time aliases are also accepted. The response is `{ "filesystems": [...] }`, with each row containing `capturedAtMs`, `mount`, `filesystem`, `type`, byte/usage fields, and nullable inode fields.

### GET /api/history/gpus

Rust daemon endpoint for per-adapter GPU history. It accepts inclusive `sinceMs` / `untilMs`, `limit` from `1` through `10000`, and optional `adapter` as an exact stable-adapter-ID match. Snake-case time aliases are also accepted. Results are ordered oldest first.

```bash
curl -fsS 'http://127.0.0.1:4274/api/history/gpus?sinceMs=1782292546568&adapter=pci-0000%3A02%3A00.0&limit=1'
```

Response:

```json
{
  "gpus": [
    {
      "capturedAtMs": 1782296146568,
      "id": "pci-0000:02:00.0",
      "vendor": "amd",
      "name": "0x1002:0x6810",
      "driver": "amdgpu",
      "busyPercent": 37.0,
      "memoryUsedBytes": 6000640,
      "memoryTotalBytes": 2147483648,
      "temperatureC": 44.0
    }
  ]
}
```

Every row has `capturedAtMs`, `id`, `vendor`, `name`, and `driver`. `busyPercent`, `memoryUsedBytes`, `memoryTotalBytes`, and `temperatureC` are absent when the backend has no value. Linux fdinfo-derived busy has the same readable-process limitation as the live snapshot.

### GET /api/history/sensors

Rust daemon endpoint for stored hardware sensor readings. It accepts inclusive `sinceMs` / `untilMs`, `limit` from `1` through `10000` (default `120`), and optional `sensor` as an exact `stableId` match. Snake-case time aliases are also accepted. `limit` counts readings, not ticks, and keeps the newest; results are ordered oldest first. Any enabled sensor source can contribute rows, including independently enabled drives and fans.

```bash
curl -fsS 'http://127.0.0.1:4274/api/history/sensors?sensor=hwmon-coretemp-0-temp1&limit=1'
```

Response:

```json
{
  "sensors": [
    {
      "capturedAtMs": 1782296146568,
      "stableId": "hwmon-coretemp-0-temp1",
      "chip": "coretemp",
      "kind": "temp",
      "label": "Package id 0",
      "value": 61.5,
      "max": 100.0,
      "crit": 105.0
    }
  ]
}
```

`max` and `crit` are the sensor's current limits and are absent when the chip reports none. The same readings appear as `sensors` inside `/api/history` samples and in `jsonl`, `json` and `toml` exports; the `csv` export keeps its fixed columns and has no temperatures.

### GET /api/history/processes

Rust daemon endpoint for typed process history. It accepts inclusive `sinceMs` / `untilMs` and a capture-group `limit` clamped to `1..10000`; snake_case time aliases are also accepted. The response is `{ "source": "fast" | "minute", "captures": [{ "capturedAtMs": ..., "processes": [...] }] }`; each capture is complete (every row stored for that instant, between N and 2N of them) and each row is the process object described under `GET /api/snapshot`, plus `rank`.

```bash
curl -fsS 'http://127.0.0.1:4274/api/history/processes?sinceMs=1782292546568&limit=1'
```

Response:

```json
{
  "source": "fast",
  "captures": [
    {
      "capturedAtMs": 1782296146568,
      "processes": [
        {
          "rank": 0,
          "pid": 4242,
          "command": "tinytop-agent serve",
          "cpuPercent": 12.5,
          "memoryPercent": 1.2,
          "rssBytes": 67108864,
          "parentPid": 1,
          "startedAt": "2026-06-24T10:00:00Z",
          "gpuPercent": 18.5,
          "swapBytes": 0,
          "cpuRank": 0,
          "memoryRank": 7
        },
        {
          "rank": 12,
          "pid": 18694,
          "command": "mai-core",
          "cpuPercent": 0.0,
          "memoryPercent": 0.1,
          "rssBytes": 107374182,
          "parentPid": null,
          "startedAt": null,
          "swapBytes": 2791728742,
          "memoryRank": 0
        }
      ]
    }
  ]
}
```

The example is shortened to two of the capture's rows: one in both lists, and one that is only in the memory list (small RSS, large swap).

Row keys on this route:

| Key | Present | Note |
| --- | --- | --- |
| `rank` | always | The row's ordinal within its capture, `0..length`. **It is not a CPU position**: the CPU list comes first, so `rank` equals `cpuRank` on the first N rows only. Use `cpuRank` and `memoryRank` |
| `pid`, `command`, `cpuPercent`, `memoryPercent`, `rssBytes` | always | |
| `parentPid`, `startedAt` | always | Serialised as `null` when absent (on the snapshot routes they are omitted instead) |
| `gpuPercent`, `swapBytes`, `cpuRank`, `memoryRank` | when known | **Omitted**, never `null`, when unknown or when the process is not in that list |

The row-count rule and the three client cases under "The process object" apply to every capture here. The minute tier is a copy of the one tick that was due in that minute, so its ranks and swap are that tick's, not an average.

The response uses `fast` only when `sinceMs` is present and falls within `processFastKeepHours` of the current time; an open-ended or older window uses `minute`.

### GET /api/history/markers

Rust daemon endpoint that returns durable timeline markers from daemon events and computed coverage gaps.

Marker types:

- `daemonStart`
- `settingsChange`
- `coverageGap`

Example:

```bash
curl -fsS 'http://127.0.0.1:4274/api/history/markers?limit=50&expected_gap_ms=60000'
```

Response:

```json
{
  "markers": [
    {
      "occurredAtMs": 1782296146568,
      "markerType": "settingsChange",
      "label": "Settings changed",
      "details": { "changed": ["targetDatabaseBytes"] }
    }
  ]
}
```

### GET /api/history/coverage

Rust daemon endpoint that returns history coverage metadata for the dashboard rail. Legacy Bun split mode may return `404`; the dashboard handles that by showing unavailable coverage values.

Example:

```bash
curl -fsS http://127.0.0.1:4274/api/history/coverage
```

Response:

```json
{
  "sampleCount": 120,
  "oldestCapturedAtMs": 1782292546568,
  "newestCapturedAtMs": 1782296146568,
  "retentionHours": 72,
  "rollupRetentionDays": 30,
  "rollupBucketCount": 60,
  "databaseBytes": 1048576,
  "targetDatabaseBytes": 134217728,
  "databaseBudgetPercent": 0.78,
  "rollupOldestCapturedAtMs": 1782292546568,
  "rollupNewestCapturedAtMs": 1782296146568,
  "tiers": [
    { "tier": "l1", "enabled": true, "keepDays": 3, "resolutionMs": 1500, "bucketCount": 120, "oldestMs": 1782292546568, "newestMs": 1782296146568 },
    { "tier": "l2", "enabled": true, "keepDays": 30, "resolutionMs": 60000, "bucketCount": 60, "oldestMs": 1782292546568, "newestMs": 1782296146568 },
    { "tier": "l3", "enabled": true, "keepDays": 90, "resolutionMs": 300000, "bucketCount": 12, "oldestMs": 1782292546568, "newestMs": 1782296146568 },
    { "tier": "l4", "enabled": true, "keepDays": 730, "resolutionMs": 3600000, "bucketCount": 1, "oldestMs": 1782292546568, "newestMs": 1782296146568 }
  ],
  "detailIntervalSec": 60,
  "thermal": { "enabled": true, "sensorCount": 5, "oldestCapturedAtMs": 1782292546568, "newestCapturedAtMs": 1782296146568 },
  "disk": { "freeBytes": null, "minFreeBytes": 5368709120, "pressure": false, "lastCheckMs": null },
  "archive": {
    "queryable": { "enabled": false, "path": "history-archive.sqlite", "bucketCount": 0, "oldestMs": null, "newestMs": null },
    "cold": { "enabled": false, "directory": "", "exportedUntilMonth": null, "fileCount": 0, "bytes": 0 }
  },
  "migration": null
}
```

`detailIntervalSec` is the filesystem check interval in seconds (`15`–`3,600`); cached filesystem rows are served between checks. `thermal` is absent until thermals have been enabled or sensor rows exist; it reports only enablement, counts, and time bounds, never sensor values. `unknownKindSensors` appears when the database holds sensors of a kind that this version does not know, for example after a downgrade; history leaves their readings out.

`alerts` (Rust daemon, since 0.22.0) reports webhook-alert health: `enabled`, `webhookTarget` (only `scheme://host[:port]` — the path and query of the saved URL may carry a secret and are never returned here), `consecutiveTicks`, `cooldownSec`, `sentCount`, `failureCount`, `lastSentMs`, `lastFailureMs` and a sanitized `lastError`. `alerts` and `otel` also carry `headersNote` when the saved headers variable was replaced on upgrade (ADR 0044) and its replacement is not set, which means that messages go out without headers.

### POST /api/alerts/test

Rust daemon endpoint (since 0.22.0, ADR 0041). Sends one test message (`"kind": "test"`) to the **saved** `alerts.webhookUrl`, even while `alerts.enabled` is `false`, so a receiver can be verified before alerts are switched on. The request has no body and never accepts a URL. Headers named by `alerts.headersEnvVar` (read from the daemon's environment, format `key=value,key2=value2`, values percent-decoded) are attached; their values are never logged or returned.

```bash
tinytop token --header | curl -fsS -X POST http://127.0.0.1:4274/api/alerts/test -H @-
```

| Status | Body |
| --- | --- |
| `200` | `{ "ok": true, "httpStatus": 204, "durationMs": 12 }` |
| `400` | `{ "error": "alerts.webhookUrl must be an http:// or https:// URL ... save a valid URL first" }` |
| `502` | `{ "ok": false, "error": "webhook returned HTTP 500" }` — the error never contains the URL or a header value |

Delivery has a 3 s connect and 5 s total timeout and does not follow redirects. A critical/recovery message has the same JSON shape: `source`, `kind` (`critical`, `recovery`, `test`), `metric` (`cpu`, `memory`, `disk`, `load`, `pressure`, `temperature`), `value`, `threshold`, `unit` (`%` or `°C`, absent in a test message), `host`, `timestampMs`, `message` and `text` (a copy of `message` for chat-style receivers). `disk` and `temperature` messages also carry `resource` (the mount, drive slot, chip or GPU), and `temperature` messages from a chip carry `sensor` (the channel with the least critical headroom). Every disk, drive slot and chip has its own streak, cooldown and recovery. `alerts.disks` (default `true`) and `alerts.temperature` (default `false`) switch these two on and off (ADR 0047).

### CLI: `db stats --json`

`tinytop-agent db stats --json` reports the main database schema and ladder state. Its flattened store fields include `gpuAdapterCount`, `gpuSampleCount`, `sensorCount`, and `sensorSampleCount` alongside the existing raw-sample counts, bounds, `userVersion`, tier, archive, disk, and OTel state. These are presence/count fields only; no sensor value is included. Inspection does not migrate an existing database, so a schema-v3 database reports both GPU counts as `0` and a schema-v4 database reports both sensor counts as `0` while retaining all four fields.

### GET /vendor/echarts.min.js

Returns `agent/assets/dashboard/vendor/echarts.min.js`, embedded by Rust and served from the same single-source dashboard tree by Bun.

### Static Assets

| Path | File |
| --- | --- |
| `/` | `agent/assets/dashboard/index.html`, embedded by Rust |
| `/index.html` | `agent/assets/dashboard/index.html`, embedded by Rust |
| `/styles.css` | `agent/assets/dashboard/styles.css`, embedded by Rust |
| `/app.js` | `agent/assets/dashboard/app.js`, embedded by Rust |
| `/ladder-rules.js` | shared dashboard ladder helpers |

## Legacy Collector API

### GET /health

Health check for the Rust daemon or legacy Bun collector process.

Response:

```json
{
  "status": "ok",
  "app": "tinytop",
  "version": "0.2.0",
  "runtime": "rust",
  "component": "collector-dashboard-daemon",
  "dashboard": "embedded",
  "capabilities": ["snapshot", "history", "embed", "mcp"],
  "interfaces": {
    "mcpEnabled": true,
    "externalApiEnabled": true,
    "dashboardEnabled": true,
    "cliDisableMcp": false,
    "cliDisableApi": false
  },
  "daemon": {
    "os": "linux",
    "arch": "x86_64",
    "install": {
      "executable": "/home/michel/.local/bin/tinytop",
      "workingDirectory": "/home/michel"
    },
    "bind": {
      "host": "127.0.0.1",
      "port": 4274
    },
    "storage": {
      "sqliteUrl": "sqlite:///home/michel/.local/share/tinytop/history.sqlite",
      "sqlitePath": "/home/michel/.local/share/tinytop/history.sqlite"
    }
  }
}
```

### GET /version

Identifies the collector-compatible API runtime. The Rust daemon exposes this on `127.0.0.1:4274`; the legacy Bun collector exposes it on `127.0.0.1:4276`.

Response:

```json
{
  "status": "ok",
  "app": "tinytop",
  "version": "0.2.0",
  "runtime": "rust",
  "component": "collector-dashboard-daemon",
  "dashboard": "embedded",
  "capabilities": ["snapshot", "history", "embed", "mcp"],
  "interfaces": {
    "mcpEnabled": true,
    "externalApiEnabled": true,
    "dashboardEnabled": true,
    "cliDisableMcp": false,
    "cliDisableApi": false
  },
  "daemon": {
    "os": "linux",
    "arch": "x86_64",
    "install": {
      "executable": "/home/michel/.local/bin/tinytop",
      "workingDirectory": "/home/michel"
    },
    "bind": {
      "host": "127.0.0.1",
      "port": 4274
    },
    "storage": {
      "sqliteUrl": "sqlite:///home/michel/.local/share/tinytop/history.sqlite",
      "sqlitePath": "/home/michel/.local/share/tinytop/history.sqlite"
    }
  },
  "sampler": {
    "lastTickDurationMs": 24,
    "lastMaintenanceDurationMs": 12,
    "lastSampleAtMs": 1796338474052,
    "pollIntervalMs": 1500,
    "lagMs": 0
  }
}
```

### GET /snapshot/latest

Uses the same handler and in-memory rule as `/api/snapshot`: it returns the latest snapshot published by the collection task, or HTTP `503` with `{"error":"no snapshot yet"}` before the first collection.

### GET /snapshot/collect

Collects a new live snapshot, stores it in SQLite, and returns it. On the Rust daemon this legacy GET requires `X-TinyTop-Token` and the write Origin policy; rejected requests do not collect or store anything. The GET method and snapshot response are retained for compatibility. The collector timer calls the collection code directly, without HTTP authentication.

```bash
tinytop token --header | curl -fsS http://127.0.0.1:4274/snapshot/collect -H @-
```

### GET /history

Returns persisted samples from SQLite. Query parameters match dashboard `/api/history`.

On the Rust daemon, an empty database or requested window returns `{"samples":[]}`. Default and relative-window requests do not trigger collection; HEAD is read-only as well. Use the authorized `/snapshot/collect` route for an immediate stored observation.

On the Rust daemon, the `processes` of all three routes are the process objects described under `GET /api/snapshot` ("The process object"): between N and 2N rows with `swapBytes`, `cpuRank` and `memoryRank`. The legacy Bun collector's rows carry none of the three.

In the default Rust daemon, these legacy collector routes are available on
`http://127.0.0.1:4274`. In legacy Bun split mode they are available on
`http://127.0.0.1:4276`.

## Error Responses

Errors are JSON:

```json
{ "error": "message" }
```

Common status codes:

| Status | Meaning |
| --- | --- |
| `404` | Route not found |
| `405` | Non-GET method |
| `500` | Collection, collector, or history query failure |
| `503` | Provider missing in test/fallback handler configuration |

## Cache Headers

Dynamic API responses set:

```text
cache-control: no-store
```

Static assets are also served with `no-store` during local development so refreshes pick up current files.
