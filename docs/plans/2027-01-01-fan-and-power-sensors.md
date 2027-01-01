# Fan speed, fan control and power sensors

**Status:** draft, 2027-01-01. Needs Michel's go. Nothing is built.
**Dev mode:** production. Once approved, tasks run back to back.

## Why

A rising temperature raises the next question: is the fan turning? The [sensors plan](2026-08-16-sensors-recording-plan.md) includes fans, PWM and power as later slices. The types, the database and the hub link already know these kinds (`SensorKind::{Fan, Pwm, Power}`), but no collector produces them.

## Threat sketch

- Entry points: world-readable files under `/sys/class/hwmon`. No new listener, no root, no child process.
- TinyTop reads and never writes. `pwm<N>` is writable by root and controls a real fan, so the collector opens it read-only and nothing in this plan can set it.
- Off by default. Switched off means that no file is opened.

## Scope

1. Read `fan<N>_input` (RPM), `pwm<N>` (0 to 255, shown as percent) and `power<N>_average` or `power<N>_input` (microwatts, shown as watts) on Linux.
2. Show each kind with its own unit. The dashboard's Thermals views treat every reading as °C today, so a fan at 1,200 RPM would be drawn as 1,200 °C.
3. Opt in per chip, in the way `thermal.extraChips` works, because board chips often list unconnected fans and nonsense values.
4. Filter kinds in every place that assumes heat: the Thermals cards and matrix, the sort by headroom, the rolling status list, and the MCP text that promises "temperatures in °C".

**Not in scope:** setting a fan speed, voltages and currents (the sensors plan rules them out), and alerts on a stopped fan (decision 2).

## Design

- No schema change. `sensor_dim.kind` stores the kind, and unknown kinds are already skipped on read.
- `max_c` and `crit_c` stay empty for these kinds. Their names say Celsius, and a fan limit means a minimum.
- New settings block `fans: { "enabled": false, "chips": [] }`, plus the same shape for `power`.

## Tasks

| # | Task | Files | Evidence |
| --- | --- | --- | --- |
| 1 | Make each consumer check the kind before the new kinds exist | `ladder-rules.js`, `app.js`, `mcp.rs` | A mixed fixture: a fan never appears as a temperature |
| 2 | Correct the status list, see below | `ladder-rules.js`, `tests/dashboard-cockpit.test.ts` | A hot reading with the real wire value `temp` appears |
| 3 | Read the three kinds | `tinytop-collectors/src/thermal.rs` | Fixtures with missing labels, 0 RPM, PWM at 0 and 255 |
| 4 | Settings, import and export | `tinytop-store/src/` | Round trip, and an old document keeps its values |
| 5 | Cards for fans and power with their own units | `agent/assets/dashboard/` | Browser check at 1280 and 390 px |
| 6 | Real hardware with a controllable fan | none | Readings compared with the kernel files |

Task 1 comes first, because shipping the collector without it would show wrong temperatures.

**Found while planning:** `deriveStatusAlerts` in `ladder-rules.js` accepts only `kind === "temperature"`, and the daemon sends `"temp"`. Heat therefore never reaches the rolling status list. The tests use the same wrong word, so they pass. Checked at `636ec0e` by calling the function with both values. Webhook alerts use the right word and aren't affected. This can be fixed before the rest of the plan.

## Decisions for Michel

1. Build fans and power together, or fans first? Suggested: fans and PWM first, and power only when one of your machines reports it.
2. Alert when a fan that was turning stops? Suggested: later. Many fans stop on purpose at low load.
