# TinyTop service runbook

Run as the account that owns the database. A foreground instance starts with
`tinytop serve` and stops with Ctrl+C. For managed startup, use
`tinytop service install` and `tinytop service start`. After login or reboot,
check `tinytop service status`, `tinytop status` and recent history. The default
loopback port is 4274 on Linux, WSL and macOS and 4275 on native Windows.
Headless mode has no HTTP listener.

If startup fails, inspect `tinytop service logs`, the configured path, directory
permissions and available space. On Windows, the logs command prints a hint.
For startup diagnostics, check the Scheduled Task status and run `tinytop serve`
in the foreground only after confirming the managed instance is stopped.
Confirm port ownership before stopping anything.
For a healthy daemon with stale charts, compare the embedded version at
`/api/version` and sample times at `/api/history/coverage`. For a missing hub,
run `tinytop hub status` and consult [hub recovery](docs/guides/HUB.md).

To retire the login service, first create a [verified backup](docs/guides/OPERATIONS.md#backup-history).
Run `tinytop service stop` followed by `tinytop service uninstall`. Confirm the
listener is gone and retain the database, sidecars, backups and credentials.
See [operations](docs/guides/OPERATIONS.md) for manual checks.
