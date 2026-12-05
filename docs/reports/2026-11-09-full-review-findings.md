# Full code review — 2026-11-09

**Status: evidence base, not a plan.** This report is the consolidated output of a 9-agent workflow review of `main` at `29d1e5db9034dd2d532990af643b34423bd158f7` (0.15.2). Every finding below was inspected at that commit via `read_file`. Short read-only probes (`cargo check` on collectors/store, `bun -e`, `tsc --noEmit` read-only, `git ls-files`) were run; no daemon was launched, no `cargo test`/`bun test` suite was run, no power-loss test was performed. Gaps are listed explicitly at the end.

**Counts:** 2 Critical, ~20 High, ~25 Medium, Low/Info remainder. Zero Critical in store/Bun/dashboard. All prior 2026-10-22 findings B1–B11 remain open; none fixed, none regressed. B3/B4/B5 were re-verified fresh with line evidence; B7/B8/B9 are carry-forward uninspected.

**Scope map:**
- **A** — `tinytop-types` + `tinytop-collectors` (linux/common/macos/windows/gpu/thermal/process_rank) + `src/parsers.ts`/`src/collector.ts`
- **B** — `tinytop-store` (migrations v1–v6, ladder, promote/prune/archive/disk/retention/transfer)
- **C** — `tinytop-agent` (main/writer/otel, serve/CLI, ADRs 0005/0006/0009/0030/0031) + `src/server.ts`/`history-store.ts`/`settings.ts`
- **D** — Bun runtime (`src/*`, `legacy/bun-collector.ts`, `src/wizard`, `src/runtime.d.ts`)
- **E** — Dashboard (`agent/assets/dashboard/app.js`, `index.html`, `ladder-rules.js`, `styles.css`, vendor, `tests/dashboard-*`)
- **F** — Operator surface (`tinytop`, `tinytop.ps1`, `tinytop.cmd`, `build-binaries.yml`), versions/pins/locks, docs (`README`/`ARCHITECTURE`/`GUIDE`/`INSTALL`), prior-report cross-check

**Severity:** Critical = data loss or wrong-file history, same as 2026-10-22 “fix these first”. High = wrong behavior or availability break on the default path. Medium = degraded behavior, parity drift, or footgun needing a specific operator setup. Low/Info = polish, docs, or test-strength notes. Hardening that needs a remote adversary step is called out where it appears rather than filed as Critical.

---

## 1. Critical

### F-C1 / B1 — Rust and shell can open different databases

- `tinytop:175-182` — `history_db_path` respects `TINYTOP_HISTORY_DB` then `XDG_DATA_HOME` else `~/.local/share`.
- `agent/crates/tinytop-agent/src/main.rs:1176` — Rust default ignores `XDG_DATA_HOME`, hardcodes `HOME/.local/share`.

**Impact:** With `XDG_DATA_HOME=/data`, `./tinytop db backup` backs up `/data/...` while the daemon writes `~/.local/share/...`. Backup/reset/stats/doctor can succeed against an empty file. Fix: Rust must honor `XDG_DATA_HOME` on non-Windows, mirroring Bun (`src/history-store.ts:25`, `src/ops.ts:38`).

### F-C2 / B2 — The user service drops the database path

- `tinytop:739` — rust unit omits `--sqlite`/`TINYTOP_HISTORY_DB`.
- `tinytop:708-768`, `tinytop:719`, `tinytop:761` — Bun units also bake only `--host`/`--port`.

**Impact:** A systemd `--user` service loses the installer shell env; daemon falls back to home path while `./tinytop db` follows `TINYTOP_HISTORY_DB`. Fix: render `Environment=TINYTOP_HISTORY_DB` (and `HOST`/`PORT`) with quoted values, or pass `--sqlite`.

---

## 2. High — Collectors (A)

### A-HIGH1 — Spacey mount kills the whole sample

- `agent/crates/tinytop-collectors/src/linux.rs:1137-1156` vs `linux.rs:931-951`
- `src/parsers.ts:217-229`

Synthesized df text embeds `path_to_string(mount)` verbatim and parses via `DfColumns::from_right` (mount = last token, percent = second-last). A mount `'C:\\Program Files'` makes `parse_percent_text` fail with `'?'` → `collect()` errors. Bun `parseDfBlocks` joins `mountParts` and survives. WSL Windows-drive mounts trigger it. This is prior B7, still open.

### A-HIGH2 — macOS/Windows carry both pre-0.15.1 CPU defects

- `agent/crates/tinytop-collectors/src/common.rs:149-168`

`refresh_cpu_list(with_cpu_usage)` runs before `refresh_processes(with_cpu)`, and first collection sleeps 120ms < `MINIMUM_CPU_UPDATE_INTERVAL` 200ms. Linux fixed both (`linux.rs:1056-1074`, `linux.rs:1034-1040`); `common.rs` was not updated. On macOS usage becomes since-boot average; on Windows replaced list opens a new PDH query and follow-up sample is not spaced. Prior B8, still open.

### A-HIGH3 — `statvfs` without timeout can hang `collect()`

- `agent/crates/tinytop-collectors/src/linux.rs:1172-1194`
- `src/collector.ts:199`, `src/collector.ts:242`

No budget for `statvfs_inodes_text` or `sysinfo::Disks` refresh. A hung NFS/9p mount blocks `collect()` forever. Bun has `RUN_TEXT_TIMEOUT_MS=10s` kill guard. No warning unlike the swap read (30ms budget + hourly warning, `linux.rs:151`).

---

## 3. High — Agent server (C)

### C-HIGH bind — No loopback enforcement

- `agent/crates/tinytop-agent/src/main.rs:1057`, `main.rs:1076-1082`
- `agent/crates/tinytop-agent/src/writer.rs:338-339`
- `src/server.ts:317`, `src/server.ts:337-341`

`--host`/`HOST` accepted verbatim, bound via `SocketAddr` parse. Operator can bind `0.0.0.0`, exposing unauthenticated `PUT /api/settings` and `POST /api/settings/import`. Bun same. `ARCHITECTURE.md:3,27,146,362` and `README.md:21` claim loopback-only by convention. Medium-adjacent variant: `SocketAddr` parse of `"{host}:{port}"` accepts only IPv4 literals — hostname `localhost` and IPv6 `::1` fail to bind, while Bun `Bun.serve hostname` accepts names (parity break, `writer.rs:338`, `server.ts:337`).

### C-HIGH shutdown — SIGTERM kills without drain

- `agent/crates/tinytop-agent/src/writer.rs:352-381`, `writer.rs:1479-1483`

No `Router` fallback, no `DefaultBodyLimit`, graceful shutdown listens only to `ctrl_c`. SIGTERM (systemd default) kills without axum drain, store close, or OTel flush. Background `JoinHandles` (`writer.rs:331-335`) never aborted/awaited. `serve_contract` uses `kill()`, so the suite never exercises shutdown.

### C-HIGH body — Unknown routes/methods not JSON; no explicit payload limit

- `agent/crates/tinytop-agent/src/writer.rs:352-381`
- `agent/crates/tinytop-agent/src/writer.rs:497-515`, `writer.rs:472-495`
- `src/server.ts:221`, `src/server.ts:225`, `src/server.ts:300-306`, `legacy/bun-collector.ts:100`, `legacy/bun-collector.ts:171`

Unknown routes/methods get axum default empty 404/405, not JSON `{error}`. Bun returns JSON 404/405. No explicit payload limit on `Json<JsonValue>` PUT/POST. Bun side confirmed uncapped at `src/server.ts:209` (`await request.json()`). Axum 0.8.9 default extractor behavior was not established from code alone (see Gaps).

### C-HIGH embed — `include_bytes!` with no staleness guard

- `agent/crates/tinytop-agent/src/writer.rs:691-707`
- `agent/crates/tinytop-agent/src/writer.rs:1401-1407`
- `src/server.ts:10`, `src/server.ts:309`
- `tests/dashboard-assets.test.ts`, `agent/crates/tinytop-agent/tests/serve_contract.rs:54-99`

Embedding is compile-time with no `build.rs`, no content hash, `/version` dashboard label static `'embedded'`. Bun serves same tree from disk so Bun reflects edits instantly while deployed Rust binary serves old bytes until rebuilt. Tests assert single-tree existence and substring `contains`, never hashes/cross-checks.

### C-HIGH Bun settings — Merge-onto-defaults silently resets

- `src/settings.ts:91-128`, `src/server.ts:193`, `src/server.ts:209`
- `agent/crates/tinytop-agent/src/writer.rs` tests `2827-2858`

`normalizeDashboardSettings` merges onto defaults, coerce with `Boolean()` (`src/settings.ts:105`), fallbacks for wrong types; partial/typed-wrong PUT succeeds and silently resets missing keys. Rust rejects (missing `topProcessCount` → 400). Bun settings in-memory only, lost on restart vs Rust persisted. Bun shape stale (no `retentionLadder`/otel fields).

### C-HIGH loop — Burst ticks + concurrent collect/backfill thundering herd

- `agent/crates/tinytop-agent/src/writer.rs:988-999`, `writer.rs:761-778`, `writer.rs:744-755`

Collection `interval` without `MissedTickBehavior::Delay` (cold loop sets `Delay` at `1069`, collection does not) uses tokio `Burst` default → slow store/maintenance causes immediate catch-up ticks. Tick loop, `/snapshot/collect` (`525-528`) and history backfill (`744-755`, empty+unbounded only) all call `collect_and_store` concurrently. Serialization is only collector `Mutex` around `collect()` (`762-765`); `insert_snapshot` + `maintain_history` run concurrently on SQLx pool. Backfill on concurrent empty reads = duplicate collects.

---

## 4. High — Bun runtime (D)

### D-H1 — Writer-retry blocks health for ~31s

