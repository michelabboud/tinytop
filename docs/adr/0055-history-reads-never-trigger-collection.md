# 0055 · History reads never trigger collection

## Context

The Rust daemon's `/api/history` and legacy `/history` handlers shared a convenience fallback: when a relative-window query returned no rows, the handler collected a new host snapshot and stored it before reading again. Those GETs and their implicit HEAD requests could therefore perform an unauthenticated collection write even though explicit `/snapshot/collect` requires a write token. The fallback also made an empty requested window look like a request for current telemetry.

This addendum amends [0053](0053-explicit-sensor-omission-from-history-responses.md)'s default-compatibility statement only for empty history responses. Its sensor inclusion defaults and explicit omission behavior remain unchanged.

## Decision

Read persisted history directly for every `/api/history` and `/history` request. An empty database or requested time window returns HTTP `200` with `{"samples":[]}`; HEAD returns the corresponding status and headers without a body. Relative and absolute bounds have the same read-only behavior, whether sensors are included or omitted. Reading history does not invoke the collector, update the latest in-memory snapshot or insert samples.

Keep collection on the daemon's existing startup/timer path and its explicitly authorized `/snapshot/collect` route. An existing retained row outside a requested relative window stays outside that response. Clients that previously relied on a history GET to collect must use the existing authorized collection route or wait for the sampler.

The MCP history tools (`get_history_points`, `get_history_sensors`, `get_history_markers`) already call the store's read paths directly, without the HTTP fallback or native collection. Retain that behavior and verify it against an empty store. Live MCP snapshot collection in standalone mode is a separate behavior and is unchanged.

## Alternatives rejected

- **Require a write credential on history reads.** This would turn established read APIs into protected writes and leave the unexpected collection behavior in place.
- **Return an in-memory live sample when persisted history is empty.** That would make history report a sample that was not stored within the requested range.
- **Keep fallback only for a default query.** The method would still write depending on the current contents of storage, and HEAD could still trigger collection.

## Consequences

History GET and HEAD requests have consistent read-only semantics. Empty responses now accurately describe the selected persisted range. No stored data is deleted or migrated; startup/timer collection and explicit authorized collection remain available. The sensor opt-out, response ordering, redaction and bounds are unchanged.

## Status

Accepted · 2026-12-26
