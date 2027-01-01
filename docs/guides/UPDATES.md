# Check for TinyTop releases

Run `tinytop update check` to ask GitHub once. Use `tinytop update check --json`
for scripts. This command works without a running daemon. It does not
enable daily checks or change your installation.

In the local dashboard, open **Settings → General → Daemon → TinyTop updates**.
Choose **Check for updates** or turn **Daily checks** on. Both actions take
effect immediately and require the local settings token from `tinytop token`.
Turning daily checks off stops future scheduled requests. Settings imports
and exports leave this choice alone. Embedded dashboards omit these actions.

## Results

| JSON status | Meaning |
| --- | --- |
| `available` | A newer stable release has a binary and checksum for this platform. |
| `current` | Your version matches the latest release. |
| `ahead` | This build is newer than the latest release. Keep the newer build. |
| `error` | The check failed. The command exits with code 1. |

A successful check exits with code 0. The output gives the installed version,
the latest stable version, the release page and the detected upgrade method.
Use your existing package manager. A source build, an older standalone install
or a relocated binary might lack a receipt. If the installer is unknown,
consult the [upgrade guide](../../INSTALL.md#upgrade) before changing files.

## Privacy and timing

The check asks `https://api.github.com/repos/michelabboud/tinytop/releases/latest`
for release metadata with the user agent `tinytop`. GitHub sees the request's
source address. TinyTop sends no machine name, telemetry or installed version.
The request times out after five seconds. The daemon saves the result locally
and waits 24 hours between successful automatic checks. Failures increase the
delay to two, four and then eight days. A successful result expires after 24 hours.
After an error, the last success time remains visible without a release offer. A manual check asks again immediately.

The dashboard reads cached status with `GET /api/updates`. A local
settings-token holder can use `POST /api/updates/check` for one check or
`PUT /api/updates` with JSON `{"daily":true}` or `{"daily":false}` to
change the schedule. The server checks its direct connection. If a local
reverse proxy forwards requests, restrict these routes to local operators.
