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

## Implementation decision, December 29

Both operators confirm an expiring offer and pin the other agent's certificate. The listener requires TLS 1.3 with mutual authentication. Each grant lists the local labels its holder can read. Revoke and re-pair to change identity or endpoint. A private trust file and the incident database are reconciled at startup and while running. See the [transport assessment](../reports/packwatch-transport.md) for the alternatives, limitations and rotation procedure.

An agent shares only its own observations. Each observer distinguishes a failed path from an unhealthy application. A peer cannot request a new check or repair. The default monitor keeps the existing telemetry settings. The watchdog-only profile suspends telemetry and keeps a separate bounded incident database. Combined mode runs both schedules. The [operator guide](../guides/PACKWATCH.md) describes the resulting commands and restart requirements.
