# PackWatch implementation plan

Dev mode is production. Credentials, health history and accurate incident reporting require protection.
Local configuration, HTTP probes, peer messages and optional Hub uploads cross trust boundaries.
An unpaired network participant could impersonate an observer or submit misleading results.
Authenticated identities, encrypted transport, scoped observation rights and bounded parsing protect those boundaries.
Private target addresses, authentication material and process details stay local by default.
Local writes require owner permissions or existing settings authorization. Peer authority covers observations only.
State writes must preserve history through crashes, disk pressure and downgrade.

| Record | Value |
| --- | --- |
| Written | December 28, 2026 |
| Updated | December 29, 2026 |
| Authorization | Michel approved the proposal on December 29 and requested detailed phases first |
| Current deliverable | Plan and interactive preview first. Implementation follows as separate work |
| First target | TinyTop 0.35.0 after P0, P1A, P1B and P1C pass |
| Supporting records | [Architecture decision](../adr/0059-packwatch.md) and [visual walkthrough](packwatch.html) |

Authorized implementation runs stages back to back after their recorded gates pass. The coordinator owns integration, shared records and candidate freezes. Scoped workers return file lists, candidate SHAs, evidence and blockers through session messages. OpenAI models handle development. Reviews use the available Hexe Ari or agy/Neon route under existing spending limits. Unavailable review capability blocks its dependent gate while independent authorized work continues.

The coordinator splits stages into batches of 5–15 tasks or approximately 2,000 changed lines, closing earlier for risk or dependency. Identity, credential and authorization changes receive task-grain deep review. Serialize shared-file edits. Independent fixtures, platform documentation and interface preparation may proceed alongside reviews. Record one broad check run per frozen candidate and independent review judgments with their evidence limits.

## Product and operator journey

PackWatch adds an optional watchdog capability to the existing TinyTop binary and service. Each agent checks configured targets, retains bounded health history, evaluates incidents and delivers alerts independently. Paired agents exchange authenticated observations. An optional Hub presents results through the existing outbound reporting relationship.

The operator chooses a profile, adds checks, verifies results, tests alert delivery and pairs another machine. Status shows observer, target, result age and reason. A sustained failure in a disposable check must produce one opening transition and one recovery per observer and check, even with the Hub unavailable. Related heartbeat and endpoint incidents open and recover independently.

| Profile | Collection and history | PackWatch behavior |
| --- | --- | --- |
| `monitor` | Existing TinyTop defaults, dashboard, history and configured exports | Default profile. PackWatch listeners and checks disabled |
| `watchdog-only` | Heavy collectors, telemetry history and telemetry upload disabled unless explicitly selected | Local checks, health history and alerts. Peer listener requires explicit enablement |
| `combined` | Existing monitoring configuration plus selected PackWatch capabilities | Independent collection and health schedules |

Profiles are separate from existing dashboard layout modes. Switching preserves monitoring settings and history. Prior Hub enrollment remains visible, with telemetry upload suspended in `watchdog-only` until explicitly selected. Health reporting receives its own opt-in. Setup displays effective collection, upload and listener choices before saving.

These are proposed CLI interfaces, unavailable in current releases. Addresses are documentation examples. P0 registers the selected listener port.

```bash
tinytop packwatch profile set watchdog-only
tinytop packwatch check add agent --id local-agent
tinytop packwatch check add process --id example-worker --name example-worker
tinytop packwatch check add http --id example-ready --url http://127.0.0.1:8080/health
tinytop packwatch status --json
tinytop packwatch alerts test
tinytop packwatch enable --listen 192.0.2.10:4290
tinytop packwatch pairing create --expires 10m
tinytop packwatch peer pair --input -
tinytop packwatch peer revoke example-peer
tinytop packwatch disable
```

Pairing material enters through standard input and stays out of shell history, arguments and logs. Help, validation errors and service commands must expose the workflow across supported platforms.

## Contracts and defaults

