# Drive temperatures (NVMe and SATA)

**Status:** Plan approved 2027-01-01. Ready for implementation.
**Dev mode:** production.

## Why

TinyTop shows CPU and GPU heat and leaves out drives. The [sensors plan](2026-08-16-sensors-recording-plan.md) lists `nvme` and `drivetemp` as a later slice, and [ADR 0026](../adr/0026-schema-v5-thermal-sensors-opt-in.md) kept them out of the first one. `thermal.extraChips` can't fill the gap for NVMe. It refuses `nvme` as "already reported elsewhere", although nothing reports it (`tinytop-store/src/thermal_settings.rs`). It does accept `drivetemp`.

## Threat sketch

- Worth protecting: drive identity. A serial number identifies hardware for good.
- Entry points: world-readable files under `/sys/class/hwmon` and `/sys/class/nvme`. No new listener, no root, no child process.
- Rule: a serial number is never stored, shown, exported or logged.
- Off by default. Without either switch or an existing explicit drivetemp opt-in, skip drive readings.

## Scope

1. Read every `temp<N>` of `nvme` and `drivetemp` chips on Linux. Keep the existing limit filter: a limit counts only above 0 and up to 200 °C, because NVMe drivers report 65,261 °C for "no limit".
2. Give each drive an id from its hardware path, for example the PCI address of an NVMe controller. The current id counts chips of one name in scan order. Two NVMe drives are common, and after a reboot they could swap histories without anyone noticing.
3. Label a drive by its device name and model, for example `nvme0n1 · <model>`.
4. Read drives on the slow cadence (`detailIntervalSec`, 60 s by default), not on every tick.
5. Alert per drive. The evaluator keeps the hottest sensor of each chip name (`alert_readings.rs`, `part_of`), so two `nvme` drives would count as one. Key drives by id there and in the matching rule in `ladder-rules.js`.
6. `tinytop doctor` says when SATA disks exist and the `drivetemp` module isn't loaded, with the command that loads it.

**Not in scope:** drive health (SMART), drives on Windows, macOS changes, and new ids for CPU chips. The last one rewrites stored identities and has its own entry in `PROGRESS.md`.

## Design

- No schema change. `sensor_dim` and `sensor_samples` already take these rows, and `SensorKind::Temp` fits.
- New settings block `driveTemps: { "nvme": false, "sata": false }` beside `thermal`, as ADR 0026 decision 2 foresees for later slices. An absent key keeps the stored value on import.
- `nvme` stays refused in `extraChips`, with a message that names the corresponding switch. `drivetemp` stays accepted there and keeps its old ids, so that nobody's history breaks. With the corresponding switch on, drives are read once, under their new ids.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | ADR: drive ids from the hardware path, and the corresponding switch | `docs/adr/` | Review |
| 2 | Scan and read drives on the slow cadence | `tinytop-collectors/src/thermal.rs`, `linux.rs` | Fixture trees: two NVMe drives in both scan orders keep their ids, sentinel limits are dropped, switched off opens no file |
| 3 | Setting, import and export, refusal text | `tinytop-store/src/thermal_settings.rs` | Round trip, and an old document keeps its values |
| 4 | Alerts per drive, in Rust and in the dashboard rules | `alert_readings.rs`, `ladder-rules.js` | Two hot drives give two messages, and the test that compares both lists passes |
| 5 | Dashboard group "Drives", doctor check, guides | `agent/assets/dashboard/`, `main.rs`, `INSTALL.md`, `API.md` | Browser check at 1280 and 390 px |
| 6 | Real hardware: one host with NVMe, one with a SATA disk | none | `tinytop collect --json --sqlite <disposable-configured-URL>`, and the same ids after a reboot |

Order: 1, then 2 and 3, then 4 and 5, then 6.

## Risks

- **Sleeping disks.** The kernel documentation says that reading the temperature [may reset the spin-down timer on some drives](https://docs.kernel.org/hwmon/drivetemp.html). Its workaround is to read less often than twice the spin-down time. Say so beside the switch.
- **SATA paths.** Which part of the path survives a reboot isn't confirmed on hardware yet. Task 6 decides, and the ADR records it.

## Implementation decision

Enable NVMe and SATA independently. Both start off. A SATA read may wake a sleeping disk. Existing explicit drivetemp choices continue to work. When the dedicated reader is enabled it owns the drive to avoid duplicate readings. Show the model without a serial number. Identity follows the slot across scan reordering. Replacement hardware in the same slot can inherit history.
