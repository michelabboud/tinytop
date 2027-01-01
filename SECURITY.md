# Reporting a security concern

For the latest stable GitHub release or the current main branch, request a
private reporting channel from the maintainer through [GitHub Issues](https://github.com/michelabboud/tinytop/issues).
Post only a request for contact. Wait for a private channel before sharing details.
Never post tokens, join lines, database files, screenshots of telemetry or logs
that might identify machines.

In private, include the operating system, TinyTop version, installation method,
affected interface, expected behavior and observed impact. Use synthetic examples.
Reports about credential handling, local data access, remote interfaces and
packaged binaries are in scope. Third-party services and unrelated software
should be reported to their respective maintainers.

The archived Bun runtime receives no fixes here. Recheck older builds on the
latest stable version using disposable data. Keep the daemon on loopback unless
you have configured appropriate network access controls. See the [operations guide](docs/guides/OPERATIONS.md).

## Release checks

TinyTop contacts the fixed GitHub release API only for an explicit check
or a locally enabled schedule. Checks never retrieve a binary. The checksum
file's presence indicates platform availability and gives no proof of publisher
identity. Keep the settings token private and restrict access through proxies.
See [release checks](docs/guides/UPDATES.md).
