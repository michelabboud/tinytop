# 0058 · Resume pending hub replay when a sender is replaced

## Context

After a backwards clock adjustment, corrected samples can fall behind the
minute the hub wants next. A sender tracks that interval independently
([0050](0050-hub-recovery.md)). Restarting the daemon or changing reporting
preferences replaces the sender. Even if the clock has caught up by then,
the hub still needs the outstanding corrections.

## Decision

Keep an optional `pendingReplay` range in the existing private link file.
Its two nonnegative, minute-aligned timestamps record the next minute to
replay and the exclusive end established by an accepted hub cursor. A new
join starts empty. Under the link lock, check the registration and update
only this range in the latest file. Save a rewind before awaiting the source
barrier. Advance only after acknowledgement and remove the range when done.
Report write errors and retry while the sender runs.

Read the range again when the replacement starts. The settings snapshot can
predate the previous sender's last write. Arm the source's
[commit barrier](0057-commit-ordered-history-watermark.md) again and wait for
a new hub reply before sending history. Only a saved replay end can extend
the ordinary clock bound on that reply. A further rollback can widen the
range, including when the clock moved back past the saved start during a
restart.

## Alternatives rejected

- Unconditionally trusting a future cursor lets an erroneous reply suppress
  history. Waiting for clock catch-up loses corrections behind the cursor.
- A separate file would need its own registration binding, permissions,
  adoption and removal rules. The link already has all four.

## Consequences

Existing links load with no pending work. The wire format and database stay
unchanged. Only replay transitions require additional private writes. An
interruption after hub acceptance but before saving progress can repeat a
block, which the hub replaces by minute. A failed initial write leaves the
correction in memory only until a retry succeeds. This records rollbacks
observed by the sender. It cannot reconstruct an adjustment that occurred
entirely while the sender was stopped.

## Status

Accepted · 2026-12-26
