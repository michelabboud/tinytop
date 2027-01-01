# Check for updates

**Status:** draft, 2027-01-01. Needs Michel's go. Nothing is built.
**Dev mode:** production. Once approved, tasks run back to back.

## Why

Nothing tells an installed TinyTop that a newer release exists. The [self-update proposal](2026-12-28-consent-based-self-update.md) starts with detection only and sets the rules. This plan turns that first slice into tasks. Installing (slices 2 to 4) is a separate plan with its own go.

## Threat sketch

- Worth protecting: the user's trust in "a new version is available", and the privacy of a local tool that makes few outgoing calls.
- Entry points: one HTTPS request to GitHub. Its answer is untrusted text.
- Attackers: someone who can change the answer, or a hub, peer or settings import that tries to name another source.
- Rules: the address is fixed in the program. The check shows a version and a link that TinyTop builds itself. It downloads and runs nothing. No hub, peer or import can switch it on or change its source.

## Scope

1. `tinytop update check [--json]` asks once and prints the installed version, the newest release, and how to update this installation.
2. Settings → General gets the same as a button. Settings → Info is read-only by design.
3. An optional check every 24 hours, off by default. It adds one line to the dashboard. There are no webhooks or pop-ups.
4. Name the right way to update: Homebrew, Scoop, WinGet, `cargo install`, `install.sh`, or "unknown, see the install guide".

**Not in scope:** downloading, installing, restarting, release notes inside the dashboard, and prereleases.

## Design

- Ask GitHub for the latest release of `michelabboud/tinytop`. Ignore drafts and prereleases. Compare versions as semantic versions, never as text.
- A source build can be ahead of the newest release, because checkpoints raise `VERSION` without a release ([ADR 0054](../adr/0054-release-manifest-version.md)). Today `main` is 0.34.9 and the newest release is 0.34.0. The answer is then "newer than the latest release", not an offer to go back.
- A release counts only when it has an asset for this system and its checksum file.
- Send no identifier. The `User-Agent` is `tinytop` without a version or host name.
- Time out after 5 seconds, keep the answer for 24 hours, and wait longer after each failure. A failed check never affects monitoring, and the dashboard shows when the last one worked.
- Detect the installation from facts, such as the package manager's folder layout. When they don't match a known layout, say "unknown" instead of guessing.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | ADR: the first outgoing call that isn't configured by the user | `docs/adr/` | Review |
| 2 | Version comparison, answer parsing, detection of the installation | new `tinytop-agent/src/update.rs` | Table tests: newer, equal, ahead, draft, prerelease, missing asset, huge or broken answer |
| 3 | Command and JSON output | `main.rs`, `help.rs`, `llm_guide.rs` | Works without a network, with a clear message and exit code |
| 4 | Button, daily check, setting | `writer.rs`, `tinytop-store/src/`, dashboard | Off by default. A test server counts requests and sees none while it is off |
| 5 | Guides and the privacy sentence in the README | `docs/`, `README.md`, `SECURITY.md` | Review |

Order: 1, 2, 3, then 4 and 5.

## Decisions for Michel

1. May a fresh installation check daily without asking? Suggested: no. TinyTop is local by default, and this should stay a choice.
2. Should the button need the settings token? Suggested: yes, because it makes the daemon send something, like the two test buttons.