Checks run every five seconds with a two-second total execution timeout. Three consecutive failed results open an incident. Two consecutive successful results recover it. Peer observations expire after three intervals by default (fifteen seconds). For peer silence, wait for both expiry and the configured reachability failure threshold before alerting. Direct HTTP failures use their own threshold. Values are configurable within validated limits and appear in status. Counters advance on completed eligible results. Inaccessible, unsupported, skipped and stale checks retain explicit reasons and cannot manufacture recovery.

| Contract | Required fields and behavior |
| --- | --- |
| Check | Version, stable local ID, kind, locally configured target, schedule, timeout, thresholds, enabled flag and privacy policy |
| Result | Observer identity, boot/session ID, target/check IDs, increasing sequence, configuration revision, observed time, duration, state and bounded reason code |
| Observation | Versioned authenticated envelope. Receiver records monotonic receipt age and rejects duplicate, reordered or incompatible data |
| Incident | Stable incident ID, observer/target/check scope, opening evidence, transition sequence, state, notification attempts and recovery evidence |
| Capability | Platform, supported checks, service startup coverage and actionable unsupported reasons |

Use `healthy`, `unhealthy`, `unknown` and `stale` consistently. Agent silence produces an unknown host/path assessment after freshness expires. A failed HTTP check establishes endpoint failure from its configured vantage point. Process presence and service-manager state remain distinct from application readiness. Display observers and physical failure zones. Independent observations increase confidence. Local checking works with one observer.

Heartbeat request timeouts count as failed reachability checks. Their incidents retain an unknown-path diagnosis. Cached application results expire independently. Silence alone cannot establish an application failure or host crash.

Monotonic time governs scheduling and freshness. Wall time serves display and history. After restart, cached peer reports start stale and require fresh authenticated data. Old sessions, replayed successes and previous configuration revisions cannot clear newer incidents. Persist transitions and notification identity atomically. Delivery is best effort with bounded retries and explicit delivery-failed status. Key each notification by incident ID and transition sequence. Retry with the same key. Per destination, finish or exhaust opening attempts before sending recovery with the opening outcome. Test lost acknowledgements and restart between attempts. Receivers can see duplicates unless they deduplicate by key. Partitioned observers may each notify under their own incident identity.

## P0 foundations

The coordinator inventories `main.rs`, `writer.rs`, `service.rs`, `alerts.rs`, the types/store/collectors crates and embedded dashboard. Current alerts provide bounded background delivery and in-memory threshold state. PackWatch adds durable health incident state and typed payloads while preserving metric alert behavior.

1. The configuration owner adds versioned profile/check types and compatible settings import/export. Boundaries are `tinytop-types`, `tinytop-store`, the CLI parser and help. Evidence covers old settings, profile round trips, effective defaults and ambiguous targets.
2. The storage owner adds private `packwatch.sqlite` through `tinytop-store`, separate from telemetry history. Credentials and identity use owner-protected sidecars. Bound event history to seven days and 10,000 events, whichever arrives first. Preserve open incidents separately within configured check limits. Evidence covers atomic writes, restart, interrupted migration, disk pressure and permissions.
3. The runtime owner adds a cancellation-aware scheduler and separates collection, checks, delivery and peers in `writer.rs` and focused PackWatch modules. `service.rs` carries the selected profile. Evidence proves hung probes cannot delay collection or shutdown.

P0 records transport options in the architecture decision. Prefer mutually authenticated TLS with pinned identities through maintained libraries. Compare an established authenticated datagram transport if footprint or reachability warrants it. Record dependency vetting, rotation and revocation behavior before implementation. Custom cryptography remains outside scope.

P0 exits with reviewed contracts, synthetic fixtures, registered listener scope and monitoring compatibility. P1A consumes these contracts.

## P1A local checks and incidents

The checks owner implements scheduler heartbeat, exact configured process selectors, native service-state adapters and fixed HTTP/HTTPS readiness probes in PackWatch modules and `tinytop-collectors`. Add targeted methods so one process check avoids complete process telemetry. Surface ambiguous matches and permissions. Qualify Windows Service Control Manager, Linux systemd and macOS launchd adapters with native evidence.

