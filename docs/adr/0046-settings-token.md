# ADR 0046: A token to change settings over HTTP

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amends:** nothing

## Context

Anything that could reach the loopback port could change every setting, including the addresses that alerts, metrics and exports are sent to. The host check (ADR 0044) covers other websites. It doesn't cover other accounts and programs on the same machine.

The page token that dashboard-only mode uses isn't a secret from them: it is part of the page that `/` returns to anyone who asks.

## Decision

1. **One token per database.** `history.sqlite.token`, beside the database, holds 256 random bits as text, from the operating system's random source on every platform. The daemon creates it on its first start with a listener and keeps it across restarts. The file appears only once it is complete, so a crash while it is created cannot leave a damaged one, and of two daemons that start together the first one's token counts. On Unix the file has mode `0600`, looser permissions are closed at startup, and a link or a file that belongs to another user is refused. On Windows it inherits the access rules of the per-user data directory.
2. **Being able to read that file is the permission.** Whoever can read it could also edit the database, so the token gives nothing new to its owner and keeps everyone else out.
3. **Four routes need it:** `PUT /api/settings`, `POST /api/settings/import` (also with `dryRun`), `POST /api/alerts/test` and `POST /api/export/test`, in the `X-TinyTop-Token` header. Without it they answer `401` with `code: "settings_token_required"`. Reading stays open, `/mcp` stays read-only and needs nothing, and dashboard-only mode works as before for reads.
4. **`tinytop token` prints it.** `tinytop token --header` prints the whole header line for `curl -H @-`, so that scripts don't put the token in a command's arguments, which other accounts can read in the process list. The dashboard asks for it the first time a browser saves, imports or sends a test, and then keeps it in that browser's `localStorage`.
5. **The command line needs no token.** `tinytop config set`, `config import` and `mode` write the database directly, so file permissions already decide.
6. **A database in memory** has no file to keep a token beside, so its settings can't be changed over HTTP. The daemon says so when it starts; a daemon with a database file has a token. It never prints a token, because a service manager keeps what a daemon prints in its logs.

If the file can't be created or read, the daemon still starts and collects, says so in its log, and answers settings changes over HTTP with `503`, `code: "settings_token_unavailable"` and the reason. The dashboard shows that reason instead of asking for a token that can't work.

## Alternatives rejected

- **Put the token in the page.** The dashboard would never have to ask, but any local program can fetch the page.
- **Open the dashboard with the token in the URL.** URLs end up in history and logs.
- **Use `Authorization: Bearer`.** A reverse proxy with basic authentication already uses that header.
- **A user name and password.** It needs storage, a reset path and a login page for one local owner.
- **Require it for reads too.** It would break every existing read-only client. It stays possible later.

## Consequences

- Scripts that change settings over HTTP have to send the header.
- Each browser asks once. Clearing its site data makes it ask again.
- To replace the token, delete the file and restart the daemon.
- `getrandom`, which was already in the dependency tree, becomes a direct dependency ([vetting](../reports/2026-12-25-dependency-vetting-getrandom.md)). If the operating system's source ever fails, the token comes from the standard library's hash seeds and the daemon logs it.
