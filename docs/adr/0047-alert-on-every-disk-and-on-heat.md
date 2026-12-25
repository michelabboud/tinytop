# ADR 0047: Alert on every disk and on heat

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amends:** [0041](0041-optional-local-threshold-webhook-alerts.md) (what is watched, the payload, and how a tick is delivered)

## Context

Webhook alerts watched CPU, memory, load, pressure and the filesystem mounted at `/`. A full data disk went unreported, and on Windows, where nothing is mounted at `/`, no disk was watched at all. Temperatures were collected and shown in red on the dashboard, but never sent.

## Decision

1. **Every disk, one reading per volume.** Each volume is compared with the existing `diskCritical` threshold. Mounts that the dashboard treats as system mounts are left out, and so are read-only images (`iso9660`, `udf`, `cdfs`, `erofs`, `cramfs`) and macOS system volumes, which share the space of `/`. A volume that is mounted more than once counts once, under its shortest path.
2. **Heat, one reading per chip.** For each chip, the temperature sensor closest to its limit is watched. The limit is the sensor's own critical value, else its maximum plus 10 °C, else the dashboard's limit for that kind of part. Readings of 0 °C or below and above 150 °C are ignored. A GPU adapter that reports its own temperature alerts at 92 °C. All of these are the limits at which the dashboard already turns red.
3. **State per resource.** Consecutive samples, cooldown and recovery are tracked for each disk, chip and adapter, so one full disk doesn't silence another. State for a resource that is gone is dropped after an hour, or after the cooldown if that is longer.
4. **Payload additions.** `resource` names the mount, chip or adapter, `sensor` names the hottest sensor, and `unit` is `%` or `°C`; a test message has none. `metric` stays `disk` for disks and is `temperature` for heat. Existing fields keep their meaning.
5. **One delivery task per tick.** Messages from one tick are sent one after another in a single task. The limit of four deliveries in flight now counts ticks, so many disks or sensors crossing together no longer lose messages.
6. **A switch each.** `alerts.disks` (default on) and `alerts.temperature` (default off) decide whether these are watched. Temperature starts off because its limits can't be adjusted and some machines reach them in normal use: a laptop GPU at 92 °C, or a processor that is designed to run at its limit. Settings saved by 0.32.2 or earlier get the same defaults. With `alerts.disks` off no disk is watched, not even `/`. Chip sensors also need the existing thermals switch, because they are only read while it is on; GPU adapter temperatures are always collected. State of a metric that is switched off is dropped.

## Alternatives rejected

- **One threshold for all temperatures.** 85 °C is normal for a processor and too hot for a drive.
- **One message per sensor.** The cores of a hot processor cross their limits together and would send a dozen messages.
- **A list of disks to watch in the settings.** It adds a control for something the thresholds and cooldown already bound. It can follow if someone needs it.
- **Only the existing switches.** Then the one way to silence a machine that runs hot by design would be to turn off all alerts, or thermals and its panel.
- **Adjustable temperature limits.** They would need one per kind of part to be useful. They can follow; the switch already ends unwanted messages.

## Consequences

- With alerts already on, new messages can arrive after the upgrade, for disks other than `/` that were full before it. Temperature messages arrive only once someone turns them on.
- Messages about disks now contain the mount path, and messages about heat the chip or adapter name.
- The mount and sensor rules exist in Rust and in JavaScript. A Rust test reads `ladder-rules.js` and fails when they differ.