- `src/server.ts:164-187`

`fetchWriterWithRetry` 10×3s +100ms sleep (~31s) per `/health|/snapshot|/history` when writer is down. Health should fail fast. Operator sees hung dashboard health during writer outage.

### D-H2 — Single-table store, no retention/rollups, missing history routes

- `src/history-store.ts:63`, `src/server.ts:278`, `src/server.ts:193`
- `agent/crates/tinytop-agent/src/writer.rs:364-371`

Bun has one table, no retention/rollups, no `/api/history/points|markers|coverage|filesystems|gpus|processes`, no `/api/otel/metrics`, no settings export/import. Dashboard points fetch throws on 404; disk grows unbounded (`MAX` limit throttles read, never deletes). Settings in-memory lost on restart.

### D-H3 — Silent-zero parsers mask outages

- `src/parsers.ts:86-120`, `src/parsers.ts:122-134`, `src/parsers.ts:186-208`, `src/parsers.ts:210-230`
- `agent/crates/tinytop-collectors/src/linux.rs:632-638`, `linux.rs:665-671`, `linux.rs:747-794`

`parseMeminfo` returns zeros on empty input, `parseLoadavg` → zeros, `parsePressure` → zeros, `parseDfBlocks` no length check invents `mount:""` rows. Rust `Err`s on the same inputs. Missing/corrupt `meminfo`/`loadavg`/PSI/df yields 0% snapshots indistinguishable from idle.

### D-H4 — Static without existence check → 200 then ENOENT stream

- `src/server.ts:304-311`

`new Response(Bun.file(filePath))` with no existence check. Probe `/missing/app.js` returns 200 then throws ENOENT on body read. Stale/missing asset breaks page with transport error, not JSON 404 like Rust `ServeError`.

### D-H5 — Processes hardcoded to 10, ignores `topProcessCount`

- `src/collector.ts:348`, `src/collector.ts:294-312`
- `src/settings.ts:34-36`
- `agent/crates/tinytop-types/src/lib.rs:216-242`

`parseProcesses` slices 10 lines, filters only pid finite, `NaN` leaks. Ignores settings `topProcessCount` 12/50 (validated but never consumed). `comm` 15-char vs Rust `cmd+name`; `parentPid`/`startedAt`/`gpuPercent` missing beyond stated swap/rank exception.

### D-H6 — `strict:true` never typechecked; `runtime.d.ts` wrong

- `package.json:17`, `src/runtime.d.ts:15-44`, `tsconfig.json:6-9`

`check:bun` runs `bun test` + `--check` only, no `tsc`. `runtime.d.ts` `kill():void` no-arg vs collector `kill(9)`, missing `process.platform/arch/execPath`, `CpuInfo=unknown`. Critic executed `tsc --noEmit -p tsconfig.json` read-only — fails today as claimed (`legacy/bun-collector.ts:59-62`, `src/collector.ts:269`, `src/server.ts:80-83`).

### D-H7 — `stderr` pipe never drained → deadlock

- `src/collector.ts:242-286`

`runText` drains stdout concurrently but `stderr` pipe never read; `Bun.spawn` type exposes only stdout. `stderr`-heavy `df`/`ps` deadlocks 10s per tick until `kill(9)`. No test for large-stderr.

### D-H8 — `/proc/stat` fallback feeds fatal throw

- `src/parsers.ts:141-142`, `src/collector.ts:233`

`readText` fallback `""` for `/proc/stat` feeds `parseProcStat` throw → `/snapshot`, `/collect` 500. Inconsistent with graceful others; untested (`parseProcStat("")` throws `Error`).

---

## 5. High — Dashboard (E) and scripts/CI (F)

### E-HIGH — ADR 0034 save guard bypassed

- `agent/assets/dashboard/app.js:3716-3737`, `agent/assets/dashboard/app.js:3880-3930`
- `agent/assets/dashboard/app.js:3170-3241`, `agent/assets/dashboard/app.js:2930-2934`
- `agent/assets/dashboard/ladder-rules.js:454-463`, `ladder-rules.js:561-563`

`applyAdvancedSettingsDocument` reads textarea `.value` with no `isConnected` check and `importSettingsFile` POSTs file JSON directly; neither is in `daemonSettingsControlManifest` nor gated by `brokenSettingsControls`. A detached textarea still answers `.value` and `advancedDocumentApplyAllowed` only checks string equality, so a detached Advanced editor saves stale data the ADR 0034 guard claims to prevent. The manifest↔collect drift is a red test (`tests/dashboard-settings-integrity.test.ts:39-45`), but the bypass paths are outside the manifest.

### F-H1 — Install compares no checksum

- `tinytop:415-437`, `tinytop.ps1:165-177`, `tinytop.ps1:311-329`
- `.github/workflows/build-binaries.yml:103-115`

`rust install-binary` `curl`/`Invoke-WebRequest` then `mv`/`Installs` without any checksum or signature verify against the `.sha256` CI produces. Compromised CDN or MITM yields arbitrary code as daemon binary. Fix: fetch `.sha256` sidecar and verify before `chmod+mv`/install.

### F-H2 — Unquoted systemd heredocs (default install path)

- `tinytop:728-746`, `tinytop:708-768`

`WorkingDirectory=$ROOT_DIR`, `ExecStart=$agent_exec` etc. are unquoted expansions inside an unquoted `EOF` heredoc. A repo path or `$HOST` containing space/newline splits the systemd directive; `$HOST` is operator-controlled env at install time. Prior report classifies as hardening (needs adversary-controlled value) — here rated High because it is the default install path, not an edge case. Fix: quote paths systemd-style and escape `$HOST`/`$PORT`, or quote heredoc delimiter and post-quote.

### F-H3 — `db backup` racy under WAL

- `tinytop:908-929`

Plain `cp` of `history.sqlite` + `-wal` + `-shm` while daemon holds WAL open. No `sqlite3 .backup`, no checkpoint, no `fsync`. Under active writes the copy can be torn (main past checkpoint, wal truncated mid-copy) or internally inconsistent. Fix: use `sqlite3 .backup` if available, or stop daemon first; at minimum `cp` wal first and `fsync` destination dir.

---

## 6. Medium — Collectors (A)

### A-MED1 — Fail-whole-sample vs degrade

- `agent/crates/tinytop-collectors/src/linux.rs:616-794`, `linux.rs:426-483`
- `src/parsers.ts:86`, `src/parsers.ts:122`, `src/parsers.ts:186`, `src/parsers.ts:210`

Rust `parse_meminfo` (`MemTotal==0` → `Err`), `parse_loadavg` short line → `Err`, `parse_proc_stat` bad field → `Err`, `parse_pressure` bad number → `Err`, all via `?`. Bun coerces to 0/NaN→0 and never throws. One bad `/proc` file drops the Rust sample while Bun emits a degraded snapshot. Resilience drift.

### A-MED2 — GPU `fdinfo` walk unbudgeted; sysfs busy unclamped

- `agent/crates/tinytop-collectors/src/gpu/linux.rs:94-242`, `gpu/linux.rs:323-391`, `gpu/linux.rs:359-365` vs `gpu/linux.rs:427-433`

`fdinfo` walk every tick even for sysfs-busy adapters (needed for per-pid `gpu_percent`), no cost budget/warning unlike swap. Sysfs busy passed unclamped while fdinfo utilisation clamps. `BusySource` sticks to `Fdinfo` until redetect. No leak (failures skipped, `previous_clients` replaced each tick), but cost is unmeasured.

---

## 7. Medium — Store (B)

Prior B3/B4/B5 were freshly re-verified; B “High: none” was wrong (see Critic adjudications).

### B-M1 — Cross-process contention on deferred transactions

- `agent/crates/tinytop-store/src/lib.rs` — `insert_snapshot` `pool.begin`, prunes, promote upserts use deferred; only settings/disk/archive-delete/v6 use `BEGIN IMMEDIATE`.

Two concurrent processes (daemon + `collect --sqlite`, ADR 0037 scenario) can `SQLITE_BUSY` after 5s `busy_timeout` → Sqlx error, tick/maintenance step fails with no retry/backoff. No corruption (rollback), but sustained overlap = sustained failures. Earlier migrations (`v1→v2` etc. `pool.begin`, `migration.rs:1418ff` vs `1231ff`) share this: concurrent migrators get bare Sqlx busy error instead of typed Migration refusal, no version re-read.

### B-M2 — Single-row blast radius on reads

- `agent/crates/tinytop-store/src/lib.rs:2575-2582` — `history_process_snapshots` `?`
- `agent/crates/tinytop-store/src/lib.rs:4434-4441` — `row_to_marker` `?`

One corrupt process rank (negative/huge) fails entire assemble; one unknown `marker_type` fails entire `read_history_markers`. Newer-writer marker forward-compat breaks older daemon reads. Fail-closed by design, availability cost. Operator repair possible; local single-user mitigates.

### B-M3 — `insert_snapshot` 5+ transactions, crash leaves stale L2

- `agent/crates/tinytop-store/src/lib.rs:1543-2110`
- `agent/crates/tinytop-store/src/maintenance.rs:382-392`

Crash/kill between metric commit and L2 rebuild leaves stale L2 bucket until next write to that minute (or promote folds stale). Sub-second window, self-heals. Promote/upsert/watermark are separate; crash between upsert and watermark causes duplicate fold next tick? Watermark lags → re-fold same bucket idempotently (upsert overwrites) — safe.

### B-M4 — `L3 keep_days=0` asymmetry

- `agent/crates/tinytop-store/src/retention_ladder.rs:219`
- `agent/crates/tinytop-store/src/maintenance.rs:314`

Validate allows 0 but maintenance prunes L3 with cutoff `now-0=now` (deletes all complete L3), unlike L4 where `0=forever` (filter `keep>0`). Operator setting L3 0 expecting “forever” silently loses L3 history. L4 message documents `0=forever`; L3 has no such note — footgun, not a crash bug.

