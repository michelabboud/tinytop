# ADR 0045: Redact command lines on the way out

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amends:** nothing; it implements what `redactionDefault` already promised

## Context

"Redact by default" (`redactionDefault`) was saved and shown, and the settings help and the API guide both said that it hides secrets in command lines before they leave the daemon. Nothing read the setting. The only redaction was in the browser, in one field of the process detail panel.

Command lines leave the daemon through the snapshot and history routes, the MCP tools and resources, and exports to a file or a remote destination.

## Decision

1. **Redact in the daemon, at each exit.** With the setting on, `command` is redacted in `/api/snapshot`, `/snapshot/latest`, `/snapshot/collect`, `/api/history`, `/history`, `/api/history/processes`, in every MCP result that carries processes, and in `tinytop export`, the scheduled export and `POST /api/export/test`. MCP redacts before it applies a text filter.
2. **Store what was collected.** SQLite keeps the original command, so turning the setting on also covers older history, and turning it off loses nothing. `tinytop db backup` copies the database as it is, and `tinytop collect --json` prints this machine's own live data unredacted.
3. **The default stays off.** Turning it on changes what existing API clients read, so it remains the operator's choice.
4. **A small tokenizer, no new dependency.** `tinytop-agent/src/redact.rs` hides the value of secret-looking flags (`--password X`, `--api-key=X`), assignments (`PGPASSWORD=X`), headers (`Authorization: Bearer X`, `X-Api-Key: X`), URL logins (`scheme://user:X@host`), `user:X` after `-u`, `-U`, `--user` and `--proxy-user`, the password options of a few well-known programs (`mysql -pX` and its companion tools, `redis-cli -a X`, `sshpass -p X`) and query or connection-string pairs (`token=X`, `Password=X`). The marker is `[redacted]`, as in the dashboard.

## Alternatives rejected

- **Redact when collecting.** It would lose data for good and leave stored history uncovered.
- **Redact in the dashboard only.** API, MCP and export readers never run that code.
- **Return only the program name.** It is safer, but it removes what tells two `java` or `python` processes apart.

## Consequences

- It is a best effort. Collected command lines have already lost their argument boundaries, so a secret with a space in it is hidden only up to the space, and a secret passed as a bare word, or in a short option of a program that is not on the list, is not recognised. The settings help says that redaction is pattern-based and can miss a secret. Prefer files or environment variables for secrets.
- The database file still holds the original command lines, so protect it and its backups like any other private file.
