# Long-range history for heat, GPU, disk and network

**Status:** draft, 2027-01-01. Needs Michel's go. Nothing is built.
**Dev mode:** production. Once approved, tasks run back to back.

## Why

CPU, memory, swap, load and the root disk are kept for two years in three summary tiers. Temperatures, GPU, disk I/O and network traffic exist only as raw rows and are deleted after 3 days by default (`prune_sensor_history`, `prune_gpu_history`, `prune_raw_history`). "Was this machine hotter last month?" has no answer. [ADR 0026](../adr/0026-schema-v5-thermal-sensors-opt-in.md) postponed the summary tier until the sensors had proved useful.

A machine that reports to a hub gains too. After a long outage it can only refill these values from raw rows (`minute_summaries.rs`), so anything older than 3 days is lost.

## Threat sketch

- Worth protecting: existing history. A schema change touches a database that can hold years of data.
- Entry points: the local migration, and one new read-only history route behind the existing `Host` check.
- Attackers and accidents: a crash during migration, a full disk, an older binary opening the new file.
- Rule: the migration only adds tables. It rewrites and deletes nothing.

## Scope

1. Keep minimum, average, maximum and sample count per device at 1 minute, 5 minutes and 1 hour, with the keep times of the existing ladder.
2. Cover sensors, GPU load, GPU memory, GPU temperature, disk read and write, network received and sent.
3. Chart them in the History view for every window, with gaps where nothing was recorded.
4. Let the hub link and the MCP history tools read the minute tier when the raw rows are gone.

**Not in scope:** pressure detail (not stored raw today, see decision 2), per-process history, per-disk or per-interface I/O.

## Design

```sql
-- schema v9, additions only
CREATE TABLE device_series (
  series_id INTEGER PRIMARY KEY,
  metric TEXT NOT NULL,          -- sensor, gpu.busy, disk.read, ...
  device TEXT NOT NULL,          -- stable id, '' for host totals
  UNIQUE (metric, device)
);
-- and the same table for 5m and 1h
CREATE TABLE device_rollups_1m (
  bucket_start_ms INTEGER NOT NULL,
  series_id INTEGER NOT NULL REFERENCES device_series(series_id),
  min REAL NOT NULL, avg REAL NOT NULL, max REAL NOT NULL,
  samples INTEGER NOT NULL,
  PRIMARY KEY (series_id, bucket_start_ms)
) WITHOUT ROWID;
```

- One pair of tables for all metrics, so that a new sensor kind needs no migration.
- Reuse the ladder's rules: fold by sample count, freeze finished buckets, promote before pruning, refold after a late write, and use the same writer lock (`maintenance.rs`).
- The first start folds the raw rows that still exist, in small batches in the background. Startup doesn't wait for it.
- New route `GET /api/history/devices` with `metric`, `device`, `source=auto|1m|5m|1h` and the usual time range. The existing routes keep their answers.
- An import that shortens a tier also counts these rows in `wouldDelete`, so that nothing is deleted unannounced.

**Size, estimated and not measured:** about 50 bytes a row. Five temperatures give 7,200 minute rows a day, and about 22 MB in all three tiers after two years. A host with 60 sensors would need about 260 MB. Task 2 measures it with `dbstat` before anything else builds on it.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | ADR: schema v9 and the shared table | `docs/adr/` | Review before any code |
| 2 | Migration, insert, measured size | `tinytop-store/src/migration.rs`, `lib.rs` | A copy of a real v8 file upgrades, a killed upgrade restarts cleanly, rows in old tables are unchanged |
| 3 | Fold, promote, refold, prune | `maintenance.rs`, `ladder.rs` | Property test: folding in steps equals folding at once. Time per tick before and after |
| 4 | Background fill from raw rows | `maintenance.rs` | Interrupted and repeated, with the same result |
| 5 | Route, MCP tool, hub link source | `writer.rs`, `mcp.rs`, `minute_summaries.rs` | A 10-day gap refills against the stand-in hub in the tests |
| 6 | Charts and coverage text | `agent/assets/dashboard/` | Browser check at 1280 and 390 px |
| 7 | Guides, and a downgrade note | `docs/` | The backup and restore steps work on a copy |

Tasks run in this order. Task 2 changes storage, so it gets a deep review of its own.

## Risks

- **Downgrade.** An older TinyTop refuses a v9 file. The upgrade note has to ask for a backup first.
- **Cost per tick.** The backlog records a past case where SQLite work grew with the file. Task 3 compares collection time on a large file, and a regression stops the plan.

## Decisions for Michel

1. Keep every sensor, or only the hottest of each chip beyond 30 days? Suggested: every sensor at 1 minute, and the hottest per chip at 5 minutes and 1 hour. That cuts most of the size on machines with many cores.
2. Include CPU, memory and I/O pressure? Suggested: yes, if task 2 stays within the estimate. It needs a raw table first.
3. Should the archive hold these rows too? Suggested: not in the first version.
