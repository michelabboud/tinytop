# Full-review defects — 2026-10-22

**Status: evidence base, not a plan.** Written from the whole-product review of `main` at `29d1e5db9034dd2d532990af643b34423bd158f7` (0.15.2). Every claim below was re-read at that commit. Tests were not run: the working disk was at the 3% floor and swap was full.

Nothing in this list is a realistic remote attack on the current build. The product is loopback-only by default and has no login. The three items in "Fix these first" are the ones that can lie about, or lose, history. The rest are smaller confirmed bugs. Hardening notes are separate and are not open at mvp.

The documented Bun process list (ten CPU-ordered rows, no swap, no ranks) is the intended split and is not a defect. The Linux per-process CPU fix (the sysinfo CPU list is not rebuilt every tick) still holds.

## Fix these first

### B1 — the shell and the Rust daemon can open different databases

`./tinytop` and the Bun store use `$XDG_DATA_HOME/tinytop/history.sqlite` when `TINYTOP_HISTORY_DB` is unset.

- `tinytop:175` `history_db_path`
- `src/history-store.ts:25`
- `src/ops.ts:38`

The Rust daemon ignores `XDG_DATA_HOME`. With `TINYTOP_HISTORY_DB` unset it always uses `$HOME/.local/share/tinytop/history.sqlite` (`agent/crates/tinytop-agent/src/main.rs:1176`).

When `XDG_DATA_HOME` points somewhere else, `./tinytop db backup`, `db reset`, `db stats`, and `doctor` touch a different file from the one `tinytop-agent serve` writes. A backup can succeed against an empty file while the live history sits on the home path.

### B2 — the user service drops the database path

The Rust unit bakes `--host` and `--port` and never `--sqlite` or `Environment=TINYTOP_HISTORY_DB` (`tinytop:739`). A systemd user service does not keep the shell that ran `./tinytop systemd install`, so the daemon falls back to the home path while `./tinytop db` still follows `TINYTOP_HISTORY_DB`.

The Bun units omit `HOST`, `PORT`, and the history path as well (`tinytop:719`, `tinytop:761`).

### B3 — promotion can publish a stale coarser bucket, then delete the minute

`insert_snapshot` holds the writer gate for the whole write, including the rollup (`agent/crates/tinytop-store/src/lib.rs:1559`). Maintenance does not take that gate. Settings save, settings import, a manual collect, and the timer all call `maintain_history` (`agent/crates/tinytop-agent/src/writer.rs:484`, `502`, `775`).

`promote` reads the finer buckets, upserts the fold, and advances `l3FoldedUntilMs` / `l4FoldedUntilMs` as three separate statements (`agent/crates/tinytop-store/src/maintenance.rs:382-392`). The pool has one connection and returns it at every await (`lib.rs:1248`), so another task can run SQL between those statements.

The timer loop itself is one task and does not overlap its own insert with its own maintenance (`writer.rs:988`). The overlap is a second caller: a settings save or import, or a manual collect, while a promotion is in flight.

A new sample is stamped at about "now", and a bucket is complete only after it has ended plus a grace of at least 3 seconds (`ladder.rs:180-188`). The bad interleaving is a collect that is still writing a sample from the end of a window, lasting longer than that grace, while another maintenance pass has already read the old minute. Promotion then upserts the old fold and moves the watermark. The next tick treats the watermark captured at tick start as deletion authority (`maintenance.rs:137-140`, `284-294`) and can delete that minute. What remains is the stale coarser aggregate.

This is not every tick. It needs a slow collect near a promotion boundary overlapping another maintenance pass.

## Smaller confirmed bugs

### B4 — the raw row commits before the minute rollup

`insert_snapshot` commits the metric row (`lib.rs:1973`) and builds the one-minute rollup afterwards (`lib.rs:2040-2091`). `rebuild_rollup_bucket` is its own read-then-insert. A crash in between leaves the raw row durable and the minute short of that sample.

`raw_is_partial` is true only when the stored count is already higher than the raw count (`ladder.rs:169`). If the failed write was the last sample of that minute, a later promotion folds the short or missing minute, and raw retention can then delete the only complete copy.

### B5 — a settings dry-run undercounts what retention will delete

`WouldDelete` counts ladder rows, fast process rows, GPU samples, and sensor samples (`agent/crates/tinytop-store/src/settings_transfer.rs:53`, `255-311`). It does not count `process_samples` or the filesystem rows that `prune_detail_history` deletes with the one-minute cutoff (`lib.rs:3511-3583`): older `fs_samples`, `fs_mount_events`, samples for mounts whose newest event is already gone, and `process_samples` older than the cutoff.

