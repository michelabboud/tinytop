# PLAN.md — the plan that is running right now

One entry per plan under `docs/plans/`. A plan not listed here as approved has no go.

| Plan | What it is | Status | Written | Approved | Last updated |
|---|---|---|---|---|---|
| [`docs/plans/2026-12-01-history-store-stall-plan.md`](docs/plans/2026-12-01-history-store-stall-plan.md) | The 19 GB history file and the sampler stall: container mounts off by default, maintenance off the sampler, a read connection and visible staleness, a better filesystem storage model, then deploy and repair | running (T1 0.16.0, T2 0.16.1, T3 0.16.2, T4 0.17.0 done; T5 deploy & repair next) | 2026-12-01 | approved 2026-12-01 (Michel: "follow your plan, go"); D1 Option C + T5 approved 2026-12-04 | 2026-12-04 |
| [`docs/plans/2026-10-09-memory-ranked-processes-plan.md`](docs/plans/2026-10-09-memory-ranked-processes-plan.md) | Per-process swap, and a top-N-by-memory list stored beside the top-N-by-CPU list | done 2026-10-09 (deployed as 0.15.2) | 2026-10-09 | approved 2026-10-09 (Michel) | 2026-10-09 |

Earlier plans (all finished before this index existed) are in `docs/plans/`.
