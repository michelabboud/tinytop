# 0053 · Let history clients explicitly omit sensor readings

## Context

Each raw history snapshot repeats hardware sensor identity and threshold fields alongside its readings. Clients that need CPU, memory or process history can avoid those bytes, while the dashboard's history scrubber needs the readings to render thermals. Removing sensors by default would silently change existing clients and the legacy `/history` response.

## Decision

Accept the optional boolean query parameter `includeSensors` on `GET /api/history` and its `/history` alias. Accept `include_sensors` as a spelling alias, following the existing time-parameter convention. Omitted or `true` retains existing responses; explicit `false` clears sensors from each assembled response snapshot before serialization. The existing empty-vector serialization rule omits the `sensors` property entirely. Invalid booleans and repeated parameter spellings are rejected by the existing typed query extractor.

Keep the dashboard's requests at their existing default because scrubbing uses historic thermal readings. Keep SQLite reads, sensor collection, retention, exports, `/api/history/sensors`, and all other snapshot fields unchanged. This is response-size control, not a storage-query optimization or permission boundary.

## Alternatives rejected

- **Omit sensors by default or change every dashboard request.** Existing history clients and thermal scrubbing would lose readings without an explicit choice.
- **Only expose the sensor-specific history endpoint.** It already exists, but it does not let a client request a complete CPU/process snapshot without repeated sensor metadata.
- **Add a storage-wide sensor option.** That spreads a response-only choice through shared store callers and exports. Database assembly still has its existing cost; a measured database bottleneck would need its own scoped change.

## Consequences

Sensor-heavy raw-history clients can reduce response bytes and serialization work by opting out. Hosts without sensors see no payload reduction. The response has no new persistent setting, schema change, migration, dependency or live-service configuration change. Default and legacy behavior remain compatible.

## Status

Accepted · 2026-12-26
