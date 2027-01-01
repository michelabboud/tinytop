# Install an update after consent

**Status:** draft, 2027-01-01. Needs Michel's go. Nothing is built.
**Dev mode:** production. Once approved, tasks run back to back.
**Depends on:** the [self-update proposal](2026-12-28-consent-based-self-update.md), whose rules apply here, and its first slice, the update check.

## Why

Updating today means running `install.sh` again or replacing a file by hand, stopping the service, and making a backup yourself before a schema change. The proposal describes a safe way in slices 2 to 4. This plan turns them into tasks and names the one thing that has to come first: a release that proves who made it.

## Threat sketch

- Worth stealing or breaking: every machine that runs TinyTop, because an updater runs new code. History comes second.
- Entry points: the downloaded file, the release page, the local confirmation.
- Attackers: someone who can replace a release asset. The checksum file lies beside the binary, so that person can replace both. A hub, peer, web page or import that tries to start an update.
- Rules: verify the publisher before anything runs. Only a local operator confirms, for one exact version. No other path can start it. Never delete history to make an update pass.

## Scope of the first version

Linux, installed by `install.sh`, running as the user service. Package managers keep their own updates, and everything else stays check-only until its turn.

## Design

1. **Proof of origin.** Two ways fit:

   | Way | For | Against |
   | --- | --- | --- |
   | [GitHub artifact attestations](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations) | No key to keep. Free for public repositories. Ties a file to this repository's workflow | Checking inside the program needs a Sigstore library, or the GitHub CLI on each machine |
   | A signing key whose public half is built into TinyTop | Small, works offline | Michel has to keep the key safe, and needs a plan for changing it |

   Both change the release workflow. That needs Michel's word, and nothing in this plan changes it before then.
2. **Stage.** Download next to the installed file with owner-only rights, check space, proof and digest, then run the new file with `--version` only.
3. **Apply.** Write a journal entry first. Stop the service, make and check a database backup with the existing `db backup`, rename the old binary aside, rename the new one in, start, and wait for `/health` and a fresh sample.
4. **Go back.** If the start fails, restore the old binary together with the backup that matches it. An old binary never opens a migrated database. After a crash, the journal says which step to finish or undo.
5. **Confirm.** `tinytop update install --version X.Y.Z` shows the version, the restart and any schema change, and asks. The dashboard can show the command, and doesn't run it in the first version.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | ADR: proof of origin, after decision 1 | `docs/adr/` | Two independent reviews |
| 2 | Releases carry the proof | `.github/workflows/build-binaries.yml`, `docs/guides/RELEASE_BUILDS.md` | A test release verifies, a changed byte fails |
| 3 | Stage and verify | `tinytop-agent/src/update/` | Wrong proof, wrong system, short file, full disk and a link in place of a file all stop before anything runs |
| 4 | Journal, apply, go back | same, `service.rs` | Killed after every step on a copy, and each run ends with a working service and complete history |
| 5 | Command and guide | `main.rs`, `INSTALL.md` | A refused confirmation changes nothing |
| 6 | Real upgrade and a forced failure in a throwaway virtual machine | none | Recorded run with a schema change |

Tasks run in this order. macOS and Windows get their own plans after task 6. Windows can't replace a running file the same way.

## Decisions for Michel

1. Attestations or a signing key? Suggested: attestations first, because they also help everyone who downloads by hand. Add the in-program check once its library is vetted.
2. Is the added risk worth it while Homebrew, Scoop and `install.sh` work? Suggested: build the update check and task 2 first, then decide on the rest from use.
