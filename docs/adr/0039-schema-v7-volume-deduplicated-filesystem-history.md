# ADR 0039: Schema v7 — volume-deduplicated filesystem history with configurable threshold and heartbeat

- **Status:** Accepted (2026-12-04; T4, 0.17.0)
- **Date:** 2026-12-04
- **Extends:** [0021](0021-cadence-classes-and-typed-history.md), [0024](0024-schema-v3-typed-history-identity-interning-filesystems-on-change.md), [0037](0037-a-capture-with-no-ranks-is-read-as-a-cpu-list.md), [0038](0038-container-runtime-mounts-excluded-by-default.md)

## Context

Even after container-runtime mounts are excluded by default (ADR 0038), two structural weaknesses remained in schema v6's `fs_samples` table:

1. **Per-mount duplication of shared disks.** `fs_samples` stored one row per `(captured_at_ms, mount)` carrying repeated `filesystem`, `fs_type`, and `size_bytes` strings. Any operator who opts in to `filesystems.includeContainerMounts = true` — or runs on a host with bind mounts, subvolume mounts, or Snap mounts sharing one backing device — still multiplies every disk write across every mount alias of that device. On the 2026-12-01 incident host, 3,203 bind mounts of `/dev/sdd` produced 3,208 rows per capture from 2 physical disks.
2. **Byte-exact store-on-change noise.** Any 4 KiB write on `/` changed `used_bytes`, writing a full new row on every filesystem capture (~516–1,440 rows per day per active disk even without bind mounts).

Michel approved Option C (interned volumes + mounts + volume time series, with `tmpfs`, `ramfs`, and `overlay` isolated per mount) and requested that the change-difference threshold and heartbeat interval be configurable settings with those defaults.

## Decision

1. **Four normalized filesystem tables (schema v7, `PRAGMA user_version = 7`).** Drop legacy `fs_samples` and store filesystem history across four tables:
   - `fs_volumes(volume_id INTEGER PRIMARY KEY, filesystem, fs_type, size_bytes, mount_scope, UNIQUE(filesystem, fs_type, size_bytes, mount_scope))` — one row per distinct backing volume.
   - `fs_mounts(mount TEXT PRIMARY KEY, volume_id REFERENCES fs_volumes, present CHECK IN (0, 1)) WITHOUT ROWID` plus `idx_fs_mounts_volume(volume_id)` — current mount-to-volume mapping.
   - `fs_volume_samples(volume_id REFERENCES fs_volumes, captured_at_ms, used_bytes, available_bytes, used_percent, inode_used_percent, inode_used, inode_total, PRIMARY KEY(volume_id, captured_at_ms)) WITHOUT ROWID` plus `idx_fs_volume_samples_time(captured_at_ms DESC)` — one time-series row per volume, never per bind-mount alias.
   - `fs_mount_events(captured_at_ms, mount, volume_id REFERENCES fs_volumes, present CHECK IN (0, 1), CHECK((present = 0 AND volume_id IS NULL) OR (present = 1 AND volume_id IS NOT NULL)), PRIMARY KEY(mount, captured_at_ms)) WITHOUT ROWID` plus `idx_fs_mount_events_volume(volume_id)` — exact point-in-time presence and volume-attachment timeline so `/api/history` and `/api/history/filesystems` preserve historical mount appearances, disappearances, and volume resizes/remounts.
