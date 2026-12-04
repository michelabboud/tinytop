# ADR 0040 — Schema v8: Disk I/O and Network I/O Throughput

- **Status:** Accepted (2026-12-04; Track 3A, `0.20.0`)
- **Related:** ADR 0021 (normalized history storage), ADR 0037 (`BEGIN IMMEDIATE` migration lock), ADR 0039 (schema v7)

## Context

TinyTop tracks CPU, memory, swap, load, PSI, filesystems, processes, GPUs, and CPU thermals, but had no visibility into host disk throughput (`/proc/diskstats`) or network throughput (`/proc/net/dev`). On busy developer workstations and WSL2 hosts, build jobs, container pulls, and database compaction often bottleneck on disk or network I/O even when CPU looks moderate.

## Decision

1. **Additive snapshot contract (`tinytop-types`).** Add optional `diskIo: Option<DiskIoSnapshot>` (`readBytesPerSec`, `writeBytesPerSec`, `readIops`, `writeIops`) and `networkIo: Option<NetworkIoSnapshot>` (`rxBytesPerSec`, `txBytesPerSec`, `rxPacketsPerSec`, `txPacketsPerSec`) to `SystemSnapshot`, omitted from JSON when `None` so older consumers, Bun, and non-Linux platforms remain backward-compatible.
2. **Linux collector (`/proc/diskstats` and `/proc/net/dev`).**
   - Disk I/O aggregates whole block devices only, excluding pseudo/ram/loop/optical devices (`ram*`, `loop*`, `zram*`, `fd*`, `sr*`) and partition nodes (`sd[a-z]+[0-9]+`, `vd[a-z]+[0-9]+`, `xvd[a-z]+[0-9]+`, `nvme[0-9]+n[0-9]+p[0-9]+`, `mmcblk[0-9]+p[0-9]+`) so sector counts are never double-counted with parent devices. Sector counts multiply by 512 bytes per Linux `Documentation/admin-guide/iostats.rst`.
   - Network I/O aggregates all interfaces except loopback (`lo`).
   - Rates derive from saturating counter deltas divided by elapsed wall time between consecutive collections (tick 1 captures initial counters before `FIRST_COLLECTION_CPU_WINDOW`).
3. **Additive SQLite Schema v8 (`PRAGMA user_version = 8`).** Add two `WITHOUT ROWID` tables pruned alongside L1 (`metric_samples`):
   - `io_samples (captured_at_ms INTEGER PRIMARY KEY, read_bytes_per_sec REAL NOT NULL, write_bytes_per_sec REAL NOT NULL, read_iops REAL NOT NULL, write_iops REAL NOT NULL) WITHOUT ROWID`
   - `net_samples (captured_at_ms INTEGER PRIMARY KEY, rx_bytes_per_sec REAL NOT NULL, tx_bytes_per_sec REAL NOT NULL, rx_packets_per_sec REAL NOT NULL, tx_packets_per_sec REAL NOT NULL) WITHOUT ROWID`
   - v7 → v8 migration runs inside one `BEGIN IMMEDIATE` transaction (re-reading `user_version` under the lock), creates both tables with `CREATE TABLE IF NOT EXISTS`, records a `schemaMigrated` audit event, and sets `PRAGMA user_version = 8`. Because no existing table is modified or rewritten, no pre-image copy is required.
4. **OpenTelemetry & Dashboard.** Register four product OTel gauges (`tinytop.disk.io.read_bytes_per_sec`, `tinytop.disk.io.write_bytes_per_sec`, `tinytop.network.io.rx_bytes_per_sec`, `tinytop.network.io.tx_bytes_per_sec`, unit `By/s`) emitted when present, and add compact **Disk I/O** and **Network I/O** summary tiles to the dashboard.

## Consequences

- Fresh v8 and migrated v7→v8 databases have identical schemas and zero migration downtime.
- `io_samples` and `net_samples` are bounded by L1 retention and reported in `WouldDelete` (`ioSampleRows`, `netSampleRows`, optional for pre-v8 databases).
- Legacy Bun and non-Linux collectors omit `diskIo` and `networkIo` cleanly; the dashboard displays `—` until supplied.
