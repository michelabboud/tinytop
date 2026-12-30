# PackWatch follow-on stages

Dev mode: production. P1D and P2 approved for parallel development on December 30, 2026. P1C still gates release.
Health labels can expose private workloads. A false recovery can hide an outage.
A compromised reporter could misattribute evidence at ingestion. Bind each upload to its authenticated machine.
A site operator could route traffic beyond its grant. Require pinned peers and locally selected labels at both ends.
A remote caller could try to induce a restart. Keep action policy, evidence and service identity local.
Bound requests, validate data before storage, protect credentials and never log raw payloads.
Persist decisions before acting. Deny action if state, permission or evidence is uncertain.

Read with the [mesh plan](2026-12-28-packwatch-mesh.md), [local decision boundary](../adr/0059-packwatch.md)
and [qualification record](../reports/packwatch-qualification.md). These scenarios specify expected results.
No row records a test run. This design enables no upload, network route, service action or deployment.

## Order and evidence

Run authorized tasks back to back when their gates pass. The coordinator owns shared files, candidate freezes
and independent reviews. Use scoped workers for disjoint files and return revisions, affected paths, commands,
sanitized receipts and failures by session message. If workers are unavailable, serialize implementation.
Keep independent review separate. Record protocol, storage and authority decisions in each affected repository
before changing those contracts. Require deep review of each trust change and milestone review before promotion.

| Stage | Entry and work possible now | Exit and next work |
| --- | --- | --- |
| P1D | Implement alongside P1C. Today's isolated agent and Hub can establish the telemetry, outage and old-version baselines. | Both repositories pass the compatibility matrix on named binaries. This optional capability does not gate the core release or private sites. |
| P2 | Review paired transport alongside P1C. Existing private-address checks, grants and expiry can be exercised in an isolated lab now. | Qualify each supported topology on independently hosted sites. Record unsupported topologies. No dependency on Hub availability. |
| P3 | Observation quality must be proven first. A separate future implementation plan and explicit opt-in are required. Today only observe disposable services and record eligibility decisions manually. | Require native platform receipts and review of the local authority boundary before enabling a specific service. No blanket activation. |

For each row retain both successful and failed runs, binary identities, system and service versions, sanitized
configuration, timing, expected and observed transitions, and rollback results. Record missing environments
as unqualified. Use disposable accounts, workloads, databases and endpoints. Preserve production state.

## P1D · Present selected local health on the Hub

**Source baseline.** In Hub 0.2.0 at `4a055bda04df8851af48a212ced3fe6905b5bdbe`,
`tinytop-link/src/wire.rs` defines version 1 identity, join and batch requests. Hub `ingest.rs` handles
machine reports. `health.rs` evaluates telemetry silence, heat and disk. TinyTop's
`agent/crates/tinytop-agent/src/writer.rs` starts the telemetry sender with a collector.
A watchdog-only installation needs a health sender that can run independently of that collector.
The following routes and controls are proposed additions.

1. **Protocol owner** updates both copies of `tinytop-link` and their shared compatibility fixtures first.
   Keep the current batch schema and cursor intact. Use an authenticated capability check on the enrolled
   connection, proposed `GET /ingest/v1/capabilities`. Only a recognized `packwatch.snapshot.v1` permits
   `POST /ingest/v1/packwatch`. Use existing certificate validation and machine authentication, prohibit redirects
   and require server-side enablement per machine. A missing route or unknown version disables health sending.
   A refusal requires operator-visible diagnosis. Never send health as generic metric names.
2. **Agent owner** works in `packwatch/`, `hub_link.rs` and the private PackWatch store after contract review.
   Default off. Require a local preview and explicit selection of eligible check IDs bound to this Hub enrollment.
   Exclude local-only checks and received peer data. Require renewed selection after relinking or target changes.
   Display actual recipients, last success, refusal, skipped updates and age. Cancel pending uploads on disable,
   leave or profile change. Keep one replaceable snapshot and one request in flight with a deadline and capped
   retry delay. Build a fresh snapshot after an outage. Never block checks, incident recording or local alerts.