### B-M5 — Silent CPU-only degradation (by design)

- `agent/crates/tinytop-store/src/lib.rs:4302ff` — `read_unranked_capture_as_cpu_list`

Pre-0.14 daemon + v6 file reads as CPU list with no swap/memory. By design (ADR 0037), but dashboard showing CPU-only with no banner could be read as “no memory incident”. Consequences document this; no code fix needed. Residual oversize hole for 0.13 union at N≤25 also documented (ADR 0037) — accepted, not a finding.

### B3 confirmed fresh — Promotion stale-fold-then-delete race stands

- `agent/crates/tinytop-store/src/lib.rs:1559` — `insert_snapshot` takes `writer_gate` (held to end of fn).
- `agent/crates/tinytop-store/src/maintenance.rs:67-348` — `maintain()` never references `writer_gate`.
- `agent/crates/tinytop-store/src/maintenance.rs:382-392` — promote reads finer, upserts fold, advances watermark as 3 separate statements with no transaction.
- `agent/crates/tinytop-store/src/lib.rs:1246-1247` — pool `max_connections(1)`.
- `agent/crates/tinytop-agent/src/writer.rs:484`, `writer.rs:502`, `writer.rs:775` — all call `maintain_history`; `writer.rs:988-999` single sequential timer loop.

Pool=1 serializes single statements only; connection released between awaits, so a second caller (settings save/import or manual collect while promotion in flight) interleaves. Prior analysis stands: stale coarser aggregate remains, watermark captured at tick start is deletion authority. Needs slow collect near promotion boundary overlapping second maintenance pass.

### B4 confirmed fresh — Raw row commits before rollup

- `agent/crates/tinytop-store/src/lib.rs:1973` — `transaction.commit()` before rollup.
- `agent/crates/tinytop-store/src/lib.rs:2040-2091` — `rebuild_rollup_bucket` after commit (read-then-INSERT/DELETE).
- `agent/crates/tinytop-store/src/ladder.rs:169` — `raw_is_partial` true only when stored count > raw count.

Crash between leaves raw durable and minute short. If failed write was last sample of that minute, later promotion folds short/missing minute and raw retention can delete only complete copy.

### B5 confirmed fresh — `WouldDelete` undercounts FS/process deletes

- `agent/crates/tinytop-store/src/settings_transfer.rs:53-61` — `WouldDelete` has 7 fields (no process_samples/fs rows).
- `agent/crates/tinytop-store/src/settings_transfer.rs:255-311` — counts L1,L2,L3,L4,process_fast,gpu,sensor only.
- `agent/crates/tinytop-store/src/lib.rs:3511-3583` — `prune_detail_history` deletes `fs_samples`, `fs_mount_events`, gone-mount rows, `process_samples` with `l2_keep` cutoff, none counted in dry-run.

Import/save then runs maintenance (`writer.rs:484/502/775`), so shorter one-minute keep (≥7 days) deletes rows dry-run never showed.

---

## 8. Medium — Agent server (C)

### C-MED parity — Bun missing routes and window keys

- `src/server.ts:42-58`, `src/server.ts:66-76`, `src/server.ts:300-302`
- `agent/crates/tinytop-agent/src/writer.rs:1378`, `writer.rs:122-127`
- `agent/crates/tinytop-agent/src/main.rs:1140-1145`, `src/server.ts:7`

(a) Missing `/favicon.svg` (Rust serves it, Bun 404). (b) `historyQueryFromUrl` reads only `snake_case` `window_seconds`/`since_ms`/`until_ms`; `camelCase` silently dropped while Rust `HistoryParams` accepts both (serde alias `writer.rs:122`). (c) No `/api/history/points|markers|coverage|filesystems|gpus|processes`, `/api/otel/metrics`, `/api/settings/export|import` → JSON 404. Windows default port differs: Rust 4275 vs Bun 4274.

### C-MED query — Three parsers, three validation behaviors

- `agent/crates/tinytop-agent/src/writer.rs:118-187`, `writer.rs:1116-1190`, `writer.rs:1192-1253`
- `src/server.ts:60-64`

`history_query` silently clamps `limit`/`max(1)` (`1129-1134`); `points` rejects `limit<1` and `since>until` with JSON 400 (`1138-1178`); `gpus` rejects (`1227-1240`); `filesystems`/`processes` silently clamp `0→1` (`1180-1190`, test `3293-3316`). Malformed `history`/`markers` params (e.g. `limit=abc`) hit axum `QueryRejection` → plain-text 400, not named JSON error. Bun `parseOptionalNumber` silently ignores `NaN` — third behavior.

### C-MED poll — `pollIntervalMs` needs restart

- `agent/crates/tinytop-agent/src/writer.rs:42-48`, `writer.rs:988-999`, `writer.rs:780-797`
- `agent/crates/tinytop-agent/src/main.rs:1063-1066`

`--poll-ms`/`HISTORY_POLL_MS` fixed at startup (floor 250ms), never re-read from `settings.pollIntervalMs`. `CollectorConfig` carries only `topProcessCount`/detail/thermal. Changing poll requires restart, despite `ARCHITECTURE.md:95` “every pollIntervalMs”. OTel interval is dynamic; collection is not.

### C-MED atomic — PUT/import non-atomic, maintenance swallows errors

- `agent/crates/tinytop-agent/src/writer.rs:497-515`, `writer.rs:472-495`
- `agent/crates/tinytop-agent/src/writer.rs:961-986`, `writer.rs:799-819`, `writer.rs:774`, `writer.rs:805`

PUT/import is write → `maintain_history` → `record_event` → `configure`. If `record_event` fails after persist+maintenance, handler returns 500 though settings committed; client retry duplicates marker. `maintain_history` swallows errors as `Ok` (logs only) — failed pruning reported as success. `configure` failure logs and returns, PUT still 200 (ADR 0031 intent: next tick retries, but no retry scheduled). Tick maintain uses stale settings read at `774` while `configure` re-reads at `805` → retention prune can use old horizon during race window.

### C-MED otel — Unconditional build, blocking shutdown, header preflight, cardinality

- `agent/crates/tinytop-agent/Cargo.toml:9-19`
- `agent/crates/tinytop-agent/src/writer.rs:821-959`
- `agent/crates/tinytop-agent/src/otel.rs:457-491`, `otel.rs:319-324`, `otel.rs:559-581`, `otel.rs:493-508`

OTel unconditional, no feature gate (`opentelemetry*` always built with `reqwest-rustls`). “Disabled by default” is runtime-only (`otel.enabled=false`). Failures non-fatal, collection continues (tests `3086-3189`), but `shutdown_best_effort` blocks up to 10s×2 synchronously on every settings change/disable (`853-859`). Preflight rejects if `OTEL_EXPORTER_OTLP[_METRICS]_HEADERS` set → export permanently fails with rate-limited 60s warning only. Cardinality bounded except filesystem per-mount×type (`559-581`) — unbounded with many mounts; resource attrs silently drop operator `service.name`/`service.version`/`host.name` overrides (`493-508`).

### C-LOW — Epoch-0, stale `now`, `panic!`, masked negatives, duplicate first sample

- `agent/crates/tinytop-agent/src/writer.rs:1117`, `writer.rs:1153` — `now_ms().unwrap_or_default()` yields epoch-0 window (1970) → empty history rather than 500.
- `writer.rs:923`, `writer.rs:876-883` — OTel loop reuses stale `now` on second clock read.
- `agent/crates/tinytop-agent/src/otel.rs:134-139` — `descriptor()` `panic!` on unknown name (hardcoded lookups only, but registry-edit footgun).
- `writer.rs:783-789` — `collector_config_from` `unwrap_or` fallbacks silently mask negative `topProcessCount` → 1.
- Startup `collect_and_store` (`317`) then `interval` first tick fires immediately (`988-998`) → duplicate initial sample.

### C-LOW — Blocking fs read, charset drift

- `agent/crates/tinytop-agent/src/writer.rs:678-686` — Directory asset mode uses blocking `std::fs::read` in async handler (traversal safe: `static_relative_path` allowlist `1375-1385` limits to 6 files).
- Content-type SVG gains charset in Rust vs Bun none (`writer.rs:1392` vs `server.ts:29`). `/embed` ignores query (`662-669`) in both.

### C-INFO — ADR 0030 frontend-only

- `agent/assets/dashboard/ladder-rules.js` live window is frontend-only; daemon has no live-window rule — `history_query` includes latest in-flight sample by default (`writer.rs:1116-1136`). ADR 0031 collector race correctly closed via `collector_config` lock + re-read inside (`799-819`) with race test `3038-3068`; remaining retention-maintenance race above.

### C-TEST — Integration contract weaker than unit

- `agent/crates/tinytop-agent/src/writer.rs:3342-3368`
- `agent/crates/tinytop-agent/tests/serve_contract.rs:36-46`, `serve_contract.rs:524-566`
- `agent/crates/tinytop-agent/tests/help_contract.rs:10-19`

`serve_contract` asserts contract by substring `contains` on raw HTTP text (no status codes, no JSON schema, no 404/405/limit/Otel e2e); uses `sqlite::memory:` + poll 100000, nulls stdio, `kill()`s child. `help_contract` existence-only (8 substring checks, no exact text/unknown-command/`serve --help`). Strength is in `writer.rs` unit tests (3647 lines: query rejections, auto-tier, OTel wiring, race, CSP) and `cli_config`/`cli_db` structured-JSON refusal tests.

### C-MAINT — Three giant files

