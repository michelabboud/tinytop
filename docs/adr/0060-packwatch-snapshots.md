# Opt-in PackWatch snapshots

Accepted for development on December 30, 2026. The telemetry cursor and peer
grants have different purposes and remain independent. The Hub authenticates
each machine on GET /ingest/v1/capabilities and POST /ingest/v1/packwatch.
Both sides must opt in. Use a short-lived upload window, strict bounded local
check summaries and a durable per-enrollment sequence watermark. A retry must
never extend freshness. Restart, clock uncertainty and silence cannot imply
recovery. Only authorized dashboard readers may see current reports. Never
transfer peer reports, targets, commands, credentials or raw errors. Bind local
selection to enrollment and check definitions. Disable reporting on either
side for rollback. Older versions continue sending telemetry.

A compromised reporter could misattribute results. Obtain identity from the
authenticated enrollment. A stalled connection could block local checks.
Keep one independent sender with deadlines and bounded retry. A revoked or
replayed snapshot could mislead an operator. Reject invalid windows and old
sequences and stop showing revoked reports. No control route is added.
