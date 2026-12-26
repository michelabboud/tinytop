# ADR 0050: Hub recovery and database-owned links

- Status: Accepted for implementation
- Date: 2026-12-26
- Dev mode: production

## Context

The sender follows a hub's history cursor. A clock rollback can therefore put new
samples behind that cursor, while three consecutive damaged minutes can hold all
later history. Link and status files currently belong to a folder rather than a
database. Windows registers Ctrl+C too late and inherits credential permissions.

## Decision

- Detect backwards movement of the source clock. Keep an independent replay
  position from the rolled-back minute until it catches the hub's acknowledged
  position; do not change the wire protocol or the local history.
- Keep refused minutes pending while probing later history at the existing slow
  retry interval. Only an accepted later minute can count them as omitted. Show
  the omission count and log it; a hub refusing all history advances no cursor.
  Bound the refusal record without forgetting its count or last position. Probe
  the oldest minute first, so a hub upgrade retries every pending minute.
- Use `<database>.hub-link.json` and `<database>.hub-link-status.json` for new
  links. The legacy file cannot identify its database: preserve its existing
  shared behavior and report that ambiguity until the owner runs `hub adopt`
  with the intended database. Under the legacy lock, that command copies the
  link into its own file and records the explicit owner. Preserve the legacy
  file. A per-database marker prevents leaving from resurrecting the old link.
- Register Windows Ctrl+C synchronously before readiness is printed.
- Apply Windows owner-only access rules before writing credential bytes and
  tighten existing credential files before reading them. Share the protection
  helper between hub links and settings tokens; do not invoke a shell or add a
  dependency. Fail closed if protection cannot be applied.
  The small Windows-only module uses `CreateFileW`, `SetSecurityInfo` and a
  protected `OWNER RIGHTS` access list. It verifies the actual list through the
  same open handle, refuses reparse points, and frees each native allocation
  exactly once. Signatures and ownership were checked against Microsoft's
  [CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew),
  [SetSecurityInfo](https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-setsecurityinfo),
  [SID strings](https://learn.microsoft.com/en-us/windows/win32/secauthz/sid-strings)
  and [descriptor conversion](https://learn.microsoft.com/en-us/windows/win32/api/sddl/nf-sddl-convertstringsecuritydescriptortosecuritydescriptorw)
  documentation. This isolates unsafe code rather than adding a dependency to
  the mirrored protocol crate.

## Alternatives rejected (and why)

- Resetting the hub cursor after a rollback requires a new protocol and can erase
  the hub's knowledge of later history. Replaying existing minute blocks keeps
  compatibility.
- Skipping after a refusal count alone silently loses history when an older hub
  refuses the whole format. Acceptance of later data remains the prerequisite.
- Renaming or deleting the legacy link destroys a useful recovery artifact.
  Unconditional legacy fallback gives every database the same identity again.
- Inherited Windows permissions are unsafe when an operator selects a shared
  data folder. Post-write permission changes expose credential bytes briefly.

## Consequences

The operator explicitly identifies the legacy link's database; the former file
cannot identify which database was intended. Other databases need their own
join. Legacy links continue to behave as before until adoption, and status
reports that they are shared. Clock corrections can replay minutes already held by the hub;
the protocol's existing replacement semantics must remain compatible. Native
Windows ACL and signal tests require Windows; Linux checks cannot establish that
runtime acceptance. The coordinator owns mirrored crate/version coordination,
full builds, independent review and release qualification.
