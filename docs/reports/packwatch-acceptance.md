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

| Environment | Read-only service target | Runtime drill | Separate lifecycle evidence required |
| --- | --- | --- | --- |
| Linux | `systemd-journald.service` | Pending native job | User unit at logout and reboot with lingering |
| Windows | `EventLog` | Pending native job | Logged-out Scheduled Task, reboot, sleep and resume |
| macOS arm64 and x86_64 | `system/com.apple.logd` | Pending native jobs | LaunchAgent login, logout and sleep/wake |
| WSL 2 | `systemd-journald.service` | Initial drill passed before adapter change | Stop the isolated distribution while the physical host responds |

## Decision

Keep 0.35.0 unpublished while required evidence is missing. Do not disrupt
production machines, personal sessions or the coordinator to generate receipts.
See the [next stages](../plans/packwatch-follow-on.md) for dependent tests.
