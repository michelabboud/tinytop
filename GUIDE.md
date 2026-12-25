# User Guide

This guide explains how to use TinyTop after it is running.

Open the dashboard:

```text
http://127.0.0.1:4274
```

Start TinyTop:

```bash
./tinytop start
```

`./tinytop start` auto-selects the Rust collector/dashboard daemon when a Rust binary or Cargo is available. Use `TINYTOP_RUNTIME=legacy ./tinytop start` only when you explicitly want the legacy Bun dashboard/collector path.

Use persistent user services:

```bash
./tinytop systemd install --rust
./tinytop systemd start
```

## Layout

The dashboard is organized for quick scanning:

1. Left rail: runtime summary, collector/dashboard version, navigation, Settings button, live status.
2. Top identity strip: host, kernel, distro, uptime.
3. Display controls: theme selection.
4. Operator strip: current Healthy, Warning, Critical, or Stale state, worst offender, last-sample age, and a detail drawer.
5. Overview gauges: CPU, RAM, swap, and load.
6. Optional GPU and CPU thermals panels when the serving daemon reports those readings.
7. History: graph-type nav, range presets, ECharts chart, timeline rail, coverage, and selected sample values.
8. Metric band: load, thread count, root filesystem, runtime.
9. Filesystem and pressure panels.
10. Process table.

## Live Status

The rail status shows the polling state:

- `Live` - polling and rendering current samples.
- `Paused` - polling paused by the user.
- `Error` - latest fetch failed; the inline status message explains the failure.

The operator strip shows:

- `Healthy` - all tracked metrics are below warning thresholds.
- `Warning` - at least one metric crossed its warning threshold.
- `Critical` - at least one metric crossed its critical threshold or the current snapshot fetch failed.
- `Stale` - the latest collector sample is older than the expected polling window.

Click the operator strip or its `Details` button to open the alert detail drawer. It lists the current metric values, warning/critical thresholds, sample age, recent trend, and what changed recently for the worst offender.

The GPU panel appears only when the daemon detects an adapter. It shows each adapter's name, busy percentage, VRAM used/total when the driver reports it, and temperature when the GPU node has a sensor. Busy is the busiest engine, matching Task Manager's rule; it is `—` on the first sample, on NVIDIA proprietary adapters, and wherever the kernel exposes no source. On Linux, fdinfo-derived busy is computed over only the processes the daemon's user can see. The Bun runtime and WSL2 never show the panel.

The Thermals panel is separate from the four overview gauges and appears only when the Rust daemon reports at least one opted-in CPU temperature. Readings are grouped by the kernel's chip name. Each row shows its label, value, and any sane maximum/critical thresholds supplied by the kernel. A row with no usable threshold shows the temperature without a bar; it never treats a missing threshold as zero. The Bun runtime, WSL2, disabled collection, and sensorless hosts show no panel or empty-state message.

The sidebar version line shows the serving runtime and product version, for example `Rust collector/dashboard v0.1.34`. The same identity is available from:

```bash
curl -fsS http://127.0.0.1:4274/api/version
```

## Refresh And Pause

- `Refresh` requests a fresh snapshot immediately.
- `Pause` stops browser polling. The Rust daemon or legacy Bun collector can still continue collecting samples in the background.
- `Resume` restarts browser polling and returns the UI to live updates.

## Confirmation Windows

TinyTop uses in-app confirmation windows for browser UI actions that discard local state. It does not use native browser `alert`, `confirm`, or `prompt` dialogs.

The History `Clear` button asks for confirmation before clearing the samples currently loaded in the browser tab. This does not delete SQLite history, stop the daemon, or change system data.

## Themes

Theme choices are stored in browser `localStorage`:

- Midnight
- Matrix
- Aurora
- Solar
- Ember

Themes affect the browser only. They do not change collection, SQLite, or system state.

## Settings

The Settings dialog opens from the left rail and uses five category tabs so adding a feature does not turn configuration into one long scrolling page:

- **General** contains `This Browser`, `This Daemon`, `Thresholds`, and `Display`. Browser controls set the active theme, graph mode, and history window for the current profile. Daemon controls hold defaults stored in SQLite, including refresh, database budget, process count, **Include container mounts** (off by default, ADR 0038), redaction, thresholds, and visible sections.
- **History** contains the Rust retention ladder (`Tiers`, `Archive`, and `Disk`): L1 raw and L2 one-minute retention, optional L3 five-minute and L4 hourly tiers, process fast-history horizon, archive options, and **Disk guard** controls — filesystem check seconds, **FS change threshold MiB** (default `1024` MiB = 1 GiB; `0` stores every change), **FS heartbeat minutes** (default `15` min), disk check interval, and minimum free GiB. `History hours` / `Rollup days` remain derived compatibility mirrors. Bun shows the runtime-only explanation and saves without `retentionLadder`.
- **Metrics** is present only when the daemon advertises `GET /api/otel/metrics`. It groups the daemon's registry in registry order and offers per-family select-all/none without storing a wildcard.
- **Thermals** is present only when the daemon advertises thermal capability. It contains the opt-in CPU thermal collector and additional CPU hwmon chip allow-list.
- **Advanced** contains the expert OpenTelemetry endpoint/protocol/header-variable/resource controls and the versioned raw settings document.
- **Info** is a read-only reference tab (`Coverage`, `Tiers`, `Services`, `Events`) showing database coverage, retention spans, service status, and the timeline event log (ADR 0035).

