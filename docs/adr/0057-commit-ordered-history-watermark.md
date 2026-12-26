# 0057 · Gate hub history on the last committed sample

## Context

A hub sender replays corrected minutes after the host clock moves backwards. The production history source previously considered every minute before `MAX(captured_at_ms)` complete. A pre-correction sample can keep that maximum in the future, allowing replay to acknowledge an old minute before corrected samples commit. Ordering by the sample row identifier is also insufficient: the existing upsert preserves the identifier when a corrected timestamp already exists.

## Decision

Store a `lastSampleCommit` record containing capture time and a strictly increasing commit generation in the existing `history_state` table, in the same transaction as each raw metric, filesystem, sensor, GPU and I/O capture and its one-minute rollup. Process rows use their existing later write path and are not part of hub minute summaries. Capture time can move backwards while generation increases, including when an existing capture timestamp is replaced. Existing databases without the record use the previous `lastCommittedSampleMs` scalar or their latest raw sample at generation zero until the next normal insertion establishes the record; no schema migration is needed.

Whenever the sender observes a rollback, including across an in-flight acknowledgement, it notifies the source before further replay reads. The production source records the current committed generation and waits for a strictly newer committed generation. A failure to read the baseline leaves replay waiting for a baseline and then a subsequent commit. A new observation resets this barrier. This is deliberately conservative: a commit concurrent with baseline acquisition can require one additional sampler commit. Live reports keep going.

The production source also waits while the committed capture time is ahead of its current source clock. Once both barriers pass, only minutes before the committed capture's minute can be sent. Clock catch-up alone cannot release the generation barrier, even when a corrected sample is still waiting to commit. A zero-progress block preserves the sender's replay cursor and its existing retry behavior.

Keep the watermark across raw-history retention, so retained minute rollups and ordinary empty gaps remain queryable up to the last committed minute. Do not require a sample in every minute or change the wire protocol, acknowledgements, history retention or collection schedule. The source rollback hook defaults to no work for simulators whose history is already complete; production storage implements the barrier.

## Alternatives rejected

- **Keep the maximum capture time or use insertion identifiers.** A rollback leaves the maximum ahead, and exact-timestamp updates need not get a new row identifier.
- **Use only the current wall clock or live snapshot.** The collector publishes its snapshot before storage commits, so neither proves the corrected sample or rollup is readable.
- **Wait only until a stored capture is no longer in the future.** Clock catch-up can satisfy that condition while the correction is still waiting to commit. Commit generation is the independent readiness signal.
- **Keep the watermark only in process memory.** A reopened store would lose commit order while a future raw sample remained. A persisted value also survives normal raw-row pruning.
- **Require raw data in each replayed minute.** Empty gaps and minute rollups whose raw samples expired would stop replay indefinitely.

## Consequences

Each sample transaction reads and upserts one small state row. Generation overflow refuses the sample transaction instead of wrapping. The existing detail-cadence timestamp is unsuitable because it is not updated on every sample and can itself remain ahead after rollback. Transaction failure leaves both generation and timestamp intact. Old databases remain readable without immediate writes or migration, and the next ordinary sample establishes commit-ordered readiness. No existing sample or rollup is deleted, rewritten or skipped by this decision.

## Status

Accepted · 2026-12-26