- `writer.rs` 3647 lines, `main.rs` 1891, `otel.rs` 1594 — router, handlers, loops, parsers, helpers and ~40% inline tests in one file each. Bun `Bun.file` serving (`server.ts:309`) vs Rust `bytes_response` (`writer.rs:733-742`) duplicate cache-control/CSP logic that can drift (only CSP/charset drift observed).

---

## 9. Medium — Bun runtime (D)

### D-M1 — Corrupt JSON 500s history

- `src/history-store.ts:49-54`, `src/history-store.ts:213-242`

`rowToHistorySample` `JSON.parse` unchecked cast as `SystemSnapshot`. Probe corrupt JSON throws uncaught, bubbles to 500, kills history until row deleted. `ops.ts` stats count `NULL` rows readers exclude (`src/ops.ts:80-93` string-match table check is brittle vs `sqlite_master`).

### D-M2 — Favicon 404, plain-text 404, no CORS

- `src/server.ts:42-58`, `src/server.ts:198-222`, `src/server.ts:33-35`

`favicon.svg` probed 404 while Rust serves it (`writer.rs:375`). Static 404 plain text breaks `{error}` shape that `PUT /api/settings` keeps. No CORS headers either runtime (loopback-only ok, document).

### D-M3 — `Boolean("false")==true`, partial PUT resets

- `src/settings.ts:105`, `src/settings.ts:91-128`, `src/settings.ts:139`

`redactionDefault` `Boolean(incoming)` turns string `"false"` into true (probe confirms). `normalize` restarts from defaults each PUT, silent fallback for wrong types (probe `pollIntervalMs "5000"` → 1500). PUT partial resets unspecified to defaults. Inconsistent with `booleanValue`.

### D-M4 — Mount-space assumption opposite Rust

- `src/parsers.ts:210-230` vs `agent/crates/tinytop-collectors/src/linux.rs:931-951`

Bun `parseInodeDf` assumes single-token filesystem/type, mount is remainder; Rust `DfColumns::from_right` opposite (filesystem may contain spaces, mount single token). Short lines invent `mount:""` rows; inode join by mount string fragile (`decode_proc_mount_escape` Rust-only).

### D-M5 — `NaN` leaks to JSON `null`

- `src/collector.ts:294-312`

`parseProcesses` only filters pid finite; `Number` `NaN` leaks to cpu/memory/rss → JSON `null` breaks number contract. Dashboard must defend.

### D-M6 — Window semantics diverge

- `src/server.ts:60-76` vs `legacy/bun-collector.ts:43-55` vs `agent/crates/tinytop-agent/src/writer.rs:1116-1135`

`historyQueryFromUrl` `window_seconds` 0 falsy → `sinceMs` undefined (unbounded); legacy defaults 300s, Rust defaults 300s. Bun `/api/history` limit validated only in store clamp (`src/history-store.ts:44-47` clamps 1..10000, probe 0/neg/NaN/huge all return 1 row).

### D-M7 — Cached rejected version permanently breaks `/health`

- `src/version.ts:32-37`

`productVersion` caches promise globally; rejected VERSION read stays rejected forever, `versionMetadata` await throws uncaught in `/health` `/version` handlers. No fallback to compiled version. `package.json` 0.2.0 drift untested (see F-M2).

### D-M8 — Shells out vs no-shell

- `src/collector.ts:339`, `src/collector.ts:346-348`
- `agent/crates/tinytop-collectors/src/linux.rs:545-562`, `linux.rs:1137-1215`

Bun shells `uname -r`, `df -PB1 -T`, `df -Pi -T`, `ps` each tick; Rust uses `sysinfo`+`statvfs`, no shell (ADR 0012). Missing binaries → empty filesystems/processes. `usedPercent` denominator differs (df `Use%` vs size incl. reserved blocks).

### D-M9 — Wizard fragile, untested failure paths

- `src/wizard/index.ts:135-153`, `src/wizard/index.ts:155-165`, `src/wizard/index.ts:265-271`, `src/wizard/index.ts:292-328`

`buildSetupSummary` `splice(7,0)` hardcodes position, fragile. `defaultRunCommand` inherit IO no timeout. `node_modules` exists check skips stale install. `startServices` honoured only in systemd mode, summary still prints yes for foreground/split; no confirmation for `bun install`/install-binary/systemd writes. No invalid-args/interactive/failure-stop tests.

### D-M10 — Cores 0, f64 precision, timestamp shape

- `src/collector.ts:356`, `src/collector.ts:91`

`cpuCount` `os.cpus().length` no `max(1)`; Rust uses `len().max(1)` (`common.rs:112`, `linux.rs:531`). f64 byte precision >2^53 loses bytes; timestamp millis-Z vs Rust `Rfc3339` precision.

### D-LOW/INFO — Naming, waste, brittle ops

- `src/collector.ts:357` — `sources.osRelease` assigned `kernelRelease.trim()`, duplicate of `kernelRelease`; `osReleaseText` used only for distro, naming aliases kernel as osRelease.
- `src/collector.ts:315-321` — double `/proc/stat` read: first read discarded on no-previous path (3 reads, waste, 120ms window vs Rust 200ms `MINIMUM_CPU_UPDATE_INTERVAL`).
- `src/collector.ts:106-121` — `parseInodeDf` assumption noted above.
- `src/ops.ts:80-93` — `readHistoryDbStats` matches `no such table` string to detect empty DB, brittle; stats `count(*)` includes `NULL` `snapshot_json` rows readers exclude.
- `src/ops.ts:116-133` — `vacuumHistoryDb` no `busy_timeout`/backup, returns `{ok:false}` on lock; opens rw DB while writer live risks locked error.
- `src/runtime.d.ts` dead svg content-type; `HOST`/`PORT` env unvalidated (can bind `0.0.0.0`).
- `legacy/bun-collector.ts:75-94`, `legacy/bun-collector.ts:179-180`, `legacy/bun-collector.ts:191` — `collectPromise` singleton dedupes concurrent `collectAndStore`; `Number` env `HOST`/`PORT`/`POLL` unvalidated; `setInterval` async without backpressure beyond dedupe.

### D-TEST — Happy-paths only

- `tests/parsers.test.ts:12-155` — happy paths only; no empty/malformed meminfo/loadavg/pressure/df, no missing cpu throw, no short-line df, no garbage loadavg.
- `tests/snapshot.test.ts:48-94` — happy contract only; no inode-miss nulls, empty df, missing PSI, malformed procstat, osRelease alias, parseProcesses.
- `tests/server.test.ts:89-292` — no PUT invalid 400, POST 405, collect/readHistory throw 500, static traversal, favicon, CORS, HEAD, writer proxy shape, version failure tests.
- `tests/history-store.test.ts:22-51` — single persist+order test; no upsert-conflict, since/until, limit clamp, null-JSON (covered separately), corrupt JSON, root fallback, cores 0.
- `tests/wizard.test.ts:13-276` — sequencing only; no invalid-args, interactive prompts, runCommand failure stop, skip/split surfaces, `--` handling, splice correctness.
- `tests/ops.test.ts:50-116` — happy/missing/empty-table only; no corrupt DB, vacuum missing/lock, runOpsCli codes, format n/a, busy_timeout.
- `tests/collector-runtext.test.ts:9-58` — covers success/false/timeout/rate; no ENOENT (probe passes), empty cmd, large stderr deadlock, large stdout, reap proof.
- `tests/version-consistency.test.ts:16-43` — pins crates/wrappers/CHANGELOG but not `package.json` 0.2.0 drift.

---

## 10. Dashboard (E) — remaining Medium/Low/Info

### E-MED — Silent history errors

- `agent/assets/dashboard/app.js:4205`, `app.js:4291-4293` vs `app.js:4220`, `app.js:4188`

`fetchHistoryPage` returns `[]` on non-OK and `fetchHistoryWindow` swallows all throws in empty catch with no status message, while `fetchHistoryPoints` throws. A 500 on raw windows renders empty chart indistinguishable from “no data”; only coverage failure is visible.

### E-MED — Lost focus return

- `agent/assets/dashboard/app.js:4612-4614`, `app.js:4621-4628` vs `app.js:2697-2710`, `app.js:1058-1096`

`operatorDetailDialog` and `settingsDialog` save/restore focus but `processDetailDialog` close handlers do not — closing Process details drops focus to body instead of Open button.

### E-MED-TEST — Grep-only vs executed tests

- `tests/dashboard-operator-alert.test.ts`, `tests/dashboard-overview.test.ts`, `tests/dashboard-process-filesystem.test.ts`, `tests/dashboard-dialog-structure.test.ts` — pure `readFileSync`+`toContain` structural grep, never execute JS; wrong threshold math/render order passes as long as identifier string exists.
- `tests/dashboard-ladder.test.ts`, `tests/dashboard-process-views.test.ts`, `tests/dashboard-gpu.test.ts`, `tests/dashboard-thermal.test.ts`, `tests/dashboard-timeline.test.ts`, `tests/dashboard-settings*.test.ts`, `tests/dashboard-settings-integrity.test.ts:139-156` — genuinely import+execute `ladder-rules.js` (normalize/validate assertions; integrity test `new Function` executes `validateDaemonSettings` validator). `tests/dashboard-assets.test.ts:80-100` executes shipped fn via `new Function`.

### E-LOW — Duplication/drift surface

