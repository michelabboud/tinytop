# TinyTop Handoff

Current seam tape: [`docs/handoffs/2026-12-01-history-store-stall.md`](docs/handoffs/2026-12-01-history-store-stall.md) (2026-12-01). The previous tape, from 2026-06-29, is `docs/handoffs/2026-06-29-handoff.md`.

Where we are:

- The history database grew to 19 GB (`fs_samples`, 3,203 Docker Desktop bind mounts) and the sampler has run below 5 % of its cadence since 2026-10-24; the plan `docs/plans/2026-12-01-history-store-stall-plan.md` is approved and no code has changed yet (`VERSION` 0.15.2).
- Next: T1 (container mounts off by default, 0.16.0), then T2, T3; T4 waits for Michel's pick of the filesystem storage model; T5 (deploy and repair the live database) needs his explicit OK.
- The production daemon (pid 529, v0.15.2) is running and untouched; do not restart it before T5.
