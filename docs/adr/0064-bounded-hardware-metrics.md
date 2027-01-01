# 0064 · Bounded hardware metrics

## Context

A temperature point per CPU core can multiply the cost of an existing OTLP export.
The hottest channel can change on every sample, making the label unsuitable as a series key.

## Decision

Keep the existing OTLP opt-in and per-metric exclusions. Use a stable hw.id for the
hottest temperature per chip or drive slot. Opting into individual channels preserves
their stable IDs. Export at most 32 thermal points and four gauges for each of eight
GPUs per snapshot in deterministic ID order. Use separate namespaces for GPUs and
sensors. Do not attach display labels. Use an instantaneous gauge for GPU bytes to
match the existing memory exporter. Only export finite readings with defined ratios.

## Alternatives rejected

Unbounded per-core exports could surprise operators. Using one series for the
whole host would hide faults in a second controller. An accumulated counter would
misrepresent memory that can decrease between samples.

## Consequences

An enabled exporter can gain up to 64 points per snapshot. Devices past the cap
are omitted. Device replacements can change series over time. GPU byte usage differs
from the convention's UpDownCounter. The local dashboard keeps all readings.

## Status

Accepted for the January 2027 monitoring batch.