- `agent/assets/dashboard/app.js:68` vs `agent/assets/dashboard/ladder-rules.js:2` — `MAX_HISTORY_PAGE_SIZE` 10_000 duplicated.
- `app.js:859` vs `ladder-rules.js:21` — `formatBytes` (`B/KiB`) vs `formatCoverageBytes` (`B/KB`), parallel formatters with different units.
- `app.js:60-66` — `DEFAULT_TOP_PROCESS_COUNT` mirrors daemon constants with only comment lock.
- `ladder-rules.js:260-262` vs `ladder-rules.js:271-280` — swap/gpu use `-1` sentinels but pid/cpu/mem sorts return `NaN` comparator → nondeterministic order for malformed rows.
- `ladder-rules.js:189` vs `ladder-rules.js:278` — memory sort `{key:'rank',direction:'desc'}` ignores direction in branch — harmless but misleading.
- `app.js:3768-3826` — save TOCTOU: collect → validate → await preview+confirmation → PUT reusing pre-await object; edits during await excluded.
- `app.js:4210-4216` — `fetchHistoryPoints` `Math.floor(NaN)` → `NaN` → `limit='NaN'` (unreachable today, `HISTORY_WINDOWS` pageSize always finite `ladder-rules.js:54-65`).
- `app.js:1223`, `app.js:1246`, `app.js:1229` — `snapshotFromHistoryPoint` clones `lastSnapshot` or `emptySnapshot` with `cores=1` then `load.one = loadPercent/100*cores` — no prior live snapshot scales history to 1 core.
- `agent/assets/dashboard/index.html:988-989` — script loaded without SRI integrity hash (same-origin so low risk).

### E-LOW — Dead-export ambiguity

- `formatGpuMemory`/`formatGpuTemperature` (0 direct refs in `app.js`), `processListsFrom` (0 direct), `swapBytesSortValue` (0 direct) look unused but live via `describeGpuAdapter`/`sortProcessRows` internal calls — dead-code pruning would break them silently; only tests import directly.

### E-INFO — Accessibility/keyboard, resilience, vendor

- Settings tablist arrow/Home/End (`app.js:4374-4382`), subtab-scoped arrows (`4403-4415`), history-chart + timeline-rail slider keys + `aria-valuemin/max/now/text` (`1950-1962`, `4646-4660`, `4694-4708`), skip link (`index.html:11`), `prefers-reduced-motion` (`styles.css:1946,3021`), breakpoints 1120/760px + `min-width:320px` (`176,2852,2879`). Inconsistent disabled pattern: history windows use `disabled` (tab-order removal `3993`) vs process memory view `aria-disabled`+click-guard (`2468-2469`, `4586-4588`).
- All `apiPath` prefixed via `dashboardBasePath` so reverse-proxy sub-paths work (`app.js:153-164`); `fetchToken` epoch ignores stale history responses (`4251,4264,4280`); echarts lazily created once with resize handler (`1528-1537`, `4710-4713`); `fetchSnapshot` dropped while loading/paused; resize redraws without debounce.
- `favicon.svg` static inline SVG (no script); `vendor/echarts.min.js` 1.1MB + LICENSE/NOTICE present (single-source asserted `tests/dashboard-assets.test.ts:24-37`).

### E-VERIFIED — XSS and rank fallback clean

- All snapshot/process/marker data rendered via `textContent`/`replaceChildren` (`app.js:2514` `command.textContent=process.command`, `2427-2440` thermal labels, `4116-4156` history/markers); only two `innerHTML` uses are static SVG literals in `setPaused` (`4315,4324`); no `href`/`src` from snapshot data; export blob `link.href=downloadUrl` is `URL.createObjectURL` blob (`3862-3865`); `title` attr `command.title=process.command` (`2513`) is not an HTML sink. No CSP meta in `index.html:1-9` — Info only.
- History/live separation correct: `liveSampleEntersHistory` gates `pushHistory` to live window only (`2763`); `liveSampleDrivesTiles` keeps live tiles while historical window charted (`2765-2772`); `renderSelectedSample` skips non-raw sources so rollup points never drive tiles (`1981-1984`); `fetchHistoryWindow` uses raw paginated `/api/history` only when `source==='raw'` else single `/api/history/points` `source=auto` (`4262-4276`); `ladder-rules.js:970-981` guards match.
- Rank fallback correct: `processListsFrom` returns `{cpu:rows,memory:null}` for unranked legacy rows (`ladder-rules.js:230`), mixed-capture unranked rows in neither list (`232-234`), `processViewFor` falls back to cpu with `NO_MEMORY_LIST_NOTICE` (`243-253`); `app.js` syncs notice + `aria-describedby` (`2473-2474`); `formatSwapBytes` dashes absent swap, keeps measured 0 (`284-286`); `processCounterText` counts shown list only (`2483`).
- Save guard is real where it applies: `validateDaemonSettings` runs `brokenSettingsControls` BEFORE any range check and returns early (`2930-2934`); `brokenSettingsControls` trusts only `isConnected===true`, not non-null (`454-463`); integrity errors name every unreadable control + “Nothing was saved” (`470-483`).

---

## 11. Scripts/CI/docs (F) — Medium/Low/Info

### F-M1 — Unpinned toolchain, no `--locked`

- `.github/workflows/build-binaries.yml:89-97`

`rustup update stable` with no `rust-toolchain` pin and `cargo build` without `--locked`/`--frozen`. Same commit rebuilt later can float compiler and lockfile resolution can drift even though lockfile is committed. Fix: pin toolchain via `rust-toolchain.toml` or actions-rs pin, add `--locked`.

### F-M2 — `package.json` version stale, untested

- `package.json:3` — version `0.2.0` vs `VERSION:1` `0.15.2`
- `tests/version-consistency.test.ts:15-43` — checks crates+fallbacks+CHANGELOG but NOT `package.json` version
- `tinytop:8`, `tinytop.ps1:4` — fallbacks correctly read 0.15.2 here

Test would not catch `package.json` drifting. Fix: extend version test to `package.json` or set `"version"` to workspace truth.

### F-M3 — README stale version and logs overclaim

- `README.md:9` — claims Version `0.7.1` vs `0.15.2` (8 minor versions behind). `CLAUDE.md:93` correctly says 0.15.2, so README alone lies.
- `README.md:319` — `./tinytop logs` vs `tinytop:1004-1011` which only tails `journalctl` and prints hint in foreground mode — operator following README in foreground gets no logs.

### F-M4 — Bun dep floating vs Cargo discipline

- `bun.lock:8` — `echarts ^6.1.0` (caret) while every Cargo dep is `=x.y.z`.
- `agent/assets/dashboard/vendor/` — vendored copy pinned but Bun dev server serves from `node_modules`.

Fresh `bun install` can lift 6.1.0→6.2.0/6.x with breaking chart behavior. Fix: pin echarts exact in `package.json` (6.1.0).

### F-M5 — `start:split` trap, no readiness probe

- `tinytop:686-696`

Collector pid captured, trap kills on `EXIT INT TERM`, but no `wait`/reap and no health check. If `bun run dev` exits early trap fires and kills collector (correct) but if collector dies first wrapper still blocks on foreground dev with no health check. Minor operator trap. Fix: note in help or add timeout guard (optional).

### F-M6 — `.gitignore` missing `*.pid`/`.env`

- `.gitignore:1-11` — covers `node_modules`/`agent-target`/`dist`/sqlite-wal/-shm but not `*.pid` or `tinytop-agent` binary, no `.env` guard.

`agent/target/release/tinytop-agent` untracked binary could be confused for source; `dist/` covered so fine. No `.env` guard for OTEL headers operators might drop in repo root — risk of committing secrets file. Fix: add `.env` and `*.pid`.

### F-LOW/INFO — Shallow tests and hygiene

- `tests/tinytop-powershell.test.ts:1-91` — string-match only, never runs `pwsh`, so runtime faults (`New-Service` quoting `tinytop.ps1:320`, `Start-Process` redirect `:223`) unexercised. Same for `tests/github-actions-build-binaries.test.ts:1-55` (does not validate matrix/runners/checksums semantics).
- `tests/top-process-count.test.ts:40-71` — cross-runtime drift guard reads 5 copies; still valuable.
- `tinytop:193-195` — `collector_url` uses `HISTORY_WRITER_HOST/PORT` retained names; docs `INSTALL.md:214-215` correctly flag retained names, but operator confusion remains. Info only.
- `tinytop:545-556` — `port_status` returns `"unknown (ss missing)"` rather than probing `/proc/net/tcp`; on minimal WSL images `ss` absent gives unhelpful doctor. Info.
- `tinytop:237-245` — `json_field` uses bash regex for JSON string fields; fine for controlled `/api/version` payload but brittle to escaped quotes. Portable fallback to `jq` would add dependency against zero-dep promise — no fix needed.
- Vendor: `agent/assets/dashboard/vendor/` ships `echarts.LICENSE` + `NOTICE` + `echarts.LICENSE-d3`; `bun.lock` carries `sha512` for echarts/tslib/zrender. No version string inside vendor dir vs `bun.lock` 6.1.0 — future manual vendor bump could drift. Add `VENDOR.txt` with version + upstream commit.

---

## 12. Low/Info — Collectors (A) and Store (B) remainder

### A-LOW/INFO — Shared, precision, parity notes