If the daemon's newest sample falls more than `max(5 s, 3 × pollIntervalMs)` behind wall-clock time, a visible **Sampler is behind** alert banner appears at the top of the dashboard with the sample age and last tick/maintenance durations, and the sidebar live badge flips to **Stale**.

Every registered metric exports by default. A checked Metrics box therefore means enabled; unchecking it adds the explicit name to `otel.disabledMetrics`. Storing the disabled set makes a metric introduced by a later TinyTop release enabled automatically instead of leaving upgraded hosts in silent shadow state. A disabled name unknown to this build is preserved during save and displayed as **unknown on this version (inert)**, so one fleet document can round-trip through machines running different releases without erasing newer choices.

The first time a browser saves or imports settings, or sends a test alert or export, the dashboard asks for the settings token. Run `tinytop token` on the machine that runs TinyTop and paste the result. The browser remembers it until its site data is cleared.

The Advanced document editor is seeded from `GET /api/settings/export`. **Validate** sends the document to the daemon's existing import dry-run and displays the daemon's authoritative errors or changed keys; the browser deliberately does not duplicate server validation. **Apply** remains disabled until that exact text passes, and editing even one character disables it again, preventing an old verdict from authorizing a document the daemon never checked.

The dialog validates ranges before saving, including the ladder's monotonic tier rules, with the same field-specific messages as the Rust server. It warns about unsaved daemon changes before closing, offers threshold presets, can reset the form back to the loaded daemon values, can stage factory defaults, and shows an effective settings readout. Boolean daemon options, including redaction and enabled dashboard sections, render as compact responsive toggle controls so several options can fit per row on desktop while remaining touch-friendly on narrow screens. Saving daemon defaults uses `PUT /api/settings`. If a save shrinks a horizon or disables a tier/archive, the dialog asks the Rust server for a dry-run first and shows the rows or buckets older than the candidate horizons; an L1 shrink may list `GPU rows deleted`. Disabled tier tables and archive files are reported as retained, not deleted. A browser-local setting wins for that browser; daemon defaults are used when no local override exists.

On the Rust daemon, `Export JSON` downloads a versioned settings document and `Import JSON…` uploads one for a server dry-run before confirmation. The file contains the daemon settings and transfer metadata, never a secret; credentials remain outside settings. Invalid envelopes and settings show the server's validation messages, and retention growth may be refused while disk pressure is active. Shell operators can use `tinytop-agent config export [--out FILE]` and `tinytop-agent config import FILE --dry-run` before applying with `config import FILE`; CLI application records the import but leaves pruning to the daemon's next tick so a second process does not run maintenance beside it.

The Rust-only `OpenTelemetry` settings group controls push export over HTTP/protobuf: enabled, endpoint, interval, service name, resource attributes, and the `headersEnvVar` name. The referenced environment variable contains OTLP request headers such as `authorization=Bearer <token>` and is read by the daemon; header values never enter settings exports. Header values are read when the exporter pipeline is built, so apply a rotated value by toggling export off and on, changing the `otel` settings block, or restarting the daemon. Settings changes are picked up on the exporter's next 5-second tick; an export already in flight (bounded by its 10-second timeout) can delay that tick, so a change is applied within 10 seconds at worst and within 5 seconds when the receiver answers promptly. Changing only the environment does not rebuild an already-running pipeline. An absent `otel` block in an imported version-1 document keeps the daemon's persisted OTel settings. Bun has no exporter.

The Rust-only `CPU thermals` settings group is intentionally opt-in and visibly off by default. Enable it to collect `coretemp` and `k10temp` CPU readings. `Additional hwmon chips` accepts comma- or newline-separated lowercase chip names containing only letters, numbers, and underscores; it is limited to 16 unique names. The group is absent when the server does not advertise a `thermal` settings block, so the Bun runtime cannot accidentally overwrite persisted Rust thermal settings. Disabling thermals removes the snapshot field and stops hardware-monitor discovery rather than recording zeroes.

Browser validation of archive and database paths is advisory; the server validates the authoritative host-native path.

