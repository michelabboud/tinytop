# PLAN.md — the plan that is running right now

One entry per plan under `docs/plans/`. A plan not listed here as approved has no go.

| Plan | What it is | Status | Written | Approved | Last updated |
|---|---|---|---|---|---|
| [`docs/plans/2026-12-04-tinytop-evolution-plan.md`](docs/plans/2026-12-04-tinytop-evolution-plan.md) | Phased evolution: Track 1 reliability hardening (`0.18.0`–`0.18.3`), Track 2 live UI/WSL polish & swap perf (`0.19.0`–`0.19.2`), Track 3 Disk/Net I/O, grouped processes, and optional webhook alerts (`0.20.0`–`0.22.0`); hard stop before Track 4 (Windows & macOS) to discuss first | Tracks 1–3 done & deployed live at `0.22.0`; paused at Track 4 talk-first gate | 2026-12-04 | approved 2026-12-04 (Michel: "all approved", Track 4 gated on talk first) | 2026-12-04 |
| [`docs/plans/2026-12-01-history-store-stall-plan.md`](docs/plans/2026-12-01-history-store-stall-plan.md) | The 19 GB history file and the sampler stall: container mounts off by default, maintenance off the sampler, a read connection and visible staleness, a better filesystem storage model, then deploy and repair | done 2026-12-04 (T1–T5 complete; deployed as 0.17.0) | 2026-12-01 | approved 2026-12-01 (Michel: "follow your plan, go"); D1 Option C + T5 approved 2026-12-04 | 2026-12-04 |
| [`docs/plans/2026-10-09-memory-ranked-processes-plan.md`](docs/plans/2026-10-09-memory-ranked-processes-plan.md) | Per-process swap, and a top-N-by-memory list stored beside the top-N-by-CPU list | done 2026-10-09 (deployed as 0.15.2) | 2026-10-09 | approved 2026-10-09 (Michel) | 2026-10-09 |

Earlier plans (all finished before this index existed) are in `docs/plans/`.