- `guest`/`guest_nice` double-count shared both sides (`linux.rs:690-720`, `parsers.ts:136-177`). Both sum guest/guest_nice into total (double-counts per `/proc/stat` docs: guest already in user, guest_nice in nice); shared behavior, same drift. Fix must change both parsers and add fixture with non-zero guest. Prior B6, still open.
- KiB truncation of rss/swap in text round-trip (`linux.rs:1239-1259`). rss/swap integer-divided to KiB and cpu/mem formatted to 1dp before `parse_processes` (`968-1013`) re-multiplies, so snapshot `rss_bytes` loses up to 1023 bytes (sub-1KiB RSS reports 0). Ranking unaffected (uses pre-text values).
- Unclamped sysfs GPU busy + thermal values (`gpu/linux.rs:359-365`, `thermal.rs:99-110`). Sensor value unclamped (bogus millidegree → arbitrary float); `ThermalScan` counters (`19-21`) consumed by no caller (Linux uses `.sensors` only). macOS/Windows silently emit `sensors=[]` (`common.rs:145`).
- `cpu.times`/`load` required-vs-omitted parity (`src/collector.ts:67-91` vs `common.rs:110-135`). Bun `cpu.times` and `load.{runnable,totalThreads,lastPid}` require; Rust macOS/Windows emits `times=None` and those loads `None` (omitted keys); Linux Rust always emits `Some`. Consumers expecting keys need defaults.
- `proc_version` semantics differ (`linux.rs:823-865`, `parsers.ts:232-270`). Rust `kernel_version` vs Bun `/proc/version`, yet both flags matching `microsoft`/`wsl`. Both degrade to Unknown/low when unavailable. WSL detection logic identical; param named `os_release` receives `kernel_release` on both sides (Rust `sources.kernel_release` at `linux.rs:437`, Bun `kernelRelease` at `collector.ts:160-165`) — confusing but consistent.
- `detectLinuxRuntime` fallback `Unknown` low; mirrors Rust except Rust `Unknown` unreachable due to kernel fallback `linux`.
- `parseMeminfo` regex (`parsers.ts:90`) requires exact `kB$` and alpha key; drops non-conforming lines silently vs Rust whitespace parse + u64 `Err`.
- Double `/proc/stat` read (`collector.ts:315-321`) — first read discarded on no-previous path (3 reads, waste, 120ms window vs Rust 200ms `MINIMUM_CPU_UPDATE_INTERVAL`).

### A-VERIFIED — Ranks, CPU fix, swap reader, gates, tests

- Ranks correct (`process_rank.rs:51-116`): saturating_add footprint (`22-26`), NaN pinned bottom + -0.0 folded (`110-116`), deterministic cpu→mem→pid tie-breaks (`93-105`), candidates’ incoming ranks discarded (`67-69`), zero count floored to 1 (`55`), rank saturates at `u32::MAX` (`118-122`), CPU-list-first ordering (`86-90`). Linux ranking uses full-precision before text formatting (`1204-1239`).
- 0.15.1 fix verified for Linux (`linux.rs:324-407` + `1042-1085`): `refresh_system` never calls `refresh_cpu_list`; `PROCESS_REFRESH_MIN_INTERVAL` guard reuses stale sysinfo table on back-to-back ticks (stamped `376-380` with real `Instant`, not injectable clock); first collection double-refreshes 200ms apart (`496-521`). `process_cpu.rs` busy-child tests assert real values (10–150% one core, machine-sum ceiling) — genuinely catch 0.0% and multi-hundred-percent failures; bounds wide enough to miss moderate scaling errors.
- Only two production expects, both on slow-cache invariant (`linux.rs:399`, `common.rs:86`, populated just above; error returns early via `?`). All other fallible ops use `?`/`ok()`/`unwrap_or`. No production `unwrap()`/`panic!` via grep; remaining expects are `cfg(test)`.
- Swap reader sound (`linux.rs:1307-1360`): open-fail/EOF/malformed → unknown (never error), `Interrupted` retried, whole-line judging avoids straddle misparse, shared buffer correctly sliced to filled (stale-byte leak test `linux_collector.rs:785-796`). Missing `VmSwap` (kernel threads) → None, swap never invented (`860-876`).
- Feature gates correct (`lib.rs:1-18,59-100`, `Cargo.toml:9-13`): linux/macos/windows + `NativeCollector` + `CollectorError::Procfs` all and-gated on feature+`target_os`, at most one `NativeCollector` per target; `common` only for macos/windows; `thermal` always compiled with `allow(dead_code)` off-linux (`12-16`); procfs/rustix optional behind `linux-collector` (`11,21-25`); gpu dispatch by `target_os` only, macos/windows stubs return None. Cross-OS cfg not compiled in this review (no macOS/Windows target available).
- Test quality high (`linux_collector.rs`, `process_rank.rs` tests): fixture assertions check exact values/JSON keys (not just no-panic), swap/ranks round-trip unknown-vs-zero (`581-597`), malformed lines dropped never shifted (`548-591`), `VmSwap` overflow/malformed matrix (`623-650`), buffer-straddle suite (`728-796`), live shape invariants + independent second-method swap check (`824-909`). Gaps: no tests for `common.rs` (zero unit tests), no macOS/Windows collector tests, no statvfs-failure or spacey-mount test, `decode_proc_mount_escape` only happy-path.
- `cargo check -p tinytop-collectors --all-targets` — Finished clean (6.90s), confirming default linux cfg compiles including tests.

### B-LOW — Store remainder

- `read_tier_buckets` `COALESCE` min→avg (`lib.rs:2151-2164`) + root min/max→avg (`4387-4392`): v1-era buckets with NULL mins display min=avg, propagating tightened mins upward on fold. Bounded to old rows; arguably dishonest vs “no data”. Intentional compat; flag for docs.
- Swap fallback correctly omitted (intentional): unknown swap stays NULL end-to-end (backfill verifies NULL, `optional_u64`). No zero invention. Confirmed intentional per review.
- Otel endpoint validator (`otel_settings.rs:134-164`): accepts non-numeric port, accepts trailing junk after IPv6 bracket (`http://[::1]x/`). Reqwest fails later. Minor validation gap.
- Process rank type split: `StoredProcessSnapshot` cpu_rank u32-checked (`lib.rs:4263-4269`) vs `HistoryProcessSample` i64 unchecked (`4281-4284`). Negative rank errors in `/api/history` but passes in `/api/history/processes`. Corrupt-only.
- `read_history_processes` open-ended (`since=None`) forces Minute tier (`lib.rs:3041-3048`) even when fast data exists — conservative single-tier choice; surprising if caller omits `since` expecting fast.
- Legacy mirrors silently clamped (`retention_ladder.rs:300-314` `max(3)`/`max(7)`) instead of refused — import of ancient doc with `retentionHours=1` silently becomes 3d. Lenient by design.
- v2→v3 `fetch_all` loads all JSON rows + holds tx while JSON-parsing (`migration.rs:1582ff`). Fine at measured scale (~2.4k rows/2.6s) but OOM/lock risk on pathological file. No batching.
- `started_at` ms conversion via `CAST(strftime('%s')...)*1000` truncates fractional seconds; spool whole-second collector unaffected (`migration.rs:1846ff`). Write path rounds via RFC3339→nanos (`lib.rs:4450ff`) — read-back skew <1s for fractional inputs only.
- Cold verify (`archive.rs:695ff`) loads whole gz to `String` + full `Vec` — bounded by month (~720 hourly rows), fine. `would_delete`/count queries and gap-marker LIMIT (`lib.rs:3763ff`) only scan first limit ASC — misses later gaps/incomplete coverage at scale; diagnostics only.
- `resolve_history_point_source` (`lib.rs:4000ff`, default poll 1500) unused in prod (agent uses `_with_poll`); dead-ish public API kept for tests. `Tier::finer`/`coarser` (`ladder.rs:28-44`) prod-unused (test-only). No other dead code found.
- Archive copy uses deferred `BEGIN` (`archive.rs:1163`) vs delete `BEGIN IMMEDIATE` (`1272`) — correct per ADR (copy holds main snapshot, write lock only on archive), but concurrent cold-export holding archive connection can busy copy INSERT. Error is clean Archive step ‘insert’, no corruption.
- `connect_for_inspection` (`lib.rs:1274ff`) skips pragmas: opens read-write with defaults (journal delete, FK off). No mutation performed; WAL side files possible on open. Info only.

### B-VERIFIED — Migrations, fold, archive, disk, SQL

