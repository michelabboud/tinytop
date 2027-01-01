# Heat and GPU metrics in the OpenTelemetry export

**Status:** Plan approved 2027-01-01. Ready for implementation.
**Dev mode:** production.

## Why

The export sends 17 metrics and none of them covers temperature or GPU. [ADR 0022](../adr/0022-gpu-telemetry-kernel-interfaces-detection-gated.md) left GPU instruments out of its phase, and [ADR 0026](../adr/0026-schema-v5-thermal-sensors-opt-in.md) put a thermal instrument in the backlog. Both values are already collected.

## Threat sketch

- Worth protecting: the collector's bill and the host's identity. Every sensor and adapter adds a series, and many services charge per series.
- Trust boundary: the configured OTLP endpoint. No new endpoint, credential or read path ([ADR 0015](../adr/0015-opentelemetry-metrics-push-export.md)).
- Use a stable structural ID and chip or driver name. Omit changing channel labels from hottest-per-chip series. No serial number, process or path.

## Scope

| Metric | Unit | Device attribute | In the conventions |
| --- | --- | --- | --- |
| `hw.temperature` | `Cel` | `hw.id` | [yes](https://opentelemetry.io/docs/specs/semconv/hardware/temperature/) |
| `hw.gpu.utilization` | `1` | `hw.id` | [yes](https://opentelemetry.io/docs/specs/semconv/hardware/gpu/) |
| `hw.gpu.memory.utilization` | `1` | `hw.id` | yes |
| `hw.gpu.memory.usage` | `By` | `hw.id` | yes, as an UpDownCounter |

The conventions mark all of them as "Development", so a name can still change. A GPU's own temperature goes out as `hw.temperature` with the adapter's id. `hw.fan.speed` follows with the fan plan.

**Not in scope:** traces, logs, histograms, and limits as metrics.

## Design

- Add the entries to `METRIC_REGISTRY` in `otel.rs`. The Metrics tab reads that list, so it needs no change beyond a new family heading.
- `otel.disabledMetrics` lists what is off, so new metrics start on after an upgrade (ADR 0027). Temperatures flow only where thermals are enabled. GPU metrics would start at once on every host that exports and has a GPU.
- Limit the sensors per host. Send the hottest sensor of each chip by default, and all of them on request. A 28-core processor would otherwise add about 29 series by itself (28 cores and the package).
- A missing value sends nothing. It is never sent as zero.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | ADR: names, device attributes, sensor limit | `docs/adr/` | Review |
| 2 | Registry entries and instruments | `tinytop-agent/src/otel.rs` | A local receiver sees each metric with its unit and `hw.id`, and a switched-off one is absent |
| 3 | Setting for "all sensors" | `tinytop-store/src/otel_settings.rs`, dashboard | Round trip, and an old document keeps its values |
| 4 | README table, API guide, changelog | `README.md`, `docs/guides/API.md` | The documented list equals the registry |

Order: 1, 2, then 3 and 4.

## Implementation decision

Follow ADR 0027 for existing exporters. Cap each host at 32 temperature series from sensors and 8 adapters with up to four series each. Keep ordering deterministic and use a stable chip identity for the hottest reading. Even all-sensor mode obeys the cap. Use a gauge for GPU memory usage and document the difference. Test missing values, disabled metrics, zero readings and the maximum of 64 extra series.
