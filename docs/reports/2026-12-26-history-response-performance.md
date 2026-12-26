# History response performance · 2026-12-26

## Scope and result

The running Rust daemon reports version `0.33.0`. Its raw history responses contain no sensor readings on this host, so omitting sensors cannot reduce their present size. The additive `includeSensors=false` request option targets clients on hosts that do have stored sensor readings. Default history requests and the dashboard retain their readings.

This work measures aggregate live behavior without modifying the service, plus adds a bounded synthetic profile of the actual candidate HTTP handler. It does not claim a reduction in live collection CPU or database work: the store still assembles sensor rows before the response-local omission.

Source baseline: `0d13a9d` on `feature/034-readiness`, with the coordinator's concurrent changes preserved. This report covers the history parameter and handler hunks in `writer.rs`, their contract tests, the history section of `docs/guides/API.md`, and [the sensor omission decision](../adr/0053-explicit-sensor-omission-from-history-responses.md).

## Live aggregate baseline

Admission measurement before sampling: 28 logical CPUs, one-minute load `14.22` (factor `0.508`), available memory `55,547 MiB`, working filesystem `48 GiB` available, `/dev/shm` `524 KiB` used. No build, install, migration, service restart, setting write, raw database access or collection request was performed.

The existing `tinytop` process, PID `1978384`, was sampled by reading only its user and system CPU tick counters from `/proc/<pid>/stat`. Six five-second intervals took `30.006 s` in total. CPU use was `2.65 CPU s`, or `8.832%` of one core. The interval estimates were `8.6%, 7.0%, 7.8%, 10.0%, 11.0%, 8.6%`; these are aggregate process activity, not a function-level attribution or an exclusive collector benchmark. The process and the host's other workloads kept running normally.

One subsequent aggregate context reading reported `34` threads, `58,584 KiB` resident/high-water memory, `1,500 ms` polling, a `106 ms` last collection tick, a `119 ms` last maintenance iteration and `0 ms` sampler lag. The two durations are last observed iterations, not averages or percentiles.

Three sequential HTTP reads used a fixed inclusive 300-second time range and `limit=120`. Both `sinceMs` and `untilMs` were supplied so an empty response could not trigger the route's existing first-use collection/backfill. Each response was capped at `4,000,000` bytes by the measurement script; only counts and timings were printed. No host identity, paths, process names, command lines or telemetry values were retained.

| Read | Samples | Sensor readings | Response bytes | End-to-end local HTTP time |
| --- | ---: | ---: | ---: | ---: |
| 1 | 120 | 0 | 2,786,744 | 207.889 ms |
| 2 | 120 | 0 | 2,786,744 | 73.566 ms |
| 3 | 120 | 0 | 2,786,744 | 65.052 ms |

The first-read difference is observed, not attributed to a particular cache. Three reads do not establish a latency distribution. A no-sensor opt-out has zero removable sensor bytes on this host; the payload's other fields are outside this change.

## Candidate contract

`GET /api/history` and the legacy `GET /history` accept `includeSensors=false` or `include_sensors=false`. Omitted or `true` preserves the existing payload. Explicit `false` omits the `sensors` key from every response snapshot through the existing empty-vector serialization behavior; every other snapshot field and stored reading remains unchanged. The existing typed extractor rejects malformed booleans and duplicate spellings with HTTP `400`.

The dashboard does not opt out: history scrubbing uses its historic thermal readings. The sensor detail endpoint, exports, collection, database assembly and retention are unchanged. No storage migration, direct dependency or persistent setting was introduced.

## Synthetic before/after profile

`writer::tests::history_sensor_payload_profile` exercises the real in-process HTTP router against a temporary database created by the existing test harness. It creates `120` captures with `32` wholly synthetic temperature sensors each (`3,840` readings), plus the harness's small synthetic host, filesystem and process fixture. No native collection occurs. The requested range is exactly `2000..180500` at `1500 ms` cadence, excluding the no-sensor seed sample.

The profile warms both default and `includeSensors=false` requests once, then alternates seven measured responses of each variant. It reports complete response bytes, their percentage reduction and each variant's median handler/body time. That time includes settings/database assembly, response projection and JSON encoding, but excludes TCP, browser parsing and rendering. The default response is the compatible before comparison; the explicit opt-out is the after comparison. This measures the optional response behavior on the same candidate, not two different binaries.

The [Linux QA job](https://github.com/michelabboud/tinytop/actions/runs/51958915954/job/160647459544) for `071467b` measured 680,701 bytes by default and 144,061 bytes with omission (78.84% smaller). Median handler times were 68.890 ms and 46.378 ms. The isolated profile passed even though the workspace test build failed on a missing test import. The profile is ignored by normal test runs to avoid routine performance work. Run it explicitly after candidate compilation:

```bash
cargo test --manifest-path agent/Cargo.toml -p tinytop history_sensor_payload_profile -- --ignored --nocapture
```

The exact aggregate output should be appended to this report before claiming measured candidate payload or latency improvement. Do not transfer the live zero-sensor baseline to this synthetic dataset or describe the response opt-out as a collector CPU optimization.

## Verification matrix

| Changed behavior | Check | Worker result |
| --- | --- | --- |
| Default/explicit-true compatibility, both route spellings, both false parameter spellings, all other fields equal, stored sensor readings retained | `history_sensor_omission_is_explicit_and_preserves_stored_readings` | Added; runtime execution belongs to coordinator |
| Invalid values, duplicate canonical parameters and mixed canonical/alias duplicates | `history_sensor_omission_rejects_invalid_and_duplicate_booleans` | Added; runtime execution belongs to coordinator |
| Actual response bytes and handler/body duration for synthetic sensors | Explicit ignored `history_sensor_payload_profile` | Measured on Linux at 071467b |
| Whitespace errors in the shared candidate | `git diff --check` | Exit `0` after this worker's code/API edits |
| Rust parse/format check of the shared handler file | `rustfmt --edition 2024 --check agent/crates/tinytop-agent/src/writer.rs` | Latest check exit `0`; this does not compile the candidate |
| Existing history routes and independent batch/release review | Integrated candidate checks | Coordinator-owned; no pass claimed here |

An initial formatting check exited `1`, identifying the new history test's line wrapping and a concurrent Windows shutdown hunk. The next read showed those shared-file changes formatted, and the fresh check exited `0`. The worker's attempted formatting-only patch made no edit because the expected unformatted text was already absent. No test failure was erased or relabeled as a pass.

Focused contract command after candidate compilation:

```bash
cargo test --manifest-path agent/Cargo.toml -p tinytop history_sensor_omission
```

No long-running process was started. No cleanup or deletion was performed, and no private response body was written to disk. This worker made no commit, tag or push; those remain coordinator-owned.