- `migration.rs:1171-1220` — v5→v6 uses `BEGIN IMMEDIATE` on pool connection, re-reads `user_version` under lock, `AlreadyMigrated` path writes nothing.
- `migration.rs:1231-1349` — v6 holding-lock: shape check via `pragma_table_info` binds, oversize refusal before writes, `ADD COLUMN`×3+backfill per table, row-count+`cpu_rank`=rank/NULL swap+NULL memrank verification, marker+`user_version=6`, single commit.
- `migration.rs:1362-1382` — oversize guard `COUNT`/`MAX` per capture >50 refuses with table/count/largest, before any ALTER.
- `migration.rs:1466-1557` — v1→v2 single deferred transaction, sqlite>=3.35 pre-check, command intern+backfill NULL-count assert (rollback on >0), `DROP COLUMN`, marker+version.
- `migration.rs:1565-1804` — v2→v3 single transaction, `fetch_all` JSON rows, per-row identity intern, assembleable count == decoded count guard, rebuild+rename+indexes, fs_mount backfill.
- `migration.rs:1806-1954` — v3→v4 single transaction, `strftime` started_at→ms rebuild, row-count equality guards per table, unparsable counted not refused.
- `migration.rs:1418-1450` — v4→v5 purely additive 2 CREATEs, no row-count/pre-image guards (correctly skipped).
- `migration.rs:2027-2145` — v0 populated: canonicalize, refuse existing pre-image, free-space fail-closed (1.2× bytes), `VACUUM INTO` pre-image, loss-bounded rebuild with cutoff binding.
- `lib.rs:1243-1267` — connect `max_connections(1)`, `apply_pragmas` WAL/NORMAL/busy 5000/FK ON, `ensure_schema`, runtime-kind canonicalize, prime caches.
- `lib.rs:3952-3967` — pragmas: WAL, synchronous NORMAL (main), busy 5000, FK ON; archive overrides to FULL.
- `lib.rs:1491-1541` — `put_settings`/`put_settings_document` `BEGIN IMMEDIATE` + rollback helper, disk-pressure revalidation inside write tx (`write_settings_on` `1036-1042`).
- `lib.rs:1543-2110` — `insert_snapshot` writer-gate serialized, 5 separate transactions (metric, fast, minute, L2 rebuild/fold, refold, readback); process failures tolerated with rate-limited warning (`2006-2032`).
- `lib.rs:760-867` — custom FIFO `WriterGate` with waker update + front-cancel handoff; pool=1 so in-process serialization complete.
- `lib.rs:4302-4312` — `read_unranked_capture_as_cpu_list`: any-ranked→as-stored, none-ranked→cpu_rank=rank; applied at `4328` and `3116` (both read_history SELECTs + `read_history_processes`).
- `lib.rs:4211-4345` — `optional_rank` u32-checked, `from_i64`/`to_i64` checked conversions, `IntegerOverflow` distinct from `Validation`; `swap_bytes` `Optional<u64>`, NULL means unknown (no zero fallback).
- `ladder.rs:77-148` — fold weighted avg (count-weighted), min-of-mins, max-of-maxes, sample_count sum, root weighted by root-only count; None on empty/≤0.
- `ladder.rs:173-189` — `bucket_start_for` `div_euclid` (negative-safe), `is_complete` saturating, grace 3000|2×poll.
- `maintenance.rs:350-398` — promote watermark-driven, max 50/tick, `is_complete` + source-watermark gate, empty gap skips via `search_from=target_end`, per-bucket upsert+watermark.
- `maintenance.rs:284-341` — prune cutoffs from tick-start watermarks (promote authority next tick), L4 archive vs direct-prune branch, orphan prune only after detail/fast deletions.
- `maintenance.rs:400-492` — `refold_ancestors` late-write path, whole-range vs merge-retained logic, replay-once guard in `lib.rs:2059-2077`.
- `archive.rs:1158-1266` — copy: deferred BEGIN, oldest-batch SELECT, `INSERT OR REPLACE BETWEEN min/max`, COMMIT, then key-set EXISTS verify (`1234-1259`) vs row_count.
- `archive.rs:1268-1317` — delete `BEGIN IMMEDIATE` + full-row `ARCHIVE_ROW_MATCH` (`78-97`, 18 cols, IS for nullable root) + watermark inside same tx only when `deleted==row_count`.
- `archive.rs:1088-1156` — ATTACH bind `?1`, `archive.synchronous=FULL` verified==2, `detach_after` on all paths + `close_on_drop` on attach failure.
- `archive.rs:530-680` — cold export `.tmp`→sha256→`verify_cold_file` (header/width/count/first-last)→rename→dir fsync→sidecar sync→manifest→watermark; crash-convergent.
- `archive.rs:695-751` — `verify_cold_file` decodes gzip, RFC4180 parse, header==DDL order, width, count, first/last bucket — real verification.
- `disk.rs:99-198` — `apply_disk_measurement`: undeterminable→`DiskCheck` error before BEGIN (writes nothing), else `BEGIN IMMEDIATE` state+lastCheck+marker atomic.
- `disk.rs:61-80`, `disk.rs:210-222` — `free_bytes_at` canonicalize both sides, longest-prefix mount, `NotFound` fail-closed for migration guard.
- `retention_ladder.rs:212-292` — ladder validation incl. L3≥L2, L4≥(L3|L2) with 0=forever, cold⇒queryable, absolute directory, minFree≥256MiB, pressure blocks `grows_from`.
- `settings_transfer.rs:83-179` — `plan_import` dry-run + `apply_import` re-plans + authoritative decode inside write tx; `would_delete` server-computed per tier (see B5 for undercount).
- `lib.rs:2147-2176`, `lib.rs:3450-3508`, `lib.rs:3714-3737` — dynamic SQL only from `Tier::table()` enum constants via `AssertSqlSafe`; all user values bound (`?`); `pragma_table_info(?)` bound; ATTACH `?1` bound.
- `lib.rs:800`, `1631`, `2537`, `2541`, `2662-2663`, `2890`, `2908` — production expects all guarded (`ticket.is_some`, non-empty rows, settings Some); no unwrap on untrusted data in src.
- Tests: `TempDatabase` sqlite:// file + `SqlitePool`/sqlx + `:memory:` variant — real bundled SQLite everywhere, zero mocks (grep `mock=0`); 2 ignored tests need fixture/timing env (`migration_v3:633ff`, `migration_v6:1282ff`).
- `cargo check -p tinytop-store` — passed 13.4s, no errors/warnings for store crate (observed).

---

## 13. Prior-report cross-check (2026-10-22, `29d1e5d` unchanged)

No code changed since 2026-10-22 report; all findings remain open; none fixed, none regressed. B3/B4/B5 freshly re-verified with line evidence (see §7); B7/B8/B9 carried uninspected; B1/B2/B6/B10/B11 reconfirmed by grep.

| Prior | Status |
|---|---|
| B1 — DB mismatch (`main.rs:1176` vs `tinytop:175`) | Open — F-C1 |
| B2 — unit drops sqlite (`tinytop:739`) | Open — F-C2 |
| B3 — promote stale-fold-then-delete | Open — fresh §7 |
| B4 — raw commits before rollup | Open — fresh §7 |
| B5 — dry-run undercounts | Open — fresh §7 |
| B6 — guest double-count (`parsers.ts:161` + `linux.rs:719-720`) | Open — §12 |
| B7 — mount-space whole-sample fail | Open — A-HIGH1 (this review calls it High, prior “smaller bug”) |
| B8 — macOS/Windows rebuild CPU list (`common.rs:150`) | Open — A-HIGH2 |
| B9 — newline splits process record (`linux.rs:1242-1254` vs `969`/`993-1010`) | Carry-forward uninspected this review |
| B10 — Bun favicon 404 (`server.ts:42-53`) | Open — D-M2, C-MED parity |
| B11 — bad PORT silent fallback (`main.rs:1059-1061`) | Open — §12 notes; PowerShell `[int]` cast throws instead (safer, inconsistent) |

**Severity disagreement noted:** Scope F rates local history-loss/operator-path B1/B2 as Critical and heredoc as High, while 2026-10-22 rates “nothing is a realistic remote attack” (loopback-only, no login) and hardening as “not open at mvp”. Facts agree; severity differs on whether to rate by remote-exploitability or by default-path history loss. This report scopes severity explicitly and keeps F’s Critical for B1/B2 (wrong-file history) and High for heredoc (default install path).

**Hardening (prior “not open at mvp”):** `--host` beyond loopback (`writer.rs:338`, `main.rs:1057`), unquoted heredoc (`tinytop:718-739`), history dir umask-readable with full command lines (`main.rs:1213`), Bun `PUT` no body cap (`src/server.ts:209` vs axum 2 MiB). Now: body-limit default unresolved (see Gaps); umask/0600 and systemd hardening (`NoNewPrivileges`/`ProtectSystem` etc.) were uncovered in scoped review and listed as gaps (see §14).

**Checked and not filed as defects (carried):** dashboard `textContent` (only static `innerHTML`), static allowlist, prod SQL `format!` interpolates static tier names. Confirmed clean in this review (§10, §12).

---

## 14. Critic adjudications (contradictions resolved)

Method: read prior index + all 8 handoffs, then targeted `read_file`/`grep`/`tsc` probes only; no new severity findings without inspected `file:line`.

1. **Store serialization — C+prior correct, B false.** B claimed “pool=1 so in-process serialization complete” and “High: none” (`lib.rs:760-867`, `1243-1267`). Inspected: `max_connections(1)` (`lib.rs:1246`) serializes single statements only; `WriterGate` acquired only in `insert_snapshot` (`lib.rs:1559`); `maintain()` (`maintenance.rs:67-348`) never acquires gate; `maintain_history` (`writer.rs:961-986`) calls it directly; `promote` (`382-392`) is 3 awaited pool statements with connection released between awaits. B3 stands; B “High none” is wrong. B M3 “self-heals” understates B4 too.
2. **WouldDelete undercount — B5 stands, B omits it.** `would_delete` (`settings_transfer.rs:255-311`) counts L1/L2/L3/L4 + process_fast + gpu + sensor only; `WouldDelete` (`51-61`) has no minute-process or filesystem fields; `prune_detail_history` (`lib.rs:3511-3583`) deletes `fs_samples` + `fs_mount_events` + gone-mount cascades + `process_samples`. Dry-run undercounts minute/filesystem deletes; import/save then runs maintenance (`writer.rs:484/502/775`).
3. **Body limit — High wording under-evidenced.** Scope C High “no explicit payload limit … Unbounded PUT body” (`writer.rs:352-381`, `472-495`/`497-515` `Json`) vs prior “Rust keeps axum’s 2 MiB JSON limit” and C’s own unresolved “whether axum 0.8 `Json` imposes default 2MB pending probe”. Inspected: router (`writer.rs:352-381`) has no `.layer(DefaultBodyLimit)` and no `.fallback`; `ServeError` (`1496-1521`) has no `JsonRejection` mapping; axum pinned `=0.8.9` (`agent/Cargo.toml:17`). “No explicit layer” proven; “Unbounded” exceeds evidence without runtime probe (>2MiB PUT `/api/settings` → 413 vs accept). Bun side confirmed uncapped (`src/server.ts:209`).
4. **Loopback — C+prior correct, D-M2 overstates.** Rust host from env/`--host` verbatim (`main.rs:1057`/`1076-1077`) bound via `SocketAddr` parse (`writer.rs:338`) with no allowlist; Bun hostname from `HOST` verbatim (`server.ts:317`) bound via `Bun.serve hostname` (`337-341`); `ARCHITECTURE.md:3,27,146,362` + `README.md:21` say “by default”/“over loopback” without enforcement. No CORS needed only holds while operator keeps default. D L1 admits “can bind `0.0.0.0`” — D-M2 “loopback-only ok” overstates.
5. **D-H6 `tsc` — corroborated by execution.** Scope D High H6 “`tsc` would fail today” looked thin (no `tsc` output; `check:bun` runs `bun test`+`--check` only). Critic executed `tsc --noEmit -p tsconfig.json` read-only: FAILS today as claimed (`legacy/bun-collector.ts:59-62` `protocol.platform/arch/execPath` TS2339, `src/collector.ts:269` `kill(9)` TS2554 Expected 0 args, `src/server.ts:80-83` same TS2339, `src/runtime.d.ts` `process` declares only env/argv/cwd/exit). Not a new finding — corroboration.
6. **Other Critical/High spot-verified, not suppressed:** A spacey-mount (`linux.rs:1087-1156`/`921-951`) and `common.rs` CPU defects (`common.rs:149-168`); C shutdown `ctrl_c`-only (`writer.rs:1479-1483`), `include_bytes` staleness (`writer.rs:691-707`), Burst vs Delay (`writer.rs:988-999` vs `1069`); F checksum-less `curl` (`tinytop:415-437`); E save-bypass cite (`app.js:3716-3737`/`3880-3930` vs manifest `3170-3241`).

