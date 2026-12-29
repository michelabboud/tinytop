# PackWatch development qualification

December 29, 2026 · Development checkpoint 0.34.3 · Release decision pending

The [plan](../plans/2026-12-28-packwatch-mesh.md) targets 0.35.0. These results cover an isolated development build. Existing monitoring services and the Hub remained in place. The [review log](../reviews/2026-12-29-packwatch.md) records failures found during development.

## Reproduce the checks

From the repository root run `node --test tests/*.test.ts`. In `agent/` run the following commands.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked --no-fail-fast -- --test-threads=3
cargo build --locked --release -p tinytop
```

Use separate private history paths for all test agents. Follow the [operator guide](../guides/PACKWATCH.md) to pair both sides. Never copy one identity to another machine.

## Development observations

The Linux release-profile executable for tree `29cb7a4` had SHA-256 `c70f630e49b3b0081869087fd1e3ac21c101685589877149f6a29e0f70d6bce7`. Its digest matched on the second physical machine. These timings are single observations with a two-second interval, one-second timeout and two failures or successes per transition.

| Drill | Observed result |
| --- | --- |
| Linux on WSL and a physical Linux peer | Both reported fresh signals after 2.54 s. One direction used direct LAN TCP and the return path used a reverse SSH tunnel through NAT. |
| HTTP 503, then 200 | Local opening and peer failure within 5.50 s. Recovery within 5.28 s. |
| Break only the tunnel | The other direction stayed healthy. Path loss observed within 7.59 s and fresh signals within 1.96 s of reconnect. |
| Stop the physical peer agent and restart it | Path alert within 7.60 s and recovery within 4.01 s. The receiver saw exactly one opening and recovery for readiness and one pair for heartbeat. Neither agent had a Hub link. |
| Revoke access | Data invalidated within 0.12 s and the peer request rejected. |
| Stop and recreate a disposable user-systemd unit | Exact process and service checks each opened once and recovered once. The user manager was running with lingering enabled. |
| Suspend only the disposable runner | With the lock held, a reader reported stale status after 2.01 s. Resuming restored fresh health. |
| Dashboard | Unauthenticated status returned 401. Authenticated refresh worked in Chromium at 1280 and 390 CSS pixels. |
| Native Windows | 22 focused unit tests and two CLI tests passed, including two-way pairing, restart and revocation. An earlier native build found the Event Log service running and the system process present. |

## Resource measurements

Run four release-profile watchdog-only processes on loopback with two runtime workers each. Fully pair all six links and share ten labels per observer, eight scheduler checks and two targeted PID checks. Use five-second intervals. Verify all 43 states per node before sampling and every five minutes. Divide process CPU time by elapsed monotonic time and sample resident memory every 30 seconds. This measures four processes on one machine.

The original implementation used over 2% of a core per node in the first five minutes, above the 1% target. Batching groups local completions for up to 10 ms and commits a peer response together. The first batched version averaged 0.80–0.85% per node after five minutes. A separate 120-sample comparison of sampler tick durations measured 112 ms at the 95th percentile in monitor mode and 108 ms in combined mode with ten local checks. The difference is within the 10% overhead allowance. It does not establish a speed improvement.

## Remaining acceptance work

Record the final 30-minute measurements on the release candidate. Include a representative mixed workload, slow receivers, partitions and stalled probes. Repeat native tests on the release revision. Confirm Linux logout and reboot behavior, Windows unattended coverage and localized service output, WSL shutdown and sleep, and native macOS launchd, login and wake behavior. A disconnected test agent exercises Hub independence without shutting down an operational Hub. Run the controlled Hub outage and compatibility drill in an isolated environment before release. Review the completed platform matrix independently before advertising support.

This checkpoint enables no fleet rollout, remote actions, discovery or Hub health upload.

## Follow-up checks

The subsequent integration run at `76954ca` passed 853 Rust tests with five opt-in instruments or fixtures ignored, along with formatting and strict workspace Clippy. The JavaScript suite passed 401 tests. The Windows test tree `8fefc7f` passed 8 access-control tests, 32 storage tests, 23 agent tests and 3 CLI tests. The initial Windows dashboard test had created its own shared directory. The corrected fixture delegates private directory creation to the store. The final peer age correction has a separate focused test.

The later Linux build repeated the physical drills. A combined-mode fixture then stalled a readiness request while the webhook receiver returned 503 twice. Collection and the scheduler advanced. Each retry kept the same opening identity. The receiver accepted the opening and then recovery, leaving no pending deliveries.

## Pushed checkpoint a6e6510

The full local run passed 854 Rust tests with five ignored and 401 JavaScript tests. Native Windows passed 67 focused tests. Two physical machines ran identical Linux executable bytes. The final combined-mode comparison recorded 60 ms at p95 against 62 ms for the monitor over 120 samples each. A separate Hub 0.2.0 fixture received reports, stopped while the agent continued sampling and delivering an opening and recovery, and received a newer report after restart. The first two attempts had fixture errors in receipt detection and restart. The successful drill compared persisted receipt timestamps directly.

The hosted Windows shutdown drill timed out while looking for the old text about all TCP listeners. The agent now reports that the dashboard listener is off because an explicit mesh listener may remain active. Checkpoint 0.34.4 updates the expected line. The test still requires a real Ctrl+C and a clean exit.