Adapters use native APIs or fixed argument arrays with validated service identifiers. Check definitions accept neither shell expressions nor scripts. Operators configure all probe destinations locally.

HTTP checks use locally configured destinations and expected status codes. Disable redirects by default, cap response reads and apply execution timeout across name resolution, connection and response. Credentials come from named environment variables or protected files. Shared results omit sensitive URLs, bodies and headers, carrying a check label and reason code.

The alert owner reuses sanitized webhook delivery from `alerts.rs`, including its four-delivery concurrency limit, with a typed PackWatch payload and durable retry bookkeeping. Evaluation remains independent of receiver availability. The interface owner adds CLI and dashboard status, event history and effective configuration under existing write authorization.

Acceptance requires deterministic timing tests for thresholds, flapping, scheduler delay, unavailable checks, restart and clock changes. Disposable process, service and HTTP fixtures produce one opening transition and one recovery. Slow delivery leaves collection and checks responsive. P1B starts after local contracts pass review.

## P1B paired LAN observations

The transport owner adds explicit two-sided pairing with durable identity, short-lived single-use pairing material and fingerprint confirmation through an operator-controlled channel. Scope peers to advertised check IDs. Pairing grants observation rights. Revocation rejects subsequent sessions and invalidates active observations. Re-pairing requires fresh trust confirmation. Mesh credentials remain independent of Hub enrollment.

Bind a separate encrypted listener to the selected interface and port. Preserve the loopback dashboard boundary. Validate wildcard binds, firewall guidance, message size limits, session limits and handshake timeouts. Start with configured addresses. Optional multicast discovery may suggest candidates after manual transport qualification, with pairing still required.

The state owner implements freshness and sequence/session handling in PackWatch modules and store contracts. Status explains disagreement and correlated failure zones. Exercise two physical machines, reconnects, address changes, unpaired identities, revocation, malformed messages and incompatible versions. Preserve accepted-observation evidence and notification receipts. P1C follows paired-path review.

## P1C failure drills and platform gates

The qualification owner uses disposable workloads on native Windows, a separate WSL instance and another physical LAN machine. Windows and WSL share a physical failure zone. Include inside-WSL readiness and an independent end-to-end check where an external application path exists.

| Controlled event | Required evidence |
| --- | --- |
| Stop application while agent runs | Application incident, fresh agent observations and recovery |
| Stop WSL while Windows responds | Unknown WSL path and fresh Windows evidence |
| Disconnect host or observer network | Unknown host/path assessment with observer named |
| Break tunnel while origin responds locally | External-path failure alongside fresh origin result |
| Stop Hub | Continuing checks, history and delivered opening/recovery alerts |
| Partition, restart and reconnect | Expiring reports, preserved incidents, fresh recovery and bounded notifications |
| Revoke identity | Rejected observations and sessions with sanitized reasons |

Linux qualifies user-systemd startup, logout/reboot coverage and lingering requirements. Windows currently uses an interactive per-user Scheduled Task. Measure logged-out and reboot coverage before claiming unattended availability. WSL evidence records distribution startup, host sleep and VM shutdown. macOS currently uses a user LaunchAgent. Validate login, logout, sleep/wake and adapters on native macOS before advertising support. Unsupported capabilities remain visible. Cross-compilation alone cannot qualify runtime behavior.

The 0.35.0 gate requires exact-candidate automated checks, native receipts, monitoring/Hub regressions, performance measurements and independent reviews. Publish a matrix naming qualified platform/check combinations and limitations. Missing required native evidence blocks the corresponding support claim and release acceptance decision.

## Performance and rollback

Initial budgets cover four paired nodes and ten checks per node. `watchdog-only` targets under 1% of one CPU core averaged over thirty minutes and under 40 MiB resident memory. Allow four concurrent checks and one in-flight execution per check, reporting skipped work. Cap configuration at 32 peers and 64 checks, peer envelopes at 64 KiB, routine traffic at 5 KiB/s per peer and pending alert records at 100. Preserve incident state on overflow and expose counters. P0 validates these proposed limits against representative hardware.

