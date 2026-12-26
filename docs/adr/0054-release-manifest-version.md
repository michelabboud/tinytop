# 0054 · Package manager manifests follow public binaries

## Context

A source checkpoint can precede a release by several changes. Homebrew, Scoop and winget need download URLs and hashes for existing assets.

## Decision

Keep VERSION authoritative for source. Record the last checksum sync in packaging/RELEASE_VERSION. Require all package managers to agree with that value. The sync script writes it after generating all manifests. A release operator must check that it equals the released version after sync.

## Alternatives rejected

Advancing package manifests on every source checkpoint would advertise unavailable binaries. Reusing old checksums under a new version would make installations fail.

## Consequences

Source checks and distribution checks can run before release. A successful source check alone cannot establish that a release was distributed.

## Status

Accepted 2026-12-26.