**Uncovered by scoped reviewers, closed by critic reads (no new severity):**

- `.git/hooks/` — only 14 `*.sample` files, no custom hook. Checked-nil.
- `dist/` — `dist/tinytop-agent-linux-x86_64` 7,844,096 bytes dated 2026-06-27 vs VERSION 0.15.2 (2026-10-09) — stale artifact; `git ls-files dist/` empty (untracked), `grep 'dist'` in `tinytop`/`tinytop.ps1`/`package.json` = 0 hits (unreferenced). Hygiene-only, not release.
- `LICENSE`/`NOTICE` — `LICENSE:1-3` Apache-2.0, `NOTICE:1-11` TinyTop + ECharts attribution, `package.json:5` Apache-2.0, `agent/Cargo.toml:13` Apache-2.0, crates `license.workspace=true`; vendor `echarts.LICENSE`/`echarts.NOTICE`/`echarts.LICENSE-d3` + `echarts.min.js` 1,121,883 bytes, script tag (`index.html:988`) no SRI. Consistent; vendored 1.1MB body never line-read (license+size only); integrity rests on `bun.lock` `sha512` + LICENSE.
- Systemd hardening — units (`tinytop:708-768`, `711-725`, `731-745`, `752-767`) have only Type/WorkingDirectory/ExecStart/Restart (+Env for dashboard), no `NoNewPrivileges`/`ProtectSystem`/`PrivateTmp`/`ProtectHome`/`RestrictAddressFamilies`/`MemoryDenyWriteExecute`. Real gap but blast-radius-only on loopback default; listed as uncovered, not new High without adversary step.
- DB file/dir permissions — `create_sqlite_parent` (`main.rs:1213-1221`, `create_dir_all`, no mode), no `set_permissions`/`PermissionsExt`/`0o700`/`0o600` anywhere in `main.rs`/`writer.rs`/`lib.rs` (sole `OpenOptions` at `main.rs:606-609` for settings-export temp also no mode); command lines stored as TEXT (`migration.rs:350-352`). Prior hardening row flags umask-readable DB with full command lines — no scoped reviewer re-verified. Local multi-user disclosure if home walkable + default umask 022.
- CVE audit — no reviewer ran `cargo audit`/`bun audit`/RUSTSEC. Pinning verified only (`agent/Cargo.toml:17-32` exact pins, `Cargo.lock` v4 committed, `bun.lock` `sha512`), not vulnerabilities (axum 0.8.9, sqlx 0.9.0, reqwest-rustls, flate2 1.1.10, sha2 0.11.0). No CVE asserted without audit output.

---

## 15. Gaps — not inspected or not executed

- Linux mount-space (B7), macOS/Windows CPU-list (B8), process-newline (B9) not re-inspected — same carry-forward from 2026-10-22. B7/B8 are filed as A-HIGH1/A-HIGH2 from mechanism-cited evidence plus prior re-read; this review did not re-open every helper for B7/B8/B9.
- No execution: `cargo check` on collectors/store passed (observed), `tsc --noEmit` (corroboration) and short `bun -e` probes ran, but `cargo test`, `bun test`, `pwsh`, workflow dispatch, daemon liveness, HTTP probes, power-loss tests were not run per brief. All test-quality claims are from reading test bodies.
- `INSTALL.md` skimmed only — downgrade to skim confirmed; full line audit not done. `ARCHITECTURE.md`/`GUIDE.md` command tables match `tinytop:275-325` and `tinytop.ps1` help; `README` stale version is the one material doc defect (F-M3).
- Axum 0.8.9 `Json` default limit unresolved from code alone (no `.layer(DefaultBodyLimit)` proven, default-extractor `2MiB` not established). Needs runtime probe (POST >2MiB JSON to `/api/settings`) or reading axum 0.8.9 `Json` extractor source.
- Graceful-shutdown WAL checkpoint under SIGTERM and collector Mutex contention/live demos remain unprobed — no live daemon probe (read-only constraint). Whether SIGTERM without drain leaves WAL needing recovery (`writer.rs:1479-1483` `ctrl_c`-only) and stdout of live daemon not observed.
- Power-loss ordering and B3 interleaving reproduction (needs slow collect near promotion boundary overlapping second maintenance pass) not executed; adjudicated from code structure (gate bypass + 3-statement promote).
- Dependency CVE status (sqlx/axum/reqwest/flate2 at `Cargo.toml:17-30`) not established: no audit run. Pinning verified; vulnerability claim neither made nor cleared.
- Cross-OS cfg compile (`macos-collector`/`windows-collector`, `target_os` gates) not verified — no macOS/Windows toolchain. `Rfc3339` timestamp byte format vs Bun `toISOString` and `serde_json` NaN→null path noted from code, not runtime-observed.
- Tinytop-store SQL safety and pool limits — only writer call sites inspected; store crate bodies were in Scope B but agent daemon loop/HTTP/auth not inspected beyond one grep hit (Scope B note).
- Full `app.js` 4725 lines beyond fetch/render/charts/tabs/save/ladder windows, full `styles.css` beyond props/breakpoints, vendor `echarts.min.js` body not read (license+size only).
- Large submissions retained in durable storage — contents uninspected per handoff; compact evidence in this report carries the severity claims.

---

## 16. Review method and file inventory

**Workflow:** 6 parallel scoped reviewers + 1 completeness critic + 1 gap follow-up (B3/B4/B5) + 1 synthesis. 9 agents total, ~10 min wall, 319 tool calls. Each scoped reviewer was instructed to `read_file` every listed body before claiming; search/grep only to locate. Schema required `complete`/`evidence`/`unresolved` for every child.

**What was read (non-exhaustive, per scope notes):**

- A: `tinytop-types/lib.rs` full incl. tests, `collectors/lib.rs`, `linux.rs` full ~1915 lines incl. unit tests, `process_rank.rs` incl. tests, `common.rs`, `thermal.rs` incl. tests, `macos.rs`, `windows.rs`, `gpu/mod.rs`, `gpu/linux.rs`, `gpu/macos.rs`, `gpu/windows.rs`, `tests/linux_collector.rs`, `tests/process_cpu.rs`, `src/parsers.ts`, `src/collector.ts`, both Cargo.toml manifests.
- B: all `tinytop-store/src/*.rs` (`lib.rs`, `migration.rs`, `ladder.rs`, `retention_ladder.rs`, `maintenance.rs`, `archive.rs`, `disk.rs`, `otel_settings.rs`, `thermal_settings.rs`, `settings_transfer.rs`), ADRs 0013/0014/0018/0019/0020/0023-0026/0036/0037 full, `migration_v6` full, `migration_v1/v2/v3/v4`, `ladder_fold`, `archive`, `sqlite_history_store`, `history_assembly` heads+key assertions, remaining store tests grep-indexed.
- C: `main.rs`, `writer.rs` full 3647 lines, `otel.rs` full 1594, `serve_contract.rs`, `cli_config.rs`, `cli_db.rs`, `help_contract.rs`, `server.ts`, `history-store.ts`, `settings.ts`, `ARCHITECTURE.md`, ADRs 0005/0006/0009/0030/0031 full.
- D: `collector.ts`, `parsers.ts` full, `server.ts`, `history-store.ts`, `settings.ts`, `ops.ts`, `version.ts`, `wizard/index.ts` full, `legacy/bun-collector.ts` full, `runtime.d.ts`, `tsconfig.json`, `package.json`, `parsers`/`server`/`history-store`/`snapshot`/`wizard`/`ops`/`version-consistency`/`collector-runtext` tests.
- E: `app.js` fetch/render/charts/tabs/save windows, `ladder-rules.js` full 981 lines, `index.html` full 991 lines, `styles.css` custom props + structure/media, favicon/vendor noted, all `tests/dashboard-*.test.ts` headers + execution-model greps + full ladder/integrity/assets/process-views heads.
- F: `tinytop` full Bash ~28KB, `tinytop.ps1` full, `tinytop.cmd`, `build-binaries.yml` full, `tinytop-script`/`tinytop-powershell`/`github-actions-build-binaries`/`top-process-count` tests full, `CLAUDE.md`, `ARCHITECTURE.md`, `README.md`/`CHANGELOG.md`/`VERSION`/`PROGRESS.md`/`GUIDE.md`/`INSTALL.md` skim, `agent/Cargo.toml`/`.lock`, `bun.lock`, `.gitignore`, `tsconfig.json`, prior defect report B1-B11 reconfirmation.

**Integrity:** No files edited during review. `cargo check -p tinytop-collectors --all-targets` clean (6.90s); `cargo check -p tinytop-store` clean (13.4s). `tsc --noEmit` fails as D-H6 claims (corroboration by critic).

**Companions:** Prior evidence base [`2026-10-22-full-review-defects.md`](./2026-10-22-full-review-defects.md) (B1-B11). Reviews of 0.13.0/0.14.0 in `docs/reviews/2026-10-09-*`.












