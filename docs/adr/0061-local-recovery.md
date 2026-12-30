# Local service recovery

Accepted December 30, 2026 for development. This extends ADR 0059 with a
local-only opt-in. It grants no authority to Hub, peers, dashboards, alerts
or configuration imports. Observation and normal incident transitions
remain independent.

Bind one explicitly authorized Linux user service to a local service check
and a loopback HTTP check, exact configuration revision, manager identity
and health store. The user manager must attest the opted-in service and
readiness endpoint. Revalidate before dispatch. Support only a fixed start
of a failed service with no automatic manager retry or dependency cascade.
No arbitrary command, elevated privilege, system service or operating system
restart is allowed. Other platforms continue observing.

Default off. Preview and observe before arming. A changed target, revision
or owner invalidates the grant. Require continuous fresh local failures
through a 60-second grace period. Recheck both probes before committing
one attempt. Under the local edit lock, verify authority again and reserve
transactionally before dispatch. Keep service-wide limits across policies,
a 30-minute cooldown and at most two attempts per 24 hours. Suppress retries
on uncertain time, lost state, open reservations and audit errors. Require
manual reconciliation after uncertain outcome. Record sanitized reasons
and identities. Verify fresh readiness within 120 seconds. Normal thresholds
govern closure. Disarm to cancel future work. Never reverse an issued start.

A stale observation or forged remote report could otherwise restart a
workload. A crash could cause repeated attempts. Keep input local, persist
before action, fail closed and use one service-wide manager authorization
per local installation. Test with disposable processes and synthetic time.
