# 0057 · Gate hub history on the last committed sample

## Context

A hub sender replays corrected minutes after the host clock moves backwards. The production history source previously considered every minute before `MAX(captured_at_ms)` complete. A pre-correction sample can keep that maximum in the future, allowing replay to acknowledge an old minute before corrected samples commit. Ordering by the sample row identifier is also insufficient: the existing upsert preserves the identifier when a corrected timestamp already exists.

## Decision

Store `lastCommittedSampleMs` in the existing `history_state` table in the same transaction as each raw metric, filesystem, sensor, GPU and I/O capture and its one-minute rollup. Process rows use their existing later write path and are not part of hub minute summaries. Capture time can move backwards, including when an existing capture timestamp is replaced. Existing databases without the scalar use their latest raw sample until the next normal insertion establishes it; no schema migration is needed.

Serialize daemon capture through insertion with the existing collector async mutex. Acquire its owned guard before spawning the capture/write task, so cancelled queued callers leave no background waiter. Once capture starts, the owned task keeps the guard until insertion and completion bookkeeping finish, even if its HTTP or sampler caller is cancelled. Release it before collector reconfiguration to preserve the existing lock order. Startup, timer and authorized collection share this path; MCP's live fallback performs no insertion.

Whenever the sender observes a rollback, including across an in-flight acknowledgement, it notifies the source before further replay reads. The production source uses `try_lock` on the same collector guard before establishing its baseline, so an older in-flight capture drains first and live reports keep moving. If the guard is busy, replay returns zero progress and retries. The baseline is a shared in-memory daemon-completion sequence, paired with the capture time of that completed sample. Only a subsequent daemon insertion advances that sequence. A new rollback observation resets the barrier.

Snapshot the completion pair before reading the stored scalar, so a late completion cannot pair a stale database read with a fresh signal. Clamp the scalar to the last completed daemon capture time; a separate CLI/store writer cannot release the daemon barrier or prematurely finish its corrected minute. The production source also waits while that capture time is ahead of its current source clock. Once both barriers pass, only earlier minutes can be sent. Clock catch-up alone cannot release replay. A zero-progress block preserves the sender's replay cursor and existing retries.

Keep the watermark across raw-history retention, so retained minute rollups and ordinary empty gaps remain queryable up to the last committed minute. Do not require a sample in every minute or change the wire protocol, acknowledgements, history retention or collection schedule. The source rollback hook defaults to no work for simulators whose history is already complete; production storage implements the barrier.

## Alternatives rejected

- **Keep the maximum capture time or use insertion identifiers.** A rollback leaves the maximum ahead, and exact-timestamp updates need not get a new row identifier.
- **Use only the current wall clock or live snapshot.** The collector publishes its snapshot before storage commits, so neither proves the corrected sample or rollup is readable.
- **Wait only until a stored capture is no longer in the future.** Clock catch-up can satisfy that condition while the correction is still waiting to commit.
- **Require only a newer database commit generation.** An old capture or a separate CLI writer can commit after the rollback baseline. Draining old daemon captures and requiring a subsequent daemon completion establishes the needed order without another persistent counter.
- **Keep the watermark only in process memory.** A reopened store would lose commit order while a future raw sample remained. A persisted value also survives normal raw-row pruning.
- **Require raw data in each replayed minute.** Empty gaps and minute rollups whose raw samples expired would stop replay indefinitely.

## Consequences

Each sample transaction adds one scalar state-row upsert. Completion bookkeeping adds a brief in-memory mutex acquisition after successful daemon insertion. The existing detail-cadence timestamp is unsuitable because it is not updated on every sample and can itself remain ahead after rollback. A failed insertion advances neither scalar nor daemon completion. A restarted daemon performs its ordinary startup capture before the hub loop begins, so it needs no persisted replay-completion sequence. Old databases remain readable without immediate writes or migration. No existing sample or rollup is deleted, rewritten or skipped by this decision.

## Status

Accepted · 2026-12-26
