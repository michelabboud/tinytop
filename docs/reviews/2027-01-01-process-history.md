# Process history and accessibility checks

## Browser and screen reader

Chrome 159.0.8154.112 and Orca 46.1 ran on a private Xvfb display with a
private D-Bus session and temporary home. Speech Dispatcher used its dummy
output module. The observations below come from Orca's speech log. No
audible playback or physical GPU measurement was involved.

Run `node scripts/process-ui-qa.mjs` from the repository root with Playwright
available. To repeat the screen reader check, start Orca with a debug log
inside the isolated session, set `PROCESS_QA_HEADED=1` and run the script in
that session. Set `CHROME_BIN` to select the browser executable. The fixture
loads the dashboard assets and replaces startup with direct rendering of
synthetic process data. It exercises the table without live polling or a
daemon.

- A 720 × 900 viewport with compact rows, a seven-digit PID, a long command,
  a four-digit CPU percentage and the GPU column yielded a 647 px table
  inside 647 px of available space. The command retained 214 px.
- Starting from the saved memory view on a CPU-only capture highlighted CPU
  descending. Orca announced the missing memory list and the historical
  CPU warning once each. Five subsequent renders at 500 ms intervals
  generated zero mutations of either status region and no repeated speech.
- Choosing By CPU removed the fallback banner. Focusing the unavailable
  By memory control announced its disabled state and the reason. Moving to
  an unmarked sample cleared the CPU warning.
- The first fixture attempt matched both the CPU button and the table. The
  selector now targets the button. A second run verified layout but audio
  initialization stalled before a complete speech trace. The isolated
  dummy output run produced the complete trace above.

## Collector and history coverage

The regression tests in `process_cpu.rs` cover a busy process, first and
immediate collections, and an exited process. The Linux collector unit tests
cover process start parsing and rejection of a changed identity. The store
test `process_cpu_warning_tracks_the_first_fixed_start_across_history_routes`
covers a missing event, the first of multiple fixed starts, and both history
representations. See [ADR 0066](../adr/0066-process-history.md) for the
boundary and its limitations.

A second review found that changing density could restore a saved memory sort
on a CPU-only capture. The density control now leaves the displayed sort
alone. The Chrome fixture switched to Comfortable and back to Compact at
720 px. The CPU column retained descending sort and its accessibility state.
The GPU table fit 662 available pixels with a 229 px command column.
