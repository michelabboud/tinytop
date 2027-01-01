# 0067 · Proof of origin for Linux updates

Proposed for qualification. Keep installation disabled.

A digest fetched beside a binary cannot establish who built it. Use GitHub
artifact attestations for the individual uncompressed release binary. Restrict
signing to the tagged release workflow on hosted runners. Bind verification to
the public michelabboud/tinytop repository, .github/workflows/build-binaries.yml,
the exact refs/tags/vX.Y.Z source and its resolved commit. Require GitHub CLI
verification of SLSA build provenance, reject self-hosted signers and compare
the confirmed SHA-256, size and native asset name before any execution.
There is no fallback for a missing tool, unavailable proof or unsupported host.

Keep the existing browser check informational. A future local Linux user service
command must confirm the exact immutable offer including migration and restart
impact before downloading. Refuse a version at or below the installed version
or highest accepted version. Preserve the independently resolved commit in
the confirmation and recheck the source ref before apply. A rollback may
only restore the exact previous journaled installation. Stage privately beside the executable. Refuse links,
wrong owners, package-managed targets and changed offers. Check the verified
binary's version before changing the service.

Journal each boundary durably, stop every writer, verify an independent backup
and retain the old binary. Startup requires a healthy endpoint and fresh sample.
Recovery must stop writers and restore the matching database before restarting
the old service. Preserve the migrated copy and its sidecars for diagnosis.
Never use a journal as authority for arbitrary paths. Fail closed on ambiguity.

Release enablement requires a genuine tagged artifact, tamper rejection,
crash injection at every boundary and a disposable VM upgrade and rollback
with schema change. A synthetic receipt cannot qualify a release.