3. **Hub owner** works in Hub ingestion, storage and authenticated read views against the reviewed fixtures.
   Derive machine identity from the token. Validate before an atomic replacement of the last snapshot.
   Limit version 1 to 64 KiB uncompressed, 64 unique local labels and one latest incident summary per label.
   Include enrollment-scoped persistent increasing snapshot sequence, configuration revision, label, result,
   bounded reason code, observation age, expiry budget, incident ID, transition sequence, state and delivery outcome.
   Exclude destinations, arguments, headers, account names, peer identities and free-form errors. Reject unknown
   fields and overflows. Persist the sequence watermark with the snapshot. Equal retries acknowledge without
   refreshing receipt time. Reject older sequences. A restored sender behind the watermark requires re-enrollment.
4. **Presentation owner** adds a read-only machine panel behind Hub dashboard access checks. Display observer,
   elapsed evidence age, incident state and delivery outcome separately from telemetry alerts. Use a short-lived
   server-issued upload window bound to the machine to bound transit age. Add elapsed time since window issuance
   to reported age conservatively, then age from monotonic receipt. Expire on budget exhaustion, uncertain time
   or Hub restart. Missing labels and silence cannot close incidents. Hide revoked data immediately, expire the
   cached snapshot after 24 hours, and retain the watermark for the enrollment. No historical replay or remote edits.

| Scenario | Required evidence |
| --- | --- |
| Old agent with new Hub, new agent with old Hub, both current with opt-in off | Compare normal batches, minute cursor and alerts to baseline. Zero health bodies. No repeated unsupported-route requests per reporting tick. |
| Enable only one side, then both, for one label | Only mutual enablement shows that label. Inspect sanitized field inventory, machine attribution and denied dashboard access without authorization. |
| Combined, watchdog-only and monitor | Combined keeps independent schedules. Watchdog-only sends selected health without starting collection or minute upload. Monitor sends no health. Record any pre-existing telemetry silence separately. |
| Lost acknowledgement, reordered report, expired window, restart and clock change | No duplicate transition, refreshed old success or false recovery. A fresh accepted report restores currency. |
| Revoke, relink, change a target, exceed size or encounter storage failure | No partial replacement or automatic resharing. A revoked machine cannot update the view. Verify unrelated reporters still progress. |
| Stop the fixture Hub across a failure and recovery | Compare local transition IDs and webhook receipts to a run without reporting. After reconnect show current evidence and the last delivery outcome. No second Hub alert for the same PackWatch event. |

Rollback by disabling health on both ends. Verify pending sends cease, cached data becomes unavailable,
telemetry advances and mesh grants remain unchanged. Preserve separate backups for both stores before migration.

## P2 · Observe across private sites

1. **Network owner** records the operator-managed routes, interfaces, peer addresses, port, allowed source pairs,
   site labels and physical failure zones in a private deployment inventory. Use an existing private overlay or
   authorized transparent tunnel that carries end-to-end mutual TLS. Permit only the selected peer TCP port
   in each required direction. Keep the dashboard, management ports and discovery outside the route.
2. **Transport owner** checks `packwatch/mesh.rs` and `mesh/` against the inventory before enrollment.
   Current endpoint validation permits private IPv4, IPv6 unique-local and loopback addresses with nonzero ports.
   An overlay using shared address space such as `100.64.0.0/10` needs a supported private route. Do not
   loosen address validation. Each advertised endpoint must be reachable as paired. Exclude address translation
   that breaks this condition. Exchange expiring offers and confirm fingerprints independently at both sites.
   Use direct grants only. A relay carries encrypted traffic and gains no observation rights.
3. **Qualification owner** uses two physical sites, a local witness at each, and an unpaired third observer.
   Record local readiness, independent external path checks, heartbeat ages, incident transitions, notification
   receipts and per-link resource use. Size intervals for measured round trips within existing expiry limits.
   Keep site labels local. Distinguish shared power, shared tunnel and unknown independence in the report.

