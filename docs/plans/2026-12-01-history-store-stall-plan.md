# History store stall and 19 GB growth — plan

- **Status:** approved 2026-12-01 (Michel: "follow your plan, go"), running
- **Written / approved / last updated:** 2026-12-01 / 2026-12-01 / 2026-12-04 (T1 0.16.0, T2 0.16.1, T3 0.16.2, T4 0.17.0 complete; T5 next)
- **Dev mode:** mvp (no `Dev mode:` line in `CLAUDE.md`; the rulebook's default for a project without one)
- **Coordinator:** the Claude Code session that wrote this plan. **Tasks run back to back:** when a task's close-out chain finishes, the next one starts in the same turn.
- **Execution and communication mode:** in-process subagents through the Agent tool, **one at a time**. Reasons measured on 2026-12-01: the working filesystem is at 97 % (35 GB free, the 3 % floor), `agent/target` is already 5.8 GB, so a second target directory per lane does not fit; and T1–T4 share `lib.rs`, `writer.rs` and the settings struct. A lane returns its close-out to the coordinator, which reads the diff and runs the close-out chain. A subagent's message is a report, never completion evidence: the coordinator re-runs the verification gates itself.

## Why

On 2026-12-01 the dashboard at `127.0.0.1:4274` froze (the sample stopped moving for 20.5 minutes) and every history route returned 500. The investigation (`docs/reports/` and the artifact "TinyTop History Store") found:

1. **One table holds the database.** `fs_samples` has 29,492,632 of 30,241,023 rows (97.5 %) and the file is 19.43 GB. ADR 0021 projected 70–80 MB from a 27-mount box.
2. **Why.** 3,203 of the 3,215 mounts are Docker Desktop bind mounts of one disk (`/dev/sdd`). Each capture wrote 3,208 rows (193 distinct `used_bytes` values among the 3,203, because they are read milliseconds apart). About 1 million rows a day, kept 30 days. Real mounts are 5; they sit on 2 physical disks (`/dev/sdd`, `C:\`) and show as 4 distinct source names.
3. **The sampler has been starved for five weeks.** At 1.5 s a day holds 57,600 samples. It held 104 % until 2026-10-23 and has been below 5 % since 2026-10-24 (minimum 0.5 %). `metric_samples` holds 997 rows for 3 days (average gap 260 s, longest 40.5 min).
4. **Mechanism.** `collect_and_store` awaits `maintain_history` inline on every tick, and the store has one connection (`max_connections(1)`). Pruning ~1 M rows a day across three b-trees of a cold 19 GB file occupies the connection; the sampler, `/api/settings`, `/api/history*`, the disk-check loop and the OTel loop wait behind it and time out. Which exact statement ran for 20 minutes is **not proven** (needs a trace); all four prune statements use indexes (`EXPLAIN QUERY PLAN`).
5. **This was recorded before and deferred.** `BACKLOG.md` 2026-10-09 (0.15.1 lane report): ~40 % of a core in the SQLite worker on a 923 MB database, "needs a profiling lane" (still open); and `spawn_collection_loop` burst catch-up after a stall (still open). The 2026-11-09 review (`docs/reports/2026-11-09-full-review-findings.md`, C-HIGH loop) flagged slow store/maintenance and pool = 1.
6. **Fix the volume before the stall.** The slow sampler hides the true write rate: at the designed 60 s capture cadence the same 3,208 rows per capture would be about 4.6 M rows (≈ 3 GB) a day.

## Threat sketch (rule 14.8)

Mode: mvp. TinyTop is a loopback-only dashboard (`127.0.0.1:4274`) with no login and no remote data. What is worth breaking: the history database (data loss is on the floor, rule 14.3) and the availability of the dashboard. Entry points: the HTTP API on loopback (anyone on the same machine, including a browser page that can reach loopback) and the settings document. Trust boundary: the process and the SQLite file in the user's home. New surface in this plan: a settings field that widens what is collected (container mounts), a read-only connection to the same file, and a destructive one-time repair of the live database. Floor items touched: no data-loss path (the repair moves the old file by rename into quarantine and deletes nothing; the migration is one transaction with a verified backup first), and no SQL built from input (mount names are bound parameters, never interpolated).

## Decisions made by Michel on 2026-12-01

- **D0. Container-runtime mounts are ignored by default and opt-in in Settings** (Michel: "we should ignore docker mounts or add them as an opt-in option in setting but default should be off").
- **D2. The existing fs rows are to be removed.** Michel asked whether to delete the Docker-mount rows or truncate the whole fs table. Recommendation and route: neither in place. T5 retires the 19 GB file by rename into quarantine (recoverable, no copy, no disk needed) and carries the small tables over. Deleting 29.5 M rows in place would take hours on the one connection and would not shrink the file. Final deletion of the quarantined file is a separate approval (rule 10.3).
- **D1. Approved 2026-12-04 (Option C + virtual-fs isolation + configurable defaults, ADR 0039):** Schema v7 normalizes filesystem history into `fs_volumes`, `fs_mounts`, `fs_volume_samples` (`WITHOUT ROWID`), and volume-linked `fs_mount_events`; `tmpfs`, `ramfs`, and `overlay` isolate per mount via `mount_scope = mount`; `filesystems.sampleChangeThresholdBytes` (default 1 GiB) and `filesystems.sampleHeartbeatMinutes` (default 15 min) are configurable in `Settings → History → Disk`.

## Tasks (sequential)

| # | Task | Touches | Version | Depends on |
|---|---|---|---|---|
| T1 | **Container mounts off by default.** New setting `filesystems.includeContainerMounts` (default `false`), carried through settings read/validate/export/import, the dashboard Settings tab, and **both** collectors (Rust and the Bun `df` collector). A named constant lists the container-runtime path prefixes; `/mnt/wsl/docker-desktop-bind-mounts/` is the one observed on this host, the others are the conventional runtime roots and are marked as not observed. Tests: the predicate on path strings, the collector on an injected disk list (3,000 aliased mounts → 5), settings round trip and rejection of a non-boolean, a dashboard assertion, and `/api/snapshot` payload size. | collectors, store settings, agent, dashboard assets, `src/`, tests, docs | 0.16.0 | — |
| T2 | **Maintenance off the sampler.** `collect_and_store` stops awaiting maintenance. Maintenance runs in its own task, on its own time budget, in bounded batches (the fast-process prune's 5,000-row pattern, applied to `prune_detail_history`'s deletes and the gone-mount deletes), with its duration logged. `MissedTickBehavior::Delay` on the collection interval (closes the 2026-10-09 BACKLOG item). Regression: a maintenance step that sleeps does not delay the next sample. | `writer.rs`, `maintenance.rs`, `lib.rs` | 0.16.1 | T1 |
| T3 | **Reads get their own connection, and staleness is visible.** A read-only pool for the API routes; a shorter, named acquire timeout. `/version` and the snapshot envelope report tick duration, last maintenance duration and sampler lag; the dashboard shows a banner when the newest sample is older than a few poll intervals. | `lib.rs`, `writer.rs`, dashboard assets, docs | 0.16.2 | T2 |
| T4 | **Filesystem storage v7** (design D1, pending Michel). Interned mounts and volumes, one sample row per volume, change threshold plus heartbeat, migration in one transaction with a verified backup. ADR 0038 written at decision time. | store, migration, collectors, docs | 0.17.0 | D1, T3 |
| T5 | **Deploy and repair the live database.** Follow the 2026-10-09 deploy order (separate build target, keep the old binary, stop and confirm, SQLite backup, install, start, verify). The repair moves the 19 GB file into `~/.quarantine/` by rename and starts from a fresh database seeded from the rollups, settings, events and process tables. **Needs Michel's explicit OK at that step** (rule 10.2: a database); the earlier 2026-10-09 "rebuild and restart freely" covered that deploy only. | host only | — | T1–T4 |

## Verification gates (every task)

`bun run check` (Bun and Rust, rule 2.2), and for T2–T4 a timing-bounded test that fails on the old behaviour first. Host load is read as a number before each build (rule 9.7: green below 25 on this 28-core box). Each task ends with the close-out chain (rule 6.1): `CHANGELOG.md`, `PROGRESS.md`, `API.md`/`OPERATIONS.md` where they change, `VERSION`, one commit, `checkpoint/<VERSION>`, push. No `v*` release tag in this plan.

## Out of scope

Native macOS and Windows collectors beyond keeping them compiling; a fold-up ladder for filesystem history (the v7 volume model makes full detail about a megabyte a month; revisit only if measured otherwise); profiling the unproven 20-minute statement beyond what T2's duration logging records.
