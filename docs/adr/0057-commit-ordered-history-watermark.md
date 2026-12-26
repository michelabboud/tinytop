# 0057 · Gate hub history on the last committed sample

## Context

A hub sender replays corrected minutes after the host clock moves backwards. The production history source previously considered every minute before `MAX(captured_at_ms)` complete. A pre-correction sample can keep that maximum in the future, allowing replay to acknowledge an old minute before corrected samples commit. Ordering by the sample row identifier is also insufficient: the existing upsert preserves the identifier when a corrected timestamp already exists.

## Decision

Store `lastCommittedSampleMs` in the existing `history_state` table in the same transaction as each raw metric, filesystem, sensor, GPU and I/O capture and its one-minute rollup. Process rows use their existing later write path and are not part of hub minute summaries. This value follows commit order and can move backwards. It is a readiness watermark, not a maximum and not a request to alter retained history. Existing databases without the key fall back to their latest raw sample until the next normal insertion writes the key; no schema migration is needed.

The production hub history source waits while that committed timestamp is ahead of its current source clock. This covers the first corrected sample still waiting to commit. Once the watermark reflects corrected samples, only minutes before its minute can be sent. A zero-progress block preserves the sender's replay cursor and its existing retry behavior.

Keep the watermark across raw-history retention, so retained minute rollups and ordinary empty gaps remain queryable up to the last committed minute. Do not require a sample in every minute or change the sender, wire protocol, acknowledgements, history retention or collection schedule.

## Alternatives rejected

- **Keep the maximum capture time or use insertion identifiers.** A rollback leaves the maximum ahead, and exact-timestamp updates need not get a new row identifier.
- **Use only the current wall clock or live snapshot.** The collector publishes its snapshot before storage commits, so neither proves the corrected sample or rollup is readable.
- **Keep the watermark only in process memory.** A reopened store would lose commit order while a future raw sample remained. A persisted value also survives normal raw-row pruning.
- **Require raw data in each replayed minute.** Empty gaps and minute rollups whose raw samples expired would stop replay indefinitely.

## Consequences

Each sample transaction adds one small state-row upsert. The existing detail-cadence timestamp is unsuitable because it is not updated on every sample and can itself remain ahead after rollback. Transaction failure leaves the prior watermark intact. Old databases remain readable without immediate writes or migration, and the next ordinary sample establishes commit-ordered readiness. No existing sample or rollup is deleted, rewritten or skipped by this decision.

## Status

Accepted · 2026-12-26