| Scenario | Required evidence |
| --- | --- |
| Two authorized sites and a third excluded observer | Selected local labels only at each entitled observer. No transitive visibility, public listener or new dashboard exposure. |
| Disconnect only the relay, then isolate one direction | Identify which observers lose freshness. Report remote path unknown while local readiness and independent alerts continue. No host-down or recovery inference from silence. |
| Delay responses beyond expiry and offset wall clocks | Expired evidence cannot recover an incident. Invalid certificate dates refuse the session. Restore time and require fresh observations. |
| Restart one observer during partition, reconnect and replay old observations in a fixture | Retain incidents across restart. Reject old sessions and revisions. Record recovery only after eligible successes and bounded delivery attempts. |
| Revoke while disconnected, reconnect, then change endpoint | Old identity or address cannot silently resume. Verify explicit new pairing and fresh evidence before restoring visibility. |
| Four nodes under slow links and receiver failure | Compare 30-minute resource and traffic traces to the mesh plan budgets. Record missed polls, queue bounds and local check latency. |

Rollback by revoking site grants at both ends and withdrawing only the dedicated route permissions.
Verify local checks and unaffected LAN pairs still work. Preserve trust history and incident evidence.

## P3 · Future local service recovery

This is a proposed safety design. Existing PackWatch remains observational. A future owner must opt in
separately on each host and for each exact service. Start with observation-only decisions and a disposable
service. Treat the following as minimum requirements for that future implementation plan.

1. **Policy owner** defines an owner-protected local policy outside settings import, dashboard, Hub, peer and
   webhook interfaces. Bind a single native service identity, manager scope, local service check, local readiness
   check and policy revision. Reject aliases that resolve ambiguously, arbitrary commands, parameters, scripts,
   host reboot, self-restart and dependency cascades. Require a verified manager permission scoped to that service.
   If a platform cannot enforce the boundary, report unsupported and continue observation.
2. **Decision owner** separates eligibility from alert delivery in `packwatch/runtime.rs`. Require fresh consecutive
   local failures meeting the configured threshold, a manager-confirmed unexpected service failure and a failed
   local readiness check for that same service. Wait a proposed 60-second grace period and recheck both immediately
   before acting. Inhibit during maintenance, startup, intentional stops, manager retries, stale or inaccessible
   evidence, ambiguous ownership and policy changes. A failed external URL, remote report or missing heartbeat
   is never eligible, even when multiple observers agree.
3. **Storage owner** reserves an attempt transactionally in the private store before dispatch. Serialize per service
   across runners. Start with one attempt per incident, a 30-minute cooldown and at most two attempts in 24 hours
   per service across incidents, configuration changes and restarts. Record evidence IDs, policy revision, decision,
   reason, manager outcome and readiness result without secrets. On uncertain time, lost state or unresolved
   dispatch, inhibit retries until local reconciliation. A database failure prevents dispatch.
4. **Native adapter owner** provides only a fixed, bounded service-manager operation on the approved local target.
   Recheck authorization and the disable switch immediately before dispatch. Never elevate the monitoring process.
   Verify readiness within a proposed 120 seconds using new observations and the normal recovery threshold.
   Manager success alone leaves the incident open. On timeout or failure, notify the operator locally, retain
   the open incident and require manual intervention. Disabling cancels queued work and preserves the audit trail.

| Future disposable drill | Required evidence |
| --- | --- |
| Default installation, observation-only policy, imported configuration or attempted remote instruction | Zero manager operations. No network interface can arm a policy or select a target. |
| Remote outage, forged status in a fixture, local application healthy, or operator intentionally stops service | Zero operations. Record the local reason for suppression without accepting remote data as authorization. |
| Unexpected local failure, recovery during grace, policy change or maintenance begins | Re-evaluation cancels the attempt. The ordinary incident state follows measured results. |
| Eligible sustained failure on a supported manager | Exactly one reservation and one operation on the named disposable service. Verify unrelated services unchanged and recovery only after fresh readiness successes. |
| Permission denied, manager timeout, readiness failure, simultaneous workers or audit-store failure | No privilege escalation or duplicate dispatch. Preserve failure evidence and identify the operator action needed. |
| Crash before or after dispatch, reboot, clock rollback, repeated flapping and emergency disable | No automatic retry of uncertain actions. Caps survive restart. Disable prevents new operations. Inspect durable audit order and independent alert delivery. |

Rollback by disarming the local policy and withdrawing the specific manager permission. Confirm observation and
alerting continue and no queued operation starts. A dispatched restart cannot be undone. Record its final service
state and reconcile it locally before any future enablement.
