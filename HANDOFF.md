# TinyTop Handoff

Current seam tape: [`docs/handoffs/2026-12-24-claude-orchestrator-seam.md`](docs/handoffs/2026-12-24-claude-orchestrator-seam.md) (2026-12-24). The previous tape is `docs/handoffs/2026-12-01-history-store-stall.md`.

Where we are:

- `main` at v0.32.2, clean. The 19 GB history stall is fixed and deployed: the live database is 2.9 GB, and the daemon is healthy on `127.0.0.1:4274`.
- Held on Michel's agy hold: the crates.io lane (stray-folder test fix, binstall metadata, package and publish dry-runs) plus the `/tmp` test-leak fix, both to go to Ari via `hexe run --profile ari-sol`.
- winget PR microsoft/winget-pkgs#498533 has been waiting for Microsoft's manual review since 2026-12-06; nothing to fix on our side.