Measure monitoring baseline, watchdog-only and combined mode, including stalled probes, partitions and receiver failure. Combined mode should add less than 10% to baseline collection duration at the 95th percentile. Preserve measurements and failed runs. A budget miss requires correction or a recorded acceptance decision.

Before activation, preserve binary, settings and database backups with integrity evidence. Disabling PackWatch cancels work and closes its listener while retaining identity, configuration and history. Restoring `monitor` reuses saved monitoring settings. Keep telemetry schema compatible with the previous release. Downgrade preserves the separate health store. Restoration verifies telemetry and future PackWatch continuity. Disabling or reinstalling preserves credentials and evidence.

## P1D optional Hub presentation

Under the December 30 sequencing decision, an interface owner may develop independently enabled health uploads and a read-only Hub view through a separately reviewed protocol capability. Display observer, evidence age, incident state and delivery status. Older Hubs retain telemetry behavior. Hub outage preserves local operation. Hub membership grants no mesh trust. The 0.35.0 core milestone stands independently of this optional stage.

## P2 private sites

The networking owner qualifies existing identities and contracts across explicitly enrolled private overlays or authorized tunnels. Test site isolation, relay loss, clock differences, revocation and reconnect. Each site continues local checks. Remote silence produces site/path unknown. Document reachability and firewall requirements, retaining independent local alerts. Public inbound management and Internet-wide discovery remain outside this phase.

## P3 future local recovery

Recovery requires a separate future opt-in and plan after observation quality is proven. Permit locally configured service-manager actions with minimal privileges, grace periods, cooldowns, attempt caps, audit entries and post-action readiness checks. Peer messages remain observational. A missing heartbeat supplies insufficient recovery authority. Remote shell, peer-issued restarts and automatic host reboots remain outside proposed scope.

## Implementation record, December 29

Michel approved the mesh plan. Work is grouped by trust and review boundary.

1. Configuration, private storage and local checks cover P0 and P1A. The PackWatch settings format lives with the agent and has its own versioned import and export commands. The service reads the selected profile on startup.
2. Peer identity, transport, sharing grants and revocation cover P1B. Confirm fingerprints on both machines. The [operator commands](../guides/PACKWATCH.md) supersede the illustrative CLI above.
3. Integration covers the scheduler, status, dashboard, delivery, performance and P1C drills. The [qualification record](../reports/packwatch-qualification.md) separates development observations from release requirements.

The simulator remains a design aid. Optional Hub presentation, cross-site qualification and recovery are separate stages.

## Dashboard workflow follow-up · December 29

Michel requested all six workflow audit fixes after PR #8 merged. Keep the existing read-only status boundary. The dashboard operator decides when to request private observations. Local browser preferences remain immediate. Daemon edits retain the existing confirmation and authorization checks.

1. Restore keyboard position after token dismissal, success and retry. Respect focus moved to another control during a request.
2. Keep snapshot age and refresh visible beside incident decisions. Warn after two configured intervals without making automatic requests. Invalidate private content on dismissal or failure.
3. Provide a direct Settings shortcut that opens the existing panel without fetching data.
4. Distinguish immediate browser preferences from discardable daemon edits.
5. Explain first-check setup, restart and verification in the read-only interface.
6. Improve touch targets and separate secondary file and reset controls on compact screens.

Test the actual dashboard at desktop, phone and reduced viewport widths, including keyboard navigation, stale data, errors and re-entry. Preserve current monitoring behavior and review the integrated change before merge. No release or installation is part of this follow-up.

### 0.34.6 · Keyboard and validation recovery

Close More when keyboard focus leaves the disclosure. Keep the new destination
focused. Preserve Escape and normal activation for every secondary action.
On short screens let the toolbar scroll with the panel and reveal Refresh
health after a shortcut jump. Keep the sticky age and action on tall screens.
Show the existing refresh range error beside the input. On a refused save,
reveal the Daemon pane and focus the invalid interval, or expose the summary
for other errors. Clear the field error on correction and keep invalid edits
local. Verify both keyboard directions, short windows and invalid saves
against an isolated daemon. Preserve the existing settings protocol.