Import does not delete those rows itself. Import and settings save run maintenance immediately afterwards, so a shorter one-minute keep (still at least 7 days) deletes minute process rows and filesystem detail the dry-run never showed.

### B6 — host CPU counts guest time twice

`parse_proc_stat` adds `guest` and `guest_nice` on top of `user` and `nice` (`agent/crates/tinytop-collectors/src/linux.rs:711-720`). proc(5) already includes guest time in `user` and guest_nice in `nice`. `calculate_cpu_usage` (`linux.rs:738-745`) therefore uses the inflated total, and `round_percent` clamps anything above 100 to 100.

The same sum is in `src/parsers.ts:161`. The shared parser fixtures use guest fields of 0, so the two runtimes agree and the bug stays hidden. With guest ticks at 0, which is common on WSL2, the percent matches real usage. On a KVM host the percent runs high and can sit at 100 while the machine is not. Process CPU goes through sysinfo, which subtracts guest, so host percent and process percents diverge there.

A fix has to change both parsers and add a fixture with a non-zero guest. Guest fields should stay on the raw counters.

### B7 — a mount path with a space fails the whole Linux sample

Block lines are written as unquoted whitespace-separated text, mount last (`linux.rs:1144-1152`). sysinfo has already turned the kernel's `\040` escape into a real space. `DfColumns::from_right` (`linux.rs:932-949`) keeps a single token as the mount and anchors the numeric columns to the right. An extra token shifts those columns, `parse_percent_text` returns an error (`linux.rs:809`), and `build_linux_snapshot_from_sources` aborts the collect (`linux.rs:433`).

A space in the device name is absorbed into the filesystem column and still parses. Inode lines skip a bad line (`linux.rs:900-906`). Block lines do not. A removable volume named `My Disk` is enough.

### B8 — macOS and Windows still rebuild the CPU list every sample

`SysinfoCollector::refresh` calls `refresh_cpu_list` on every collect (`agent/crates/tinytop-collectors/src/common.rs:150`). The `System` value itself is kept. This file is compiled only for the feature-gated macOS and Windows collectors.

That is the same reset the Linux path already stopped doing. On macOS the replaced list makes usage the since-boot average. On Windows the replaced list opens a new PDH query, and the follow-up sample is not spaced across the collection interval. The call site is confirmed. sysinfo's CPU-update internals were not re-read for this report.

### B9 — a newline in a process argument splits the process record

`sysinfo_process_text` appends the command as the last column of a line (`linux.rs:1242-1254`) with no escape for newline. `parse_processes` splits on lines (`linux.rs:969`). The first physical line still parses as the tab format, with the command cut at the newline. The continuation has no tab, so it falls through to the whitespace parser (`linux.rs:993-1010`). Five or more fields that parse as pid, cpu, memory, and rss become an extra row with no swap and no ranks. Fewer fields are dropped and the rest of the command is lost.

Ranking already ran on the intact command. The text never leaves the process. A newline inside an argument is uncommon. The parser still accepts it as a second process.

### B10 — the Bun server 404s the favicon

`agent/assets/dashboard/index.html:7` requests `favicon.svg`. The file is in that tree, and the Rust allowlist serves it. Bun `staticFileName` has no `/favicon.svg` entry (`src/server.ts:42`), so the Bun dashboard 404s the icon.

### B11 — a bad port environment variable is ignored

`PORT` and `HISTORY_WRITER_PORT` are parsed with `.ok()`, and an unparseable value is replaced by the default (`main.rs:1058-1061`). The same text after `--port` is a hard error. `./tinytop doctor` can print a port the daemon did not bind.

## Hardening — not open at mvp

Each of these needs a step the attacker cannot take on the stock loopback install.

| Note | Where | Missing step |
| --- | --- | --- |
| `--host` / `HOST` can bind beyond loopback, and the listener does not check. Settings write and history read have no login. The default stays `127.0.0.1`. | `writer.rs:338`, `main.rs:1057` | Someone changes the bind address. |
| The systemd unit is an unquoted heredoc. A space or newline in the repo path or in `HOST` can split a directive. | `tinytop:718-739` | That value is under someone else's control. |
| The history directory is created with `create_dir_all` and the process umask. A typical umask leaves the database readable by any local account that can walk the home directory. Process rows store full command lines. | `main.rs:1213` | A second local account can read the home directory. |
| Bun `PUT /api/settings` calls `request.json()` with no body cap. The Rust server keeps axum's 2 MiB JSON limit. | `src/server.ts:209` | A client can reach the Bun port with a huge body. |

Checked and not filed as defects: dashboard snapshot fields are assigned with `textContent` (the only `innerHTML` writes are two static pause icons); static files are an exact pathname allowlist; production SQL `format!` interpolates static tier table names, not request data.
