# Monitoring integration checks

Development checkpoint 0.34.10. The earlier plans were accepted in PRs
14 through 21. No lifecycle or release acceptance is implied.

## Verification

The initial combined Linux workspace run passed 901 tests with five ignored.
The dashboard and installer suite passed 416 tests after updating the settings
manifest, changelog and README links. Strict workspace Clippy passed. Early
parallel builds shared a target and picked up incompatible local libraries.
Integration used a dedicated target. Follow-up checks on the final commit
are recorded in the pull request.

Isolated one-shot Linux probes used a development binary with SHA-256
`68c9f6266cc57097361baf8fb48e27b6d20d5b52d624f16993f4cf2e1234d239`.
Each probe started with a fresh database, checked default-off behavior,
then enabled one source. Two machines reported three and four NVMe
temperatures respectively, matching their kernel readings. A dual-adapter
host returned PWM 88 for both channels. Both RPM files returned
EOPNOTSUPP. The first comparison script stopped at the unsupported file.
A repeat explicitly checked that the daemon omitted both RPM readings.
Fixtures cover zero and nonzero RPM. Live RPM, SATA standby and physical
drive reordering remain unverified. No installed service was changed.

The manual network check identified the latest stable release and correctly
classified this newer source build. Local receiver tests checked OTLP units,
missing readings and cardinality. See [storage measurements](2027-01-01-device-history.md)
for the separate history experiment.

## Review corrections

Independent reviews found conflicting task order, unbounded label identity,
polling timer duplication, stale cached status, a race with revoking daily
checks, and incomplete installer evidence. The implementation now serializes
consent, expires old offers and requires platform-specific installer evidence.
Sensor reviews prompted slot revalidation after hot-plug, distinct cooling
card labels, opaque platform channel IDs and least-headroom alert selection.

Final integration review also found that a long runtime poll interval could
expire drive streaks prematurely, and a stale raw sensor row could survive
the display cache. Use the actual collection period as a lower bound and
expose slow channels only in the timestamped dashboard envelope. Regression
tests include a 60-second poll with 15-second detail settings and an expired
drive row still present in the underlying sample.
