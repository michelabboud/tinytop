# TinyTop Integration Contract

TinyTop is a loopback-first host telemetry dashboard. External tools such as
tutus-remotus should reach it through host-local access they already control,
for example SSH-exec `curl 127.0.0.1:4274/api/...` for server-side telemetry
reads or an SSH/local tunnel for browser embedding.

TinyTop does not require public binding, browser CORS, bearer tokens, mTLS, or
outbound push for this integration contract. The default listener remains
`127.0.0.1`.

## Compatibility Commitment

The endpoints and fields documented here are the stable integration contract for
TinyTop `0.2.x`.

TinyTop may add fields at any time. It should not rename, remove, or retype the
documented fields without a major version bump.

## Capability Detection

`GET /api/version` advertises feature support:

```json
{
  "status": "ok",
  "app": "tinytop",
  "version": "0.2.0",
  "runtime": "rust",
  "component": "collector-dashboard-daemon",
  "dashboard": "embedded",
  "capabilities": ["snapshot", "history", "embed"]
}
```

Known capabilities:

| Capability | Meaning |
| --- | --- |
| `snapshot` | `GET /api/snapshot` is available |
| `history` | history APIs such as `GET /api/history/points` are available |
| `embed` | `GET /embed` serves the embeddable dashboard view |

## Embeddable Dashboard

`GET /embed` serves the same live dashboard in iframe-friendly mode. It removes
the TinyTop navigation/sidebar, top toolbar, and display controls while keeping
the telemetry panels, charts, filesystems, pressure, history, and process views.

The embeddable dashboard uses **base-relative** same-origin URLs for its assets
and API calls, so it also loads correctly when an integrator serves `/embed`
behind a reverse-proxy **sub-path** (for example tutus-remotus exposing it at
`/proxy/{id}/embed`, stripping the prefix before forwarding to TinyTop's
loopback listener). No prefix configuration is required on the TinyTop side, and
the standalone dashboard is unaffected. When embedded this way the framed
document's origin is the integrator's own origin, so TinyTop's default
`frame-ancestors 'self'` already permits the embed and no
`TINYTOP_EMBED_FRAME_ANCESTORS` change is needed.

Behind a reverse proxy, list the public name that people open, with
`--allowed-host mon.example.com` or `TINYTOP_ALLOWED_HOSTS=mon.example.com`.
TinyTop checks two headers against `localhost`, `127.x`, `[::1]` and that list
([ADR 0044](adr/0044-loopback-host-check-and-tinytop-variable-names.md)):

- `Host`, on every request. nginx sends the upstream address by default, which
  passes; with `proxy_set_header Host $host;` it sends the public name.
- `Origin`, on every request that changes something. The browser sets it to the
  public address, and proxies pass it on unchanged.

So a proxied dashboard that only shows data can work without the list, but
saving or importing settings and the two test buttons need the name listed,
whatever `Host` the proxy sends. Without it they answer HTTP `403` with a
message that names the refused origin.

Theme query parameters:

| Query | Result |
| --- | --- |
| `/embed?theme=dark` | maps to TinyTop's `midnight` palette |
| `/embed?theme=light` | maps to TinyTop's `solar` palette |
| `/embed?theme=midnight` | uses the named TinyTop palette |
| no `theme` query | uses the normal dashboard default/local preference |

Iframe permission is controlled by `TINYTOP_EMBED_FRAME_ANCESTORS`.

Default:

```bash
TINYTOP_EMBED_FRAME_ANCESTORS="'self'"
```

Example for tutus-remotus local UI:

```bash
TINYTOP_EMBED_FRAME_ANCESTORS="'self' http://127.0.0.1:9323"
```

Only `/embed` receives:

```text
Content-Security-Policy: frame-ancestors ...
```

The standalone dashboard keeps its existing behavior.

## GET /health

Health and identity endpoint.

Required stable fields:

| Field | Type | Notes |
| --- | --- | --- |
| `status` | string | `ok` when the daemon is healthy |
| `app` | string | always `tinytop` |
| `version` | string | product version |
| `capabilities` | string array | supported integration features |
| `daemon.os` | string | daemon operating system |
| `daemon.arch` | string | daemon architecture |
| `daemon.bind.host` | string | bound host |
| `daemon.bind.port` | number | bound port |
| `daemon.install.executable` | string | executable path |

## GET /api/version

Detection and runtime identity endpoint.

Required stable fields:

| Field | Type | Notes |
| --- | --- | --- |
| `status` | string | `ok` |
| `app` | string | always `tinytop` |
| `version` | string | product version |
| `runtime` | string | `rust` or `legacy-bun` |
| `component` | string | runtime component identity |
| `dashboard` | string | `embedded`, `directory`, `legacy`, `disabled`, or `none` |
| `capabilities` | string array | supported integration features |
| `daemon.os` | string | daemon operating system |
| `daemon.arch` | string | daemon architecture |
| `daemon.bind.host` | string | bound host |
| `daemon.bind.port` | number | bound port |
| `daemon.install.executable` | string | executable path |

## GET /api/snapshot

Live host telemetry.

Required stable top-level fields:

| Field | Type | Notes |
| --- | --- | --- |
| `timestamp` | string | ISO timestamp |
| `identity` | object | host identity |
| `cpu` | object | CPU usage |
| `memory` | object | memory usage |
| `swap` | object | swap usage |
| `load` | object | load and runnable/thread counts |
| `pressure` | object | PSI data; empty on platforms without PSI |
| `filesystems` | array | mounted filesystems |
| `processes` | array | top-N process list |
| `gpus[]` | array, optional — absent when no GPU adapter is detected | detected GPU adapters and available metrics |

Stable identity fields:

| Field | Type |
| --- | --- |
| `identity.hostname` | string |
| `identity.platform` | string |
| `identity.arch` | string |
| `identity.distro` | string |
| `identity.kernel` | string |
| `identity.runtime.kind` | string |
| `identity.runtime.confidence` | string |
| `identity.runtime.reason` | string |
| `identity.uptimeSeconds` | number |

Stable metric fields:

| Field | Type |
| --- | --- |
| `cpu.usagePercent` | number |
| `cpu.cores` | number |
| `cpu.times` | object, optional by platform |
| `memory.totalBytes` | number |
| `memory.availableBytes` | number |
| `memory.usedBytes` | number |
| `memory.usedPercent` | number |
| `swap.totalBytes` | number |
| `swap.freeBytes` | number |
| `swap.usedBytes` | number |
| `swap.usedPercent` | number |
| `load.one` | number |
| `load.five` | number |
| `load.fifteen` | number |
| `load.runnable` | number, optional when unavailable |
| `load.totalThreads` | number, optional when unavailable |
| `load.lastPid` | number, optional when unavailable |

Stable filesystem item fields:

| Field | Type |
| --- | --- |
| `filesystem` | string |
| `type` | string |
| `sizeBytes` | number |
| `usedBytes` | number |
| `availableBytes` | number |
| `usedPercent` | number |
| `mount` | string |
| `inodeUsedPercent` | number or null |
| `inodeUsed` | number or null |
| `inodeTotal` | number or null |

Stable GPU item fields:

| Field | Type |
| --- | --- |
| `gpus[].id` | string |
| `gpus[].vendor` | string |
| `gpus[].name` | string |
| `gpus[].driver` | string |
| `gpus[].busyPercent` | number, optional by driver/source |
| `gpus[].memoryUsedBytes` | number, optional by driver/source |
| `gpus[].memoryTotalBytes` | number, optional by driver/source |
| `gpus[].temperatureC` | number, optional by driver/source |

Stable process item fields:

| Field | Type |
| --- | --- |
| `pid` | number |
| `name` | string, optional — live snapshots only |
| `command` | string |
| `cpuPercent` | number |
| `memoryPercent` | number |
| `rssBytes` | number |
| `parentPid` | number or null |
| `startedAt` | string, optional |
| `processes[].gpuPercent` | number, optional — absent when the collector has no per-process GPU source |

## GET /api/history/points

Sparkline and chart history endpoint.

Query parameters:

| Parameter | Type | Notes |
| --- | --- | --- |
| `limit` | number | maximum returned points |
| `since_ms` | number | inclusive lower bound, Unix milliseconds |
| `until_ms` | number | inclusive upper bound, Unix milliseconds |
| `window_seconds` | number | relative window fallback when explicit bounds are absent |
| `source` | string | `auto`, `raw`, or `rollup` |

Response shape:

```json
{
  "points": [
    {
      "capturedAtMs": 1760000000000,
      "cpuUsedPercent": 12.5,
      "memoryUsedPercent": 50.1,
      "swapUsedPercent": 0,
      "loadOne": 0.42
    }
  ]
}
```

TinyTop may include additional point fields for future chart series.

## Serve a prefix without rewriting it

Use `tinytop serve --base-path /tools/mon` or set
`TINYTOP_BASE_PATH=/tools/mon`. Pass the same option to `status`,
`service render`, `service install`, or `install.sh --service`.
Use plain ASCII path segments with no trailing slash. The daemon reserves
`/health` and `/api/version` for local discovery and serves other endpoints
only under the configured path. A GET to the bare prefix redirects to the
trailing slash with its query preserved. Embed at `/tools/mon/embed`.

Choose one owner for the prefix. With the daemon option, nginx must retain
the incoming URI. Place these locations inside your server block.

```nginx
location = /tools/mon {
    proxy_set_header Host $http_host;
    proxy_pass http://127.0.0.1:4274;
}
location ^~ /tools/mon/ {
    proxy_set_header Host $http_host;
    proxy_pass http://127.0.0.1:4274;
}
```

For Caddy use a path matcher with the original URI.

```caddyfile
@monitor path /tools/mon /tools/mon/*
reverse_proxy @monitor 127.0.0.1:4274
```

Keep the listener on loopback, allow the browser host explicitly and
configure access controls at your proxy. A prefix provides no authentication.

For an isolated browser drill, put Playwright on Node's module path and
run `python3 scripts/prefix-qa.py agent/target/debug/tinytop` with nginx
and Caddy available. Use absolute paths for optional `--nginx` and
`--caddy` overrides. The drill uses a private database on loopback, checks
the redirect and embedded dashboard and saves a setting with its own token.
