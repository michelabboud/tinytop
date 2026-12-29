# 0059 · PackWatch decisions stay local

## Context

A monitoring system should be able to explain loss of its own dashboard. A Windows agent and a WSL agent can observe different layers of the same machine. They still share power and hardware. An outside witness supplies a separate viewpoint. Silence alone cannot identify which component failed.

## Decision

Introduce an opt-in profile within the TinyTop agent. The default profile keeps its current behavior. Each enabled agent owns its targets, identities, freshness limits, incident state and alert routes. Pair peers explicitly. Accept bounded health observations only. Keep the optional Hub reporting path separate from pairing and from local decisions.

Use a local check for service readiness, a separate external check for the user path and an independent physical observer for host reachability. Preserve the observer identity and time with each result. Mark unobservable checks unknown. During a network partition, agents can alert independently. The first release performs no repair actions.

## Alternatives rejected

- A Hub-controlled scheduler would make loss of the Hub a loss of monitoring.
- A separate daemon would duplicate installation, service management and platform maintenance.
- Requiring a majority before every alert would suppress useful warnings on small or partitioned networks.
- Executing arbitrary scripts supplied by peers would give a reporting connection control over the host.

## Consequences

Operators must explicitly configure pairing and delivery. Some partitions can cause duplicate notifications. A watchdog-only installation needs its own bounded state even with telemetry history off. Site bridging and local recovery require separate verification. Existing Hub users keep their current link and sharing choices.

## Status

Accepted for planning on 2026-12-29. The [implementation plan](../plans/2026-12-28-packwatch-mesh.md) defines delivery and verification. No runtime changes ship with this record.
