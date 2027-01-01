# 0065 · Reserve the SQLite writer before migrating history

## Status

Accepted 2027-01-01. Extends [0037](0037-a-capture-with-no-ranks-is-read-as-a-cpu-list.md). Schema version 8 stays unchanged.

## Context

Two agent starts may read the same old schema. One can then publish a
backup or rebuild a table while the other still plans to do the same.
A deferred transaction also lets a reader discover a competing writer
after it has made decisions about the file.

## Decision

Take `BEGIN IMMEDIATE` before deciding which tables to create or change.
Each step rereads `user_version` under that reservation. If another opener
finished the step, skip it and continue the chain. Refuse unexpected older
or unsupported versions. Reapplying current DDL requires the current version.

The v0 and v6 rebuilds reserve the writer through row counts, backup verification,
publication and schema commit. A separate read-only connection opens the
same canonical database for `VACUUM INTO`. SQLite requires that operation
outside a transaction, and the writer pool has just one connection.
The existing backup checks, no-overwrite publication and recovery rules remain.

The v0 compaction still runs after commit. Before recording its outcome, reread
the pending audit under the writer reservation. Preserve a completed audit
and insert at most one marker for this particular transition.

## Alternatives rejected

A process-local mutex cannot coordinate a daemon and a command-line invocation.
Blind retries can replay an already completed rebuild. Treating a pre-existing
backup as proof of success could reuse a stale file from a failed migration.

## Consequences

Other writers may wait through a backup and reach their busy timeout.
The operator can retry after the first writer finishes. Two openers can
both compact the file while recovering a pending audit, but the first completed
audit wins. A failed rebuild can still leave a verified backup for recovery.
No data format changes. Small captures from the unreleased 0.13.0 writer
remain indistinguishable from older CPU-only lists at the same row count.
The existing guard rejects captures above the historical maximum of 50.
