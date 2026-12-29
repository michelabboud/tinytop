# PackWatch acceptance matrix

Development checkpoint 0.34.7. The [release gate](../plans/2026-12-28-packwatch-mesh.md#p1c-failure-drills-and-platform-gates)
requires evidence for the actual candidate. A process restart does not qualify an operating system restart.
Record unavailable combinations explicitly. Prior evidence remains in the
[development report](packwatch-qualification.md).

## Reproduction

Run `python3 scripts/packwatch-native-qa.py PATH_TO_BIN --service SERVICE` on
the corresponding host. On Windows use `py -3` or `python` in place of `python3`. Add `--report NEW_FILE.json` to preserve the binary digest and phase outcomes. Failed runs retain diagnostics in a private temporary directory on the runner. Only sanitized receipts leave CI runners. The script uses a temporary database and a local
HTTP fixture. Expect a healthy agent, service, process and endpoint, then a
failed endpoint with its worker still present. Stopping the test runner must
mark observations stale. Restarting must preserve the observer and open
incident. Restoring readiness must close it once. Exiting the test worker
must leave the endpoint healthy. The command fails on any mismatch.

## December 29 observations

Local binaries came from agent tree `741342d5e54afecae4715dee5e5a9f11556d0f88` in [PR 11](https://github.com/michelabboud/tinytop/pull/11).
Linux x86-64 release-profile SHA-256
`3d71f827120c4e9554fdd5e4aae9546cd0bbb97a265b56d17393a38561451643`.
Windows x64 debug SHA-256
`159e0ff73e13a1fb6e55daecc196274eda665c7ea38b43c5ad93ad25b8b835f6`.
Subsequent Rust changes only gate collector-specific tests on the corresponding feature.
For hosted jobs use the JSON artifacts on the matching commit. Each records its own binary digest.

| Environment | Read-only service target | Runtime drill | Lifecycle coverage |
| --- | --- | --- | --- |
| Linux | `systemd-journald.service` | Passed on three LAN machines | See guest drill below |
| Windows | `EventLog` | Passed locally | Interactive Scheduled Task still needs logout, boot and resume evidence |
| macOS arm64 and x86_64 | `system/com.apple.logd` | Check both native CI receipts | LaunchAgent login, logout and sleep/wake remain open |
| WSL 2 | `systemd-journald.service` | Passed locally | Isolated distribution stopped and restarted. Host sleep and shared VM shutdown remain open |

- **Linux**. A disposable user unit and its worker each opened one incident
  on exit and recovered once after restart on all three machines. One fixture
  needed a dedicated worker because a renamed multicall executable failed at startup.
  In an isolated Ubuntu 24.04 KVM guest with lingering enabled, the user
  service kept its PID after the last login session ended and the pulse
  advanced by 20 s. The first reboot trials had an observer ordering error
  and a network wait timeout. See the PR for the repeat boot result.
- **Windows and WSL**. Two WSL distributions paired over loopback. Terminating
  only the test distribution left the observer healthy. It reported
  `peer_path_unknown` and stale peer data. Starting the distribution and runner
  again restored the original pairing. During a repeat, a separate native
  Windows runner reported a healthy scheduler and EventLog throughout.
  These processes share one physical failure zone.
- **Off-site tunnel**. Two observers exchanged only selected checks through a
  temporary Internet SSH relay. Removing the path left both local checks healthy.
  Both path incidents were visible by 12.43 s. Fresh reports returned within
  3.55 s of checking the restored path. Each observer recorded one opening and
  one recovery. Revocation invalidated local evidence and blocked subsequent
  access. The relay hosted no observer. This rehearsal leaves multi-site
  qualification open.
- **Hub outage**. With an isolated Hub 0.2.0 offline, sampling advanced,
  a stalled endpoint timed out and the local scheduler remained healthy.
  Two receiver rejections preserved the opening event ID. The receiver
  accepted the opening and recovery in order with zero pending deliveries.
  After Hub restart the stored telemetry timestamp advanced.
- **Collection budget**. Over 120 ticks per mode on WSL, monitor p95 was
  95 ms and combined p95 was 93 ms, within the 10% allowance. This comparison
  cannot establish a speed improvement. See the PR for the separate 30-minute
  four-observer soak result and hosted checks.

## Remaining lifecycle procedure

On a recoverable test machine, record the binary digest, startup registration,
boot identity and observer identity. Use an independent observer in a different
failure zone. Record the last fresh observation before logout, then check for
new samples while logged out, after reboot before login and after login.
Exercise sleep and wake separately. For WSL also observe full guest VM shutdown
and distribution start. Verify stale remote evidence during any gap, unchanged
identity on return and a single recovery after fresh checks. Document any
login requirement even when the service behaves exactly as configured.

## Decision

Keep 0.35.0 unpublished while required evidence is missing. Do not disrupt
production machines, personal sessions or the coordinator to generate receipts.
See the [next stages](../plans/packwatch-follow-on.md) for dependent tests.
