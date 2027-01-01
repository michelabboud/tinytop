# 0062. Linux drive slots and read-only fans

## Status

Accepted for implementation on 2027-01-01. Hardware qualification is separate.

## Context

Linux can renumber hwmon devices at boot. Serial numbers reveal persistent
hardware identities. Reading SATA temperatures may delay disk spin-down.
Fan RPM and controller duty values have different units from temperatures.

## Decision

Use independent, default-off `driveTemps.nvme` and `driveTemps.sata` options.
Read enabled drives on the detail interval and emit fresh samples only.
Canonicalize the device link and retain only the PCI address, the ATA port
for SATA, and the temperature channel. Drop unsupported layouts instead of
guessing a slot. Read a model for display, never a serial. Group alerts by
slot across temperature channels. Legacy `thermal.extraChips` drivetemp
selection remains available with its original IDs unless the SATA reader
owns that chip.

Require `fans.enabled` and an explicit list of chip names. Read only
`fanN_input` and `pwmN` for values. Preserve zero, store RPM and raw PWM
(0 through 255) and leave Celsius limits empty. A fan may stop intentionally.
The existing typed history and link formats carry these values.

## Alternatives rejected

Scan order can join unrelated histories. A serial or a hash of one tracks
the drive across machines. A single temperature switch would enable disk
reads unexpectedly. Repeating cached values as fresh samples would inflate
history and advance alert counters without observations.

## Consequences

Replacement hardware in the same slot inherits history. Controller or port
renumbering can start a new history. SATA users must choose an interval
compatible with drive sleep. Slow readings are absent between samples.
Power collection needs separate hardware validation.
