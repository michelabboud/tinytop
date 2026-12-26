# ADR 0056: Atomic legacy hub ownership and stable command locks

- Status: Accepted for implementation
- Date: 2026-12-26
- Dev mode: production
- Supersedes: legacy adoption and leave decisions in ADR 0050

## Context

Copying a legacy credential and then recording its owner exposes two active
credentials if the process crashes between those writes. Commands that choose a
link before waiting for its lock can also mutate the wrong file after another
command adopts or replaces the link. The daemon previously used the configured
database path while the command line resolved symbolic links.

## Decision

- Adoption writes one atomic `hub-link-owner.json` record identifying the
  database file name in that folder. That database keeps using `hub-link.json`;
  the credential is never copied. Other databases fail closed to their own
  scoped files. An unreadable or malformed owner marker enables no legacy link.
- A legacy leave atomically writes a stopped owner marker. Every database stops
  using the shared credential; the original credential stays available for
  recovery. A scoped leave continues to affect only that database.
- Final join publication, adoption, set and leave take the configured legacy
  lock first, then the canonical scoped lock, including when modifying a legacy
  file. Set and leave compare the selected path and the original registration's
  token, machine ID and name salt after obtaining both locks. They refuse a
  changed selection or credential before any mutation. They
  read and write the exact locked file. Sender certificate saves retain their
  existing single-file lock and never acquire the legacy coordination lock
  after a scoped lock.
- The daemon and command line share a two-path context. Scoped state follows the
  canonical database. Legacy state follows the configured database file name
  with only its parent resolved, preserving the location used by version 0.33
  when the database file is a symlink. Never inherit a legacy hub from the
  symlink target's folder. Resolve the nearest existing parent for a database
  that does not exist yet. Invalid or inaccessible paths fail closed.
- A canonical managed marker takes precedence over every legacy owner record.
  Replacing an adopted link with a new scoped registration and then leaving
  must never reactivate the adopted credential.

## Alternatives rejected (and why)

- A credential copy followed by a marker, in either order, requires recovery
  across two publications. One owner record has no intermediate copied identity.
- Retrying a stale command automatically can apply a user's choice to a newly
  joined hub. A clear retry error preserves that choice for the caller.
- A per-database legacy-leave marker leaves other databases sending under the
  same machine identity while claiming that the machine has left.
- Resolving legacy state beside a symlink's target silently stops an existing
  link or chooses an unrelated hub in that folder. Only scoped state moves to
  the canonical location; the legacy credential stays where it was.

## Consequences

Legacy sharing continues until explicit adoption or leave. Adoption is an
ownership selection, not a token migration. Existing stopped markers and
credential files are retained. Commands in one folder serialize their short
publication steps. The legacy credential path and status remain stable for its
selected owner. Native lock and daemon regression tests establish behavior;
formatting and source checks alone do not establish runtime acceptance.
