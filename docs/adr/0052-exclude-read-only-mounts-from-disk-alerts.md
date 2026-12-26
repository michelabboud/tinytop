# ADR 0052 — Exclude read-only mounts from disk alerts

- **Status:** Accepted
- **Date:** 2026-12-26
- **Amends:** [0047](0047-alert-on-every-disk-and-on-heat.md)

## Context

A full read-only mount can be normal for a macOS disk image or a Linux AppImage mounted with FUSE. The filesystem-type exclusions miss these mounts because the same types can be writable elsewhere. On current macOS versions the startup root can itself be read-only, while the writable startup data lives on a separate APFS mount.

## Decision

Carry the operating system's read-only flag from the existing `sysinfo` storage enumeration into each live filesystem snapshot. The optional JSON property `readOnly` is emitted when true. Older snapshots and filesystem history reconstructed from normalized SQLite rows retain the existing behavior and supply no read-only evidence.

Filter out flagged mounts before choosing a representative per volume. This lets a writable mount count even when the same volume has a shorter read-only alias. The writable APFS mount at `/System/Volumes/Data` represents startup disk usage when there is no writable root mount. Other system mount and image exclusions still apply.

## Alternatives rejected

- **Add more filesystem types or path patterns.** That would suppress alerts on writable mounts that share a type or path pattern with an image.
- **Drop read-only mounts from collection.** Their capacity remains useful for inspecting a host. The capacity threshold needs the flag only when evaluating a fresh sample, so the normalized history and hub formats need no migration.

## Consequences

Read-only mounts retain their capacity telemetry, while webhook disk alerts can use only writable candidates. macOS startup disk alerts on a sealed system identify `/System/Volumes/Data`. The Linux collector adds the flag to its own tab-framed block rows while accepting older rows without it. A remount takes effect at the next filesystem refresh.
