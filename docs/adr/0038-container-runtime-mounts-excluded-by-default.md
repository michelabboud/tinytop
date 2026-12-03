# ADR 0038: Container-runtime mounts excluded by default

- **Status:** Accepted (2026-12-04; T1, 0.16.0)
- **Date:** 2026-12-04
- **Extends:** [0021](0021-cadence-classes-and-typed-history.md), [0024](0024-schema-v3-typed-history-identity-interning-filesystems-on-change.md), [0031](0031-a-settings-write-configures-the-collector-immediately.md)

## Context

On 2026-12-01, the live TinyTop history database reached 19.43 GB (29,492,632 of 30,241,023 rows in `fs_samples`), roughly 250× the 70–80 MB steady-state size projected in ADR 0021. The host reported 3,215 mounts, of which 3,203 were Docker Desktop bind mounts under `/mnt/wsl/docker-desktop-bind-mounts/` backed by the same `/dev/sdd` volume. Because any write to `/dev/sdd` changes `used_bytes` across all 3,203 aliases at once, the store-on-change rule (ADR 0024) wrote 3,208 rows on every filesystem capture (~1 million rows a day at the degraded cadence, and ~4.6 million rows or ~3 GB a day at the designed 60-second cadence), and the live `/api/snapshot` `filesystems` array ballooned to ~1.1 MB per poll.

Michel decided on 2026-12-01 that container-runtime mounts must be excluded by default and available only via an explicit opt-in setting.

## Decision

1. **Opt-in setting, default off.** Add `filesystems.includeContainerMounts` (boolean, default `false`) to `DashboardSettings` in both runtimes (`tinytop-store` in Rust and `src/settings.ts` in Bun), exposed as a switch in the dashboard Settings dialog (`General → Daemon`), carried through settings read/validate/PUT/export/import, and preserved when older documents omit the `filesystems` key. Non-boolean values are rejected with a validation error.
2. **Filter in both collectors before inode reads and serialization.** Exclude any mount whose path lies strictly beneath a named container-runtime root unless `includeContainerMounts` is `true`:
   - `/mnt/wsl/docker-desktop-bind-mounts` — **observed** on the development host on 2026-12-01 (3,203 aliases of `/dev/sdd`).
   - `/mnt/wsl/docker-desktop`, `/var/lib/docker`, `/var/lib/containerd`, `/run/docker` — **conventional** runtime roots (**not observed** on the development host), included because the same per-container mount explosion occurs under each.
   - Matching is by path component after trimming trailing slashes, never by plain substring. A mount at the root itself (for example a dedicated `/var/lib/docker` partition) is **not** excluded, because an operator needs to see whether that volume is full. A sibling path sharing a string prefix (for example `/var/lib/dockerfoo`) is **not** excluded.
3. **Zero cross-runtime drift.** Rust owns the canonical list in `agent/crates/tinytop-collectors/src/container_mounts.rs` and Bun mirrors it in `src/container-mounts.ts`. A Bun test (`tests/container-mounts.test.ts`) parses the Rust source and fails if the two lists disagree.
4. **Immediate effect on toggle (ADR 0031).** Changing `filesystems.includeContainerMounts` invalidates the collector's slow filesystem cache so the next collection re-enumerates immediately rather than waiting up to a full `detailIntervalSec` window.
5. **Drop before `statvfs`.** In the Linux Rust collector, excluded container mounts are dropped before `statvfs(2)` inode enumeration so excluded bind mounts do not add thousands of syscalls per slow tick.

## Alternatives rejected

- **Hide container mounts only in the dashboard UI.** Rejected because `/api/snapshot` would still serialize ~1.1 MB per poll and `fs_samples` would still record ~3,203 duplicate rows per capture.
- **Hardcode exclusion with no opt-in switch.** Rejected because an operator debugging container storage or verifying mount presence may deliberately want to inspect container mounts on a smaller host.
- **Filter by filesystem type (e.g. `overlay` or `9p`) or by substring.** Rejected because legitimate host mounts use those types (WSL mounts `C:\` via `9p`), and substring matching risks dropping ordinary mounts such as `/var/lib/dockerfoo` or a dedicated `/var/lib/docker` volume.
- **Deduplicate by device alone without a container-mount filter.** Complementary rather than a replacement: deduplication belongs to the schema v7 volume storage model (T4), whereas filtering container mounts at collection time also prevents thousands of `statvfs` calls and ~1 MB live snapshot payloads.

## Consequences

- Default installations on container-heavy hosts drop thousands of aliased mounts before `statvfs`, JSON serialization, and SQLite writes, shrinking the snapshot `filesystems` payload from ~1 MB to under 2 KB on the 3,000-alias benchmark fixture.
- Dedicated host volumes mounted directly at `/var/lib/docker` or `/var/lib/containerd` remain visible.
- Non-container mount explosions (such as Snap squashfs mounts or non-standard runtime roots) are not handled by prefix filtering alone and are addressed by the upcoming volume-based storage model (T4).
