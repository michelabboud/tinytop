# ADR 0049: Keep HTTP write credentials in the current page

- **Status:** Accepted
- **Date:** 2026-12-26
- **Amends:** [0044](0044-loopback-host-check-and-tinytop-variable-names.md), [0046](0046-settings-token.md)

## Context

The dashboard kept the settings token in origin-scoped `localStorage`. Another program later serving the same origin could read that credential. The legacy `GET /snapshot/collect` route also writes a sample, but its GET method skipped the Origin check and it did not require the settings token. A foreign page could trigger a collection with an image request.

## Decision

The dashboard keeps an entered settings token only in JavaScript memory for the current page. Reloading or opening another page requires entering it again. It never reads a credential from browser storage or writes one there. At page startup it removes only the obsolete `tinytop.settingsToken` local-storage entry. If browser policy prevents removal, it reports a fixed warning without exposing the credential or the browser's error message; the page still works using memory. Operators must clear that origin's site data when removal is blocked. Other browser preferences remain intact.

`GET /snapshot/collect` retains its method and response for existing clients, but now requires the existing `X-TinyTop-Token` header and treats any supplied Origin as a write Origin. The normal Host check, allowed-host list and dashboard-only API gate still apply. `--allow-remote` retains its documented Host/Origin bypass, while token authentication remains required. A missing or incorrect token returns `401`, and an unavailable daemon token returns `503`, with the existing structured codes. A rejected request must not collect or store a sample. Read-only snapshot and history routes remain accessible under their existing policy.

## Alternatives rejected

- **Keep local storage or use session storage.** Both persist a credential beyond the active page's memory and leave browser storage available to later code on that origin.
- **Change collection to POST immediately.** That would break existing clients; token authentication and Origin validation protect the legacy GET without that compatibility change.
- **Rely only on Origin.** Non-browser clients can omit that header; the owner-only settings token supplies write authorization.
- **Clear all site data.** That would unnecessarily erase unrelated user preferences.

## Consequences

Existing scripts that force a stored collection must send the settings-token header, preferably through `tinytop token --header | curl -H @-` so it does not appear in process arguments. The daemon timer still collects directly without an HTTP request. Dashboard users enter the token once per loaded page that performs a protected action. Token rotation and file permissions retain their existing behavior.
