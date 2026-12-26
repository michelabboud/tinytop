# Hub recovery review

Two independent OpenAI sessions examined fbca444..d36a087. Hexe runs 7377 (Sol high) and 7376 (Sol xhigh) blocked acceptance. The first rechecks 7390 and 7389 inspected 9821068, ccd9d2d and 16a0777. Rechecks 7396 and 7397 inspected 465b8df.

| Case | Review disposition |
| --- | --- |
| Hub cursor rewind or an empty later probe | Clear stale refusals and retry the oldest minute. Closed in 9821068. |
| Clock change during a request | Start replay behind the acknowledgement. Closed in 9821068. |
| Crash during legacy adoption | Publish one owner record and keep the original credential. Closed in 16a0777. |
| Command waits for a replacement | Compare the registration identity again under the legacy and scoped locks. Closed in 465b8df. |
| Leave after adopting and replacing a link | Managed markers outrank legacy owner records. Closed in 465b8df. |
| Configured database is a file symlink | Preserve the original adjacent legacy credential and use canonical paths for scoped links. Closed in 465b8df. |
| Clock catches up before corrected data commits | The commit generation in 465b8df prevents release by time alone. Both reviewers identified one remaining case where a pre-rollback capture commits after the baseline. |

The running sender keeps replay progress in memory. A restart during a rollback and a real two-machine reconnect need separate qualification. The local database keeps the original history. Neither the review nor a simulated sender run establishes that a remote hub applied a correction.

Both reviewers cleared the last source finding in e403ee3. Replay establishes its baseline only after an older daemon capture drains, then requires a later daemon completion. The completion timestamp bounds the readable range even if another writer has inserted a newer row. The regression covers the delayed old commit, clock catch-up and unrelated writes. Cancellation tests cover both a queued caller and an in-flight commit. The follow-up in 54b74af bounds the wait for guard release in those tests.