For an operator-managed cold copy, enable both `retentionLadder.archive.queryable` and `retentionLadder.archive.cold`. Completed eligible UTC months land in the configured archive directory (beside the main database when `directory` is empty) as `tinytop-1h-YYYY-MM.csv.gz` plus a `.sha256` sidecar, and a month is exported only once every one of its rows has left the main database. Run `sha256sum -c tinytop-1h-YYYY-MM.csv.gz.sha256` from that directory before copying or restoring a file. The CSV is the cold record; restore tooling should read it as an RFC 4180 document in archive DDL column order. Cold export never removes the queryable SQLite rows, and rows that arrive after their month was exported stay queryable rather than changing the sealed CSV.

## History

History renders CPU, RAM, swap, and load-derived percent values from SQLite-backed collector samples.

The browser hydrates recent samples from SQLite on page load, so refreshing the page should not reset the chart to a single sample.

On the Rust daemon, a red disk-pressure banner means the database filesystem has less free space than `retentionLadder.diskCheck.minFreeBytes`. TinyTop does not delete anything because of the banner: it continues collecting and still permits retention shrinkage, but refuses extending a horizon or enabling a tier/archive until pressure clears. Free disk space or shrink history, then wait for the next configured disk check; restarting the daemon also checks immediately. The timeline records one `diskPressure` marker when a breach begins and one `diskRecovered` marker when it clears.

The default page-load request uses the `Live` range preset. You can switch the browser's loaded range to `15m`, `1h`, `6h`, `24h`, `7d`, `30d`, `90d`, `1y`, or `All`. Live, 15m, and 1h use paged raw snapshots. From 6h up, one `source=auto&limit=10000` request lets the Rust daemon select the finest tier that both holds the range start and fits the response: at defaults, 6h → 1 minute (360 points), 24h → 1 minute (1,440), 7d → 5 minutes (2,016), 30d → 5 minutes (8,640), 90d → 1 hour (2,160), and 1y → 1 hour (8,760). All uses the coarsest tier holding the oldest data; its newest 10,000 hourly buckets span about 416 days, with the archive holding the rest. A long preset is disabled only when no enabled tier holds its start and the archive is not queryable; the tooltip names the controlling ladder setting. If the active preset becomes unavailable, the dashboard refetches the nearest finer preset without changing the saved choice. The browser down-samples only when it needs fewer points to render smoothly. These ranges are read windows, not the database retention period.

The sample count badge shows:

- `N samples` when all samples are visible.
- `N samples / M shown` when the graph has more samples than the current visible window.

## Graph Modes

### Line

Shows each metric as an independent line over time. Use it to compare trends without stacking values.

### Area

Shows stacked filled areas. This emphasizes total pressure across CPU, RAM, swap, and load. Because it is stacked, vertical height is cumulative rather than each line having an independent baseline.

### Bar

Shows stacked bars per timestamp. Bar mode calculates visible capacity from chart width and enforces a minimum bar width. When the visible window is full, new bars enter from the right and older visible bars leave on the left.

### Heatmap

Shows metric/time cells. Stronger color means a higher sampled value. Use it to spot bursts or quiet periods across metrics.

### Treemap

Shows the selected or latest sample as proportional blocks. Use it for a compact current-sample composition view rather than a time series.

## Timeline

The timeline row sits below the chart.

- Choose `Live`, `15m`, `1h`, `6h`, `24h`, `7d`, `30d`, `90d`, `1y`, or `All` to load that timestamp range; presets from `6h` up need the Rust daemon.
- Drag the timeline rail to inspect the nearest loaded sample by timestamp.
- The main gauges and detail panels update to the selected raw sample. Rollup points update the History readout without replacing live filesystem/process detail with aggregate placeholders.
- The position label shows the selected local datetime.
- The coverage card shows oldest/newest samples, database size and budget, each available ladder tier's horizon/count/range, disk pressure, archive status, and the opted-in thermal sensor count/range when the Rust daemon serves those `/api/history/coverage` fields. Thermal coverage never exposes a sensor value. Older runtimes omit the newer portions without breaking the card.
- Timeline markers show daemon starts, settings changes, disk-pressure/recovery transitions, and coverage gaps from `/api/history/markers`.
- Click `Now` beside the rail to return to the newest sample in the loaded range.
- Click `Clear` to empty the current tab's session buffer after confirming.

Keyboard controls on the chart:

- `ArrowLeft` - previous sample
- `ArrowRight` - next sample
- `Home` - oldest available sample
- `End` - return to live

## What Is Persisted

Persisted in SQLite:

- recent host snapshots
- timestamp
- graph metric columns
- typed history tables used to assemble detail views since schema v3; when a value was not recorded, Pressure and Threads/runnable show `—`, and selecting a point in `live`, `15m`, or `1h` renders its processes and filesystems
- daemon dashboard defaults
- one-minute metric rollups in the Rust daemon
- daemon timeline events for starts, settings changes, disk-pressure breaches (`diskPressure`), and recoveries (`diskRecovered`)

