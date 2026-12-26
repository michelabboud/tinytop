# 0051 · Create Unix history artifacts with owner-only access

## Context

History can contain host identifiers and process command lines. A permissive umask allows other local accounts to read newly created databases, backups and exports. The December 25 review recorded this as finding 13.

## Decision

Request mode `0700` when creating history, archive, backup and export directories, and mode `0600` when creating their files. The process umask may further restrict these permissions. Create database and backup files before asking SQLite to write into them. SQLite derives its Unix write-ahead log, shared-memory index and rollback journal modes from the database. Export payloads are written to exclusively created private staging files and then renamed into place.

Directory creation preserves existing ancestors, including user-selected shared directories. The creation policy leaves legacy file permissions and ownership as configured by the operator. An existing database's SQLite sidecars continue to inherit that database's permissions. For non-Unix systems, access remains governed by the platform's existing rules.

## Alternatives rejected

A process-wide umask change affects unrelated writes and concurrent tasks. Changing modes after writing can expose contents during creation. Recursively changing existing directories would also affect operator-managed paths.

## Consequences

Private file modes apply even when the destination directory already exists. Operators who need to restrict an existing installation must review its directory, database, SQLite sidecars and old exports and backups. The CLI must use the same directory and file helpers before it creates any history paths. Use a filesystem path after `sqlite://` for a writable Unix database so Rust and SQLite agree on the file being opened.

## Status

Accepted · 2026-12-26
