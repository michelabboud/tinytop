# PLAN.md — the plan that is running right now

## 2027-01-01 · Monitoring and update detection

| Plan | Decision |
| --- | --- |
| [Drive temperatures](docs/plans/2027-01-01-drive-temperatures.md) | Separate NVMe and SATA controls, stable slot IDs and slow sampling |
| [Cooling](docs/plans/2027-01-01-fan-and-power-sensors.md) | Read fan and PWM channels on selected chips. Wait for power hardware. |
| [OTLP](docs/plans/2027-01-01-otel-heat-and-gpu-metrics.md) | Export bounded hardware gauges |
| [History](docs/plans/2027-01-01-long-range-device-history.md) | [Measurement complete](docs/reports/2027-01-01-device-history.md). No migration in this batch. |
| [Release checks](docs/plans/2027-01-01-update-check.md) | Local consent, detection only |
| [Path prefix](docs/plans/2027-01-01-base-path.md) | Lower priority, tied to a routing need |
| [Update installation](docs/plans/2027-01-01-verified-update-install.md) | Require verified provenance and rollback tests |
| [Peer discovery](docs/plans/2027-01-01-packwatch-peer-discovery.md) | Corrected the service name. P1C remains a prerequisite. |

Check settings compatibility, isolated sensor and export fixtures, real hardware
when available, browser behavior and the workspace suite before integration.
Keep existing services and live configuration unchanged.

One entry per plan under `docs/plans/`. A plan not listed here as approved has no go.

| Plan | What it is | Status | Written | Approved | Last updated |
|---|---|---|---|---|---|
| [PackWatch](docs/plans/2026-12-28-packwatch-mesh.md) · [Offline simulator](docs/plans/packwatch.html) | Local checks, paired LAN peers and failure drills | Hub and private-site development in progress, lifecycle evidence deferred | 2026-12-28 | 2026-12-29 | 2026-12-29 |
| [Registry and backlog](docs/plans/2026-12-27-distribution.md) | Verify published crates and reconcile historical status | done | 2026-12-27 | approved 2026-12-27 | 2026-12-28 |
| [0.34.0](docs/plans/2026-12-26-034.md) | Distribution, hub reliability, local data, performance and mobile | shipped | 2026-12-26 | approved 2026-12-26 | 2026-12-26 |
| [`docs/plans/2026-12-04-track-4-windows-macos-plan.md`](docs/plans/2026-12-04-track-4-windows-macos-plan.md) | Track 4 (Option C — Full Hardware Parity): Windows & macOS collector parity (`0.23.0`), native DXGI/PDH & IOKit GPU (`0.24.0`), Windows Scheduled Task & macOS `launchd` (`0.25.0`), Homebrew/Scoop packaging & 4-platform native CI builds (`0.26.0`) | done 2026-12-04 (`0.23.0`–`0.26.0` shipped & verified on native 4-platform CI) | 2026-12-04 | approved 2026-12-04 (Michel: "C") | 2026-12-04 |
| [`docs/plans/2026-12-04-tinytop-evolution-plan.md`](docs/plans/2026-12-04-tinytop-evolution-plan.md) | Phased evolution: Track 1 reliability hardening (`0.18.0`–`0.18.3`), Track 2 live UI/WSL polish & swap perf (`0.19.0`–`0.19.2`), Track 3 Disk/Net I/O, grouped processes, and optional webhook alerts (`0.20.0`–`0.22.0`); hard stop before Track 4 (Windows & macOS) to discuss first | done 2026-12-04 (Tracks 1–3 deployed live at `0.22.0`; Track 4 continued in dedicated plan above) | 2026-12-04 | approved 2026-12-04 (Michel: "all approved", Track 4 gated on talk first) | 2026-12-04 |
| [`docs/plans/2026-12-01-history-store-stall-plan.md`](docs/plans/2026-12-01-history-store-stall-plan.md) | The 19 GB history file and the sampler stall: container mounts off by default, maintenance off the sampler, a read connection and visible staleness, a better filesystem storage model, then deploy and repair | done 2026-12-04 (T1–T5 complete; deployed as 0.17.0) | 2026-12-01 | approved 2026-12-01 (Michel: "follow your plan, go"); D1 Option C + T5 approved 2026-12-04 | 2026-12-04 |
| [`docs/plans/2026-10-09-memory-ranked-processes-plan.md`](docs/plans/2026-10-09-memory-ranked-processes-plan.md) | Per-process swap, and a top-N-by-memory list stored beside the top-N-by-CPU list | done 2026-10-09 (deployed as 0.15.2) | 2026-10-09 | approved 2026-10-09 (Michel) | 2026-10-09 |

Earlier plans (all finished before this index existed) are in `docs/plans/`.

## PackWatch completion · 2026-12-29

Approved by Michel. Finish the [mesh plan](docs/plans/2026-12-28-packwatch-mesh.md)
in dependency order. The first batch is unattended platform and performance
qualification. Freeze the agent inputs for the checkpoint. Run isolated native
adapter checks, restart, endpoint, slow receiver, partition, revocation and Hub
outage scenarios, four-node CPU and memory sampling, and a paired-mode timing
comparison. Record candidate identity and distinguish observed results from
unavailable platform coverage in the [matrix](docs/reports/packwatch-acceptance.md).
Review code and evidence independently before a release decision. Preserve
existing agents and data during all drills.

The December 30 sequencing decision permits opt-in Hub reporting and
private-site qualification in parallel with the remaining platform drills. The fourth adds separately
opted-in local recovery only after observation quality is established. See the
[follow-on designs](docs/plans/packwatch-follow-on.md). Keep each protocol and
action boundary independently reviewed. Never grant repair authority to peers.

## PackWatch · December 30, 2026

Michel approved parallel Hub and private-site development. P1C remains a release
requirement. Keep this workstation running. Preserve local data and existing
fleet settings. Review the shared contract, then exercise both endpoints, the
read-only dashboard, disabled and incompatible configurations, stale evidence,
revocation and isolated remote sites. Require independent review before merge.
P3 service actions stay out of scope. Production mode applies.

## PackWatch local recovery · 2026-12-30

Michel approved development of the remaining work. Implement the [local
policy](docs/adr/0061-local-recovery.md) in production mode. The coordinator
owns CLI opt-in, policy binding, docs and integration. Separate owners handle
the manager, private audit transactions and decision worker. Review each
boundary before merge. Test suppression first, then a dedicated isolated
service, grace cancellation, restart verification, durable limits, failure
and reconciliation. Re-run fleet-independent checks and native CI. Do not
arm live services. The earlier deferral of disruptive workstation and Mac
lifecycle drills remains in force. Keep release and rollout gated on P1C.

## 2027-01-01 · Open work execution

Track the 27 items in the January status report. Use isolated data and
the fleet lock for builds. Preserve live services, credentials and history.

1. Profile the writer and maintenance workload on populated disposable databases.
   Check mixed sensor history, late inserts and pruning before changing storage.
   Serialize old migrations, update assertions and remove redundant process writes.
2. Fix process controls, fallback sorting, historical reliability notices,
   accessibility, PID reuse and near-interval sampling. Test compact GPU tables.
3. Qualify Linux sensor sources and add opt-in power readings with unit checks.
   Implement the requested base path across daemon, dashboard, CLI and service.
4. Exercise update provenance and transaction recovery in isolation. Refuse
   unverified installation. Preserve fail-closed capture and replay safeguards.
5. Reconcile the qualification matrix with native receipts. Defer disruptive
   workstation tests. Keep discovery and release behind P1C, and preserve
   manual pairing. Track external package review separately.
6. Record reviews, failures and remaining dependencies before integration.
