# Handoff — 2026-12-24 — Claude orchestrator seam (pause on Michel's order)

Written by the Claude session `claude@tinytop` (Opus 5.5, orchestrating only) at Michel's order of 2026-12-24 11:02 IST, relayed by Foxy: *"we are at 98% usage, please pause, write a full handoff, then run hygiene protocol one more time, including hexe hygiene protocol, and only after you are done, you can proceed"*.

## Repo state

- Repo `michelabboud/tinytop`, branch `main`, HEAD `280fc42` ("Sync v0.32.2 Homebrew, Scoop, and Winget SHA-256 checksums", 2026-12-13). In sync with `origin/main`, working tree clean before this commit.
- `VERSION` 0.32.2. Schema v8, MCP `2026-07-28`. `main` is pure Rust; the Bun runtime is on the `legacy/bun` branch.
- This commit adds only this file and repoints `HANDOFF.md`. `VERSION` was **not** bumped on purpose: an agy session is open in this checkout, and the version-consistency test spans many files that agy may be editing. The next real task bumps it.

## Verified done (checked by me, read-only)

- **The 19 GB history-store stall is fixed and deployed.** agy implemented the whole stall plan (T1–T5, `docs/plans/2026-12-01-history-store-stall-plan.md`): container mounts off by default, maintenance off the sampler, a read connection, the new filesystem storage model, and the live repair. The live database `~/.local/share/tinytop/history.sqlite` is now 2.9 GB (it was 19.4 GB) and has stayed at 2,899,693,568 bytes from 2026-12-24 00:24 to 08:53. Its WAL is 4.6 MB.
- **The live daemon is healthy.** `tinytop serve` (pid 483 since the WSL crash and reboot at 2026-12-23 22:42) on `127.0.0.1:4274`, v0.32.2, `/api/version` returns 200. The systemd user unit is `active` and came back by itself after the crash.
- **Most of the crates.io brief is done by agy** (Foxy's brief, 2026-12-05): package renamed to `tinytop` with `agent/` as the package root, exact `=0.32.2` versions on the internal crates, descriptions and metadata on all four crates, a self-contained package (`agent/assets/` plus an `include` list), and all three OS collectors in the default features.

## In progress / open

1. **crates.io lane — not started, held.** Remaining:
   - The `main.rs` test near line 2925 sets `LOCALAPPDATA` to `C:\Users\michel\AppData\Local` and creates that folder literally on Linux, at `agent/crates/tinytop-agent/C:\Users\michel\AppData\Local`. Fix it to use a temp dir and add a regression check. The folder is excluded from the package but is still a test bug.
   - Add `[package.metadata.binstall]` with per-target overrides for `tinytop-linux-x86_64`, `tinytop-macos-aarch64`, `tinytop-macos-x86_64` and `tinytop-windows-x86_64.exe`.
   - Verify the macOS and Windows builds of the default features (CI runners).
   - Run `cargo package --list` per crate, then `cargo publish --dry-run` in order: `tinytop-types`, `tinytop-store`, `tinytop-collectors`, `tinytop`.
   - The old lane brief in the session scratchpad is stale (it proposes moves agy already made). Rewrite it before dispatch.
2. **Test suites leak `/tmp/tinytop-*` folders.** There were 980 folders (45 MB) before the 12-23 reboot wiped them. The Rust/Node test suites do not clean up their temp homes and runtime dirs. The same defect is in `BACKLOG.md` line 28 (2026-10-09, from the Bun era); it still applies to the Rust suites.
3. **winget — waiting on Microsoft.** [microsoft/winget-pkgs#498533](https://github.com/microsoft/winget-pkgs/pull/498533) ("New package: MichelAbboud.TinyTop version 0.31.2") has been open since 2026-12-06. Every automated check passed, the CLA is signed, and the PR carries the labels `Azure-Pipeline-Passed`, `New-Package`, `Policy-Test-2.9` and `Validation-Guide`. `Policy-Test-2.9` is the "excessive profanity and inappropriate content" manual review; no trigger word was found in the manifest, so it looks like a false positive. No reviewer has acted. Typical new packages merge in about 3 days. The 0.32.0–0.32.2 manifests in `packaging/winget/` are ready; submit 0.32.2 as an ordinary update only after the first merge.
4. **Stale docs to correct:**
   - The previous tape `docs/handoffs/2026-12-01-history-store-stall.md` still says no code had changed, and it names hexe-orc, which is now gated.
   - The stall-plan file's task statuses predate agy's work.
   - The database artifact (https://claude.ai/code/artifact/c1f77c20-48bf-4647-8273-f05f86d51b62, v2) shows pre-fix statuses and row counts.
   - `PLAN.md` says "D1 Option C + T5 approved 2026-12-04". I have not seen that approval from Michel myself; it was written by agy.

## Holds and standing orders (all still in force)

- **The agy hold.** Michel: *"agy anti gravity is running a dev fix on this repo, so please wait with these instructions untill it finishes first"*. It has not been lifted. An agy session is open in this repo (`agy --conversation 7f8cba99-…`, pid 124164, cwd `~/projects/tinytop`). Nothing of the crates.io lane, the doc fixes or the backlog fix starts until Michel says agy is done.
- **Claude orchestrates only** (Michel, 2026-12-20): all implementation, tests, fixes, reviews and research go to Ari through plain `hexe run --profile ari-*` (the crates.io lane goes to `ari-sol`). No Claude subagents for that work. Fable needs Michel's consent. hexe-oai and hexe-orc need his OK every time.
- **Publishing to crates.io** needs Michel's own explicit yes, naming the four crates and the version. A published version can never be deleted.
- **Heavy work** only when the 1-minute load is below 25 (28 cores) and the disk has more than 20 GB free.

## Next steps, in order

1. Michel lifts the agy hold ("agy done").
2. Review agy's last commits and rerun the gates: `cargo test`, `clippy -D warnings` and `fmt --check` with `--manifest-path agent/Cargo.toml` (`-p` where possible, `CARGO_INCREMENTAL=0`), then `node --test tests/*.test.ts`. Dispatch them to Ari.
3. Rewrite the crates.io lane brief and dispatch it to `ari-sol` in a worktree under `tinytop_lanes/`. Its scope is item 1 above plus the `/tmp` leak fix.
4. Correct the stale docs listed in item 4.
5. Ask Michel for the crates.io publish yes.

## Questions for Michel

- Is agy finished in tinytop?
- Should someone post a nudge on the winget PR? It goes out under his name, so nothing has been posted.
- Did he approve "D1 Option C + T5" on 2026-12-04, as `PLAN.md` records?

## Left running

- Nothing of mine: no lanes, no hexe runs, no containers, no builds.
- The live `tinytop serve` daemon is the production service and stays running. Stop it with `systemctl --user stop tinytop`, but only on Michel's word.
