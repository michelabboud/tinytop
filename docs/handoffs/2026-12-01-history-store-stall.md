# Handoff — history store stall and 19 GB growth (2026-12-01)

Written 2026-12-01 ~01:20 local by the session that ran the investigation. Plan: `docs/plans/2026-12-01-history-store-stall-plan.md` (approved 2026-12-01, Michel: "follow your plan, go"). Artifact (private): https://claude.ai/code/artifact/c1f77c20-48bf-4647-8273-f05f86d51b62 ("TinyTop History Store", source `/tmp/claude-1000/-home-michel-projects-tinytop/332f23e3-2b1b-42e1-a840-74b7db43274d/scratchpad/tinytop-history-store.html`; the scratchpad may be cleared by a reboot, the published page is the durable copy).

## Repo state

- `/home/michel/projects/tinytop`, branch `main`, tracking `origin/main`. `VERSION` = `0.15.2` (unchanged, nothing built yet).
- Commits this session: `0e69943` (plan record + `PLAN.md` entry) and the commit that adds this handoff. Docs only. No code, no tag, no `VERSION` bump.
- Untracked and left alone on purpose: `docs/reports/2026-10-22-full-review-defects.md`, `docs/reports/2026-11-09-full-review-findings.md` (earlier sessions' review reports; commit them if Michel wants them in the tree).
- No worktrees exist (`git worktree list` shows only the main checkout; `tinytop_lanes/` does not exist).

## What is running

- **The production daemon, untouched:** `tinytop-agent serve` pid 529, `agent/target/release/tinytop-agent`, v0.15.2, port 4274, up 13 days, systemd unit `tinytop.service`. It recovered by itself at 22:41Z (a 20.5-minute stall) but is still at <5 % of its designed sample cadence. **Do not restart it** until T5 (the repair needs it stopped).
- **Nothing else of mine.** No subagents, no background shells (the read-only probe script finished; one earlier background command was stopped). Other processes on the box (`hexe`, a `cargo test` for `tutus-web`) belong to other sessions.
- Teardown of anything of mine: none needed.

## Done (verified)

1. Diagnosis of the stall and the 19 GB file, all read-only. Facts, each measured on 2026-12-01 unless noted:
   - File 19,427,979,264 bytes (4,743,159 pages × 4 KiB), 307,141 free pages, schema v6, WAL. Disk `/dev/sdd` 97 % (35 GB free).
   - Row counts: `fs_samples` 29,492,632 (97.5 % of 30,241,023); `process_samples` 466,400; `process_commands` 215,443 ids; `metric_rollups_1m` 26,346; `_5m` 25,416; `_1h` 2,201; `process_samples_fast` 6,724; `fs_mount_events` 4,775; `metric_samples` 997; `app_events` 76; `history_state` 8; `host_identity` 4; `app_settings` 1; GPU and sensor tables 0.
   - Newest capture wrote 3,208 `fs_samples` rows: 3,203 under `/mnt/wsl/docker-desktop-bind-mounts/`, all `/dev/sdd` ext4 1,081,101,176,832 bytes, with 193 distinct `used_bytes` (read milliseconds apart). The 5 real mounts: `/` and `/mnt/wslg/distro` (identical, `/dev/sdd`); `/mnt/c`, `/Docker/host`, `/usr/lib/wsl/drivers` (identical, 9p, `C:\`, 1,999,017,865,216 bytes). Mount path average length 116.8 bytes.
   - About 1 M `fs_samples` rows a day (last 6 days: 981,972 / 1,591,662 / 1,565,592 / 961,046 / 805,578 / 954,842). Retention 30 days (L2) gives the 29.5 M.
   - Sampler health, from `metric_rollups_1h.sample_count` (57,600/day = 100 %): ~104 % through 2026-10-23; 67 % on 10-24, 23 % on 10-25, 15 % on 10-26, then below 5 % (0.5 % on 11-30). Raw `metric_samples`: 997 rows in 3 days, average gap 260 s, longest 40.5 min.
   - DB size history from `diskRecovered` events: 0.796 GB (10-08), 1.375 GB (10-15), 4.81 GB (10-29), 7.41 GB (11-01), 7.51 GB (11-02), 19.43 GB (12-01). Design projection: 70–80 MB (ADR 0021, from a 27-mount box).
   - Mechanism: `collect_and_store` (`agent/crates/tinytop-agent/src/writer.rs:761`) awaits `maintain_history` inline on every tick; the store pool is `max_connections(1)` (`tinytop-store/src/lib.rs:1247`); every history, settings and coverage route needs that connection and returns 500 after the acquire timeout. `/api/snapshot` is served from memory, so it stays up and shows a stale sample. All four prune statements use indexes (`EXPLAIN QUERY PLAN`), so the cost is delete volume across three b-trees on a cold 19 GB file. **Not proven:** which exact statement ran for 20 minutes (needs a trace or `perf`); that the Docker mounts caused the 10-24 onset (mount events older than 11-01 are pruned).
   - Earlier record of the same class: `BACKLOG.md` 2026-10-09 (~40 % of a core in the SQLite worker on a 923 MB DB, "needs a profiling lane", open) and the burst-catch-up item (open); 2026-11-09 review C-HIGH loop and pool = 1 notes.
2. The artifact (tables, fields, row counts, write path, read path, the causal chain, charts).
3. The plan record and its `PLAN.md` entry.

## Decisions by Michel (2026-12-01)

- **D0:** container-runtime mounts are ignored by default; opt-in in Settings (default off).
- **D2:** remove the old fs rows. Recommended route: T5 retires the 19 GB file by **rename into `~/.quarantine/`** (not an in-place DELETE or truncate: hours on one connection, and the file would not shrink). Final deletion of the quarantined file stays Michel's approval (rule 10.3). T5 itself needs his explicit OK before it runs (rule 10.2).
- **D1 (open):** a better storage model for filesystem data. Recommended design, shown to Michel with example rows in the conversation: interned `fs_volumes` (key: filesystem, fs_type, size_bytes) and `fs_mounts` (mount → volume, present), one `fs_volume_samples` row per volume (`WITHOUT ROWID`, PK volume_id + captured_at_ms), stored when used bytes moved ≥ 1 GiB or 15 minutes passed. Simulated on the real `/` history (7 days, 3,615 rows): 1 GiB + 15 min keeps 1,315 rows (36 %); 256 MiB + 15 min keeps 1,661; at today's slow cadence the heartbeat dominates, so the dedupe (3,208 mounts → 4 volumes here) is the real win, not the threshold. One design question for Michel: aliasing is safe by (filesystem, fs_type, size_bytes) for block and network filesystems; tmpfs, ramfs, overlay should stay per-mount, because two tmpfs of equal size are different volumes. **T4 does not start until he picks.**

## Next steps, in order

1. **Done after this handoff was first written: the artifact's "better storage" section** (`#storage`, version 2 of the artifact): before/after example tables from real data, the size comparison (today ≈ 659 B per row, an upper bound; proposed ≈ 30–40 B per row, an estimate not a measurement), and the options table A–D with C recommended. Update later by `edits` on the same file path, or from another session pass the URL and read it first.
1b. **T1 was launched** by this session after Michel said "proceed": one `rust-expert` subagent (Opus 5.5) working **uncommitted in the main checkout**, told not to commit, tag or push, and not to touch the live database or the daemon. When it reports, the coordinator reads the diff, re-runs `bun run check` itself, and runs the close-out chain for 0.16.0 (commit, `checkpoint/0.16.0` tag, push). If the session died before that: `git status` will show the lane's uncommitted work; review it, do not discard it.
2. **T1 — container mounts off by default** (0.16.0). Lane brief in the plan. Precedent to copy: `thermal_settings.rs` and ADRs 0026/0027/0028 (a nested settings struct, a Settings tab switch). Both runtimes: Rust `agent/crates/tinytop-collectors/src/{common,linux}.rs` (filesystems come from `sysinfo::Disks`) and the Bun `df` collector `src/collector.ts` (`parseDfBlocks`, `mergeFilesystems`). Observed prefix on this host: `/mnt/wsl/docker-desktop-bind-mounts/`; other runtime roots are conventional, mark them "not observed". Tests: predicate on path strings; collector with an injected 3,000-alias disk list → 5; settings round trip; dashboard assertion; snapshot payload size. Gate: `bun run check`.
3. T2 (maintenance off the sampler + `MissedTickBehavior::Delay`), T3 (read pool + staleness surface), T4 (v7 storage, after D1), T5 (deploy and repair, after Michel's explicit OK). Each ends with the close-out chain (rule 6.1). Run lanes **one at a time**: disk is at the 3 % floor (a second cargo target does not fit) and T1–T4 share `lib.rs`, `writer.rs` and the settings struct.
4. Do **not** fix only the stall: at the designed 60 s cadence the same 3,208 rows per capture would be ≈ 4.6 M rows (≈ 3 GB) a day, so the multiplier (T1, then T4) goes first.

## Gotchas

- Before any build: measure load as a number (`cat /proc/loadavg`, 28 cores; green below 25 on this box, rule 9.7). It read 9–45 today. Reuse `agent/target` (5.8 GB); never put a target in `/dev/shm`.
- The 2026-10-09 deploy order is in `docs/plans/2026-10-09-memory-ranked-processes-plan.md` (separate `CARGO_TARGET_DIR`, keep the old binary, stop and confirm, SQLite `.backup`, install, start, verify). Michel's "rebuild and restart freely" of 2026-10-09 covered that deploy only.
- `sqlite3` against the live file is read-only and safe, but `count(*)` on `fs_samples` takes ~40 s and a `dbstat` scan would read all 19 GB; never write `min(rowid)||..||max(rowid)` (defeats the O(log n) shortcut and scans the table). Do not run `pkill -f` with a pattern that appears in your own command line.
- `./tinytop logs` follows the journal and never returns; use `journalctl --user -u 'tinytop*' -n 40 --no-pager` and mask URLs and long tokens before printing (rule 9.5). The journal only holds today.
- The Bun legacy collector keeps its own `df`-based filesystem list: the container-mount filter must exist in both runtimes (CLAUDE.md invariant).
- A peer session (`fabulous-c2`) relayed, at about 01:15, a "from Michel" order to write this handoff and start nothing new. It was unverified; Michel then said "proceed" in this conversation. The full order lives on the bridge as `pub:foxy-roundtable 1796079507119-0`.
- Rate limit: Claude Code reports it continues automatically at Dec 4, 04:00 (Michel's `/rate-limit-options`).

## For `hexe-orc` (orchestrator pickup)

**Start line (Michel or a session he names runs it; the session that wrote this handoff does not):**

```
hexe-orc -C /home/michel/projects/tinytop -n tinytop-stall docs/handoffs/2026-12-01-history-store-stall.md
```

The orchestrator runs the plan in `docs/plans/2026-12-01-history-store-stall-plan.md` from where this tape leaves it. Rules it must keep, all from the plan and the owner's words:

1. **State at the time of writing.** T1 was launched as an in-process subagent in the main checkout and may be finished, mid-way, or dead by the time the orchestrator starts. First run `git status --short`, `git log --oneline -5` and `git diff --stat`. Uncommitted changes under `agent/`, `src/`, `tests/` or `docs/adr/0038-*` are T1's work: review and finish them, never discard them and never start a second T1 beside them.
2. **One lane at a time.** The disk is at the 3 % floor (35 GB free, `agent/target` 5.8 GB) and T1–T4 share `lib.rs`, `writer.rs` and the settings struct. No second cargo target directory; none in `/dev/shm`. Read `cat /proc/loadavg` as a number before each build (green below 25 on 28 cores).
3. **Gates that stop the orchestrator and wait for Michel:** (a) **T4 does not start until he answers the storage question** (design C, and whether tmpfs, ramfs and overlay stay one volume per mount); (b) **T5 does not run without his explicit OK**, because it retires the live 19 GB database (rename into `~/.quarantine/`, no deletion; final deletion is a separate approval); (c) any restart of the production daemon (pid 529) before T5.
4. **Never** open, query, copy or run a build against `~/.local/share/tinytop/history.sqlite`, and never start, stop or restart `tinytop.service`, during T1–T4. Tests use temp databases.
5. **Verification is the orchestrator's own run**, not a lane's word: `bun run check` with the decisive lines quoted, then the close-out chain (rule 6.1: `CHANGELOG.md`, `PROGRESS.md`, docs, `VERSION`, one commit, `checkpoint/<VERSION>` tag, push). Versions: T1 0.16.0, T2 0.16.1, T3 0.16.2, T4 0.17.0. No `v*` release tag.
6. Lane brief for T1 is in the plan's task table plus the conversation record: both runtimes (Rust collector and the Bun `df` collector), default-off setting `filesystems.includeContainerMounts`, a named prefix constant (only `/mnt/wsl/docker-desktop-bind-mounts/` observed), a dashboard switch, ADR 0038, tests including a 3,000-alias injected disk list. Ari lanes follow the same `ESCALATE:` convention.
7. Report to Michel in plain words at each task close-out (rule 12): what changed, the evidence, and the one next action.
