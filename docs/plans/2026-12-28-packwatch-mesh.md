# Packwatch: an opt-in watchdog mesh for TinyTop

**Status:** Proposed, December 28, 2026. This is a design, not an implemented or released feature.

## Decision

Build Packwatch as a mode of the existing TinyTop agent, not a second daemon. Reuse the cross-platform process collectors, service packaging, local history infrastructure and bounded alert delivery. TinyTop's default system monitoring, settings, and loopback dashboard remain unchanged. Existing agents do not open a peer listener or advertise themselves unless the operator explicitly enables mesh mode.

The existing [Hub link](../guides/HUB.md) is an outbound reporting path. Keep it compatible and optional. A Hub can display health and notifications, but must not decide whether peers are up, relay commands, or be required for local checking and alerts. A watchdog-only profile also must not silently enroll in the Hub or send existing telemetry history.

```text
  TinyTop A ─── authenticated observations ─── TinyTop B
      ╲                                         ╱
       ╲────── TinyTop C (other failure zone) ─╱

  Each: local checks, local state, local alert evaluation
  Optional: existing outbound Hub reporting, separate from mesh membership
```

## Phase 1: local network, read-only

- **Profiles:** Keep normal monitoring as the default. Add a watchdog-only profile with heavy collectors and telemetry history off unless selected. Retain a small, bounded health-event history and enough local state to suppress duplicate alerts and resume after restart. Avoid collecting full process lists just to check one process. Make unsupported or inaccessible checks explicit, not silently healthy.
- **Named checks:** Start with agent heartbeat, a configured process or service check, and a configured HTTP health endpoint. A running process is not proof the service is ready. Use bounded timeouts and consecutive misses, with recovery thresholds and reason codes. Operators configure targets locally; peers send observations, not commands, arbitrary URLs, scripts, or process details.
- **Pairing and transport:** Start with explicitly configured and paired peers to qualify transport; add LAN discovery as a convenience that never grants trust. Give each node a durable identity and support removal and re-pairing. Use authenticated, encrypted transport from the start via established libraries; separate mesh credentials from Hub enrollment. Do not expose the existing dashboard or management API to enable mesh. Scope any opt-in listener to the intended interface and document firewall behavior.
- **Observations:** Include observer ID, target/check ID, state and freshness. Distinguish healthy, unhealthy, stale and unknown. Do not treat “cannot observe this target” as “target is down.” Prefer two independent observations for a stronger claim when available, but do not require consensus to keep monitoring. Old observations must not clear a fresh incident after reconnection.
- **Alerts:** Reuse the existing local alert delivery pattern where it fits. Alert on sustained state changes, not every tick; send recovery once. Use incident IDs and best-effort duplicate suppression without requiring the Hub. During a partition, allow duplicate alerts rather than assuming an unavailable coordinator sent one. No automatic remediation in this phase.

### First failure drill

Use native Windows, a separate WSL instance of TinyTop, and a second physical LAN machine. Native Windows and WSL are distinct observations, not independent physical failure zones. Give the test app an inside-WSL health probe and, where applicable, a separate end-to-end probe independent of that WSL instance.

| Controlled test | Expected diagnosis |
| --- | --- |
| Stop the test app; WSL heartbeat still arrives | Application unhealthy; WSL remains observable |
| Stop WSL; native Windows remains reachable | WSL unreachable from the observer; Windows still reachable |
| Disconnect Windows or lose the observer's network path | Host/path unreachable; do not claim a Windows crash without evidence |
| Break a test tunnel while the app remains healthy locally | Tunnel or external path unhealthy; origin healthy from its local vantage point |
| Stop the Hub | Peer checks, local history and alerts continue |
| Partition peers and reconnect | Stale reports expire; fresh results win; no alert storm |
| Present an unpaired peer or revoke a previously paired one | No observation or command accepted from that identity |

Use disposable fixtures, not live workloads. Test process, HTTP, and timer logic with deterministic fixtures, then validate native packaging on at least Windows/WSL and Linux; verify macOS separately. Windows currently uses a per-user Scheduled Task: validate unattended/logged-out coverage before advertising it. Check normal mode and existing Hub upload behavior for regressions, and record actual profile overhead instead of claiming zero cost. Demonstrate an alert and recovery with the Hub offline before calling the LAN milestone complete.

## Phase 2: multiple sites, not public management

Reuse the same identities and observation schema over an existing private overlay or authorized private tunnel. Use explicitly enrolled sites; do not open public inbound management ports or rely on LAN discovery across the Internet. Verify node revocation, relay loss and site isolation before expanding. A disconnected site must continue its local checks, and remote peers should report site/path unreachable rather than claiming individual hosts crashed. Do not turn the Hub into a rendezvous or control dependency merely to bridge sites.

## Later: bounded local recovery

Treat remediation as a separate opt-in. If alerts prove reliable, consider explicitly permitted local service-manager actions, with minimal privileges, grace periods, cooldown, attempt caps, audit entries and a post-restart health check. The local agent owns the policy and execution. Do not add remote shell, peer-issued restarts, automatic host reboots, or silent escalation. A lost heartbeat alone never authorizes a restart.

## Implementation order

1. Inventory the existing collectors, settings, notification pipeline and service startup semantics. Define a local watchdog profile and a small health result schema.
2. Qualify named-process and fixed HTTP checks, plus deduplicated local failure/recovery alerts.
3. Add explicit peer pairing and fresh observations, then optional authenticated LAN discovery and failure drills.
4. Add optional Hub presentation as a separate compatibility change. Only then qualify the private multi-site profile. No production deployment, feature flag change, or action permission is implied by this plan.