2. **Virtual filesystems stay isolated per mount.** For `tmpfs`, `ramfs`, and `overlay` (case-insensitive), `mount_scope` equals `mount` so two equal-sized mounts of those types (for example `/run` and `/dev/shm`) never merge into one volume. For block and network filesystems (`ext4`, `xfs`, `btrfs`, `9p`, `drvfs`, etc.), `mount_scope` is `''`, collapsing all bind-mount aliases of one device and size into a single `volume_id`.
3. **Configurable change threshold and heartbeat with sensible defaults.** Extend `filesystems` in `DashboardSettings` (Rust and Bun) and expose both controls in `Settings → History → Disk`:
   - `filesystems.sampleChangeThresholdBytes`: default `1_073_741_824` (1 GiB / 1024 MiB), valid range `0..=107_374_182_400` (0 to 100 GiB). When `0`, any change in `used_bytes`, `available_bytes`, `inode_used`, or `inode_total` writes a sample; when `> 0`, a write is triggered when `|used_bytes - prev.used_bytes| >= threshold`.
   - `filesystems.sampleHeartbeatMinutes`: default `15`, valid range `1..=1440` (1 minute to 24 hours). Forces a volume sample write when `captured_at_ms - prev.captured_at_ms >= sampleHeartbeatMinutes * 60_000` even if usage stayed below the byte threshold.
   - First observation of any volume always writes immediately. When multiple mounts in the same capture share a `volume_id`, the shortest mount path (lexicographic tie-break) is chosen as the canonical sample for that volume, writing at most one row per `(volume_id, captured_at_ms)`.
4. **Atomic v6 → v7 migration with verified backup.** Before modifying a file-backed v6 database that contains `fs_samples` rows, TinyTop checks free-space headroom, refuses to overwrite an existing `<db>.pre-v6.sqlite`, creates a standalone backup via `VACUUM INTO`, and verifies the backup on a read-only connection (`PRAGMA integrity_check = ok`, `PRAGMA user_version = 6`, matching `fs_samples` row count). The schema rebuild itself runs in one `BEGIN IMMEDIATE` transaction (re-reading `user_version` under the write lock as in ADR 0037), validates the v6 column shapes of `fs_samples` and `fs_mount_events`, migrates all rows into `fs_volumes` / `fs_mounts` / `fs_volume_samples` / `fs_mount_events`, drops `fs_samples`, writes a `schemaMigrated` audit event, and sets `PRAGMA user_version = 7`. Fresh v7 databases and migrated v6→v7 databases share the exact same table and index definitions.
5. **Bounded v7 pruning with orphan volume cleanup.** `prune_detail_history_batched` drains expired `fs_volume_samples` (keeping each volume's newest carry-forward floor), expired `fs_mount_events` (keeping each mount's newest event), gone mounts' events and `fs_mounts` entries, and finally orphaned `fs_volumes` (with no remaining references in `fs_mounts` or `fs_mount_events`) along with their `fs_volume_samples` in bounded batches, evicting deleted volume IDs from the in-memory writer cache.

## Alternatives rejected

- **Option A (keep `fs_samples` per mount, add only a byte threshold).** Rejected because a threshold alone only reduces a single active disk from ~516 to ~190 rows/day and leaves the 3,200× bind-mount multiplier intact whenever container mounts are enabled or non-Docker bind mounts exist.
- **Option B (rollup/summary table only, drop raw per-volume history).** Rejected because operators lose exact mount-to-volume attribution and step-change timestamps needed to diagnose sudden disk fills, while Option C already keeps full 30-day volume detail under ~1 MB/month.
- **Option D (deduplicate only in collector memory without schema change).** Rejected because `fs_samples` would still repeat strings on every row and lose mount-alias visibility when an operator opts into container mounts.
- **Deduplicating `tmpfs`/`ramfs`/`overlay` by `(filesystem, fs_type, size_bytes)` alone.** Rejected because two independent equal-sized `tmpfs` mounts (such as `/run` and `/dev/shm`, or two container `overlay` layers) have independent usage and would overwrite each other.

## Consequences

- Even with `filesystems.includeContainerMounts = true` and 3,000 bind mounts of `/dev/sdd`, each capture writes at most one `fs_volume_samples` row per physical volume (instead of 3,000+).
- With defaults (1 GiB threshold, 15-minute heartbeat), steady-state filesystem storage is ~96 rows/day/volume (~2,880 rows/month/volume, well under 1 MB/month).
- `/api/history` and `/api/history/filesystems` preserve their existing JSON response contracts without breaking the dashboard or API clients.
- Older settings documents that omit `sampleChangeThresholdBytes` or `sampleHeartbeatMinutes` decode cleanly using defaults and never break upgrades or config import.