SQLite retention:

- The Rust daemon prunes and promotes history according to `retentionLadder`; L1/L2 also derive the saved `retentionHours` and `rollupRetentionDays` compatibility mirrors.
- The Rust daemon reports target DB budget usage from `targetDatabaseBytes`.
- Legacy Bun split mode keeps raw samples until you archive or reset local history.
- `/api/history` query windows limit what is returned to the browser; retention settings control pruning.

Persisted in browser `localStorage`:

- theme
- graph mode
- selected history range
- visible history series
- process table list (by CPU or by memory), filter, PID/CPU/RAM/RSS/Swap/GPU sort, and density
- filesystem system-mount toggle
- last section

Not persisted:

- selected timeline position after page reload
- pause state
- scroll position

## Reading The Numbers

- CPU is calculated from `/proc/stat` deltas.
- RAM and swap come from `/proc/meminfo`.
- Load percent is derived from 1-minute load divided by CPU core count, capped to 100 for overview gauge and chart display.
- Pressure values come from `/proc/pressure/*` when available.
- GPU busy is the busiest engine's percentage over the sampling interval, capped at 100%.
- CPU thermals are degrees Celsius from opted-in hwmon chips. Warning and critical styling is derived only from present kernel `max` and `crit` thresholds; a missing or nonsensical threshold is omitted.
- Per-process GPU percentage is shown only when at least one process row has a value.
- The process table shows one of two lists, chosen with **List: By CPU / By memory** above it. **By CPU** is the table TinyTop always had and is the default. **By memory** ranks by resident memory (RSS) plus swap, so a process that has been pushed out to swap, and shows almost no RSS, is still listed; in that view the RSS and Swap headers are underlined together and read `RSS + SWAP`. The choice is remembered in this browser.
- Each list holds the number of processes set in **Processes** (Settings → General → Daemon). The counter at the top right (`12 / 12 rows`) counts the list on screen, with the search filter applied on the left of the slash.
- Choosing a list shows it in its own rank order. Clicking a column header then sorts inside that list; choosing the list again returns to its rank order.
- **Swap** is the process's swapped-out memory. `0 B` is a measured zero; `—` means it is not known (a kernel thread, a process that exited during the read, a platform without per-process swap, or a capture recorded before this was measured).
- **Per-process CPU recorded before 0.15.1 is wrong** (almost always 0, occasionally several times too high), so the By CPU order of a past sample from an older version means nothing; its memory figures are right. Nothing on screen marks those samples yet.
- The same choice applies when you scrub the timeline to a past sample. A capture recorded before TinyTop kept the memory list has none: the table then shows that capture by CPU, **By memory** is unavailable, and a sentence above the table says so. The legacy Bun runtime never records the memory list or swap, so it always shows that sentence.
- In the Rust daemon, filesystem and process data come from Rust crates instead of shelling out.
- Process detail rows include parent PID and start time when the active collector can provide them. The copy command uses a redacted command string to avoid copying obvious token/password values.
- In legacy Bun mode, filesystem capacity comes from `df` and process rows come from `ps`.

## Refresh Behavior

On page load:

1. The browser requests runtime identity from `/api/version`.
2. The browser requests recent raw history from `/api/history` or rollup points from `/api/history/points`, depending on the selected range.
3. It requests timeline markers from `/api/history/markers`.
4. It fills the chart and timeline from SQLite-backed samples or rollup points in the selected timestamp range.
5. It requests the latest snapshot from `/api/snapshot`.
6. It starts polling every 1500 ms.

The daemon's own collection tick is `pollIntervalMs`; filesystems are re-checked every `detailIntervalSec` (default 60 seconds), and the Filesystem panel shows `as of hh:mm:ss` when its rows are older than one poll. The **Processes** field (Settings → General → Daemon; default `12`, allowed `1`–`50`) is the length of each of the two process lists a sample keeps, the top N by CPU and the top N by memory (RSS plus swap), both in the live table and in history; a process in both lists is stored once, so a sample holds between N and 2N processes. A saved count applies on the daemon's next collection tick. Raising it stores proportionally more process-history rows; an install that already has saved settings keeps its saved count when TinyTop is upgraded, so raise it there by hand.

If history is unavailable, the dashboard still works from live polling, but the chart starts with newly collected samples.

## Privacy And Safety

The dashboard is local by default. It binds to `127.0.0.1`, reads local system telemetry, and writes local SQLite history. Nothing leaves the box by default. The only outbound path is the OpenTelemetry export, which is off by default; after the operator enables it in the Settings dialog or with `config import`, it sends the §12 system metrics (never process names, settings, or header values) to the endpoint the operator configures.
