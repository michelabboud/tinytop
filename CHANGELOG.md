# Changelog

## 0.34.11 (development)

- Serve the dashboard under a configured path and preserve it in service definitions.
- Read legacy Apple fan RPM on Linux when explicitly selected.
- Guard old history migrations and process identity. Improve process settings,
  history reliability, compact tables and announcements.
- Report and retry declined Hub history without silently discarding samples.
- Request artifact provenance during tagged binary publication. Installation stays disabled.

## 0.34.10 - Hardware monitoring and release checks

- Choose NVMe and SATA temperatures independently on Linux. Both default to off. SATA temperature reads can interrupt drive standby.
- Display fan speed and PWM duty on selected chips without changing their settings. Drive alerts use the channel closest to its critical limit.
- Existing OTLP exporters gain up to 64 points per export for available temperature and GPU readings. Individual sensor channels are optional.
- Run `tinytop update check` or use the local dashboard to check GitHub for stable releases. Daily checks require local opt-in. No installation or restart occurs.

## 0.34.9 - Local PackWatch recovery

- Preview and observe one opted-in Linux user service. A separately armed policy can start it after sustained local failure. Inspect decisions and turn recovery off before maintenance.

## 0.34.8 - Optional PackWatch reporting

- Preview and select local checks to report to an enrolled Hub. Reporting is off by default and grants no peer access.

## 0.34.7 - PackWatch qualification

- Exercise PackWatch on native runners and document separate release, private site and local recovery checks.

## 0.34.6 - Settings focus and validation

- Keep the keyboard destination visible when leaving More or opening PackWatch in a short window.
- Show the allowed refresh interval beside the field and return to it on an invalid save.

## 0.34.5 - PackWatch dashboard workflows

- Jump directly to PackWatch from Settings, follow the first-check guide and see when a snapshot needs refreshing.
- Restore focus after authorization, distinguish browser preferences from daemon edits and give touch controls more room.

## 0.34.4 - Windows shutdown verification

- Match the headless readiness message in the Windows console check. An explicitly enabled PackWatch peer listener can operate while the dashboard is off.

## 0.34.3 - PackWatch development checkpoint

- Add optional watchdog-only and combined profiles, local process, service and HTTP checks, durable incidents and ordered webhook retries.
- Pair explicit LAN peers with mutual TLS. Share selected check results and detect stale observations without relying on the Hub.
- Inspect health with the CLI or a token-protected dashboard panel. Existing installations start with monitoring only.

## 0.34.2 - Design checkpoint

- Document the PackWatch rollout and provide a self-contained failure simulator. The agent still runs its existing monitoring profiles.

## 0.34.1 - Development checkpoint

- Reconcile the backlog against the 0.34.0 release and record distribution status. No collector behavior changed.

## 0.34.0 - 2026-12-26

- **HTTP change** — Immediate collection now requires the settings token. The dashboard asks again after a reload.
- Navigate the cockpit on small screens, omit sensor details from history on request and skip disk alerts on read-only mounts.
- New Unix data files are private. Verified backups require hard-link support. Existing permissions stay unchanged.
- Hub links now follow the history database. Pending clock corrections survive sender restarts. See the hub guide before adopting an older shared link.

## 0.33.2 - Development checkpoint

- Keep pending clock corrections across daemon restarts and reporting preference changes. The private hub link records outstanding minutes until acknowledged.

## 0.33.1 - Development checkpoint

- Map the five release binaries for cargo-binstall and isolate Windows path tests. Track verified binary versions separately from source checkpoints.
- Add hub instructions to the embedded guide and skill.
- The cockpit stacks panels on small screens, wraps its controls and supports swiping between slides.
- **HTTP clients** must send the settings token for `GET /snapshot/collect`. The dashboard asks again after a page reload. Empty history requests return an empty list and never collect a sample.
- Use `includeSensors=false` to reduce raw history payloads. The default includes captured sensors. Disk alerts skip read-only mounts.
- New Unix data files are private. Verified SQLite backups and migration copies require hard-link support. Existing permissions stay unchanged.
- New hub joins use database-specific links. Review the hub guide before adopting a legacy shared link. Windows uses owner-only credential files.

## 0.33.0 - 2026-12-26

A security and alerting release: settings changes over HTTP need a token, the listener checks who is calling, and credentials can only come from `TINYTOP_*` variables. Alerts now cover every disk and, if you want, heat. A machine can also report to a TinyTop hub. Read the three **Breaking** entries before you update.

- **Breaking: credential settings only accept `TINYTOP_*` variable names (ADR 0044).** `alerts.headersEnvVar`, `otel.headersEnvVar`, `export.s3AccessKeyEnv`, `export.s3SigningKeyEnv` and `export.azureSasEnv` must match `^TINYTOP_[A-Z0-9_]+$`. If you saved another name, the daemon starts with the default name instead and says so once in its log. Until the variable with the new name is set, S3 and Azure exports fail and name it, while alerts and OpenTelemetry metrics are sent without their headers; the alert and OpenTelemetry status lines in Settings say so. Copy the value to a `TINYTOP_` variable in the daemon's environment and save that name in Settings.
- **Breaking behind a reverse proxy: the loopback listener checks `Host` (ADR 0044).** Requests must name `localhost`, a `127.x` address or `[::1]`, and a write that carries an `Origin` must come from one of those too. If you open the dashboard through a proxy, list its public name with the new `--allowed-host NAME` or `TINYTOP_ALLOWED_HOSTS=name1,name2`. Without that, saving settings is refused whatever `Host` the proxy sends, because the browser's `Origin` carries the public name; reading keeps working if the proxy sends the upstream address as `Host`. `--allow-remote` skips the check, as before.
- **Breaking: changing settings over HTTP needs a token (ADR 0046).** `PUT /api/settings`, `POST /api/settings/import`, `POST /api/alerts/test` and `POST /api/export/test` answer `401` without an `X-TinyTop-Token` header. The new `tinytop token` command prints the token, which the daemon creates beside its database on first start, and `tinytop token --header | curl -H @- …` sends it without showing it in the process list. The dashboard asks for it once per browser. If the daemon has no usable token, for example because the file cannot be written or the database is in memory, these requests answer `503` with the reason instead. Reading, `/mcp`, and `tinytop config` and `tinytop mode` on the command line work as before.
- **Webhook alerts cover every disk and, if you turn it on, heat (ADR 0047).** Before, only the filesystem mounted at `/` was checked, so other disks, and every disk on Windows, never sent an alert. Now each volume is checked against the disk threshold, and with the new `alerts.temperature` switch each chip and GPU against its own temperature limit (sensors need thermals switched on). The switch is off by default, because some machines run at their limit in normal use; `alerts.disks` (on by default) turns the disk alerts off. Both are in Settings → General. Each one has its own cooldown and recovery message. Payloads gain `resource`, `sensor` and `unit`, and disk messages now name the mount. If alerts are already on, expect new messages for disks that are full today.
- **Fixed: saved temperatures can be read back.** With thermals on, every reading was stored but history always returned an empty list. `/api/history` samples and `jsonl`/`json`/`toml` exports now carry `sensors`, and there is a new `GET /api/history/sensors` route and `get_history_sensors` MCP tool. Readings already in the database show up as well, except for sensor kinds that a newer version stored and this one does not know; those are left out and counted instead of failing the request. The CSV export keeps its columns.
- **Fixed: "Redact by default" now redacts (ADR 0045).** The setting was saved but had no effect. While it is on, passwords, tokens, API keys, `Authorization` values, URL and `curl -u` logins, and the password options of `mysql`, `redis-cli` and `sshpass` in process command lines are replaced with `[redacted]` in the API, MCP results and exports, including for history that was stored earlier. It is still off by default, and the database keeps the original command lines. Redaction works on patterns, so treat it as a safety net.
- **Report to a hub (`tinytop hub join|status|set|leave`, `tinytop-link`, `hub_link.rs`).** A machine can send its telemetry to a hub that collects from several machines. Off until you join with a line from the hub. Live numbers every few seconds, finished minutes from SQLite, and the missing ones after a break. Program names are off by default, command lines are never sent. No new port, no schema change. If the hub refuses the history, nothing of it is skipped and `hub status` says why. See `docs/guides/HUB.md` and ADR 0048.
- **Processes have a `name`.** Live snapshots (`/api/snapshot`, `collect --json`, MCP) carry the executable's file name beside the command line, also when its path holds spaces. Stored history does not keep it.
- **Releases publish `tinytop-link` too.** `scripts/publish-crates.sh` publishes the crates with dependencies first, skips versions that are already on crates.io, and stops before the first one if a skipped crate has changed.
- **Fixed: a stop right after the start is clean.** The daemon said that it runs a moment before it listened for `SIGTERM` and Ctrl+C. A stop in that moment ended it without the clean shutdown.

## 0.32.2 - 2026-12-13

Security dependency refresh (`serde_json 1.0.150 → 1.0.157`), full **native macOS QA suite** (Apple Silicon + Intel), cross-platform Rust workspace test portability fixes, and **Node 24 / Node.js LTS** GitHub Actions modernization.

- **Security dependency update (`agent/Cargo.toml`, `agent/Cargo.lock`).** Updated `serde_json` (`1.0.150` → `1.0.157`) resolving `RUSTSEC-2026-0649`, `RUSTSEC-2026-0650`, and `RUSTSEC-2026-0659` (`cargo audit` clean with `0` vulnerabilities).

- **Full macOS QA workflow (`.github/workflows/macos-qa.yml`, `scripts/macos-export-qa.py`, `scripts/macos-ui-qa.mjs`).** Added an on-demand, weekly, and PR-triggered macOS QA workflow running natively on both Apple Silicon (`macos-15`) and Intel (`macos-15-intel`), exercising the full Rust workspace tests, release build, `npm test`, `launchd` plist validation (including `--headless`), 55 Local/S3 SigV4/Azure Blob/SCP/headless/mode CLI checks, and 129 Playwright browser checks with screenshots across every theme, layout, Settings tab, and export form.
- **Cross-platform collector & workspace test fixes (`macos.rs`, `windows.rs`, `writer.rs`, `cli_db.rs`, `migration_v1.rs`, `archive.rs`, `serve_contract.rs`, `history_assembly.rs`).** Added `configure_calls()` to `MacOsCollector` and `WindowsCollector` so `cargo test --workspace` compiles and passes natively on macOS and Windows; made snapshot tests platform-aware for Linux-only `/proc/stat` `cpu.times` and GPU-bearing macOS/Windows hosts; canonicalized temp dirs for macOS `/var` → `/private/var` symlinks; closed SQLite pools explicitly before post-`VACUUM` file-size checks; and widened parallel CI timing budgets.
- **GitHub Actions Node 24 & latest Node.js LTS (`build-binaries.yml`, `macos-qa.yml`).** Upgraded all workflow actions to Node 24 runtimes (`actions/checkout@v7`, `actions/upload-artifact@v7`, `actions/download-artifact@v8`, `actions/setup-node@v7` with `node-version: "lts/*"`), eliminating Node 20 deprecation warnings.

## 0.32.1 - 2026-12-06

Full **CLI ↔ GUI settings parity**: added **File & Remote Auto-Export (Local · S3 · Azure · SCP)** and **Runtime Mode** controls directly into the web dashboard Settings dialog, plus a live **Export now (test)** button (`POST /api/export/test`).

- **File & Remote Auto-Export in GUI (`Settings → Advanced → Export`).** Added every `export.*` SQLite setting (`enabled`, `destination`, `format`, `compression`, `intervalSec`, `windowSec`, `prefix`, Local directory, S3 endpoint/region/bucket/access-key env/signing-key env/path-style, Azure account/container/SAS env, SCP target/port/identity file) with automatic destination-aware field switching, client-side validation mirroring Rust's `ExportSettings::validate()`, full ADR 0034 save-manifest integrity coverage, and secret-free env-var-only credential handling.
- **Runtime Mode selector in GUI (`Settings → General → Daemon → Interfaces & API`).** Added the `Runtime mode` dropdown (`full`, `dashboard-only`, `api-only`, `headless`) synced 1:1 with `tinytop mode` and SQLite.
- **Live test export endpoint (`POST /api/export/test`).** Added an **Export now (test)** button in `Settings → Advanced → Export` that runs one immediate export against the saved Local/S3/Azure/SCP configuration and reports the exact receipt (destination, location, sample count, byte size) or sanitized error inline.

## 0.32.0 - 2026-12-06

Added **True Headless Mode**, **instant runtime mode switching (`tinytop mode`)**, **CLI-managed SQLite configuration (`tinytop config show|get|set|export`)**, and **scheduled + one-shot telemetry auto-export** to Local, S3-compatible object storage, Azure Blob Storage, and SCP with JSON/JSONL/TOML/CSV + optional gzip compression — all with **zero new external crate dependencies**.

- **True Headless Mode (`--headless`, `TINYTOP_HEADLESS=1`, `tinytop service install --headless`, or persisted `settings.mode = "headless"`).** Runs native telemetry collection, tiered SQLite history, maintenance, webhook alerts, OTLP export, and scheduled auto-export while binding **zero TCP ports**.
- **Runtime Mode Switching (`tinytop mode [full|dashboard-only|api-only|headless] [--no-restart] [--json]`).** Switch any existing TinyTop installation cleanly between `full`, `dashboard-only`, `api-only`, and `headless` modes without losing `history.sqlite`. Persists `mode` + synchronized `interfaces` in SQLite, records a `SettingsChange` history marker, and automatically restarts the installed background service (`systemd --user`, `launchd`, or Windows Scheduled Task) unless `--no-restart` is passed.
- **CLI Config Managing SQLite (Single Source of Truth).** Extended `tinytop config` with `show [--format json|toml]`, `get <key.path> [--json]`, `set <key.path> <value> [--json]`, and `export [--format json|toml] [--out FILE]` — validating every write against `DashboardSettings::validate()` and storing everything directly in SQLite (`history.sqlite`) with zero competing config files.
- **One-Shot & Scheduled File/Remote Auto-Export (`tinytop export`, `exporter.rs`, `export_settings.rs`).**
  - **Formats & Compression:** `jsonl`, `json`, `toml` (deterministic encoder), and `csv` with `none` or `gzip` compression (reusing existing `flate2`).
  - **Destinations (secret-free SQLite config — credentials live strictly in env vars or `ssh-agent`):**
    - `local`: atomic temp-file + rename into `{localDir}/{prefix}/{hostname}/{YYYY-MM-DD}/tinytop-{HHMMSS}.{ext}[.gz]`
    - `s3`: S3-compatible `PUT` (AWS S3, Cloudflare R2, MinIO, Backblaze B2) signed with pure RFC-2104 HMAC-SHA256 AWS SigV4 over existing `reqwest` + `sha2` (`TINYTOP_S3_ACCESS_KEY_ID` + `TINYTOP_S3_SECRET_ACCESS_KEY`)
    - `azure`: Azure Blob `PUT` with `x-ms-blob-type: BlockBlob` + SAS token from `TINYTOP_AZURE_BLOB_SAS`
    - `scp`: native host `scp` executed via argument array (`-B -q -o BatchMode=yes -P <port> [--]`, never shell interpolation) using host SSH keys / `ssh-agent`
  - **Live-reloaded background loop:** `writer::serve` runs a non-blocking incremental auto-export loop (in both HTTP and headless modes) that picks up `tinytop config set export.*` changes live without restarting.
- **Enhanced `tinytop status`, help & tests.** `tinytop status` now reports active `mode` (recognizing `headless` cleanly when no TCP port is bound) and auto-export status. Added unit & integration coverage across `export_settings.rs`, `exporter.rs` (including RFC 4231 HMAC + loopback S3/Azure HTTP PUT server), `cli_config.rs`, and `serve_contract.rs` (verifying zero TCP ports bound in persisted headless mode).

## 0.31.2 - 2026-12-06

Ultrawide & 1440p **Cockpit Mode** KPI density upgrade eliminating horizontal/vertical wasted space inside KPI tiles and keeping History Y-axis labels crisp at any aspect ratio.

- **Compact 2-column horizontal KPI tiles (`styles.css`, `app.js`).** Capped Cockpit KPI row height (`94–112px` in Bento, `112–132px` in Wallboard instead of `18%`/`24%` of viewport height) to give more vertical room to History, Thermals, Processes, and Filesystems on tall/2K displays. Placed the ring, big value, and richer details (`used · free`, `5m · 15m` load) on the left and a tall live sparkline (`46–58px`) with `min / peak` readout filling the right half.
- **Crisp non-stretched History chart axes.** Moved the `100% / 75% / 50% / 25% / 0%` Y-axis labels to an HTML rail and enabled `vector-effect="non-scaling-stroke"` on Cockpit History polylines so tall Wallboard charts stay razor-sharp.

## 0.31.1 - 2026-12-06

Playwright layout & geometry polish pass eliminating empty spaces, clipping, and null-snapshot edge cases across all three **Cockpit Mode** layouts (`Bento`, `Mission Control`, and `Wallboard`).

- **Auto-collapse empty Thermals on sensorless hosts (WSL/VMs/servers).** When a host reports zero thermal sensors, Cockpit Mode automatically collapses the Thermals slot instead of rendering a blank placeholder — letting `Live History` stretch full-width in Bento, balancing `I/O & Runtime Health` + `Filesystems` in Mission Control, and filling Wallboard's 3-column lower row with `Live History`, `Top Processes`, and `Filesystems`.
- **Zero horizontal clipping & full-height Top Processes (`styles.css`, `app.js`).** Removed the inherited `min-width: 660px` on `.cockpit-proc-table`, added container-query column compacting (`<= 520px` hides `PID` & inline CPU bars so `CPU` and `RSS` never clip), and scaled row counts dynamically (`12–16` rows) so tall `1080p` and Wallboard cards have no bottom dead space.
- **Filesystem total size fix & bottom I/O/PSI summary.** Read `fs.sizeBytes ?? fs.totalBytes` (fixing `0 B` totals on Rust snapshots), display up to 5 visible mounts, and anchor a compact `DISK I/O · NET I/O · PSI` footer strip inside the Filesystems card.
- **Wallboard & Mission KPI density + null-snapshot guard.** Centered Wallboard KPI rings with bottom sparklines/progress bars, added per-metric sparklines to Mission Control's `Compute & Memory` column, and guarded `pressureValue(snapshot, ...)` before the first sample arrives.

## 0.31.0 - 2026-12-06

Added **Zero-Scroll Cockpit Mode** (3 full-screen desktop layouts: `Bento`, `Mission Control`, and `Wallboard`), a multi-column **`BE AWARE OF →` / `All Good` Priority Status Carousel**, opt-in **Rolling Section Carousels**, and expanded **Display & Layout Settings**.

- **Zero-scroll Cockpit Mode (`Bento`, `Mission Control`, `Wallboard`).** Switch between classic `Standard` scroll and three `100vh` zero-scroll desktop layouts from the top bar, `Settings → General → Browser` (local override), `Settings → General → Daemon` (`defaultLayout`, persisted in SQLite), `?view=bento|mission|wallboard` URL query parameters, or keyboard shortcuts (`C` toggle Cockpit, `F` fullscreen, `1`/`2`/`3` switch presets). Clicking any widget header (`↗`) drills straight into that full panel in Standard mode.
- **Multi-column General Status / `BE AWARE OF →` Priority Carousel (`ladder-rules.js`, `app.js`, `styles.css`).** Displays a calm green **`✓ ALL GOOD`** summary when healthy and switches to a high-contrast **`BE AWARE OF →`** priority alert wall when CPU, RAM, Swap, Load, Thermals, GPU, Disk, PSI, or staleness crosses thresholds. Alerts sort `CRITICAL → WARNING → WATCH` with priority-weighted dwell times (`10s / 6s / 4s` or `5s / 3s / 2s`, or `Manual`), animated progress bar, clickable queue pills, and hover-to-pause. Supports `1c | 2c | 3c` preference with automatic viewport scaling (`> 1120px` up to 3 columns, `761–1120px` caps at 2 columns, `<= 760px` caps at 1 column).
- **Opt-in Rolling Section Carousels.** Optionally auto-rotate **Thermals** (`Hottest → CPU Heatmap → LED Meters → Power & Board`) and the **Secondary Spotlight** (`Filesystems → Disk & Net I/O → PSI & Runtime`) on calm configurable intervals (`Off / 6s / 10s / 15s / 30s`) with hover-to-pause and manual `◀ ▶` / dot controls.
- **Expanded `Settings → General → Display` & Auto-Reflow (`tinytop-store`, `index.html`, `app.js`).** Added `defaultLayout` and ON/OFF toggles for `Show status (Be Aware Of)`, `Show GPU`, and `Show thermals` (backward-compatible with existing SQLite rows and settings JSON) with live zero-hole grid reflow in Cockpit mode.
- **Future roadmap recorded (`docs/plans/FUTURE_FEATURES.md`).** Tracked dedicated mobile-responsive Cockpit and touch-swipe UX as a deferred post-`v0.31.0` item.

## 0.30.0 - 2026-12-06

Complete **Thermals v2** dashboard suite with **5 interactive visualization modes** (`Cards`, `Grouped`, `Trends`, `Arcs`, `LEDs`), per-subsystem headroom intelligence, 60-second live sparklines & velocity trends, and a new **Thermal (FLIR)** infrared dashboard theme.

- **Special `Thermal (FLIR)` dashboard theme (`tinytop-store`, `styles.css`, `index.html`, `app.js`).** Added `"thermal"` as TinyTop's 6th first-class theme (validated in Rust settings storage, selectable from the topbar Theme deck and Settings → General for both browser and daemon defaults) with an Ironbow infrared palette (deep obsidian-indigo surfaces, cold-blue → thermal-gold → molten-orange → crimson-magenta scale) and thermal panel glow accents.
- **Per-subsystem limits & headroom-driven tiers (`ladder-rules.js`).** When hardware `max`/`crit` thresholds are absent (such as on Apple Silicon macOS), TinyTop applies realistic subsystem defaults (CPU/PMU `85/95 °C`, GPU `80/88 °C`, SoC/Die `90/100 °C`, Storage/NAND `70/80 °C`, Battery `45/55 °C`, Power/VRM `90/110 °C`, System/Board `60/75 °C`) while always prioritizing real hardware thresholds when present. Colors reflect remaining headroom (`> 10 °C` under warn → Cool, within `10 °C` → Warm, `≥ warn` → Hot, `≥ crit` → Critical filled pill).
- **"Least headroom" header callout, sort switcher & session peak ticks.** Surfaces the sensor closest to its limit right in the Thermals header (`Least headroom: NAND CH0 68.4 °C (12° left)`), scales bars from `20 °C` to `crit + 10 °C` with vertical `warn`, `crit`, and `session peak` markers + **Reset peak**, and lets you sort by **Headroom** or raw **°C**.
- **Five thermal view modes (`Cards | Grouped | Trends | Arcs | LEDs`).**
  - **Cards:** Compact color-coded cards with headroom ticks, inline 60-second sparklines + `°/m` velocity arrows, Top-12 default + **Show all N**.
  - **Grouped:** Collapsible subsystem/chip accordions with an automatic compact **Core Heatmap Strip** for multi-core CPU groups (`PMU tdie*`, `Core *`, `Tccd*`).
  - **Trends:** Wide 60-second SVG sparkline rows with dashed `warn` line, colored `°/m` trend velocity, and headroom left.
  - **Arcs:** Mini radial SVG arc gauges ending at `crit + 10 °C` with a `warn` dot and center °C + headroom readout.
  - **LEDs:** 24-segment hardware LED meters showing thermal zones in the unlit track plus a vertical CPU core LED equalizer.
- **Native Linux ARM64 (`aarch64`) release binaries & automated release pipeline (`.github/workflows/build-binaries.yml`, `scripts/sync-release-checksums.py`, `install.sh`, `Formula/tinytop.rb`).** Added native `ubuntu-24.04-arm` builds for `tinytop-linux-aarch64` across CI, `install.sh`, and Homebrew (`on_linux { on_arm ... }`), plus automated `sync-manifests` (commits updated Homebrew/Scoop SHA-256 checksums to `main`) and optional `publish-crates` workflow jobs.
- **Fresh `v0.30.0` README/crates.io screenshots, OTel test stabilization & rustfmt polish.** Captured fresh retina Midnight & Thermal (FLIR) dashboard screenshots (`docs/assets/tinytop-dashboard-v0.30.0.png`, `docs/assets/tinytop-dashboard-full-v0.30.0.png`), widened `serve_otel_hung_receiver_never_stalls_collection` hang timeout from `2s` to `5s` to eliminate parallel-load flakiness, and formatted the entire Rust workspace cleanly with `cargo fmt`.

## 0.29.4 - 2026-12-06

Fixed broken hero banner, screenshot images, and repository links on **crates.io** (`https://crates.io/crates/tinytop`).

- **Absolute GitHub URLs in `README.md`.** Replaced all relative image and documentation paths (`docs/assets/tinytop-hero.png`, screenshots, `INSTALL.md`, `docs/guides/*`, `LICENSE`, `NOTICE`) with absolute GitHub raw/blob URLs so crates.io no longer rewrites them under `.../HEAD/agent/...`. Added a crates.io version badge, switched the Windows Scoop install command to the direct raw manifest URL (no git clone required), and added a regression test in `tests/version-consistency.test.ts` preventing relative URLs in `README.md`.

## 0.29.3 - 2026-12-05

Relocated **Thermals** below the gauges, live History graph, Metric Band, and GPU, and redesigned thermal sensors into a compact, color-coded card grid with grouping and collapsing controls.

- **Dashboard layout relocation (`agent/assets/dashboard/index.html`).** Moved `#gpu-panel` and `#thermal-panel` below `#overview` (gauges), `#history` (live graph & timeline), and `.metric-band` so high-sensor machines (such as Apple Silicon MacBook Pros with 30–70+ sensors) never push live graphs off-screen.
- **Color-coded thermal cards (`styles.css`, `ladder-rules.js`, `app.js`).** Replaced the tall vertical single-column list with a responsive multi-column card grid showing Cool (`< 50 °C`, green), Warm (`50–69 °C`, cyan), Hot (`70–84 °C`, amber), and Critical (`≥ 85 °C`, red) tier badges, tinted accents, bold numeric readouts, and thermal fill bars (honoring hardware `max`/`crit` thresholds when present and falling back to a `0–100 °C` scale on threshold-free macOS sensors).
- **Top-12 hottest default, subsystem grouping, and panel collapse.** Shows the 12 hottest sensors by default with a 1-click **Show all N** toggle, adds a **Hottest / Grouped** switcher (grouping generic macOS/Windows sensors into collapsible `CPU / PMU`, `GPU`, `SoC / Die`, `Storage / NAND`, `Battery / Power`, and `System / Board` buckets sorted by peak temperature, while preserving chip names on multi-chip Linux hosts), and adds a **Collapse / Expand** panel toggle with live `Peak / Avg` header summary persisted in `localStorage`.
- **Homebrew tap root formula (`Formula/tinytop.rb`).** Added `Formula/tinytop.rb` at the repository root (synced with `packaging/homebrew/tinytop.rb`) so macOS Homebrew 4+ users install cleanly via `brew tap michelabboud/tinytop https://github.com/michelabboud/tinytop && brew install michelabboud/tinytop/tinytop`.

## 0.29.2 - 2026-12-05

Published **`tinytop`** (along with `tinytop-types`, `tinytop-collectors`, and `tinytop-store`) to **crates.io** so users on Linux, macOS, and Windows can install directly with `cargo install tinytop`.

- **crates.io workspace packaging (`agent/Cargo.toml`).** Promoted `agent/Cargo.toml` to the root `tinytop` package (retiring the separate `tinytop-agent` manifest), added crates.io metadata (`description`, `homepage`, `readme`, `keywords`, `categories`, versioned internal workspace dependencies, and explicit `include`), bundled `agent/assets/SKILL.md` with compile-time and unit-test byte-equality checks against `skills/tinytop/SKILL.md`, and switched version lookups to `env!("CARGO_PKG_VERSION")`.
- **Cross-platform default collector features.** Enabled `default = ["linux-collector", "macos-collector", "windows-collector"]` on `tinytop` and `tinytop-collectors` (all OS-specific crates remain target-gated via `target.'cfg(target_os = ...)'`), so `cargo install tinytop` builds the native collector out of the box on Linux, macOS, and Windows.
- **Self-contained crate tests.** Moved `thermal_end_to_end.rs` into the root `tinytop` integration test suite using `tinytop_collectors::thermal` so `tinytop-store` has no cross-crate relative `include!` paths.
- **Security dependency refresh (`cargo audit` clean).** Updated `sqlx` (`0.9.0` → `0.9.1`, bringing `libsqlite3-sys` to `0.40.0`), `rustix` (`1.1.4` → `1.1.6`), `tokio` (`1.52.3` → `1.54.1`), and transitive lockfile dependencies (`rustls`, `rustls-webpki`, `webpki-root-certs`, `quinn-proto`, `quinn-udp`, `ctutils`, `url`) to clear all 15 RustSec advisories and warnings (`RUSTSEC-2026-0459`, `RUSTSEC-2026-0385`, `RUSTSEC-2026-0338`, `RUSTSEC-2026-0340`, `RUSTSEC-2026-0343`, `RUSTSEC-2026-0523`, `RUSTSEC-2026-0524`, `RUSTSEC-2026-0538`, `RUSTSEC-2026-0285`, `RUSTSEC-2026-0346`, `RUSTSEC-2026-0348`, `RUSTSEC-2026-0349`, `RUSTSEC-2026-0382`, `RUSTSEC-2026-0383`, `RUSTSEC-2026-0592`, `RUSTSEC-2026-0486`, `RUSTSEC-2026-0386`).

## 0.29.1 - 2026-12-05

Dashboard UI polish fixing hover cursors and opacity on all toggle switches and checkboxes.

- **Toggle switch cursor & opacity fix (`agent/assets/dashboard/styles.css`).** Scoped the `.settings-group :read-only` rule strictly to `input[type="number"]:read-only` and `input[type="text"]:read-only` (preventing HTML `:read-only` from matching `<input type="checkbox">` switches and applying `cursor: not-allowed` / `opacity: 0.78`), added `cursor: pointer` across all Settings toggle labels and main dashboard checkboxes, and verified all 22 Settings switches + 5 dashboard checkboxes with headless Playwright.

## 0.29.0 - 2026-12-05

Live **MCP ON/OFF** and **Dashboard-only External API** controls in Settings plus headless CLI override flags (`--no-mcp`, `--no-api`, `--no-dashboard`).

- **Persisted interface controls (`interfaces.mcpEnabled`, `interfaces.externalApiEnabled`).** Added `InterfaceSettings` in `tinytop-store` (both `true` by default) with full `tinytop config export/import` round-trip, `changedKeys` reporting, and backward-compatible decode preservation.
- **Live MCP toggle (`POST`/`GET`/`DELETE /mcp`).** Turning `interfaces.mcpEnabled` off immediately rejects `/mcp` requests with HTTP `403` JSON-RPC errors and removes `"mcp"` from `/api/version` `capabilities` without restarting the daemon.
- **Dashboard-only mode (`interfaces.externalApiEnabled = false`).** Rejects direct external requests to `/api/*` (except `/api/version`), `/snapshot/*`, and `/history` with HTTP `403`, while injecting an unpredictable per-process `<meta name="tinytop-ui-token">` into served dashboard HTML (`/`, `/index.html`, `/embed`) and automatically sending `X-TinyTop-UI` from the dashboard so charts and Settings remain fully functional.
- **Headless CLI flags & env overrides.** Added `--no-mcp` (`TINYTOP_DISABLE_MCP=1`), `--no-api` (`TINYTOP_DISABLE_API=1`), and `TINYTOP_DISABLE_DASHBOARD=1` (alongside `--no-dashboard`) on `tinytop serve`, surfaced via `/api/version` `interfaces` and the dashboard Settings UI.
- **Dashboard UI & tests.** Added **Settings → General → Daemon → Interfaces & API** switches and CLI override notice, Rust unit tests for live toggle + UI token + CLI overrides, and `tests/dashboard-interfaces.test.ts`.

## 0.28.1 - 2026-12-05

Built-in AI agent skill installer (`tinytop skill` / `tinytop integration`) and seamless upgrade restarts in `install.sh`.

- **Built-in Agent Skill / integration installer (`agent/crates/tinytop-agent/src/skill.rs`).** Compiled `skills/tinytop/SKILL.md` directly into the `tinytop` binary and added `tinytop skill status|install|uninstall|print` (alias: `tinytop integration`, shortcut: `tinytop --skill`) supporting 18 AI coding harnesses (`agents`, `claude`, `codex`, `antigravity`, `cursor`, `grok`, `opencode`, `copilot`, `windsurf`, `roo`, `cline`, `amp`, `goose`, `droid`, `qwen`, `kimi`, `kilo`, `pi`), `all` (detected harnesses + shared `agents`), `--dir <path>`, `--outdated-only`, `--dry-run`, and `--json`.
- **Seamless upgrade restarts in `install.sh`.** Staged verified binaries inside `$INSTALL_DIR/.tinytop.new.$$` before `mv -f` for same-filesystem atomic swaps (preventing `ETXTBSY`), switched Linux `--service` upgrades to `enable` + `restart`, automatically restarted already-active `systemd --user` / `launchd` services during plain upgrades, and added clear restart guidance for unmanaged foreground daemons.

## 0.28.0 - 2026-12-05

Pure-Rust **`tinytop`** single-binary CLI, archived legacy Bun runtime, native cross-platform service management, built-in `--llm-guide`, and fleet-style ANSI/plain help.

- **Single `tinytop` binary & retired shell wrappers.** Renamed the release binary from `tinytop-agent` to `tinytop` (`tinytop.exe` on Windows) across `Cargo.toml`, GitHub Actions release assets (`tinytop-linux-x86_64`, `tinytop-macos-aarch64`, `tinytop-macos-x86_64`, `tinytop-windows-x86_64.exe`), `install.sh` (with backwards-compatible fallback to `tinytop-agent-*` for `<= v0.27.0`), Homebrew, and Scoop. Retired the `./tinytop`, `tinytop.ps1`, and `tinytop.cmd` shell wrappers.
- **Native cross-platform service & status commands (`agent/crates/tinytop-agent/src/service.rs`).** Added `tinytop service render|install|uninstall|start|stop|restart|status|logs` (aliases: `systemd`, `launchd`, `task`) for Linux `systemd --user`, macOS `launchd` LaunchAgent, and Windows zero-admin per-user Scheduled Task, plus `tinytop status|doctor [--json]`.
- **Built-in `--llm-guide [--full] [--json]` (`agent/crates/tinytop-agent/src/llm_guide.rs`).** Embedded compact and full AI-agent manuals directly in the binary with live daemon/SQLite state inspection at invocation time.
- **Fleet-style ANSI/plain CLI help & global flags (`agent/crates/tinytop-agent/src/help.rs`).** Added the ANSI Shadow `TINYTOP` gradient banner and human-colored sectioned help at interactive TTYs, automatic zero-ANSI plain output for pipes, bots/agents (`CLAUDECODE`, `GEMINI_CLI`, `CURSOR_AGENT`, `CODEX_CI`, `CI`), `NO_COLOR`, and `TERM=dumb`, plus global `--color <auto|always|never>`, `--no-ansi-colors` (`--no-color`, `--no-colors`), `--machine`, `--help --json`, `tinytop <command> --help`, `--version --json`, and bare `tinytop` quick-start banner.
- **Legacy Bun runtime archived.** Preserved the legacy Bun runtime verbatim on `origin/legacy/bun` (from `v0.27.0`) and removed `src/`, `legacy/`, `bun.lock`, `tsconfig.json`, and Bun-only tests from `main`, migrating dashboard/packaging/workflow tests to zero-dependency `node --test`.

## 0.27.0 - 2026-12-05

Native **Model Context Protocol (MCP `2026-07-28`)** support, standalone POSIX `install.sh`, smart port-conflict resolution, and redesigned cross-platform documentation.

- **MCP `2026-07-28` server (`agent/crates/tinytop-agent/src/mcp.rs`, `docs/guides/MCP.md`).** Built-in read-only MCP server with zero new dependencies, implementing the stateless `2026-07-28` core (per-request `_meta["io.modelcontextprotocol/protocolVersion"]`, `MCP-Protocol-Version` / `Mcp-Method` / `Mcp-Name` routing headers, `ETag` + `If-None-Match` (`304`) caching on list responses, loopback-only `Origin` DNS-rebinding protection, and `structuredContent` outputs) with backwards-compatible `initialize` negotiation for `2025-11-25`, `2025-06-18`, `2025-03-26`, and `2024-11-05`.
  - **Streamable HTTP:** `POST /mcp` (plus `GET /mcp` → `405` and `DELETE /mcp` → `204`) built directly into `tinytop-agent serve` and advertised in `/api/version` `capabilities`.
  - **Stdio CLI:** `tinytop-agent mcp` forwards to a live local daemon over Streamable HTTP when reachable, or falls back transparently to a standalone local collector + SQLite reader.
  - **Read-only surface:** 7 tools (`get_system_snapshot`, `get_top_processes`, `get_filesystems`, `get_gpu_status`, `get_history_points`, `get_history_markers`, `get_health`), 3 JSON resources (`tinytop://snapshot`, `tinytop://health`, `tinytop://settings`), and 2 diagnostic prompts (`diagnose_performance`, `check_disk_health`).
- **Smart port-conflict checking & auto-port selection (`port check`, `--auto-port`).** Added `tinytop-agent port check [--host] [--port] [--pick-free] [--json]` distinguishing `available`, `tinytop` (preserves port `4274` on in-place upgrades), and `in_use` (suggests a free port in `4277..4324`, skipping Windows `4275` and legacy `4276`). `tinytop-agent serve` now binds before opening SQLite, failing cleanly with actionable `--port` / `--auto-port` guidance or auto-binding a free port when `--auto-port` (`TINYTOP_AUTO_PORT=1`) is set.
- **Standalone POSIX one-line installer (`install.sh`).** Works on Linux (`x86_64`), WSL2, and macOS (`aarch64` & `x86_64`) via `curl -fsSL https://raw.githubusercontent.com/michelabboud/tinytop/main/install.sh | sh` (and `sh -s -- --service` for `systemd --user` / `launchd`), with mandatory SHA-256 verification, macOS quarantine clearing, and automatic port-conflict resolution.
- **Agent Skill for AI harnesses (`skills/tinytop/SKILL.md`).** Added a cross-harness `SKILL.md` teaching Claude Code, Codex, Antigravity, and other CLI agents to use TinyTop's MCP `2026-07-28` tools, local HTTP API, or standalone `collect --json` for workstation diagnostics.
- **Documentation & QA.** Redesigned `README.md` with a refreshed hero banner and cross-platform install section up front, added `tests/install-script.test.ts`, and expanded `scripts/ci-runtime-qa.py` and `.github/workflows/build-binaries.yml` to test MCP `2026-07-28`, `port check`, and `install.sh` natively across all four CI runners.

## 0.26.1 - 2026-12-04

Security & correctness hardening closing the last four remaining Rust High review findings (`F-H1`, `E-HIGH`, `C-HIGH bind`, `C-HIGH embed`).

- **SHA-256 verification on binary installs (`F-H1`).** `./tinytop rust install-binary` and `.\tinytop.ps1 rust install-binary` now download the `.sha256` sidecar, validate 64-hex format, and verify the downloaded binary's SHA-256 digest before installing — failing closed and removing temporary files on mismatch or missing sidecar.
- **ADR 0034 save-guard on Advanced JSON editor (`E-HIGH`).** Both `validateAdvancedSettingsDocument` and `applyAdvancedSettingsDocument` in `agent/assets/dashboard/app.js` now check `brokenSettingsControls` (`isConnected === true`) before reading `.value` or posting to `/api/settings/import`.
- **Loopback enforcement & `localhost`/IPv6 bind resolution (`C-HIGH bind`).** `resolve_bind_addr` in `tinytop-agent` now accepts `localhost`, IPv4, and bracketed/unbracketed IPv6 (`::1`, `[::1]`) and refuses non-loopback binds (`0.0.0.0`, `::`, LAN IPs) unless the operator explicitly passes `--allow-remote` or sets `TINYTOP_ALLOW_REMOTE=1`.
- **Embedded dashboard rebuild tracking & SHA-256 stamp (`C-HIGH embed`).** Added pure-stdlib `agent/crates/tinytop-agent/build.rs` emitting `cargo:rerun-if-changed` for every embedded dashboard asset and publishing `dashboardAssetsSha256` on `GET /api/version` & `GET /version`.
- **Tests.** Added `tests/tinytop-install-checksum.test.ts` (end-to-end local HTTP server match/mismatch/404 tests), detached-editor tests in `tests/dashboard-settings-integrity.test.ts`, PowerShell checksum assertions in `tests/tinytop-powershell.test.ts`, and Rust unit tests for `resolve_bind_addr`, `--allow-remote`, and `dashboardAssetsSha256`.

## 0.26.0 - 2026-12-04

Track 4, Phase 4D (`docs/plans/2026-12-04-track-4-windows-macos-plan.md`): Homebrew & Scoop packaging, cross-platform documentation, and native 4-platform CI build verification.

- **Homebrew formula (`packaging/homebrew/tinytop.rb`).** Supports macOS Apple Silicon (`macos-aarch64`), macOS Intel (`macos-x86_64`), and Linux (`linux-x86_64`) with a built-in `brew services` stanza.
- **Scoop manifest (`packaging/scoop/tinytop.json`).** Installs `tinytop-agent-windows-x86_64.exe` as `tinytop-agent.exe` with GitHub release `checkver`/`autoupdate` and `.sha256` hash verification.
- **Cross-platform documentation.** Added `docs/guides/MACOS.md` and refreshed `README.md` to document Linux/WSL, Windows (`tinytop.cmd` / Scheduled Task / DXGI+PDH GPU / Scoop), and macOS (`launchd` / IOKit GPU / Homebrew) through `0.26.0`.
- **Tests.** Added `tests/packaging-manifests.test.ts` enforcing JSON/formula validity and `VERSION` parity.

## 0.25.0 - 2026-12-04

Track 4, Phase 4C (`docs/plans/2026-12-04-track-4-windows-macos-plan.md`, ADR 0043): native background lifecycle on Windows (per-user Scheduled Task) and macOS (`launchd` LaunchAgent).

- **Windows per-user Scheduled Task (`tinytop.ps1`, ADR 0043).** Replaced raw `New-Service` (which failed with SCM Error 1053 on non-SCM console binaries and isolated `LocalSystem` from `%LOCALAPPDATA%` and DXGI/PDH GPU sessions) with `Register-ScheduledTask` (`AtLogOn`, interactive user session, hidden window, `RestartCount 3`, no Administrator elevation required) under both `.\tinytop.ps1 service ...` and `.\tinytop.ps1 task ...`.
- **macOS `launchd` LaunchAgent (`tinytop`, ADR 0043).** Added `./tinytop launchd render|install|uninstall|start|stop|restart|status|logs` generating `~/Library/LaunchAgents/io.tinytop.agent.plist` with `RunAtLoad`, `KeepAlive`, `HOST`/`PORT`/`TINYTOP_HISTORY_DB` propagation, XML escaping + newline rejection, and `stop`/`restart` delegation on macOS.
- **Tests.** Updated `tests/tinytop-powershell.test.ts` and added `tests/tinytop-macos-launchd.test.ts`.

## 0.24.0 - 2026-12-04

Track 4, Phase 4B (`docs/plans/2026-12-04-track-4-windows-macos-plan.md`, ADR 0042): native Windows (DXGI + PDH) and macOS (IOKit `IOAccelerator`) GPU telemetry backends.

- **Windows GPU backend (`gpu/windows.rs`).** Implemented `WindowsGpuBackend` using already-locked `windows =0.62.2` (zero new crates in `Cargo.lock`): enumerates hardware adapters via DXGI (`IDXGIFactory1::EnumAdapters1`, skipping software WARP adapters), queries live local VRAM via `IDXGIAdapter3::QueryVideoMemoryInfo`, and reads adapter-level and per-PID GPU engine utilization via RAII-guarded PDH `\GPU Engine(*)\Utilization Percentage` queries.
- **macOS GPU backend (`gpu/macos.rs`).** Implemented `MacOsGpuBackend` using already-locked `objc2-io-kit =0.3.2` and `objc2-core-foundation =0.3.2` (zero new crates in `Cargo.lock`): enumerates `IOAccelerator` entries (Apple Silicon `AGXAccelerator` and Intel/AMD PCI GPUs) with RAII `IOObjectRelease` guards and extracts `Device Utilization %`, VRAM / unified memory usage, and GPU temperature from `PerformanceStatistics`.
- **Wired into `SysinfoCollector` (`common.rs`).** Native Windows and macOS collectors now detect and attach GPU adapter telemetry and per-PID GPU % automatically, degrading cleanly to empty on headless VMs.
- **Cross-platform parser tests (`gpu/parsers.rs`).** Added unit tests covering PDH instance parsing, multi-engine busiest-engine aggregation, Apple Silicon/AMD/Intel vendor normalization, and `PerformanceStatistics` bounds; verified zero-warning cross-target `cargo clippy` on `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`.

## 0.23.0 - 2026-12-04

Track 4, Phase 4A (`docs/plans/2026-12-04-track-4-windows-macos-plan.md`): cross-platform collector parity for native Windows and macOS (`common.rs`).

- **Fixed Windows/macOS CPU & first-tick sampling (`B8` / `A-HIGH2`).** `SysinfoCollector::refresh` now initializes the CPU list once instead of rebuilding it on every tick, seeds CPU, process, disk I/O, and network baselines before waiting `sysinfo::MINIMUM_CPU_UPDATE_INTERVAL` (`200 ms`) on tick 1, and refreshes usage deltas cleanly on every subsequent tick.
- **Process command sanitization (`B9`).** Stripped `\r`, `\n`, and `\0` characters from process commands on Windows and macOS (matching Linux).
- **Disk I/O & Network I/O on Windows & macOS.** Enabled `sysinfo` `network` and `component` features (zero new crates in `Cargo.lock`) and added delta-rate calculation for `diskIo` (`Disk::usage()` read/write bytes/s) and `networkIo` (`Networks`, skipping `lo`/`lo0`/Windows loopback interfaces, computing RX/TX bytes/s and packets/s).
- **Opt-in Thermals on Windows & macOS.** Added `sysinfo::Components` thermal collection when `thermal.enabled = true`, normalizing valid temperatures and thresholds into `SensorReading` while remaining completely silent when disabled.
- **Tests.** Added cross-platform unit tests in `tinytop-collectors/src/sysinfo_helpers.rs` and verified zero-warning cross-target compilation on both `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`.

## 0.22.0 - 2026-12-04

Track 3, Phase 3C of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`, ADR 0041): optional local threshold webhook alerts. **Off by default; no schema change (stays v8).**

- **`alerts` settings block (`tinytop-store/src/alert_settings.rs`).** `enabled` (default `false`), `webhookUrl` (http/https, host required, no embedded credentials), `headersEnvVar` (default `TINYTOP_ALERT_WEBHOOK_HEADERS`), `consecutiveTicks` (1–60, default 3), `cooldownSec` (30–86400, default 300) and `notifyRecovery` (default `true`). Validated on every write path, exported/imported with the rest of the settings document, and an older document without `alerts` keeps the persisted values.
- **Alert evaluator (`tinytop-agent/src/alerts.rs`).** A pure state machine over CPU, memory, root filesystem, load and PSI pressure using the existing `thresholds.*Critical` values: fires after N consecutive critical samples, repeats only after the cooldown, sends one recovery notice, and treats an unavailable reading as neither a breach nor a recovery.
- **Bounded, non-blocking delivery.** Webhooks are POSTed from background tasks with a 3 s connect / 5 s total timeout, no redirects and at most 4 deliveries in flight, so a dead receiver can never stall collection. Secret headers come only from the named environment variable; they are marked sensitive, never stored, never exported, and never appear in an error (errors also drop the URL).
- **`POST /api/alerts/test`** sends a test message to the saved webhook (works while alerts are off); 400 when no valid URL is saved, 502 with a sanitized error when delivery fails. `/api/history/coverage` gains an `alerts` block (redacted `scheme://host` target, sent/failure counts, last error).
- **Dashboard.** **Settings → General → Thresholds → Webhook alerts** with all six controls registered in the save manifest (ADR 0034), a help text, a **Send test alert** button and a status line. Hidden on the Bun runtime, which has no alerts.
- **Dependency (rule 1.5).** `reqwest =0.13.4` (`rustls`, no default features) is now a direct dependency of `tinytop-agent`; it was already in `Cargo.lock` through `opentelemetry-otlp`, so the lock file gains no new crate. Vetting is recorded in ADR 0041.
- **Tests.** State-machine, header-redaction, local-receiver delivery, 500/unreachable and endpoint tests in Rust; `tests/dashboard-alerts.test.ts` in Bun.

## 0.21.0 - 2026-12-04

Track 3, Phase 3B of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): grouped process view rolling up CPU and memory (RSS + swap) by application with expandable per-PID child rows.

- **Grouped process view (`processGroupKey`, `groupProcessesByApp`).** Added an **Individual / Grouped** mode selector (`#process-group-mode`) alongside the **By CPU / By memory** list switcher in the Processes panel, persisted via `tinytop.processGroupMode`. Grouped mode rolls up CPU %, RAM %, RSS, swap, and GPU % by normalized executable name, displays PID count badges, sorts cleanly by any column (including `RSS + swap` footprint in By memory view), and expands on demand to show individual child PID rows with their `Open` detail dialogs.
- **Tests.** Added `tests/dashboard-process-grouping.test.ts` verifying path/shell/kernel-thread normalization, CPU/RSS+swap/GPU aggregation, By memory footprint sorting, and HTML control hooks while preserving all ADR 0032/0033/0036 invariants.

## 0.20.0 - 2026-12-04

Track 3, Phase 3A of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`, ADR 0040): Disk I/O and Network I/O monitoring across the Linux collector, SQLite schema v8, OTLP exporter, and dashboard overview.

- **Linux Disk I/O & Network I/O collection (`tinytop-collectors/src/linux.rs`).** Added `/proc/diskstats` (whole block devices only, excluding partitions, `loop*`, `ram*`, `zram*`, `dm-*`, `md*`, `sr*`) and `/proc/net/dev` (non-loopback interfaces) delta-rate calculation for `diskIo` (`readBytesPerSec`, `writeBytesPerSec`, `readIops`, `writeIops`) and `networkIo` (`rxBytesPerSec`, `txBytesPerSec`, `rxPacketsPerSec`, `txPacketsPerSec`), seeded before the first-tick CPU window so tick 1 already carries live rates and guarded against counter resets.
- **Additive SQLite schema v8 (`tinytop-store`, ADR 0040).** Added `io_samples` and `net_samples` (`WITHOUT ROWID` keyed by `captured_at_ms`) via atomic `v7 → v8` migration, persisted them in `insert_snapshot`, rehydrated them in `/api/history`, pruned them alongside L1 raw history, and added `ioSampleRows`/`netSampleRows` to `WouldDelete` dry-run import plans.
- **OTLP metrics (`tinytop-agent/src/otel.rs`).** Extended the OTel metric registry from 13 to 17 gauges with `tinytop.disk.io.read_bytes_per_sec`, `tinytop.disk.io.write_bytes_per_sec`, `tinytop.network.io.rx_bytes_per_sec`, and `tinytop.network.io.tx_bytes_per_sec` (`By/s`).
- **Dashboard overview tiles.** Added **Disk I/O** and **Network I/O** summary tiles to the live metric band (`#disk-io-value`, `#disk-io-detail`, `#network-io-value`, `#network-io-detail`) with `formatRateBytesPerSec` and `describeIoSummary` helpers in `ladder-rules.js` and Bun unit tests in `tests/dashboard-io.test.ts`.
- **Tests.** Added `migration_v8.rs` in `tinytop-store`, `/proc/diskstats` and `/proc/net/dev` parser/rate tests in `tinytop-collectors`, updated OTel/CLI contract tests in `tinytop-agent`, and added `tests/dashboard-io.test.ts`.

## 0.19.2 - 2026-12-04

Track 2, Phase 2C of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): reduce per-tick `/proc/<pid>/status` swap-read overhead on busy hosts and clean up Bun test temp directories.

- **Cadenced full swap scan + hot-set refresh (`linux.rs`).** Added `ProcessSwapCache` (keyed by `(pid, start_time)` so recycled PIDs never inherit stale swap) and `FULL_SWAP_SCAN_INTERVAL` (`15 s`) while skipping kernel threads (`memory == 0 && virtual_memory == 0 && cmd.is_empty()`). Tick 1 and every 15 s perform a full scan across all user processes; intermediate ticks refresh only the hot set (top `2 × N` by RSS, cached `RSS + swap`, and CPU, plus any newly spawned or recycled PIDs), cutting per-tick `/proc/<pid>/status` reads by ~8–10× on 600-process hosts while keeping swap ranking fresh.
- **Zero `/tmp/tinytop-*` leftovers from `bun test`.** Added `makeTempDir` + `afterEach` recursive cleanup in `tests/tinytop-script.test.ts` so Bun test runs clean up all temporary home, runtime, backup, and systemd unit directories automatically.
- **Tests.** Added `swap_cache_honors_interval_and_rejects_recycled_pids` and `intermediate_ticks_scan_fewer_pids_than_full_scan_on_live_host` in `tinytop-collectors`.

## 0.19.1 - 2026-12-04

Track 2, Phase 2B of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): per-volume disk-growth sparklines in the Filesystems panel and live Sampler health readout in Settings → Info → Coverage.

- **Per-volume disk-growth sparklines.** Added `buildFilesystemSparklineSeries` in `agent/assets/dashboard/ladder-rules.js` and periodic `/api/history/filesystems` polling (60 s throttle, 24 h window) in `app.js` to render a compact inline SVG sparkline and signed growth readout (`+2 GiB (6h)`, `-3 GiB (6h)`, or `steady`) on each mounted filesystem with ≥ 2 stored samples.
- **Sampler health readout in Settings → Info → Coverage.** Added `describeSamplerHealth` and a read-only **Sampler health** block (`#info-sampler-health-group`, wired `?` help text) showing live `Last tick`, `Last maintenance`, `Lag`, and `Poll interval` reported by `/api/snapshot` (`sampler`).
- **Tests.** Extended `tests/dashboard-filesystems.test.ts` with unit tests for growing/shrinking/steady sparkline series, sampler health formatting, and Settings → Info markup hooks (preserving ADR 0034/0035 invariants).

## 0.19.0 - 2026-12-04

Track 2, Phase 2A of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): collapse WSL, Docker, and read-only system internal mounts by default in the Filesystems panel.

- **WSL & system mount collapsing (`isSystemFilesystem`, `partitionFilesystems`).** Moved system-mount classification into `agent/assets/dashboard/ladder-rules.js` and extended it to collapse WSL/Docker/kernel internal mounts (`/mnt/wslg/*`, `/mnt/wsl/*`, `/usr/lib/wsl/*`, `/usr/lib/modules/*`, `/usr/src/linux-headers-*`, `/Docker/*`, `/run/*`, `/snap/*`, `squashfs`, `fuse.portal`, `overlay` internals, and zero-byte pseudo mounts) by default while always preserving `/` and real user mounts (`/mnt/c`, `/mnt/d`, etc.).
- **Dynamic toggle count (`Show system mounts (N)`).** Updated `#filesystem-show-system-label` in the Filesystems panel to display the exact count of hidden system mounts (`Show system mounts (9)` on a typical WSL2 host) and raised the expanded display limit to 24 mounts when toggled on.
- **Tests.** Added `tests/dashboard-filesystems.test.ts` covering the full 12-mount live WSL2 fixture, root preservation, component-bounded prefix checks, and HTML toggle hooks.

## 0.18.3 - 2026-12-04

Track 1, Phase 1D of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): SQLite store atomicity, serialized rollup promotion, and complete dry-run deletion reporting.

- **Atomic raw sample + 1-minute rollup commit (`B4`).** Moved the `metric_rollups_1m` update inside `SqliteHistoryStore::insert_snapshot`'s main SQLite transaction (along with `raw_row_existed` check) so a crash can never leave `metric_samples` committed without its corresponding L2 rollup.
- **Serialize rollup promotion against active writes (`B3`).** `maintenance::promote` now acquires `SqliteHistoryStore::lock_writer` (`WriterGate`) per promoted bucket and commits the promoted bucket and its `history_state` watermark atomically inside one transaction (`upsert_tier_bucket_and_watermark`), preventing a concurrent late write from falling between reading the source tier and advancing the watermark.
- **Complete `WouldDelete` dry-run counts (`B5`).** Added `processSampleRows`, `fsVolumeSampleRows`, and `fsMountEventRows` to `WouldDelete` in `settings_transfer.rs` (matching the exact `prune_detail_history_batched` eligibility predicates at the L2 retention cutoff) and surfaced them (along with `sensorSampleRows`) in `agent/assets/dashboard/ladder-rules.js` while keeping backward compatibility with older daemons.
- **Tests.** Added `would_delete_counts_process_and_filesystem_detail_rows_at_the_l2_horizon` (`settings_transfer.rs`), `insert_snapshot_and_concurrent_promote_preserve_all_rollup_samples` (`sqlite_history_store.rs`), and Bun dry-run summary assertions (`tests/dashboard-ladder.test.ts`).

## 0.18.2 - 2026-12-04

Track 1, Phase 1C of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): Linux collector accuracy and resilience fixes.

- **Fix guest CPU double-counting (`B6`).** Per Linux `proc(5)`, `/proc/stat`'s `user` and `nice` counters already include `guest` and `guest_nice`. Stopped adding `guest` and `guest_nice` a second time into `CpuTimes.total` in both Rust (`tinytop-collectors/src/linux.rs`) and Bun (`src/parsers.ts`) while preserving `guest` and `guest_nice` on `CpuTimes`.
- **Preserve spaces in mount paths and filesystem names (`B7`, `A-HIGH1`).** Switched internal `df_blocks_text` and `statvfs_inodes_text` framing in `linux.rs` to tab-separated columns (sanitizing `\t`/`\r`/`\n`), and updated `DfColumns` whitespace fallback parsing to anchor on the `(total, used, available, percent%)` numeric block so mounts like `/mnt/My Drive` and filesystems like `C:\Program Files` both parse intact.
- **Sanitize newlines in process command lines (`B9`).** Replaced `\r` and `\n` in `process_command` (`linux.rs`) with spaces so multi-line process cmdlines cannot break tab-delimited `ps_text` rows or drop subsequent processes.
- **Bounded wall-clock timeout around `statvfs` / disk enumeration (`A-HIGH3`).** Guarded slow filesystem enumeration (`sysinfo::Disks` + `statvfs`) in `LinuxCollector` with a `3 s` timeout (`DISK_ENUMERATION_TIMEOUT`), reusing cached filesystems (or empty fallback on tick 1), preventing duplicate probe thread leaks while a mount stays hung, harvesting the probe once it recovers, and emitting a rate-limited warning (at most once per 5 minutes).
- **Tests.** Added Rust unit tests in `linux.rs` (`hardening_1c_tests`) covering non-zero guest CPU, mount/filesystem spaces, newline-bearing process commands, and hung disk probe timeout + no duplicate threads + recovery, plus a non-zero guest CPU test in `tests/parsers.test.ts`.

## 0.18.1 - 2026-12-04

Track 1, Phase 1B of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): graceful `SIGTERM` / `SIGINT` shutdown with WAL checkpointing, consistent JSON 404/405/413 HTTP hardening across Rust and Bun, and `/favicon.svg` on Bun.

- **Graceful `SIGTERM` & `SIGINT` shutdown (`C-HIGH shutdown`).** `tinytop-agent serve` now handles both `SIGINT` and Unix `SIGTERM` cleanly: stops accepting new HTTP connections and drains in-flight requests, signals and drains all five background loops (collection, maintenance, cold archive, disk check, and OTel with best-effort pipeline shutdown) within a 5 s bound, and explicitly closes `SqliteHistoryStore` (checkpointing the WAL and closing both pools before exiting 0).
- **JSON 404/405 fallbacks & explicit 256 KiB body size limits (`C-HIGH body`).** Added `DefaultBodyLimit::max(256 KiB)`, JSON `404`/`405` fallbacks, and JSON rejection mapping (`413` / `400` / `415`) on Rust (`writer.rs`), plus matching 256 KiB body enforcement (`413`) and JSON `404`/`405` responses on Bun (`src/server.ts`).
- **Bun `/favicon.svg` parity (`B10`).** Added `/favicon.svg` to the Bun static asset allowlist in `src/server.ts` so the legacy Bun dashboard serves the SVG favicon cleanly instead of 404ing.
- **Tests.** Added `serve_handles_sigterm_gracefully_and_checkpoints_wal` (`serve_contract.rs`), `unknown_route_and_wrong_method_return_json_404_and_405` and `oversized_settings_body_returns_json_413` (`writer.rs`), and Bun `/favicon.svg` + JSON 404/405/413 tests (`tests/server.test.ts`).

## 0.18.0 - 2026-12-04

Track 1, Phase 1A of the evolution plan (`docs/plans/2026-12-04-tinytop-evolution-plan.md`): DB path parity, systemd environment propagation, WAL-safe online backups, and strict port/poll environment validation.

- **XDG_DATA_HOME DB path parity in Rust (`B1`).** `tinytop-agent` now honors non-empty `XDG_DATA_HOME` (`$XDG_DATA_HOME/tinytop/history.sqlite`) on Unix before falling back to `$HOME/.local/share/tinytop/history.sqlite`, matching `./tinytop` and the Bun store, and treats empty `TINYTOP_HISTORY_DB` as unset.
- **Systemd unit environment propagation (`B2`).** `./tinytop systemd render` and `./tinytop systemd install` now propagate resolved `TINYTOP_HISTORY_DB` (honoring `TINYTOP_HISTORY_DB` or `XDG_DATA_HOME`) into generated Rust and Bun units, plus `HOST`, `PORT`, `HISTORY_WRITER_HOST`, and `HISTORY_WRITER_PORT` into Bun units, safely escaping values and rejecting embedded newlines.
- **WAL-safe online `db backup` via SQLite `VACUUM INTO` (`F-H3`).** Added `SqliteHistoryStore::backup_to` and `tinytop-agent db backup <output-file> [--out <file>] [--sqlite <url>] [--json]` which creates a standalone, verified (`PRAGMA integrity_check = ok`) SQLite copy safely while the daemon is writing in WAL mode and refuses to overwrite existing files. Updated `./tinytop db backup` to delegate to `tinytop-agent db backup` (with `sqlite3 ... VACUUM INTO` fallback and warning-guarded raw copy only if neither is present).
- **Strict `PORT`, `HISTORY_WRITER_PORT`, and `HISTORY_POLL_MS` validation (`B11`).** `tinytop-agent serve` and `serve-writer` now fail loudly on non-numeric or zero `PORT`, `HISTORY_WRITER_PORT`, `--port`, `HISTORY_POLL_MS`, and `--poll-ms` values instead of silently falling back to defaults.
- **Tests and docs.** Added Rust unit tests for `XDG_DATA_HOME` precedence and strict port/poll validation, integration tests in `cli_db.rs` for active-WAL online backup and no-overwrite refusal, Bun CLI tests in `tests/tinytop-script.test.ts` for systemd env propagation, newline rejection, and `db backup` delegation, and updated `docs/guides/OPERATIONS.md` and `PROGRESS.md`.

## 0.17.0 - 2026-12-04

Task 4 of the history store stall and 19 GB growth plan (`docs/plans/2026-12-01-history-store-stall-plan.md`, ADR 0039): SQLite schema v7 replaces per-mount `fs_samples` with volume-deduplicated filesystem history, configurable change threshold and heartbeat settings, and an atomic v6→v7 migration with a verified backup.

- **Schema v7 volume-deduplicated filesystem storage (`PRAGMA user_version = 7`).** Replaces legacy `fs_samples` with four normalized tables: `fs_volumes` (one row per backing volume), `fs_mounts` (`WITHOUT ROWID`, current mount-to-volume mapping), `fs_volume_samples` (`WITHOUT ROWID`, one usage sample per `(volume_id, captured_at_ms)`), and volume-linked `fs_mount_events` (`WITHOUT ROWID`, exact point-in-time mount presence and volume-attachment timeline). Block and network mounts collapse by `(filesystem, fs_type, size_bytes)` while `tmpfs`, `ramfs`, and `overlay` isolate per mount via `mount_scope = mount` so equal-sized virtual mounts never merge.
- **Configurable filesystem sampling threshold and heartbeat.** Added `filesystems.sampleChangeThresholdBytes` (default `1_073_741_824` = 1 GiB / 1024 MiB, range `0..=100 GiB`; `0` stores every change) and `filesystems.sampleHeartbeatMinutes` (default `15`, range `1..=1440`) across Rust (`tinytop-store`), Bun (`src/settings.ts`), and `Settings → History → Disk` (`#daemon-fs-change-threshold-mib`, `#daemon-fs-heartbeat-minutes`, registered in `daemonSettingsControlManifest`). Older settings documents omitting these fields decode cleanly using defaults or persisted values.
- **Atomic v6 → v7 migration with verified backup.** Before modifying a populated file-backed v6 database, creates `<db>.pre-v6.sqlite` via `VACUUM INTO` (after free-space headroom check and refusing to overwrite an existing backup) and verifies it on a read-only connection (`PRAGMA integrity_check = ok`, `PRAGMA user_version = 6`, exact `fs_samples` row count). Rebuilds filesystem tables inside one `BEGIN IMMEDIATE` transaction (re-checking `user_version` under the lock, ADR 0037), drops `fs_samples`, records a `schemaMigrated` audit event, and sets `user_version = 7`. Fresh v7 and migrated v6→v7 schemas are identical.
- **Updated history reads and bounded orphan-volume pruning.** `/api/history` and `/api/history/filesystems` assemble from `fs_volumes`, `fs_volume_samples`, and `fs_mount_events` with unchanged response contracts. `prune_detail_history_batched` drains expired `fs_volume_samples` (keeping each volume's newest carry-forward floor), expired `fs_mount_events`, gone mounts, and orphaned `fs_volumes` in bounded batches while evicting deleted `volume_id`s from the writer cache.
- **Tests and docs.** Added `agent/crates/tinytop-store/tests/migration_v7.rs` (8 tests, including a 3,000 bind-mount deduplication test collapsing to 2 volumes / 4 samples, `tmpfs`/`ramfs`/`overlay` isolation, threshold/heartbeat gating, verified `.pre-v6.sqlite` backup, and orphan-volume pruning/remount), `tests/filesystem-sampling-settings.test.ts` (Bun), ADR 0039 (`docs/adr/0039-schema-v7-volume-deduplicated-filesystem-history.md`), and updated `docs/guides/API.md`, `PLAN.md`, and `PROGRESS.md`.

## 0.16.2 - 2026-12-04

Task 3 of the history store stall and 19 GB growth plan (`docs/plans/2026-12-01-history-store-stall-plan.md`): read routes get their own read-only SQLite connection pool with a shorter acquire timeout, `/version` and `/api/snapshot` expose sampler health and lag, and the dashboard shows a staleness banner when the newest sample falls behind.

- **Dedicated read-only SQLite pool.** `SqliteHistoryStore` now maintains a separate read-only pool (`READER_MAX_CONNECTIONS = 4`, `read_only(true)`, `PRAGMA query_only = ON`, `READER_ACQUIRE_TIMEOUT = 3 s`) for file-backed WAL databases alongside the single writer connection (`WRITER_ACQUIRE_TIMEOUT = 10 s`). API reads (`get_settings`, `history_coverage`, `stats`, `read_history*`, `read_tier_buckets`, `count_*`) no longer queue behind writes or maintenance.
- **Sampler health and lag on `/version` and `/api/snapshot`.** Both `/version` (`/api/version`) and the `/api/snapshot` (`/snapshot/latest`) response envelope now include a live-computed `sampler` object reporting `lastTickDurationMs`, `lastMaintenanceDurationMs`, `lastSampleAtMs`, `pollIntervalMs`, and `lagMs`.
- **Dashboard staleness banner.** Added `#staleness-banner` (`role="alert"`, hidden when healthy) driven by `evaluateSampleStaleness` in `ladder-rules.js` (triggers when the newest sample is older than `max(5 s, 3 × pollIntervalMs)` and updates the live badge to **Stale**), with fallback to `snapshot.timestamp` on runtimes without `sampler`.
- **Tests.** Added `read_routes_do_not_block_while_writer_connection_is_held` (`tinytop-store`), `api_reads_succeed_while_writer_connection_is_held` and `version_and_snapshot_report_sampler_tick_maintenance_and_lag` (`tinytop-agent`), and `tests/dashboard-staleness.test.ts` (Bun).

## 0.16.1 - 2026-12-04

Task 2 of the history store stall and 19 GB growth plan (`docs/plans/2026-12-01-history-store-stall-plan.md`): history maintenance moves off the sampler tick onto its own budgeted background task with bounded batched deletes, and the collection loop uses `MissedTickBehavior::Delay`.

- **Maintenance off the sampler.** `collect_and_store` no longer awaits `maintain_history` on every sampling tick. Scheduled maintenance runs in its own background task (`spawn_maintenance_loop`, every `30 s`, `MissedTickBehavior::Delay`) with a `2 s` wall-clock budget (`DEFAULT_MAINTENANCE_BUDGET`), and logs `duration_ms` and `budget_exhausted` whenever work ran, the budget expired, or a pass took `>= 100 ms`.
- **Bounded batched deletes for detail and gone-mount pruning.** `prune_detail_history_batched` applies the 5,000-row batch pattern (`DETAIL_PRUNE_BATCH_ROWS`) to `fs_samples`, `fs_mount_events` (`WITHOUT ROWID`), gone-mount `fs_samples` and `fs_mount_events` (oldest-first so a mid-mount budget stop preserves the latest `present = 0` marker and resumes cleanly), `process_samples`, and `process_samples_fast`, yielding between batches and stopping when the time budget expires.
- **No burst catch-up after a slow tick.** `spawn_collection_loop` now sets `tokio::time::MissedTickBehavior::Delay` on its collection interval, closing the 2026-10-09 `BACKLOG.md` item.
- **Tests.** Added `sleeping_maintenance_step_does_not_delay_the_next_sample` and `collect_and_store_does_not_run_maintenance_inline` in `tinytop-agent`, plus `prune_detail_history_batched_respects_batch_limit_and_time_budget_and_resumes_gone_mounts` in `tinytop-store`.

## 0.16.0 - 2026-12-04

Task 1 of the history store stall and 19 GB growth plan (`docs/plans/2026-12-01-history-store-stall-plan.md`, ADR 0038): container-runtime mounts are excluded by default in both runtimes and opt-in through Settings.

- **New setting `filesystems.includeContainerMounts` (default `false`).** Persisted in `app_settings` (`tinytop-store/src/filesystem_settings.rs`) and mirrored in the legacy Bun runtime (`src/settings.ts`). Carried through settings read, validation, `PUT /api/settings`, config export, and config import; absent `filesystems` blocks in older documents preserve persisted settings, while non-object `filesystems` blocks and non-boolean `includeContainerMounts` values are rejected.
- **Container-runtime mount filter in both collectors.** Mounts strictly beneath a named container-runtime root (`CONTAINER_RUNTIME_MOUNT_PREFIXES` in Rust `agent/crates/tinytop-collectors/src/container_mounts.rs` and Bun `src/container-mounts.ts`) are dropped unless `includeContainerMounts` is enabled. Observed prefix on the development host: `/mnt/wsl/docker-desktop-bind-mounts` (3,203 aliases of `/dev/sdd`). Conventional prefixes (not observed on this host): `/mnt/wsl/docker-desktop`, `/var/lib/docker`, `/var/lib/containerd`, `/run/docker`. Matching is component-bounded after stripping trailing slashes: a dedicated mount at `/var/lib/docker` itself or a sibling like `/var/lib/dockerfoo` is kept. On Linux, excluded mounts are dropped before `statvfs(2)` inode reads.
- **Immediate effect on toggle (ADR 0031).** Changing `filesystems.includeContainerMounts` invalidates the collector's slow filesystem cache so the next sample re-enumerates immediately without waiting for `detailIntervalSec`.
- **Dashboard Settings switch.** Added **Include container mounts** (`#daemon-include-container-mounts`, `role="switch"`) to Settings → General → Daemon, registered in the ADR 0034 settings integrity manifest (`daemonSettingsControlManifest`).
- **Tests.** Rust unit and integration tests cover the path predicate, a 3,000-alias Docker Desktop fixture dropping to 5 mounts by default and shrinking the serialized `filesystems` payload below 2 KiB (>500× smaller than opted-in), immediate re-enumeration on toggle, `filesystems` settings round-trip and non-boolean/non-object rejection, and `/api/snapshot` payload shrinkage via the agent router. Bun tests (`tests/container-mounts.test.ts`) pin exact prefix parity with Rust, verify the 3,000-alias Bun collector fixture, settings round-trip/rejection, `/api/snapshot` toggle, and dashboard switch markup.
- **Docs.** Added ADR 0038 (`docs/adr/0038-container-runtime-mounts-excluded-by-default.md`) and updated `docs/guides/API.md`, `PLAN.md`, and `PROGRESS.md`.

## 0.15.2 - 2026-10-09

The fixes from the deep review of the whole batch (`docs/reviews/2026-10-09-deep-batch-review-0.13.0-0.15.1.md`). No change to the daemon's behaviour, the schema or the routes.

- **A test now owns the one line that keeps a process command line from being read as markup.** The dashboard script may assign `innerHTML` in exactly two places, the pause button's constant icons; a third fails `tests/dashboard-process-views.test.ts`. The code was already safe; nothing guarded it.
- **The CPU regression test's busy child ends by itself** after a bounded loop, so a test run that is killed cannot leave a process holding a core.
- **The guides say that per-process CPU recorded before 0.15.1 is not usable** (`docs/guides/API.md`, `GUIDE.md`); before, only this file and the backlog said so.
- `docs/guides/API.md`: a host with fewer than N processes returns fewer than N rows. `PROGRESS.md` is current. The plan's deploy section is reordered: build elsewhere, keep the old binary, stop, back up, install, start.

## 0.15.1 - 2026-10-09

Fix: per-process CPU was 0.0 % for almost every process in almost every sample, so the "by CPU" list was not ranked by CPU. In the Linux collector; no schema, route, setting or dashboard change.

- **Cause.** On every tick the collector rebuilt `sysinfo`'s CPU list (`refresh_cpu_list`) just before refreshing the process table. `sysinfo` computes a process's CPU as its CPU time since the previous refresh divided by the machine's CPU time between its last two readings; the rebuild replaces that state with a new one whose previous reading is zero, and the process refresh a few milliseconds later does not read again (it re-reads at most once per 200 ms). Every process's CPU time for one tick was therefore divided by the machine's CPU time **since boot**. Measured 2026-10-09, 19 hours after boot, on a process using a whole core: `0.0021 %`, equal to the predicted quotient to four digits. The same lines are in 0.12.1 and the stored history shows the same pattern back to 2026-09-09; the memory-ranked process work of 0.13.0–0.15.0 neither caused nor fixed it.
- **Why history holds a few non-zero rows.** Soon after a reboot the divisor is still small, so busy processes read above 0.05 % for the first hours: the host was restarted twice on the evening of 2026-10-08, and the non-zero rows of that night start at a stored host uptime of 142 s (0.3 %; 18 % in the first sample after the second restart) and thin out to nothing as the uptime grows. And when a tick was slow enough that more than 200 ms passed between the rebuild and the end of the process scan, the divisor was only the time since the rebuild, and every process read several times too high (2026-10-09 15:31–15:34 UTC, during a heavy build: `redis-server` at 1353 %, five rows clamped at the 2800 % ceiling of a 28-core machine). Reproduced in a harness: 542–547 % for a process using one core. **Per-process CPU stored before this fix is not usable**, in either direction; nothing rewrites it.
- **Fix.** The collector no longer touches the CPU list; the process refresh maintains the machine's CPU reading itself. The first collection, which has no previous sample, waits 200 ms (`sysinfo`'s minimum; it was 120 ms, under it) between its two reads, so a one-shot `collect --json` and the first sample after `serve` starts report CPU over that window, as the host CPU figure already did. A collection that follows another within 200 ms (an on-demand `/snapshot/collect`, or the timer catching up after a slow tick) keeps the process table of the previous one instead of refreshing it: refreshing would divide a few milliseconds of process time by the whole previous interval (measured 8.2 % for a process using one core). The rest of such a sample is read fresh.
- **The unit is unchanged and now stated**: a percentage of one core, 100 = one core fully used, up to 100 × the core count, the scale of `top` and `ps` (`docs/guides/API.md`). The dashboard, the stored columns and the legacy Bun collector (`ps` `pcpu`) already assumed it.
- **The "by CPU" list is now ranked by CPU.** With every value at 0.0 the list was decided by its tie-break (memory, then pid) and was in effect a second memory list. `process_rank.rs` is unchanged.
- **Verified on a throwaway instance** (own database and port, 60 s): tinytop against `top` over the same 1.5 s, in percent of one core: `rustc` 437.9 / 396.7, a one-core shell loop 94.6 / 94.1, a second `rustc` 94.6 / 94.1, the live tinytop service 48.3 / 47.1, `herdr` 10.6 / 11.1. Stored fast rows: 822 of 1,077 non-zero.
- Tests: `tests/process_cpu.rs` drives the real collector against a child process that burns one core: every tick, the first collection, and a collection straight after another; each fails on 0.15.0 (the last one fails without the 200 ms guard). The CPU list of a sample must also not add up to more than the machine.
- Not changed, not tested: the `sysinfo`-only collector for macOS and Windows (`common.rs`) rebuilds the CPU list on every tick in the same way and was not built or run here. A process first seen in a sample reads 0 there; that is `sysinfo`'s behaviour.

## 0.15.0 - 2026-10-09

Task 3 of the memory-ranked processes plan (`docs/plans/2026-10-09-memory-ranked-processes-plan.md`): the dashboard and the documentation. No collector, store, schema, route or setting changes; the Rust agent must be rebuilt to serve the new dashboard, because it embeds the assets.

- **The process table shows one of two lists: By CPU or By memory.** A control labelled **List** sits above the table, beside Search and Density. By CPU is the default, so the table after an upgrade is the one it was before, with one more column. By memory ranks by resident memory (RSS) plus swap, which is what the sample has stored since 0.13.0: a process that has been swapped out and shows almost no RSS is still listed. In that view the line under the heading reads "Top local processes by memory: RSS plus swap, so a swapped-out process still ranks.", and the RSS and Swap headers are underlined together and read `RSS + SWAP`.
- **A Swap column**, between RSS and GPU, and a Swap figure in the process detail dialog. `0 B` is a measured zero; a dash means the value is not known (it is absent from the sample). The column sorts like the others, with unknown below zero.
- **The same control works on a past sample.** Scrubbing the timeline shows that capture's list. A capture that has no memory list (recorded by a writer older than schema v6, ADR 0037) is shown by CPU, By memory becomes unavailable, and one sentence above the table says so: "This capture has no by-memory list: it was recorded without memory ranks or per-process swap, so its processes are shown by CPU." The remembered choice is not changed, so the memory list comes back on the next capture that has one.
- **The counter counts the list on screen.** A sample now carries between N and 2N processes; `12 / 12 rows` is the shown list (after the search filter / in the list), not the union.
- **Choosing a list and sorting a column are one mechanism.** Choosing a list sets the table's sort to that list's own order (By CPU: CPU descending, as before; By memory: rank order, which no single column expresses, so no header is highlighted). Clicking a header then sorts inside the shown list; choosing the list again returns to its order. Both are stored with the other view preferences in `localStorage` (`tinytop.processView`, beside `tinytop.processSort`).
- **The control is a labelled group of two buttons with `aria-pressed`**, the same pattern and the same style rules as the graph-type and history-range choices. It is not a tablist and not a second switch (ADR 0032, ADR 0033). When a capture has no memory list, By memory is `aria-disabled` rather than `disabled`, so it keeps keyboard focus while the timeline is scrubbed, and it is described by the sentence above.
- **The table fits a 720 px window again, in both lists.** Before this change it already needed 777 px there (the Details column was out of sight and a byte figure wrapped onto two lines); with the Swap column it needed 839 px. Inside the process panel the command column now gives way instead of holding 420 px, and no cell wraps. Measured in a real browser at 720 px, all five themes, both lists: table 647 px in a 647 px container, page 705 px in 705 px. At 1280 px the command column is 492 px where it was about 440 px. The full command stays in the cell's `title` and behind Open.
- **The legacy Bun runtime shows a working table.** Its collector reports no ranks and no swap, so its rows are read as the CPU list in the order received, with By memory unavailable, the same sentence, and a dash in every Swap cell.
- The rules are pure functions in `ladder-rules.js` (`processListsFrom`, `processViewFor`, `sortProcessRows`, `formatSwapBytes`, `processCounterText`, `naturalProcessSort`) with their own test file, `tests/dashboard-process-views.test.ts`: both lists out of a union; a capture with no memory rank anywhere; a mixed capture whose unranked row lands in neither list; absent swap against a measured zero; N = 1; duplicate ranks keeping arrival order; the counter text; the Bun collector's shape; and source guards for the control's structure, the `[hidden]` restatements and the single switch implementation. Two rules were broken on purpose (unknown swap formatted as `0 B`; a missing memory list returned as an empty one): five tests failed, and passed again once restored.
- Docs: `docs/guides/API.md` now documents the process object once for every route that returns it, with `swapBytes`, `cpuRank`, `memoryRank`, the N-to-2N row rule and the three cases a client must handle, and corrects `/api/history/processes` (`rank` is the row ordinal; which keys are `null` and which are omitted). `README.md`, `GUIDE.md`, `ARCHITECTURE.md` and `PROGRESS.md` are brought current; `CLAUDE.md` states the one exception to "the two runtimes must stay behaviourally identical".
- Not changed: no route gained a parameter, and the dashboard still reads history through `/api/history`. Not tested: the Bun server's own page in a browser (its rows were reproduced by stripping the keys from the Rust daemon's responses); a host with a GPU, where the table has one more column at 720 px.

## 0.14.2 - 2026-10-09

The five rulings on the deep review of schema v6 (`docs/reviews/2026-10-09-deep-review-0.14.0-c22b57a-schema-v6.md`). No schema change, no new setting, no new route.

- **Process rows with no rank at all are read back as a CPU list (ADR 0037).** If a daemon older than 0.14 is still running when a newer binary migrates the database, it keeps inserting its ten columns into the new tables and leaves `cpu_rank` and `memory_rank` empty — no error, and those rows appeared in neither list. A capture in which *every* row has both ranks empty is now returned with `cpuRank` equal to `rank` on each row, in `/api/history/processes` and in the processes of `/api/history` samples. A capture in which at least one row has a rank is returned exactly as stored; a capture that mixes ranked and unranked rows is not repaired. Nothing is written back to the database.
- **A snapshot stored without ranks comes back with them.** It is still stored with both ranks empty, and the sample returned by the insert (and any later read) now carries `cpuRank` = position, where it used to return the processes unchanged.
- **Two daemons starting on one database no longer produce a misleading error.** The v5→v6 migration now takes the write lock first (`BEGIN IMMEDIATE`) and reads the schema version again once it holds it. The process that arrives second waits, finds the file already migrated and opens it normally: one migration, one `schemaMigrated` marker. Before, the second process failed at its first `ALTER` with "database is locked" and was told to look for a trigger or a view.
- **A database that stays locked says so**: `the database is locked by another process: … could not take the write lock for the schema v6 migration`, with the remedy `another tinytop process holds the database — stop it (./tinytop stop, or ./tinytop systemd stop for the service) or wait for it to finish, then start again`. The wait is the connection's 5 s busy timeout.
- **A version other than 5 or 6 found under the lock is refused** (`schema v6 migration found schema version N after taking the write lock`), with the file untouched.
- **The migration refuses a file that a 0.13.0 binary wrote to, where it can tell.** Before the first write it counts the rows of every capture in both process tables and stops if any holds more than 50 (`MAX_TOP_PROCESS_COUNT`): before 0.13.0 a capture never exceeded the configured process count, so a larger one already uses `rank` as an ordinal and the backfill would label its memory-only rows as CPU-ranked. The error names the table, the number of such captures and the largest. A 0.13.0 capture of 50 rows or fewer cannot be told apart from an older one and is not caught.
- **Measured** on 920,000 process rows, six runs with the new lock and the capture check: 937–1,081 ms inside the migration (1.12–1.28 s for connect, migrate and close). With the check removed in the same session: 910, 933 and 1,211 ms, so the check costs less than the spread between runs. Across every measurement so far the migration takes 0.86–1.30 s.
- The `durationMs` of the `schemaMigrated` marker now starts when the write lock is held, so it excludes time spent waiting for another process.
- Corrected in the 0.14.0 entry below: the migration "rewrites no existing value" (it does write `cpu_rank` on every existing row), and its measured range.
- Tests: two stores racing to migrate one file, eight rounds; a migrator held behind a lock while "the other process" migrates on a second connection, through the migration function and through the store's own connect; a version of 4 and of 7 found under the lock; the locked-database error text, with the lock held for the whole busy timeout; a capture of exactly 50 rows migrating and one of 51 refused with the file compared byte for byte; an old-shape ten-column insert into a v6 table read back through every process read path, with the stored rows queried before and after; mixed and memory-only captures returned as stored. Not tested: two separate operating-system processes (the tests use separate connections and pools in one process, which is what SQLite's locking sees), and the older migrations, which this change does not touch.

## 0.14.1 - 2026-10-09

The three accepted findings of the mechanical review of 0.13.0 (`docs/reviews/2026-10-09-mechanical-review-0.13.0-e70160c.md`, findings 1, 2 and 4). No snapshot field, API route, schema or setting changes.

- **A swap read that runs over its budget now tells the operator.** The Linux collector reads one `status` file per process on every tick, against a named budget of 30 ms (`SWAP_READ_BUDGET_PER_TICK`). Until now nothing in the daemon looked at the result, so a host with several thousand processes ran over it unseen. The collector now writes one line to standard error (the service log): `process collector warning: per-process swap read took 41.3 ms for 2314 processes, over the 30 ms per-tick budget; the read is not shortened, and this warning repeats at most once every 60 minutes`. The read itself is unchanged: it is never shortened or skipped.
- **The warning is rate-limited to one line an hour per collector** (`SWAP_BUDGET_WARNING_INTERVAL`, a constant, not a setting). A host that is over budget is over it on every tick, which unlimited would be 57,600 lines a day at the default 1.5 s interval. The hour runs from the last line written; a read inside the budget neither warns nor resets it, so a host that dips under the budget and back does not warn more often.
- Tests: an overrun warns once with the exact text; a second one inside the hour is silent and one at the hour warns again; a read inside the budget (the budget itself included) never warns; one nanosecond over is an overrun; a clock that steps backwards stays quiet. The decision takes the time as a parameter, so none of them waits. Not tested: that the line reaches standard error, which is one `eprintln!` of the tested text.
- **The tie-break test for the memory list can now fail.** It tied two processes on memory with the busier one also holding the lower pid, so "CPU descending" and "pid ascending" gave the same order and the test passed with the CPU key removed. The busier process now has the higher pid, and the memory order is asserted on its own.
- **The live swap test no longer assumes every Linux kernel writes a `VmSwap:` line.** It looks at every status file under `/proc` itself first: where none has the line, unknown swap for every process is checked as the correct result; where any has it, the collector must still read this process's own swap and must not come back empty.

## 0.14.0 - 2026-10-09

Task 2 of the memory-ranked processes plan (`docs/plans/2026-10-09-memory-ranked-processes-plan.md`): the store. The dashboard and the API documentation are task 3.

- **Schema v6 (ADR 0036): process history keeps both lists and per-process swap.** `process_samples_fast` (per tick) and `process_samples` (per minute) gain three nullable columns — `swap_bytes`, `cpu_rank`, `memory_rank` — and the store now writes and reads them. Until now it dropped the three fields the collector started producing in 0.13.0, so a sample read back from history had lost its memory ranking and its swap.
- **`rank` is now the row's ordinal within its sample**, still the primary key with `captured_at_ms`, and no longer "the CPU position": the CPU list comes first, so `rank` equals `cpu_rank` on the first N rows, and the memory-only rows follow. History is still returned in `rank` order.
- **The migration adds columns in place — no table is rebuilt, no row is deleted and no existing value is rewritten.** It runs once, at the first start of this version, in one transaction: a v5 file either becomes a v6 file or is left exactly as it was. Rows already stored get `cpu_rank = rank` (they were the top N by CPU, in CPU order); their swap and memory rank stay empty, because they were never measured.
- **Measured: 0.86–1.30 s** for 920,000 process rows (0.86–0.96 s in the first three runs, 1.30 s in the deep review's run; the live database held 795,468 on 2026-10-09), growing the file by about 4.5 bytes per row. The dashboard is unavailable for that second; no start timeout applies.
- **A process table the migration does not recognise stops the daemon instead of being altered** — for example a column of the same name added by hand. The error lists the expected and the found columns; the remedy is to restore a backup (`./tinytop db backup`) or move the file aside.
- **No way back to 0.13.0 on the same file**: an older binary refuses a v6 database. Take the backup before deploying.
- `/api/history/processes` rows, and the processes inside `/api/history` samples, now carry `swapBytes`, `cpuRank` and `memoryRank`. Each is omitted when unknown or when the process is not in that list, so every row that was returned before is unchanged; what is new are the fields and the memory-only rows after the first N.
- The per-minute table is a copy of the one tick that was due, as before — ranks and swap are not averaged across a minute.
- A swap value too large for SQLite's integer is refused the same way an oversized resident size is: that tick's process rows are not written, the metric sample is kept, and the writer logs a warning.
- A sample holds between N and 2N process rows (17 at the default 12 when measured on 2026-10-09), so process history grows by about 40 % at the default.
- Tests: migration from every earlier schema version, empty and populated; the backfill, with every pre-existing column compared bit for bit; a failure injected after the first table was already altered, leaving the file untouched; fresh and migrated shapes compared; write and read-back of samples in both lists, CPU-only, memory-only and with unknown swap, at N, between, and 2N rows. The four `tinytop-agent` tests that could only check row counts now check both lists on the sample read back from the store.
- Not changed: the archive database and the monthly CSV exports hold hourly metric buckets only and never contained process rows.

## 0.13.0 - 2026-10-09

Task 1 of the memory-ranked processes plan (`docs/plans/2026-10-09-memory-ranked-processes-plan.md`): the collector and the snapshot types. Nothing is stored yet — the store, the API and the dashboard are tasks 2 and 3.

- **A sample is now the union of two process lists: the top N by CPU and the top N by memory**, where memory is resident plus swapped. It was the top N by CPU alone, and on 2026-10-09 only 7 of the top 12 by memory were also in the top 12 by CPU. `topProcessCount` is the length of *each* list, so a sample holds between N and 2N rows; a process in both lists appears once.
- **Swap per process**: `ProcessSnapshot` gains `swapBytes`, read on Linux from the `VmSwap` line of `/proc/<pid>/status`. A swapped-out process shows almost no resident memory (the live `mai-core` had 0.1 GB resident and 2.6 GB in swap), so ranking by resident memory alone would still have missed it. A process that exits during the read, a kernel thread (no `VmSwap` line), a refused open and a malformed line each leave that one process's swap **unknown** — the field is omitted, never written as `0` — and never fail the sample. macOS and Windows report no per-process swap; the field stays unknown there and the memory list ranks by resident memory.
- **Two ranks per process**: `cpuRank` and `memoryRank`, zero-based positions in their lists, omitted when the process is not in that list. All three new fields are optional in JSON, so a snapshot written before them still deserializes.
- **The CPU list comes first, in CPU order**; the processes that are only in the memory list follow, in memory order. A consumer that reads the first N rows sees the CPU ranking it saw before.
- **Ties are now broken deterministically.** They were left to the iteration order of the process table (a hash map), so idle processes could reshuffle between two identical ticks. CPU list: CPU descending, then memory descending, then pid ascending. Memory list: memory descending, then CPU descending, then pid ascending.
- One selection function, `tinytop_collectors::process_rank::rank_processes`, serves the Linux collector and the `sysinfo` collector used on macOS and Windows, so the two cannot rank differently.
- **Cost of the swap read, measured, not assumed.** Memory ranking needs the swap of every process, so each tick reads one `status` file per process. Measured 2026-10-09 on this host (782–796 processes, release build, six runs of 25 ticks each, load average 6–8 on 28 logical CPUs): **the median tick cost 12.1, 12.6, 14.7, 14.7, 17.4 and 18.7 ms, the slowest single tick 26.7 ms** — 15–24 µs per process, almost all of it the kernel producing the text (opening and closing the files alone is about 5 ms). The collector's named budget, `SWAP_READ_BUDGET_PER_TICK`, is **30 ms: 2 % of one core at the default 1.5 s interval**. The cost is linear in the process count and the budget is not: the read reaches 30 ms somewhere between 1,250 and 2,000 processes, so **a host with several thousand processes will exceed it**. The read is kept on every tick regardless — reading swap only once a minute would leave the per-tick memory list ranking by resident memory alone and miss the swapped-out process. It is a constant, not a setting. `LinuxCollector::last_swap_scan()` reports each tick's duration and coverage, and `live_swap_read_cost_on_this_host` (an ignored test, run on its own) repeats the measurement.
- Four `tinytop-agent` tests asserted that a sample holds exactly `topProcessCount` rows. They now assert the stronger shape: a CPU list of exactly N with ranks `0..N` in order in the first N rows, a memory list of the same length, and N to 2N rows in total; where they read history back they assert N to 2N rows whose `rank` is the contiguous row ordinal. Test code only.
- The process text that the Linux collector builds and parses within one tick gained three columns (swap, CPU rank, memory rank). It is written and read inside `tinytop-collectors` only.
- Not changed: the legacy Bun collector keeps its own fixed list of ten processes ranked by CPU and reports neither swap nor ranks.

## 0.12.1 - 2026-10-09

Michel, after the 2026-10-09 memory incident: *"lets extend the apps to 12 instead of 7 and make it a variable in tinytop setting, with default of 12"*.

- **Each sample now keeps 12 processes by default instead of 8** — in the live process table, in `process_samples_fast` (per tick) and in `process_samples` (per minute). The count was already a daemon setting, `topProcessCount` (the **Processes** field under Settings → General → Daemon, `1`–`50`, in `GET`/`PUT /api/settings` and the export/import document since ADR 0007); only its default moved. The history looked like "seven" because `rank` is zero-based: `max(rank) = 7` is eight rows.
- **An existing install keeps its stored count.** The settings row stores the whole document, so a database that has ever saved settings carries `"topProcessCount": 8` explicitly and an upgrade does not rewrite it — a stored 8 cannot be told apart from a chosen 8. Set the field to 12 once in the dialog (or `PUT /api/settings`); it applies from the next collection.
- The default and the `1`–`50` bounds are now **named constants** (`DEFAULT_`/`MIN_`/`MAX_TOP_PROCESS_COUNT`) in `tinytop-store`, `tinytop-collectors`, `src/settings.ts` and the dashboard script instead of bare `8` and `1, 50` literals repeated across both runtimes. The copies cannot import one another, so `tests/top-process-count.test.ts` and a `tinytop-agent` test read all of them and fail on drift.
- No schema change: `rank` has no range constraint, the primary key is `(captured_at_ms, rank)`, and neither the prune nor the read path bounds it. A new store test writes 12 and 50 processes and reads back every rank from both tables.
- Cost, measured on the live 818 MiB database at 8 processes (`dbstat`): the two process tables and their four indexes hold 64.0 MiB at steady state (24 h of per-tick rows, 30 days of per-minute rows). Twelve is 1.5× the rows, so about **+32 MiB (+4 %)**. The command dictionary (`process_commands`, 225 MiB with its unique index) is not row-proportional and may also grow as four more processes per sample introduce command lines not seen before; that part is not predictable from retention settings.
- Not changed, and worth knowing: the list is ranked by **CPU**, not memory, so a process holding a lot of memory while idle can still be absent at 12. The legacy Bun collector keeps its own fixed 10 and does not read the setting.

## 0.12.0 - 2026-09-02

Michel, on the new Info tab: *"in services add the PID of the rust daemon? right?"* and *"also the open port"*.

- **Settings → Info → Services now names the process answering the page**: PID, the address it is listening on, the runtime, the executable and the database file. The Services group splits into **Daemon process** and **Optional services**, because the daemon is not an optional subsystem — it is the thing serving the dashboard.
- **`/api/version` gains a `pid` field.** It already carried the bound host and port, the executable, the working directory and the database path; only the pid was missing, and it is `std::process::id()` — one field, no new dependency. The addition is additive, and a daemon that does not send it renders *"not reported"* rather than a dash, so a missing field is never mistaken for a placeholder.
- Port `0` and pid `0` are treated as **values, not missing fields** — they are compared against `null`/`undefined` explicitly rather than by truthiness, and a test pins both.
- The executable and database paths get full-width rows and wrap on any character. Truncating the one value someone came to Info to copy would defeat the tab.

## 0.11.0 - 2026-09-02

Michel, pointing at the block under the history chart: *"the idea of dashboard is to see important information in a glance — why is this important as in first page dashboard? I would say, its place is in settings page, just add Info Tab in settings"*.

- **Seven reference blocks left the dashboard for a new read-only Settings → Info tab** (ADR 0035): the coverage stats (oldest / newest / DB / budget / budget used / rollups), the L1–L4 tier span cards, the archive, OpenTelemetry and thermal service lines, and the timeline event log. None of them answers a question you have *at a glance* — they answer questions you go looking for — and they were occupying the space directly under the primary chart to report that a service is off and that there is plenty of disk. Info groups them as **Coverage · Tiers · Services · Events** in the existing sub-tab pattern.
- **Info is always available**, unlike Metrics and Thermals: it has no capability to gate on, so each group shows its own empty state when the runtime reports nothing. A tab that vanishes between runtimes is worse than one that says "nothing to report".
- **The disk reading is split by severity, not by location.** `describeDiskCoverage` produces reference material when healthy (*"184 GiB free; minimum 5.0 GiB"*) and an **alert** when not (*"below 5 GiB. Shrink history or free disk before extending retention"*). The healthy form moved to Info; the alert stays on the dashboard and now renders **only** under pressure. Moving the block wholesale would have buried a warning behind two clicks and a tab — and because the row is no longer always present, its appearance is itself the signal.
- **The chart keeps its own readout.** `#history-sample-values` shows the values at the scrubbed point and has no meaning away from the chart, so it stays.
- **Not one renderer changed.** The blocks keep their classes and ids, and every renderer addresses its target by id, so only the container differs. The single addition, `syncInfoServicesEmptyState`, asks the DOM whether any service line is visible rather than re-deriving it from the coverage payload — so the empty state cannot disagree with what is on screen.
- **Info never truncates a value.** At the inherited column width `Sep 01, 11:44:23 PM` clipped to `Sep 01, 11:44:2…`, which is exactly the number you open the tab to read. Coverage columns are widened to fit a whole timestamp and a tier's two-timestamp range wraps to a second line. Verified in a browser: zero clipped elements and zero overflow across all four groups.

## 0.10.1 - 2026-09-02

Michel, on the raw settings document: *"in advanced you can give the document more space, since the window is larger"*, *"click on validate and see that the notification change the size"*, *"add scroll"*. Chasing that found two defects, one of them shipped in 0.9.0.

- **Fixed: the Thermals tab rendered an empty dialog, and the dialog's action buttons could be laid out below its bottom edge.** Wrapping Advanced's two fieldsets in sub-panels (0.9.0) added an opening `<div>` without its matching close, and the browser's error recovery silently re-parented everything after it: `#settings-panel-thermals` became a **child of the Advanced panel** — so it inherited `[hidden]` and showed nothing unless Advanced was also selected — and `.settings-dialog-actions` moved **inside the scrolling body**, which cost `.settings-card` the third row of its three-row grid (measured `102px / 716px / 0px`) and pushed Save, Cancel, Reset and Defaults out of the dialog where they could not be clicked. A parser repairs this kind of mistake silently, which is how it survived a release; the new `tests/dashboard-dialog-structure.test.ts` reads `<div>` **depth in the source** instead — all five tab panels must share a depth, the actions must be a sibling of the body, and the tags must balance. Verified against the shipped markup, where it reports Thermals at depth 4 against every other panel's 3.
- **Fixed: `.settings-dialog-body` had `min-width: 0` but not `min-height: 0`.** It is the `minmax(0, 1fr)` row of the card, and a grid item's default `min-height: auto` refuses to shrink below its content — so even correctly nested, a tall panel would squeeze the action row to nothing. This was also why showing the validation notice appeared to resize the dialog. The body is now the one scrolling region: after clicking Validate the dialog height and the action row's position are **unchanged** (818 px and 950 px, before and after), and the body scrolls 66 px instead.
- **The raw settings document editor now fills the dialog.** It has a sub-tab to itself since 0.9.0, so nothing sits beside it to keep short. Its height is derived from the dialog's own `min(820px, 100dvh - 2rem)` rather than from `100dvh` — the dialog is capped at 820 px, so on a tall window the viewport says nothing about the room available, and a first attempt sized against it produced an 880 px editor inside a 716 px box. It now renders 396 px where a binary search over the real layout puts the no-scroll maximum at 397 px.

## 0.10.0 - 2026-09-02

Michel, on the 0.9.0 dialog: *"FIX this ---> a sub-tab that unmounts silently drops settings on save"* and *"make nicer designs here"*.

- **A settings save now refuses a form it cannot read, instead of writing whatever the controls last held** (ADR 0034). `collectDaemonSettingsFromForm` reads 48 controls through an id-based cache taken at load, and a *detached* input still answers `.value` — verified in a browser: after removing a panel, `isConnected` is `false` and `.value` is still `"7"`. A missing one takes a fallback default. Either way the save serialised a value the user was not looking at and `PUT` it, with no exception, no failed request and no symptom until someone noticed their settings were wrong. 0.9.0 addressed this with a rule ("panels are hidden, never unmounted") and a test that greps the source; **a convention and a source-shape check are not a guarantee**, and unmounting an inactive panel is the obvious thing a future change would do. The save path now checks that every control it depends on reports `isConnected === true` and refuses by name if not. Proven end to end: with the Archive sub-panel removed from the document, the save produced **zero** `PUT`s and reported *"Nothing was saved: 4 settings could not be read — removed from the page after it loaded (Queryable archive, Cold CSV.gz archive, Cold after months, Archive directory)"*; the control case saved normally.
- **The check runs before any value is judged.** A range check on a detached input *passes* — it is checking the stale value — so continuing would produce a clean validation of data that never came from the form.
- **The manifest of guarded controls cannot fall behind the code**: a test extracts the `elements.*` set from the collect function and from the manifest and fails on any difference in either direction. Both drift classes were verified to fail it before shipping (adding a read without a manifest entry; deleting a manifest entry).
- **The retention ladder is now a list of tiers rather than a grid of boxes.** Four rows of `badge · resolution · on-off · span`, sharing explicit column tracks — not `auto`, which sizes per row and staggers them — so the columns read straight down and each tier's controls stay on its own row by construction. A switched-off tier recedes while its switch keeps full contrast. Row padding and gap are tuned to measurement: the earlier values overflowed a 720 px window by 9 px with the help paragraph open. Supersedes 0.9.0's two-column tier grid, which fixed the pairing but still read as eight unrelated boxes.
- **Fixed: the crate versions and both wrapper scripts were left at 0.8.2 when 0.9.0 shipped.** `/api/version` reads the `VERSION` file and correctly said 0.9.0, but `env!("CARGO_PKG_VERSION")` — which stamps the OTel `service.version` resource attribute and every exported settings document — still said 0.8.2. So exports misreported which build produced them. All four crates and both wrappers are now at the release version, and a new test asserts every restatement of the version agrees with the `VERSION` file, including that the newest CHANGELOG section matches. The bump had been a manual habit with nothing checking it, which is why it drifted the first time it was forgotten.

## 0.9.0 - 2026-09-01

The settings shell redesign (ADR 0033). Michel's four remaining instructions after using the deployed 0.8.1 dialog: redesign History, add a secondary row of tabs so nothing scrolls, do the same for Metrics, and add `(?)` help in sections and groups. (The fifth — the faulty toggle — shipped in 0.8.2.)

- **A settings panel with more content than a short viewport can hold now shows a secondary tab row.** General splits into Browser · Daemon · Thresholds · Display, History into Tiers · Archive · Disk, Advanced into Export · Document, and Metrics into the six `METRIC_REGISTRY` families built at runtime, so the sub-tabs cannot drift from the metrics they select. Thermals keeps no row because it already fits. **Every one of the 16 tab/sub-tab stops now measures overflow 0 at a 720 px window, including with a help paragraph expanded** — before this change General and Advanced scrolled at that height.
- **History is regrouped, and its tier rows are laid out in two fixed columns rather than `auto-fit`.** One flat fieldset held fourteen controls of three kinds, and because `auto-fit` wraps by rendered width, a switch for one tier landed between two *other* tiers' number fields. Each tier's enable switch now shares a row with its own days field by construction. Verified by geometry, not by eye: the four rendered rows are `L1 | L2`, `Enable L3 | L3 days`, `Enable L4 | L4 days`, `Keep L4 forever | Per-tick process history`.
- **The two tab rows are separate keyboard scopes.** Arrows move within the row that holds focus and never jump between rows; each row has its own roving `tabindex` and `aria-label`; the secondary selection is remembered per parent tab. Verified in a browser: arrows in History's row wrap without moving the primary tab, an arrow on the primary row moves primary and leaves History's sub-selection untouched, and returning to History lands on the sub-tab last used.
- **A sub-panel is hidden, never unmounted**, because `collectDaemonSettingsFromForm` reads through the id-based `elements` cache and a *detached* input still answers `.value` — unmounting would have kept saving, silently, with whatever a field held when it left the document. Proven end to end rather than asserted: four fields edited across three different sub-tabs, the dialog parked on a sub-tab holding none of them, and the captured `PUT /api/settings` body carried all four values.
- **Each settings group gains a `(?)` that expands a real paragraph in the DOM**, wired with `aria-expanded` and `aria-controls` rather than a `title` tooltip (invisible to touch, inconsistently announced). One paragraph per group, saying what the setting changes *and what it costs* — reasoning that has been written down in ADRs 0013–0021 since those decisions were made and had never reached the UI. Eight groups get one; OpenTelemetry, the raw document and CPU thermals deliberately do not, because they already carry permanently-visible warnings.
- **The OpenTelemetry group now lays out in columns.** ADR 0029 gave it one field per row because it shared the Advanced panel with the document editor and had half the width; with Advanced split into sub-tabs it owns the full width, and one field per row overflowed the short viewport by 43 px (measured). Supersedes that clause of ADR 0029.
- Metric family names now reach a DOM `id`, so they are folded to `[a-z0-9-]` and duplicates are suffixed — two families folding to one id would point two tabs at one panel and leave the other unreachable with no error.

## 0.8.2 - 2026-09-01

- **Every switch in the settings dialog was drawing two knobs** (ADR 0032). `styles.css` carried two switch implementations that could not override each other, because they drew the knob with *different pseudo-elements*: ADR 0028's `.settings-dialog input[type="checkbox"]` via `::after` at specificity (0,1,1), and a legacy v0.1.31 `.settings-group .toggle-row input[type="checkbox"]` via `::before` at (0,2,1), which won on track size and colour. Both matched every toggle, so all 13 rendered a 16 px knob travelling 18 px *and* a 12.79 px knob travelling 13.84 px — a 4.16 px offset when checked, which read as a smeared or half-thrown switch. Measured in a real browser before and after: **13 of 13 toggles painted two knobs; now 0 of 13.** The legacy block is deleted and ADR 0028's rule survives — it is the only one that also reaches the metric picker rows built at runtime — while adopting the legacy geometry (42 × 24 track, 16 px knob, 18 px travel), which is the size the dialog has used since v0.1.31 and the better pointer target.
- **The on-state switch colour now follows the theme accent instead of a pinned amber.** On `ember` this is a near-identical orange; on `solar`, `aurora`, `matrix` and the default it changes from orange to that theme's cool accent. This is deliberate: `.history-series-toggles` and `.inline-toggle` already use `accent-color: var(--cyan)`, so the dialog switches were the only accented control in a different hue. ADR 0032 carries an errata recording that its own first statement of this consequence was wrong for `solar`.

## 0.8.1 - 2026-09-01

- **The D1 regression test no longer depends on how many processes the host exposes.** It persisted `topProcessCount = 3` and asserted the inserted count was `<= 3`, comparing against a bare default collect *only* when the host showed more than three processes — so on this workstation (default collect returns 8) the contrast fired and the test was meaningful, while inside a containment lane with a tiny process table the comparison was skipped, the surviving assertion was `3 <= 3`, and the **unfixed code would have passed too**. It now collects twice into separate fixture databases with `topProcessCount` 1 and 2 and asserts exact counts and strict ordering, so it fails on any host with at least two processes; "fewer than two visible" is a hard failure rather than a warning. Found by the blind review of lane S1, which was dispatched *after* 0.8.0 because that lane had been the only one to ship unreviewed.
- The 0.6.0 changelog's known-limitation line still told a 0.7.2 reader that `collect` never reads persisted settings. It was true of 0.6.0 and a changelog records what shipped, so the sentence is preserved verbatim with a fixed-in-0.7.2 pointer appended rather than rewritten.

## 0.8.0 - 2026-09-01

Settings correctness: the three defects from `docs/reports/2026-08-31-settings-defect-inventory.md`, planned as S1/S2/S3 and shipped as 0.7.2, 0.7.3 and this release. Michel's instruction: *"please proceed with S1-S3"*.

- **A settings change made through the dashboard or API now configures the collector before the response returns** (D2, ADR 0031), so a toggle stops reading as a broken switch. It applies to `PUT /api/settings` **and** `POST /api/settings/import` — the plan named only the PUT, but an import is equally a settings write; an import *dry run* stays non-mutating. The change is effective from the next collection, which begins after the save returns; it does not alter a collection already in flight.
- **The configure path now reads the newest persisted settings while holding its configuration guard**, which closes a race the obvious implementation would have introduced. The tick reads settings and applies them with a history prune in between, so a write landing in that window would have been reverted for a tick by the tick's older snapshot — and the `applied == desired` guard cannot detect that, because it would compare the new config against the old one, find them different, and apply the old one. Making the guard the single serialization point means the last writer to the store is always the last writer to the collector. The tick order is otherwise unchanged, and the idempotence guard is now load-bearing rather than an optimisation.

## 0.7.3 - 2026-09-01

- **The dashboard's thermal validator now mirrors the backend's rule *order*, not just its wording** (D3). The backend is the only validator that can refuse a write, so the client must fire the same rule with the same words; otherwise the message an operator sees depends on which validator ran first. The inventory recorded this as three diverging strings, but re-reading both sides found more: the backend loops **per chip in array order**, returning on the first offending *element* (pattern → reserved → duplicate), while the client scanned the whole array **per rule**. For `["cpu_a","cpu_a","amdgpu"]` the server answered *duplicate* and the client answered *reserved* — so aligning only the strings would have looked fixed while a different rule still fired. The client now walks the array once, per element, in the backend's order, and the three diverging messages match `thermal_settings.rs` verbatim; the pattern message already agreed and is untouched. The duplicate message stops being a constant and **names the offending chip**, as the backend's `format!` does, so an operator learns which entry repeats.
- Thermal bars and severity now honour the whole of ADR 0026 decision 4's `0 < t <= 200 °C` band instead of only its lower half. A ceiling outside the band makes the bar absent rather than scaling every reading against a nonsense maximum — which is what sheep's nvme `temp2_max` of `65261850` would otherwise do, rendering a permanently-empty bar with no explanation.
- A thermal reading with a missing, empty, or non-string `chip` no longer heads a group rendered as the literal string `undefined`; such readings group together under `unknown`. They are not dropped — losing a reading is worse than labelling it. Both of these are unreachable from our own backend and are deliberate defence against any other producer of the same shape.

## 0.7.2 - 2026-09-01

- `tinytop-agent collect --json` without `--sqlite` remains hermetic and uses collector defaults without opening a database, while `collect --json --sqlite <db>` configures the collector from that target database's stored settings before inserting the row.

## 0.7.1 - 2026-09-01

Three defects Michel found using 0.7.0, two of them in the dialog 0.7.0 had just shipped and one pre-existing (ADR 0029, ADR 0030).

- **The settings dialog closed itself when you switched tabs** (ADR 0029). Michel diagnosed the mechanism himself — *"the window change sizes and suddenly under the mouse is NOT setting windows so it closes itself"* — and that is exactly it, in three parts: each tab carries a `focus` listener, and focus lands on **mousedown**, so the panel swapped and the content-sized dialog resized *before mouseup*; a `<dialog>` is centred, so shrinking moved its top edge **down**, out from under the pointer; and a `click` is dispatched to the **nearest common ancestor of the mousedown and mouseup targets**, which for a press inside and a release on the backdrop is the dialog itself — so `event.target === settingsDialog` matched and the dialog dismissed itself mid-click. The dialog is now **one fixed box for every tab** (`height: min(820px, calc(100dvh - 2rem))`, `.settings-card` at `height: 100%`), so no tab switch can move it under the pointer, and the tab row no longer jumps. The dismiss handler additionally requires the gesture to have **started** on the backdrop, which removes the whole class — including the quieter case where dragging to select text in the Advanced document editor and releasing past the edge closed the dialog and discarded the edit.
- **Every tab now fits the fixed box without scrolling**, on Michel's instruction to redesign any tab that did not. Measured in a real browser against 650px of body: general 672→**629**, history 372→353, metrics 884→**621**, thermals 185→174, advanced 783→**447**; the dialog reports a single height (820) across all five tabs. Metrics fits because families now sit **side by side**, each listing its metrics in one column. Advanced is now **two columns** — the OpenTelemetry fields one per row on the left, the raw settings document on the right where a JSON editor wants the height, its editor flexing to fill and its Validate/Apply beneath it at normal button size. General needed no redesign, only a tighter shared rhythm. `overflow: auto` stays on the body purely as a small-viewport fallback. Two selectors were also found **silently dead**: `.metric-family` and `.advanced-document-settings-group` tie with `.settings-group` on specificity and lose on source order, so the first never applied its single-column rule and the second lost `display: flex` to `display: grid` — which laid the JSON editor out *beside* its buttons. Both are now panel-scoped, with a comment saying why.
- **A historical timeline was pushed sideways by live samples** (ADR 0030) — pre-existing, not introduced by T18, and reported as *"if i choose anything which is not NOW in timeline, the current metric keep pushing it"*. `renderSnapshot` called `pushHistory` unconditionally, so every poll appended the current sample to the array the chart draws, whatever window was selected. The visible symptom was live points piling up at the right edge of a window that should end where the user asked; the worse one was silent, because `hydrateHistoryPoints` downsamples a selected window to the 1200-sample render cap, so each live push then made `trimHistory` **evict the oldest point of the chosen window** — about one per tick, replacing the whole selected range with live data inside half an hour. Now only the `live` window charts polled samples (`liveSampleEntersHistory`), while a historical window with nothing scrubbed still renders the **tiles** from the live snapshot (`liveSampleDrivesTiles`) so the chart shows the past and the gauges still report now; a scrubbed selection wins over both. The tile render must run **after** `renderSelectedSample`, which otherwise re-renders the tiles from the window's last stored raw sample and froze the gauges — caught in the browser, not by the wiring test, and now pinned by an ordering assertion.
- Verification: Rust **28 suites / 411 passed / 0 failed / 2 ignored**, Bun **261 passed / 0 failed across 22 files** (254 at 0.7.0; +7 regression tests), `rustfmt --check` and clippy `-D warnings` clean. Behavioural proof for the timeline fix used a control rather than a single observation: on `15m` the sample counter held at 300 across 7 s while the tiles changed 3 times, and on `live` over the same interval the counter moved 161 → 165 — the historical window frozen, live still streaming, tiles alive in both. The fixed-box and fit measurements above were taken in a real browser against a scratch daemon on a throwaway database; the live `:4274` was never used as a test target.

## 0.7.0 - 2026-09-01

Phase 5, Task 18: the OTel metric registry with per-metric export selection, the tabbed settings dialog it needed, and a settings UI that finally looks like a control surface (ADR 0027, ADR 0028). The thirteen exporter instruments stop being string literals at their construction sites and become one `METRIC_REGISTRY` the daemon builds from and `GET /api/otel/metrics` serves, so the dashboard never hardcodes a metric list and "advertised" cannot drift from "exported". Selection is stored as the **disabled** set (`otel.disabledMetrics`, default empty), which is the direction that survives an upgrade: a metric added in a later release ships ON rather than silently off. A well-formed name this build does not know is accepted, preserved byte-identically and shown inert, so one fleet configuration round-trips across TinyTop versions instead of quietly losing a newer release's choices.

**The cost lever, measured rather than asserted.** ADR 0027 justified selection as a per-series cost lever and estimated "of the order of forty active series" on this box, of which turning off `system.filesystem.*` would remove "of the order of half". Measured end to end on this host — a scratch daemon on a throwaway database exporting to a capture receiver, the OTLP protobuf decoded and its data points counted — the real numbers are larger and the lever is stronger than the ADR claimed: **98 series across 13 metrics with everything enabled, 14 series across 11 metrics with the two `system.filesystem.*` metrics disabled — 84 series removed, an 85.7 % drop.** The filesystem pair alone is 84 of the 98 (28 mounts × 1 for utilization, 56 for usage). The two disabled metrics are **absent from the request entirely** — 11 metrics present, not 13 carrying zeros — which is ADR 0027 decision 6 (skipped at record time, never recorded-then-stripped) holding on real traffic.

- Agent / store (T18, `ari-sol-deep`): `METRIC_REGISTRY` as a `[MetricDescriptor; 13]` so the count is enforced by the type, with `descriptor()` panicking on a name the registry does not carry and validation covering uniqueness, the name grammar, families, descriptions, units and the exact 10/3 semantic-convention split. `otel.disabledMetrics` is a set, not a list: at most 64 entries, each matching `^[a-z][a-z0-9._]*$` and at most 128 characters, duplicates refused with the repeated value named. `collect_and_export` builds one `HashSet` per export and skips each disabled gauge before `record()`; disabling every metric exports an empty request **without** advancing the failure counter, because an empty export is a configuration, not an error. `GET /api/otel/metrics` is read-only and `no-store`, and deliberately carries no `endpoint` and no `headersEnvVar` — the header value comes from the service environment and must never reach a settings-shaped response. No dependency added; `Cargo.lock` untouched by the lane.
- Dashboard (T18b, `ari-sol`): the settings dialog becomes five tabs — General · History · Metrics · Thermals · Advanced — with every panel **permanently mounted** and selection expressed only through `[hidden]`. That is the load-bearing decision: because no control is ever detached, `collectDaemonSettingsFromForm` still reads History and Thermals values while Metrics is on screen, so switching tabs can never silently drop a field. A real tablist (roving `tabindex`, arrows that wrap, Home/End), the remembered tab restored through guarded `localStorage` and resolving to General when it is no longer available, and capability-driven tabs — Metrics appears only when the route answers, and a non-OK or failed request hides it with no error state, because an absent capability is not a failure the user needs to read about. The picker hardcodes nothing: it renders whatever the route returns, grouped by family in registry order, and unknown names stay visible, read-only and survive a save untouched. Advanced is a validate-then-apply document editor whose only authority is the server's existing dry-run: Apply enables solely for the exact validated text and any keystroke disables it again. Two client gaps closed — `extraChips` accepted `amdgpu`/`i915`/`nvme` in the browser though the server refused them, and a failed settings save discarded the server's message.
- Settings UI/UX (ADR 0028), on Michel's instruction *"use toggle instead of checkboxes, make elements align, use modern UIUX/CSS"*: every boolean in the dialog is an on/off **setting**, so it is now a switch carrying `role="switch"` rather than a checkbox, which is the browser's answer to a different question. The switch is the native input restyled in place (`appearance: none` + an `::after` knob) rather than a wrapper component, because there are two populations of boolean here — thirteen static fields and the metric rows built at runtime — and one rule set covers both so they cannot drift. The on-state pairs `--cyan` with `--surface`; every theme remaps the named tokens to its own palette, so the switch adopts each theme's accent for free and the knob stays legible in both directions (`ember` `#fb923c`/`#1c1110`, light `solar` `#0369a1`/`#ffffff`). Checkboxes **outside** the dialog — history series, filesystem filter — are deliberately left alone: they select members of a set, which is what a checkbox means. Three alignment defects fixed with it: the family's bulk control was `float: right` and never lined up with its legend; the metric row faked alignment with a magic `margin-top: 0.2rem`; and `.metric-setting-row > span` being a grid gave each metric's *unit* a line of its own, so the unit is now a small tag beside the name.
- Verification: merged-main gate re-run and counted by the orchestrator, before and after the UI change with identical results — Rust **28 suites / 411 passed / 0 failed / 2 ignored**, Bun **254 passed / 0 failed across 22 files** (baseline 228 across 21), `rustfmt --check` and clippy `-D warnings` clean. Both lanes were git-read-only by design, so their verified worktrees were committed by the orchestrator after every claim was validated at source: the registry arity, the `descriptor()` panic, the 64/128/duplicate bounds, the handler's read-only projection and the absence of any secret-bearing field in its response. Rendered-page check in a real browser against a scratch daemon on a throwaway database, **both themes**, covering all five tabs, the keyboard path (roving focus, `ArrowLeft` wrapping from the first tab to the last, Home), the metrics picker with its long `filesystem` family expanded, and the off-state rows — the two filesystem switches rendering off exactly as the API had set them.
- **Census correction.** T18b's lane `ESCALATE` was a containment artifact, not a defect: a hexe lane cannot bind a socket, so the pre-existing `tests/server.test.ts` failed `Bun.serve({ port: 0 })` with `EADDRINUSE`, and the brief had wrongly demanded `bun run check:bun` — a script that starts a server — as the lane's gate. Re-run outside the sandbox the same worktree is 254/0. The lane declined to modify the out-of-scope test or work around containment, which was correct. Separately, the Rust count moved 385 → 411 while the source gained exactly **14** test functions (all T18's, all named in its report, none deleted and `#[ignore]` unchanged at 2). The current run reconciles exactly — 403 annotations + the 10 `thermal.rs` tests that `include!` re-executes inside `thermal_end_to_end.rs` = 413 = 411 passed + 2 ignored + 0 filtered — whereas the **385 recorded for 0.6.0 does not reconcile against its own tree** (389 + 10 − 2 = 397). The apparent +26 is therefore a stale baseline figure, not tests appearing or disappearing; 411 is the first count that has been reconciled against the source.

## 0.6.0 - 2026-08-31

Phase 5, Task 17: opt-in CPU thermals and schema v5 (ADR 0026). Michel's order was "make it opt in option", so thermals ship **disabled by default** and are switched on per host from the Settings dialog or a `config import` document. When enabled on Linux the collector reads the CPU package and per-core temperatures from `coretemp` or `k10temp` (plus anything named in `thermal.extraChips`), keeping the kernel chip name verbatim; `amdgpu`, `i915` and `nvme` are refused, because GPU temperature already ships as `gpus[].temperatureC` (ADR 0022/0025) and NVMe belongs to the parent sensors plan's later disk slice. Schema v5 is purely additive — `sensor_dim` + `sensor_samples` and `PRAGMA user_version = 5`, no rebuild and no pre-image, measured at 0–1 ms on a populated file. Sensor identity is `hwmon-<chip>-<k>-temp<N>` and deliberately excludes the `hwmonN` directory index, which is stable neither across hosts nor across boots: `coretemp` is `hwmon1` on sheep and `hwmon0` on trashcan, and both produce `hwmon-coretemp-0-temp1..5`. Thresholds are reported only when present **and** sane (`0 < t <= 200`), so sheep's `nvme temp2_max` sentinel of 65261850 m°C is absent rather than a number, and the dashboard renders an absent threshold as no threshold — never a gauge maximum, never 0. Disabled means the thermal collector touches hwmon not at all; the GPU backend's read of its own DRM device's hwmon is a separate, pre-existing path and is unaffected.

- Store / collector / types (T17, hexe run 689): the v5 DDL appended to the v4 groups as `CREATE_SENSOR_TABLES_V5_SQL`; `sensor_dim` interned by `stable_id` with the cache primed at connect and `last_seen_ms` written at most once a minute (the ADR 0025 rule); `SensorReading { stable_id, chip, kind, label, value, max, crit }` on `SystemSnapshot.sensors`, `skip_serializing_if = "Vec::is_empty"` so a sensorless host omits the key entirely rather than sending `[]`; `ThermalSettings { enabled, extra_chips }` in the `otel` mould, with an absent `thermal` key on import keeping the persisted block; both ticks guarded so a disabled collector performs no `read_dir`. ADR 0026 amendment: `stable_id` is a real field on the wire, because the identity computed by the collector had no other path to the store and a `#[serde(skip)]` carrier would have silently lied about itself after any JSON round trip.
- Fix round (T17-fix1, hexe run 38 of the dispatcher after 37 resource-guard refusals; luna's blind review raised 7, the orchestrator validated each at source and 3 needed code): `StoreStats::stats()` and `settings_transfer.rs`'s `would_delete` ran `(SELECT COUNT(*) FROM sensor_dim)` unconditionally while `connect_for_inspection` is documented as opening **without** migrating, so `db stats` on a v4 file died with `no such table: sensor_dim` — both now probe the optional tables once and substitute a literal `0`, keeping every field present. **The audit the brief demanded found the same defect class already live for the GPU tables on a v3 file**, fixed the same way. `thermal.extraChips` gained `RESERVED_EXTRA_CHIPS`. One end-to-end proof walks collector → wire → store on a missing hwmon root.
- Dashboard (T17b): the per-chip Thermals panel (hidden when no sensor is present, exactly as the GPU panel is), the CPU thermals settings group, and the history coverage row; `sensorBarPercent` returns `null` when neither `crit` nor `max` is usable and the renderer creates no bar element at all in that case. Reviewed first-hand before the merge (0 HIGH, 1 MED, 3 LOW, nothing blocking) — T17 had a blind review and T17b had none.
- Verification: merged-main gate re-run and counted by the orchestrator rather than taken from any report — Rust **28 suites / 385 passed / 0 failed** (baseline 27/367), Bun **228 passed / 0 failed across 21 files**, `rustfmt --check` and clippy `-D warnings` clean; `cargo audit` 0 vulnerabilities over 296 dependencies (the same 3 allowed warnings carried since 0.4.0), `bun audit` clean. Hardware acceptance over ssh: **sheep** (Intel N97, kernel 6.8) 5 `coretemp` readings, `max`/`crit` 105/105, `nvme` present as `hwmon0` and correctly excluded; **trashcan** (Xeon E5-1620 v2, kernel 7.0) 5 readings at 91/105, **two `amdgpu` chips present at `hwmon2`/`hwmon3` and neither reported**, the unnamed `hwmon1` skipped silently, `db stats` `userVersion 5` with 5 sensors and 35 sample rows. `strace` on both hosts recorded **zero opens under `/sys/class/hwmon` while disabled** (the only hwmon-shaped opens are the GPU backend's own `/sys/class/drm/card*/device/hwmon/` reads, ADR 0022 behaviour since 0.5.4). Rendered-page check in a real browser on the merged build, **both themes**, against sheep's live sensors through an ssh tunnel: five rows under a `coretemp` group, `max 105 °C · crit 105 °C`, bar fill 52.381 % for 55 °C against the 105 °C ceiling, complete `aria-label` per row, and zero console errors; the sensorless local host renders the panel hidden with the settings group still available.
- Known limitations recorded rather than papered over: ADR 0026 gains a known-limitation section for the residual `stable_id` fork when two **same-name** chips swap sysfs order across a reboot (unreachable on every current fleet host, since `<k>` is only load-bearing when a chip name repeats; the backlog fix is the ADR 0025 `pci-<PCI_SLOT_NAME>` stable-device-path trick). `tinytop-agent collect --json` builds a default collector and does **not** read persisted settings, so it never reports sensors — the daemon is the path that honours the flag, and the README now says so. (Fixed in 0.7.2: `collect --sqlite <db>` now loads that database's settings; bare `collect --json` stays hermetic by design.) T17-fix1's end-to-end test reaches the collector through `include!`, which re-executes that file's own 10 unit tests inside the new target: of the +18 passes, **8 are new coverage and 10 are duplicates**, so removing the `include!` would yield 375, not a loss of ten tests.

## 0.5.4 - 2026-08-30

Phase 5 lane 4, Task 15: the GPU collector on Linux plus schema v4 (ADR 0025). Adapters are discovered from DRM sysfs (`/sys/class/drm/card<N>`, `card<digits>` only, `drm-driver` mandatory); busy is read from `gpu_busy_percent` where the driver exposes it and otherwise derived from the per-engine `drm-engine-*` / `drm-cycles-*` (or `drm-total-cycles-*`) deltas in `/proc/<pid>/fdinfo` — Δ over the engine capacity × Δt, the adapter reported as its busiest engine — so `busyPercent` is `null` whenever no readable DRM client exists (the "no evidence" reading of ADR 0025 decision 5, not 0 %); a failed busy verdict is cached until the next re-detect; VRAM and temperature come from the adapter's sysfs and hwmon where the driver exposes them; NVIDIA's proprietary driver is identity-only; WSL2 exposes no adapter. Only pids whose `fdinfo` the daemon's user can read contribute (the readable-pid caveat — 8 readable / 242 denied on trashcan); no subprocess and no vendor library is ever used. Schema v4 rebuilds both process tables with `started_at_ms` (the RFC 3339 `started_at` text converted, unparsable values counted before the drop), interns adapters in `gpu_adapters` and stores one `gpu_samples` row per adapter per tick — all in ONE guarded transaction with per-table row-count guards; `GET /api/history/gpus` and the `db stats` GPU counts read them back. Windows (PDH + DXGI) and macOS (IOKit) are Task 16.

- Store / collector / agent (T15, hexe run 674 on the second dispatch — run 670 escalated correctly on the pinned `time` crate lacking its `parsing` feature; the feature was authorised on the existing pinned line and `Cargo.lock` is unchanged by the lanes): `GpuBackend` detection inside the slow tick, `sample()` + `process_busy()` every tick, the collector built GPU-free under test so no non-ignored test touches `/sys` or `/proc`; the v4 DDL, `migrate_v3_to_v4` with its `schemaMigrated` marker (`fromVersion 3, toVersion 4, fastRows, minuteRows, startedAtUnparsed, durationMs`); GPU rows written inside the metric transaction before its commit, the adapter cache primed at connect and `last_seen_ms` refreshed at most once a minute; `started_at_ms` and every GPU metric read as `Option` on both tiers; the GPU prune with its own label and `wouldDelete.gpuSampleRows`. T15-fix1 (hexe run 676, after luna run 675's findings validated by Fable — 1 P1 re-ranked P2, 2 P3, 15/17 claims held): `parse_fdinfo` treats `drm-total-cycles-*` as the cycles form (Xe prints both prefixes; the diagnostic fires on either), the sqlite-architecture current-schema line, the `migration_v3.rs` schema-equality comment, the INSTALL v4 wording (a nullable `gpu_percent` column on the minute tier).
- Dashboard (T15b, hexe run 671; luna run 673: no finding at any severity, nine claims held): the GPU panel (absent-safe, hidden when no adapter is present), the row-gated GPU column in the process table with its sort key (`—` rows sort last through the `-1` sentinel) and the detail-row `GPU` line, `wouldDelete.gpuSampleRows` in the import dry-run, GUIDE coverage; the legacy Bun runtime is unchanged.
- Verification: lane gates outside the sandbox (`gate-t15-lane.log`, `gate-t15-fix1.log`, `gate-t15b-lane.log` in the Temple): Bun 197 → 209 across 20 files, Rust 301 → 344 passed / 0 failed / 2 ignored across 27 suites, `rustfmt --check` + clippy `-D warnings` clean, `tinytop-types` + `tinytop-collectors` `cargo check` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin` clean; real-file migration of a fresh copy of the live v1 database (`gate-t15-realfile.log`): v1→v2 394 ms, v2→v3 2,548 ms, v3→v4 34 ms (11,987 minute rows rebuilt, 0 unparsable start times), 3,215 ms in total, integrity ok; the daemon migrated another fresh copy itself in 264 + 1,014 + 18 ms; hardware acceptance (`2026-08-30-t15-acceptance-checklist.md`): trashcan (2 × amdgpu GCN 1, the fdinfo path) `busyPercent` 96.8 % under a Mesa EGL load, VRAM 6.0 → 19.2 MB, 44 → 57 °C, `gpuPercent` on the load pid only, scan 4.53 ms over 8 readable / 242 denied pids; sheep (i915) 97 % in 2.90 ms; WSL2 `gpus` absent, `db stats` `userVersion 4` with 0 adapters / 0 samples, `process_samples_fast` 51.9 B/row + 19.8 B/row index (plan target ≤ 60; the 0.5.3 baseline was 66.7); merged-main gate (`gate-main-t15-merged.log`) Bun 209/20, Rust 344/0/2; the rendered-page check on the merged release build: WSL2 (panel + column hidden, live and 30 minutes back over a fresh live copy the daemon migrated v1→v4 itself) and trashcan through an SSH tunnel (2 adapters, 94–96 % busy, the GPU column, real sort clicks in both directions with `tinytop.processSort` persisted, the detail dialog at `GPU 94.8 %`).

## 0.5.3 - 2026-08-30

Phase 5 lane 3, Task 14: schema v3 (ADR 0024) plus the dashboard's replay repair — and the fix for a production regression that had blanked the overview, process, filesystem and pressure panels on every release since 0.3.1. `metric_samples` is rebuilt without `snapshot_json`: each row stores its own `uptime_seconds`, `memory_available_bytes`, `swap_free_bytes`, `last_pid` and the filesystem enumeration stamp, `runnable_threads`/`total_threads` become nullable, and the eight identity strings are interned once in `host_identity`. Filesystems are stored on change, keyed by the collector's enumeration stamp, with `fs_mount_events` recording each mount's appearance and disappearance; `/api/history` snapshots are assembled from the typed tables in window-sized batches (no `cpu.times`, no pressure lines, load source fields absent when the collector has none). The v2→v3 migration is one transaction with a guard before the drop: every row that still holds JSON is decoded and must come out assembleable, or the file is left untouched.

- Store (T14, hexe run 661): the v3 DDL with the `CHECK (identity_id IS NULL OR (uptime_seconds, memory_available_bytes, swap_free_bytes all NOT NULL))` invariant; `insert_snapshot` interns the identity, writes the typed scalars, and writes filesystem rows/events only for a NEWER enumeration stamp whose mounts appeared, disappeared or changed; process rows are written after the metric row commits in their own transactions, failures isolated behind a once-a-minute warning; the prune keeps each mount's newest row and event as the carry-forward floor; every runtime JSON path, `snapshotJsonKeepMinutes` and the JSON coverage counters are gone (the key is still accepted and ignored on PUT and import, the import warning reads `snapshotJsonKeepMinutes is no longer used and was ignored`).
- Migration (T14-fix1, hexe run 665; ADR 0024 amendment): a fresh backup of the live v1 database was REFUSED by the guard — 25 rows written by the legacy Bun collector carried `filesystems[].inodeUsed = -999001` (its unclamped `inodeTotal − inodeFree` on a WSL drvfs mount that reports more free inodes than total). The backfill now normalises a legacy payload's negative `inodeUsed`/`inodeTotal` to absent and counts those rows (`legacyInodeRowsNormalised` in the migration audit and the `history migration info` line); the refusal stays for JSON this version does not know, with a remedy that names the manual `UPDATE metric_samples SET snapshot_json = NULL WHERE sample_id = <n>` (INSTALL.md §Upgrade, "Refused schema migration").
- Types/collectors: `LoadSnapshot.runnable`, `total_threads`, `last_pid` are `Option<u64>` (absent when a collector has no source; Linux keeps `Some`); the T12-fix1 `process_totals` stopgap is removed.
- Dashboard (T14b, hexe run 660; T14b-fix1, hexe run 664 after luna run 662's P0): raw-window samples are normalised through one constructor (`normalizeHistorySamples(…, "raw")`) on BOTH the fetch path and the live-poll path — `pushHistory` had stored no `source` since T5-fix1 (`9770dbf`), so `renderSelectedSample` refused every live poll and the overview/process/filesystem/pressure panel was blank on 0.3.1–0.5.2 (reproduced with Playwright on the live 0.3.1 page, proven fixed on a rendered page); history rows render `—` for pressure and the threads line as a number; the JSON control and `snapshotJsonRows` leave `WOULD_DELETE_FIELDS`.
- Fix round (T14-fix2, hexe run 668, after luna run 667 validated by Fable — no P0; her P1 on the regressing enumeration stamp validated as a contract gap, ADR 0024 amendment #2: the on-change rule is monotonic and the discard is now warned once a minute): full ordered `table_info` equality migrated-vs-fresh, the carried filesystem VALUES asserted, three documentation corrections (`fs_samples` DDL excerpt, the non-existent in-progress migration guard, "full/complete raw snapshots"), the u64→i64 overflow remedy.
- Verification: lane gate outside the sandbox (`gate-t14-lane.log`, `gate-t14-fix1.log` in the Temple): Bun 192/192 (19 files), Rust 295 → 300 passed / 0 failed / 1 ignored across 25 suites, `rustfmt --check` + clippy `-D warnings` clean, `tinytop-types` + `tinytop-collectors` `cargo check` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin` clean; real-file migration of the 337 MB live v1 backup (42,893 rows, 2,451 JSON rows): v1→v2 327 ms, v2→v3 2,748 ms, 25 rows normalised, integrity ok; acceptance drivers (`2026-08-30-t14-acceptance-checklist.md`): daemon-driven v1→v2→v3 358 + 2,541 ms with the guard count matching (2,461 = 2,461), on-change filesystems 4.89 rows/mount (vs ~162 per detail tick before), `metric_samples` 217.7 B/row, `/api/history` 1 h window (2,360 rows, 110 MB) 287–312 ms on the release daemon (plan amendment (l): < 500 ms); merged-main gate Bun 197/197, Rust 301/0/1; the rendered-page check on the merged build (Playwright on a temp daemon over a fresh live copy): the live point and a point 30 minutes back both render processes, filesystems and a numeric thread count, pressure `—` for history.

## 0.5.2 - 2026-08-29

Phase 5 lane 2, Task 13: schema v2 (ADR 0023). Process history stops repeating command lines: a `process_commands` dictionary (`command_id INTEGER PRIMARY KEY`, `UNIQUE(command)`) interns each distinct command once, the minute table `process_samples` carries `command_id` instead of the `command` text (the column is dropped with `ALTER TABLE … DROP COLUMN`), and a new `process_samples_fast` table (WITHOUT ROWID) keeps one row per top-N process per poll tick for `processFastKeepHours` (1–72, default 24). A v1 file migrates to v2 in ONE transaction — dictionary, fast table, `command_id` backfill verified complete, both command indexes, the column drop, one `schemaMigrated` marker, `PRAGMA user_version = 2` — behind a `sqlite_version() ≥ 3.35.0` check made before any write and an in-flight guard; there is no pre-image and no `VACUUM` (ADR 0023). Measured on a read-only copy of the live 225 MB v1 file (8,439 process rows, 465 commands): 273 ms in the ignored real-file test, 199 ms daemon-driven with exactly one marker and no unmapped row. The Bun runtime is untouched (the legacy runtime is not a v2 consumer).

- Store: `process_commands`, `process_samples_fast`, `command_id` on `process_samples`; `insert_snapshot` interns commands inside its transaction and writes the fast row every tick and the minute row on the detail interval; `read_history_processes` answers from the fast table when `sinceMs` lies inside the keep window and from the minute table otherwise, joining the dictionary; `migrate_v1_to_v2`; `MaintenanceReport.detail_rows_pruned` carries the prune count (`detail_rows` keeps its meaning: detail rows written since the last pass); expired fast rows are pruned each pass and orphaned commands drained in 1,000-row batches only after a prune removed something.
- Settings: `retentionLadder.processFastKeepHours` (1–72, default 24) on the Rust runtime, validated on both sides; `wouldDelete.processFastRows` is counted unconditionally like every tier; export/import carries the key and older documents without it keep the default.
- API/CLI: `/api/history/processes` takes `sinceMs` (alias `since_ms`) and reports `source: "fast" | "minute"`; `db stats --json` gains `userVersion`.
- Dashboard: the retention-ladder group gains the fast-process keep control (hidden with the group on the Bun runtime); the import preview lists `processFastRows`.
- Docs: README (persistence table, schema v2), GUIDE, `docs/guides/API.md`, `docs/sqlite-history-architecture.md` (schema v2 and the one-transaction migration), plan §4 contingency, ADR 0023.
- Fix round (T13-fix1, hexe run 657, after luna run 655 validated by Fable — no P0; her P1.1 was the review brief's two-dot diff instrument, two P1s re-ranked P3, one P2): a `DROP COLUMN` failure inside the v1→v2 transaction is reported with SQLite's own message instead of the version refusal (the version had already been proven before any write), and the rollback is exercised for the first time — a probe index on `process_samples.command` makes the migration refuse (`error in index idx_probe_command after drop column: no such column: command` on the linked 3.51.3) and leaves the file at `user_version 1` with its rows, columns and zero markers, then succeeds once the index is gone; the growing-horizon dry-run test proves its zero comes from a maintenance pass (a 30 h row counts 1 first, `process_fast_rows 2` after the pass); the interning test compares the per-table `command_id` of one capture/rank with the dictionary's; the source-selection test plants a fast-only `pid 424242` capture so the fast read (2 captures) and the minute/open reads (1, never 424242) can no longer pass on swapped tables.
- Verification: lane gate outside the sandbox (`gate-t13-lane.log`): Bun 192/192 (19 files), Rust 276 passed / 0 failed / 1 ignored across 23 suites, `rustfmt --check` + clippy `-D warnings` clean, live daemon active; fix-round gate (`gate-t13-fix1.log`) 277/0/1 + 192/192; Fable's acceptance 12/12 on a temp daemon and the live-file copy (`2026-08-29-t13-acceptance-checklist.md` in the Fabulous fleet notes): fresh files start at v2 with no marker, the daemon migrates the copy in 199 ms with one marker, the read rule and per-call settings are live, `processFastKeepHours` 0 and 73 → 400 byte-exact, `db stats --json` `userVersion 2`, 0 orphans, ranks 0–7 in both tables. **`process_samples_fast` measures 66.7 B/row (table) + 19.1 B/row (index) against the plan's ≤ 60 B target — reported, not tuned: `started_at TEXT` (~20 B) is T14's interning decision.** Release gate on main: `gate-release-0.5.2.log` in the Fabulous fleet notes.

## 0.5.1 - 2026-08-29

Phase 5 (cadence classes and GPU telemetry, ADR 0021/0022) opens with its first lane, Task 12: the collector now owns three cadence classes — fast (CPU, memory, swap, load, pressure, processes, uptime on every `pollIntervalMs` tick), slow (filesystems every `retentionLadder.detailIntervalSec`, served from a cache between checks and stamped `filesystemsCapturedAtMs`), static (hostname / kernel / distro, re-read on the slow tick) — so `statvfs` runs once per mount per interval instead of once per mount per 1.5 s tick; `/api/snapshot` answers from the daemon's memory; `topProcessCount` is finally effective; `cpu.times` is optional instead of twelve fake zeros on the sysinfo collectors.

- Types: `cpu.times` is `Option<CpuTimes>` (present on the Linux collector, absent on macOS/Windows) and `SystemSnapshot` gains the additive `filesystemsCapturedAtMs` (Unix ms of the last mount enumeration); documents without either key still deserialize.
- Collectors: `CollectorConfig { top_process_count, filesystems_interval }` and `Collector::configure()`; the Linux sources split into `collect_fast_sources` / `collect_slow_sources` with an injectable monotonic clock and hidden counters for tests; the slow cache is never reset by `configure` (a shorter interval can make the next tick due at once); `topProcessCount` (1–50) replaces both hard-coded `take(10)` / `truncate(10)`.
- Agent: `/api/snapshot` and `/snapshot/latest` read the published snapshot from memory (`503 {"error":"no snapshot yet"}` only before the first collection; the daemon collects once before it binds); `collect_and_store` re-configures the collector only when `topProcessCount` or `detailIntervalSec` changed, one tick after the settings write; the tick order stays collect → publish → insert → settings → maintain.
- Dashboard: the Filesystem panel shows `as of hh:mm:ss` (`describeFilesystemFreshness`, strict one-poll boundary) when its rows are older than one poll; hidden on the Bun runtime.
- Docs: README implementation notes and persistence table (`detailIntervalSec` = filesystem check interval), GUIDE refresh behaviour, ARCHITECTURE data flow, API `/api/snapshot` freshness fields and the 503.
- Fix round (T12-fix1, hexe run 648, after luna run 644 validated by Fable): the sysinfo (macOS/Windows) collector derived `load.totalThreads` and `load.lastPid` from the already-truncated top-N list — a constant 10 "threads" since the collector existed, tracking `topProcessCount` after this change; both now come from the full process table via the ungated, unit-tested `process_totals` (`totalThreads` is the PROCESS COUNT on those platforms — sysinfo has no thread totals — documented on the field and in API.md; the honest `Option` lands with schema v3, plan Task 14). The filesystem-interval control is labelled `Filesystem check seconds` (GUIDE had named a label that did not exist).
- Verification: lane gate outside the sandbox on the lane worktree — 21 Rust suites 261/0, Bun 188/188, clippy `-D warnings` and `rustfmt --check` clean, both offline cross-target `cargo check`s (`x86_64-pc-windows-msvc`, `aarch64-apple-darwin`); fix-round gate 264/0 + 188/188; Fable's acceptance on a temp daemon (`:4290`, scratch DB): `filesystemsCapturedAtMs` moved once per 60 s while `timestamp` moved every poll, `topProcessCount 3` applied on the next tick; the per-mount `statvfs` syscall count is NOT measured (no `strace` on the box). Release gate on main: `gate-release-0.5.1.log` in the Fabulous fleet notes.

## 0.5.0 - 2026-08-29

Phase 4 of the tiered history ladder closes the plan with one task and its two review rounds: an OpenTelemetry metrics push exporter for the Rust daemon (ADR 0015, spec §12) — off by default, HTTP/protobuf only, driven by the daemon's own task through the SDK's `ManualReader` (behind `opentelemetry_sdk`'s `experimental_metrics_custom_reader` gate, accepted under exact pins `opentelemetry 0.32.0` / `opentelemetry_sdk 0.32.1` / `opentelemetry-otlp 0.32.0`; vetting report `docs/reports/2026-08-29-dependency-vetting-opentelemetry.md`), pushing the latest collected snapshot as the thirteen §12 gauges with a `service.name` / `service.version` / `host.name` resource, request headers read only from the environment variable the operator names (never stored, never exported, never logged), a cumulative failure counter with a once-a-minute warning, and status surfaced through `/api/history/coverage`, `db stats --json` and the dashboard's OpenTelemetry group (Bun keeps no exporter). The lock delta is 203 → 296 packages and the release binary grew by 7,170,632 B at T11 (10,614,800 → 17,785,432 B; re-measure at the next release build); `aws-lc-sys` makes a C compiler a build prerequisite (CMake only on its fallback paths). Lanes: T11 = hexe runs 625 (a correct escalation on the SDK feature gate) → 627; T10-fix2 = run 626; fast blind review luna 630 → fix round 632 (the status lock held across the disabled-branch sleep — coverage latency 4.15 s → 9 ms measured); the Phase-4 deep dual-blind sol 633 ∥ luna 634 (no P0; one P1) → fix round 637 (P4-fix1). With this release the tiered-history-ladder plan (T1–T11, four phases, ADRs 0013–0020) is complete.

- Dependencies: added exact-pinned OpenTelemetry metric exporter dependencies for Rust HTTP/protobuf push export.
- Store: added the additive, secret-free `otel` settings block and persisted-value compatibility for imports that omit it.
- Exporter: added Rust-daemon-only latest-snapshot OTLP gauges, environment-provided headers, independent task execution, and rate-limited failure handling.
- API/coverage: exposed OTel status, interval, last success/failure, error, and failure count through `/api/history/coverage`.
- CLI: extended `db stats` with OTel exporter status and the headers environment-variable name/presence, never its value.
- Dashboard: added the Rust settings dialog's OpenTelemetry group and coverage status while keeping Bun without an exporter.
- Docs: documented OTLP metrics, units and attributes, systemd environment setup, collector configuration, settings transfer, and two-runtime behavior.
- Dashboard: the import confirmation now names a retention-ladder change that affects no stored history (`retention ladder changes — no stored history is affected`) and an imported document identical to the current settings, instead of listing only the other keys or opening empty; the save path still shows no dialog for a zero-impact change (T10-fix2, hexe run 626; found by the 0.4.1 acceptance pass).
- Exporter fix round (T11-fix1, hexe run 632, after luna run 630 and Fable's acceptance pass): the export loop no longer holds the status lock across its idle sleep while export is disabled — on a default install every `/api/history/coverage` request could wait up to 5 s (measured 4.15 s → 9 ms); settings changes are applied on the next 5-second tick regardless of an in-flight export (≤ 10 s with a receiver hung to the timeout; measured 8.9 s); the loop never builds a pipeline before the first snapshot exists (no `host.name = "unknown"`); `intervalSec` is clamped to 5–3600 when the stored document was edited outside the settings API; `tinytop.load.percent` and `tinytop.pressure.*` carry the `%` unit; the 64-character resource-attribute key cap is named in the validation message on both runtimes; loop-level tests with an injectable tick; `cmake` and a C compiler documented as build prerequisites (`aws-lc-sys`).
- Phase-4 fix round (deep dual-blind sol run 633 ∥ luna run 634, validated by Fable; hexe run 637): `otel.endpoint` refuses URL credentials and host-less URLs (reqwest would have turned `user:password@` into a Basic `Authorization` header while the URL lived in settings, the export document, coverage, `db stats` and stderr — ADR 0016's invariant is now enforced at the validator) and secret-shaped `resourceAttributes` keys (one shared nine-word constant on both sides); settings writes decode and merge the document inside the `BEGIN IMMEDIATE` transaction (`put_settings_document`, used by PUT and import) so a concurrent write can no longer be reverted by a document that omits a block, and the change marker names the pair actually replaced; `OTEL_EXPORTER_OTLP_HEADERS` / `OTEL_EXPORTER_OTLP_METRICS_HEADERS` cannot be selected as `headersEnvVar` and their presence refuses the pipeline unconditionally; a hung-receiver test proves collection completes while an export is pending; `db stats` presence is proven for both branches; the 64-character key cap has its 65-character case; dashboard expectations use the production formatters; the interval clamp's comment states the store's validation; docs: GUIDE's privacy paragraph names the one outbound path, INSTALL/README/the vetting report require a C compiler (CMake only on `aws-lc-sys`'s fallback paths) and note that `http-proto` compiles the trace feature, spec §12 amendment #3 and a dated ADR 0015 amendment record `ManualReader`, the exact pins and the filesystem `type` attribute.

## 0.4.1 - 2026-08-29

Phase 3 of the tiered history ladder closes with one task: a versioned, secret-free settings document that moves between daemons (ADR 0016) — `GET /api/settings/export`, `POST /api/settings/import` (`?dryRun=true` previews with server-computed `wouldDelete`), the `config export` / `config import` CLI verbs, and the dashboard's Export/Import buttons, which also replace the client-side "approx." retention estimates with the same dry-run. The blind review (luna run 617) and its fix round closed a save-path regression the task had introduced (a theme-only save prompted "also changes: defaultTheme"), a stranded `<FILE>.tmp` after a failed export write, a missing directory fsync after the publish, and the hard-link publish on filesystems without `link(2)` (FAT/exFAT — now a re-checked rename fallback with its window documented), and added the missing version-type, invalid-path-invariant and one-object-refusal tests. Audits at the tag: `cargo audit` 0 vulnerabilities (3 pre-existing allowed warnings), `bun audit` clean; `user_version` stays 1 — no migration.

- API: added Rust-only settings export and import routes, including attachment metadata, read-only dry-run validation, exact candidate-horizon deletion counts, warnings, authoritative apply-time validation, maintenance, and source-qualified import markers.
- CLI: added no-create `config export` and `config import` commands with atomic no-overwrite files, structured dry-run/refusal output, round-trip markers, and maintenance deferred to the daemon's next tick.
- Dashboard: added Rust-capability-gated Export/Import controls and replaced retention estimates with server-computed dry-run counts; disabling tiers or archive reads now says their stored tables/files are retained.
- Store: centralized transfer envelope validation, planning, application, changed-key calculation, legacy-mirror normalization, prune-predicate counts, and import marker details in one shared module without adding a dependency or schema change.
- Fix round (luna run 617, hexe run 619): `describeImportPlan` takes `{ includeOtherChanges }` so a theme-only save no longer prompts; `config export --out` removes its `.tmp` on a failed write/sync, fsyncs the directory after the publish, and falls back to a re-checked `rename` where hard links are unsupported; `importSettingsFile` no longer shadows the DOM `document`; tests for `"1"`/`1.5` config versions, zero-event invalid paths, and the CLI's single refusal object.

## 0.4.0 - 2026-08-29

Phase 2 of the tiered history ladder closes. Since 0.3.0 the daemon gained the queryable archive (0.3.1; ADRs 0014, 0018, 0019 — copy, fsynced commit, key-set verify, full-row delete, watermark inside the delete transaction, after the lane escalated on SQLite's file-by-file WAL commit order and the blind review found the interval-count livelock), the verified monthly cold export with its `db archive` commands and the Phase-1 CLI carry-overs (0.3.2; a month is exportable only once every hour of it has expired from L4; the command centre became hermetic under test after a gate stopped the live service), and the disk-pressure check with its two timeline markers (0.3.3; ADRs 0017 and 0020 — first check at start on a blocking thread, one `BEGIN IMMEDIATE` transaction per check, an undeterminable measurement keeps the last state). The Phase-2 deep dual-blind review over `v0.3.0..v0.3.3` (sol + luna, one brief, 21 claims) and its fix round are recorded in the Fabulous archive; its fix round closed two P0s (the cold export could seal a month whose rows were still leaving main; the command-centre harness still wrote a PID file under the real state directory) and a P1 (`put_settings` read the pressure state outside its transaction), tightened the CSV verifier and archive point reads, capped an export pass at twelve months, and made the workspace clippy-clean with clippy in the gate. Audits at the tag: `cargo audit` 0 vulnerabilities (3 pre-existing allowed warnings), `bun audit` clean. `user_version` stays 1; the archive and cold export stay off until enabled.

- Prevented cold export from sealing a month until every row has left the main database; candidate evaluation now stops at the first month still being moved.
- Made command-center test runs hermetic by isolating home/XDG paths and system command stubs per invocation.
- Tightened cold CSV verification to reject quotes in unquoted fields and characters after a closing quote.
- Made archive-point reads apply the same schema inspection and newer-schema refusal as archive coverage and manifests.
- Bound one cold-export pass to twelve oldest eligible months while leaving archive-status manifest listings unbounded.
- Enforced Rust formatting, warning-free Clippy, and workspace tests in `check:rust`; removed the remaining mechanical Clippy findings.
- Serialized settings growth validation with the persisted disk-pressure state in one immediate transaction.

## 0.3.3 - 2026-08-29

Phase 2 Task 9: the disk check (spec §9 hourly block, §5 pressure rule; ADRs 0017 and 0020). The Rust daemon now measures free space on the filesystem holding the database — once immediately at start, then every `retentionLadder.diskCheck.intervalMinutes`, on a blocking thread so a hung mount cannot stall the HTTP runtime — and keeps `history_state.diskPressure` as a four-transition state machine: crossing below `minFreeBytes` activates pressure, records `sinceMs` and writes one `diskPressure` timeline marker; a continuing breach refreshes the numbers and writes nothing; recovery clears it with one `diskRecovered` marker. Pressure never deletes anything; it only refuses extending a horizon or enabling a tier or archive, exactly the rule Phase 1 already enforced from a state nobody was writing. ADR 0020 settles what the spec left open: an undeterminable measurement writes nothing and keeps the last known state (the migration's one-shot guard fails closed; a standing check must not refuse valid settings after a transient enumeration failure), there is no hysteresis, and the previous state is read and the new state, `lastDiskCheckMs` and any marker are written inside one `BEGIN IMMEDIATE` transaction. The first lane (hexe run 596) escalated correctly on a brief that had excluded the test file whose `DiskPressureState` literals needed the new `sinceMs` field; the blind review (luna, run 600) found the read-modify-write outside the transaction and two test gaps, fixed in the fix round (run 603). Coverage and `db stats --json` gain `pressureSinceMs`; the dashboard gains red/green colours for the two markers. Follow-up recorded in the backlog: refuse growth when no successful check has happened for more than two intervals (a stale healthy state is a signal, not a boundary). No on-disk schema change; `Cargo.lock` unchanged.

Phase 2 Task 9 adds the Rust daemon's disk-pressure check (spec §9; ADRs 0017 and 0020). It runs once at daemon start and then at the configured interval, measures the mount containing the database on a blocking thread, and commits the pressure state, last-check time, and any transition marker atomically. An undeterminable measurement keeps the last known state and check time unchanged.

- Added injected and real `sysinfo` free-byte providers plus a four-transition disk-pressure state machine with `diskPressure` and `diskRecovered` timeline markers.
- Refuse only retention growth, tier enables, and archive enables while pressure is active; shrink operations remain available and disk pressure never deletes history.
- Added the immediate, repeating daemon disk task; settings are re-read per tick, so an interval change applies at the next tick without ending collection on errors.
- Exposed `pressureSinceMs` alongside `freeBytes`, `minFreeBytes`, `pressure`, and `lastCheckMs` through history coverage and `db stats --json`.
- Added red/green timeline colors for the two disk markers and kept the existing coverage-driven pressure banner Bun-neutral. Rendering “since …” in the banner is deferred to a later UI task; this release exposes the timestamp through the API and CLI only.
- Added temp-database integration coverage for breach, continuing breach, recovery, healthy refresh, undeterminable measurements, settings refusal/recovery, HTTP coverage, CLI reopen, and real-directory measurement.
- Serialized the disk-pressure read-modify-write under `BEGIN IMMEDIATE` on one connection, preventing concurrent callers from recording duplicate transition markers.
- Clamp hand-edited disk-check intervals to the validated 5–1,440 minute range before sleeping and log an out-of-range stored value once per tick.

## 0.3.2 - 2026-08-29

Phase 2 Task 8: the cold export. When `retentionLadder.archive.cold` is on, the daemon writes each completed UTC month of the queryable archive as `tinytop-1h-YYYY-MM.csv.gz` with a `sha256sum -c`-compatible sidecar, records it in `archive_manifest`, and advances `coldExportedUntilMonth` (spec §9/§14; ADR 0014 Decision 2). The spec's month rule alone would have exported a month on its first archived row and then locked the rest out behind the monotone watermark — rows reach the archive one hour at a time as they expire from L4 — so a month is exportable only once it is `coldAfterMonths` old, every one of its hours has expired from main (`end_of_month + l4.keepDays + 1 day ≤ now`), and it is past the watermark. Every file is verified before it is published: written to `.tmp`, fsynced, hashed, decoded again and checked for header, row count, record width and first/last bucket, then renamed, the directory fsynced, sidecar, manifest row, watermark — a failure at any step names it and leaves the queryable archive untouched; cold export never deletes archive rows. The lane (hexe run 584) also closed three CLI carry-overs from Phase 1: every `db` path now closes its store so the WAL is checkpointed on exit (the root of the `cli_db` fixture flake), inspection of a missing database refuses instead of creating one, and `/api/history/points` rejects `limit=0` and inverted ranges with 400s that name the values. The blind review (luna, run 589) found the `cold fsync` step naming two failure points on both sides of the rename, a record-width gap in verification, an incomplete-archive read that reported an empty manifest, and a month-listing/`time` mismatch for negative timestamps — all fixed in the fix round (runs 593/594). The fix round also made the Bash command-center hermetic under test: `bun run check` on a box with `tinytop.service` installed ran the real `./tinytop stop` and stopped the live daemon, so `TINYTOP_SYSTEMD_UNIT_DIR` now overrides the unit directory and the Bun harness always points it at an empty temp dir. Dependencies (rule 5): `flate2` pinned at 1.1.10 (released 2026-08-28: gzip writer infinite-loop fix, incomplete-stream rejection) and RustCrypto `sha2` 0.11.0; `zlib-rs` appears in the lock through a weak feature and is never compiled. No on-disk schema changes (`user_version` stays 1; `archive_manifest` existed since 0.3.1).

- Export complete UTC archive months only after the configured calendar age, every hour has expired from finite L4 retention, and the prior cold watermark has passed; disabled or forever L4 has no exportable months.
- Added read-only manifest inspection and one-pass, oldest-first cold export through a standalone archive connection, without attaching it to the main pool or deleting queryable archive rows.
- Write DDL-ordered RFC 4180 CSV through pure-Rust gzip level 6, fsync and hash the temporary file, decode it again to verify row count and boundary buckets, then atomically publish the file, checksum sidecar, manifest row, and watermark in order.
- Added step-specific cold-export errors and convergent retry behavior; a failed pass leaves the queryable archive intact and may leave only safe-to-remove temporary or replaceable output files.
- Run cold export hourly after a one-minute startup delay; errors are logged without stopping collection or the scheduler.
- Report manifest-backed cold file counts and bytes in history coverage and `db stats`.
- Added read-only `db archive status` and one-pass `db archive export-now`, with structured refusals for disabled cold/queryable settings and no-create handling for missing databases and archives.
- Added archive eligibility, verified files and sidecars, corruption recovery, exact CSV round-trip, no-delete, incomplete-month, manifest no-create, CLI, and help-contract coverage.
- Close every CLI-opened SQLite store so the last connection checkpoints and removes its WAL, including one-shot collection.
- Refuse `db stats`, `db check`, `db vacuum`, and `db archive` inspection of a missing main database without creating the file, sidecars, or parent directory.
- Reject `/api/history/points?limit=0` and inverted `sinceMs`/`untilMs` ranges with field- and value-specific HTTP 400 errors.
- Pinned `flate2` 1.1.10 with its default pure-Rust `miniz_oxide` backend and RustCrypto `sha2` 0.11.0 for gzip and streamed SHA-256 verification; the inert `zlib-rs` 0.6.7 weak-feature lock entry is never compiled.

## 0.3.1 - 2026-08-29

Phase 2 of the tiered history ladder opens with Task 7, the queryable archive (spec §6/§9/§10; ADRs 0014, 0018 and 0019). Expired hourly (L4) rows now move into `history-archive.sqlite` instead of being deleted when `retentionLadder.archive.queryable` is on, and `source=auto` reads fall through to it for ranges older than L4. The lane that built it (hexe run 573) escalated — correctly — on the move mechanic the plan prescribed: with the main database in WAL mode, SQLite commits attached files one by one, `main` first, so a single cross-file transaction could delete a batch before its copy was durable. ADR 0018 replaced it with copy → commit → verify → delete, and the blind review of that fix (luna, run 576) found the interval-count verify livelocking after a partial batch and the two-column delete match; ADR 0019 settled key-set verification, full-row equality, an fsynced archive commit and a watermark inside the delete transaction. Nothing here touches the on-disk main schema (`user_version` stays 1); the archive file is created only by a move, never by a read or by `db stats`.

- Added the queryable hourly archive at `history-archive.sqlite`, relocated by `retentionLadder.archive.directory` when configured. Per ADRs 0018 and 0019, expired L4 rows move by committing and fsyncing an `INSERT OR REPLACE` archive copy with `archive.synchronous = FULL`, verifying every selected key exists in that committed copy, and only then committing a full-row-equality main deletion with `archiveMovedUntilMs` in the same transaction; maintenance work remains bounded per tick.
- Made archive schema creation transactional across all three objects and `PRAGMA user_version`, preventing a stopped initialization from leaving a partial `user_version = 0` archive that later runs refuse.
- Implemented read-only, no-create archive point and coverage reads. `source=auto` can now return archived hourly points with `available:true`, while explicit archive reads remain empty and unavailable when the queryable archive is disabled.
- Added archive failure/convergence, relocation, auto-read, idle-detach, delete-mode, coverage/no-create, and in-process HTTP regression coverage using temp-directory databases only.
- Restored the seven-column rollup history-point read path so migrated v0 one-minute rows remain readable without decoding migration-added nullable minimum/maximum columns.
- Refused archive schema setup for newer `user_version` files and unrelated `user_version = 0` SQLite databases without writing to or restamping them.

## 0.3.0 - 2026-08-29

Phase 1 of the tiered history ladder (spec `docs/superpowers/specs/2026-08-28-tiered-history-ladder-design.md`; ADRs 0013 and 0017). This release consolidates the per-lane versions **0.2.7** (T1 — schema v1 and the fail-closed, pre-imaged migration), **0.2.8** (T2 — count-weighted fold, frozen buckets, promote-before-prune; the rollup decimation defect is fixed going forward, already-decimated rows are not repaired), **0.2.9** (T3 — `retentionLadder` settings with legacy aliases and disk-pressure rules), **0.2.10** (T5 — dashboard ladder group, coverage card, long-range presets, shrink confirmation) and **0.2.11** (T4 — `source=auto` four-tier reads, coverage, filesystem/process detail APIs), plus the T6 CLI and documentation work listed below. Upgrading migrates the database on the first daemon start: a complete `<db>.pre-v0.sqlite` pre-image is taken before any row is touched (needs free space ≥ 1.2 × the database size; minutes on a large file) and is never deleted automatically — see INSTALL.md. Reviewed by six per-lane blind reviews and one deep dual-blind review over `v0.2.6..v0.3.0` (Fabulous `docs/fleet/tinytop/`).

- Coalesced history-coverage requests and throttled routine dashboard polling to one request per 15 seconds while forcing preset, confirmation-estimate, and post-save refreshes.
- Made retention-ladder capability fail closed until settings prove support, hiding Rust-only controls and stripping `retentionLadder` from unavailable-runtime saves.
- Corrected tier-disable confirmation copy to report retained buckets and read fallback instead of predicting deletion.
- Rendered an unmeasured history-disk check as unknown instead of inventing `0 B` free.
- Made Bash and PowerShell wrappers read the adjacent `VERSION`, with a current `0.2.11` fallback for copied standalone scripts and explicit version commands.
- Updated Phase 1 architecture, API, operator, migration/WAL, progress, guide, spec, and ADR documentation to match the landed four-tier implementation.
- Expanded `tinytop-agent db stats --json` with four-tier ladder coverage, the JSON-bearing raw-sample count, and archive/disk state while preserving the existing `StoreStats` field names.
- Added `tinytop-agent db pre-image status` and guarded `db pre-image remove --yes`. Removal refuses unless the exact canonical pre-image exists, the main database reports `user_version >= 1`, and `PRAGMA integrity_check` returns `ok`; refusal is structured JSON on stdout and never deletes a directory or glob.
- Added black-box temp-database CLI coverage for the stats shape, absent status, all removal refusal paths, successful exact-file removal, and post-removal database integrity, plus pure predicate tests for the non-confirmed, absent, pre-v1, and failed-integrity checks.
- Documented the 0.3.0 migration window and disk requirement, the four-tier architecture/read surface, the new CLI, and the Phase 1 T1–T6 close-out state.
- Fixed pre-image inspection so a missing main database is never created; status reports `databaseExists: false`, and removal refuses because the pre-image may be the only copy.
- Fixed pre-image status and removal through symlinked database paths by sharing the migration's canonical database-path resolution.
- Removed the duplicate raw-sample stats scan from `tinytop-agent db stats` by reusing the stats already carried by history coverage without changing its JSON shape.
- Deferred default database-path resolution for `db` and `serve` until after parsing, so an explicit `--sqlite` never creates the default state directory.
- Fixed same-timestamp detail replacement to remove filesystem and process members omitted by the replacement snapshot.
- Included the SQLite WAL sidecar in migration headroom and `bytesBefore`/`bytesAfter` audit accounting.
- Guarded frozen/partial minute merges against duplicate raw-row replays while documenting that the first post-prune replay remains indistinguishable from a late write.
- Prevented `db stats`, `db check`, and `db vacuum` from migrating existing databases; stats now returns a structured pre-v1 refusal while check and vacuum inspect any schema version in place.
- Added an authentic post-schema-commit migration crash seam and recovery test covering the pending audit, post-commit VACUUM, audit completion, and exactly one migration marker.
- Preserved completed maintenance counts in `MaintenanceError` when a later step fails, and included the partial report in the agent's error log.
- Replaced bare history-detail/points query extraction with field-aware parsing whose JSON rejections name the parameter, observed value, rule, and remedy.
- Removed directory creation from SQLite URL normalization and limited parent creation to commands that may create a database.
- Protected retained L3/L4 buckets from late-write replacement when their finer source tier has passed its retention horizon, merging one new sample instead.
- Replaying an already-counted timestamp older than the L2 horizon no longer merges it into a retained L3/L4 bucket again; only a genuinely new raw row takes the merge path.
- Counted both inclusive range endpoints during `source=auto` tier selection so a `k × resolution` range requires room for `k + 1` points.

## 0.2.11 - 2026-08-28

- Expanded the Rust history-points API to read L1 raw, L2 one-minute, L3 five-minute, and L4 hourly data. `source=auto` now selects the finest enabled tier that retains the requested start and fits the clamped page limit, reports `source` and `resolutionMs`, falls back to the coarsest retaining tier on overflow, and returns a truthful unavailable archive page until queryable archive reads land.
- Expanded history coverage with all four tiers, the snapshot-JSON horizon, detail cadence, disk state, archive configuration/state, and schema-migration state while preserving every existing coverage field.
- Added bounded Rust-only `/api/history/filesystems` and `/api/history/processes` reads over the typed detail tables, including exact mount filtering and complete process groups by capture timestamp. History query parameters accept the specified camelCase names while retaining the existing snake_case aliases.
- Added in-process Axum router tests using temp-directory SQLite stores for the complete 12-row `auto` selection table, coverage shape, filesystem filtering/limit clamping, grouped processes, and JSON-only raw history. Added exact test-only `tower = 0.5.3` and `http-body-util = 0.1.3` pins already present in the lockfile.
- Fixed direct `read_history_points` callers with `limit: None` to use the same 10,000-point effective limit for `auto` source selection and tier reads instead of truncating the selected tier to the legacy 120-row default.
- Added pure clamp and router regression coverage proving detail-history limits clamp to 1–10,000, default to 120, and accept `limit=99999` while returning all matching fixture rows or capture groups.
- Tightened history-coverage contract tests to assert the exact tier, disk, queryable-archive, and cold-archive key sets plus a null migration state on fresh databases.
- Clarified the history read-path documentation so points-store callers and raw-history callers have explicit, distinct omitted-limit behavior.

## 0.2.10 - 2026-08-28

- Added `90d`, `1y`, and `all` dashboard history presets; every preset from `6h` up now selects its tier automatically (`source=auto`, one complete page). Presets disable themselves with a setting-specific tooltip when no enabled tier holds their range (or, on the Bun runtime, beyond `1h`).
- Added the complete History ladder settings group, exact client-side mirrors of the Rust ladder validation messages, L4 forever mode, and read-only `retentionHours`/`rollupRetentionDays` compatibility mirrors derived from L1/L2.
- Added a pre-save shrink confirmation that lists approximate affected rows/buckets from current coverage until the server-computed Task 10 dry-run replaces it.
- Expanded History coverage with per-tier ranges/counts, disk-pressure status, and archive status, while remaining compatible with runtimes that omit newer coverage keys.
- Added the shared `ladder-rules.js` browser module to both the embedded Rust agent and Bun static-asset allow-list.
- Fixed Rust dashboard serving for the shared `ladder-rules.js` module and added unit plus served-asset contract coverage.
- Standardized dashboard disk-pressure handling on the coverage API's `disk.pressure` field, removing the stale `disk.active` compatibility hedge.
- Added non-persistent fallback to the nearest finer available preset when coverage makes the selected window unavailable.
- Expanded Bun's accepted default-history windows to all ten presets; Bun hides the Rust-only ladder/coverage UI, keeps legacy retention inputs editable, and omits `retentionLadder` from saves.
- Switched every preset from 6h up to one `source=auto&limit=10000` request and render from returned source/resolution metadata; previously `30d` silently showed only the newest 6.9 days.
- Corrected the GUIDE timeline walkthrough to list all ten presets and identify the Rust-only long-range boundary.
- Disabled 6h-and-longer presets when the Bun runtime lacks coverage/points routes, with a Rust-daemon tooltip and automatic fallback to a working raw preset.

## 0.2.9 - 2026-08-28

- Added the validated camelCase `retentionLadder` settings block with configurable L1/L2 horizons, L3/L4 toggles and monotonic retention, L4 forever mode, snapshot JSON retention, detail cadence, archive configuration, and disk-check thresholds.
- Single-sourced external settings decoding in `DashboardSettings::from_document`; legacy-only documents merge onto the persisted ladder, while ladder-authoritative saves overwrite the derived `retentionHours` and `rollupRetentionDays` mirrors.
- Single-sourced disk-pressure growth refusal in the ladder validator with the exact free/minimum-byte message, while preserving shrink operations.
- Fixed the one-tick disabled-tier race by saving `l3Enabled`/`l4Enabled` atomically with settings, before a subsequent insert can refold an ancestor. Settings now also drive typed-detail cadence immediately, and settings-change markers report one `retentionLadder` key rather than its derived aliases.

## 0.2.8 - 2026-08-28

- Added the Rust L1 raw → L2 one-minute → L3 five-minute → L4 hourly history ladder with sample-count-weighted folding, minimum/maximum preservation, nullable root utilization, legacy L2 bound fallback, bounded 50-bucket promotion passes, and persistent fold watermarks.
- Fixed the measured rollup decimation defect by freezing completed one-minute buckets: L1 pruning no longer rebuilds the cutoff minute from its surviving tail. The regression test fails against the old path when a 40-sample bucket collapses to 16 under the deterministic 90-second cutoff, then passes unchanged after the prune rebuild is removed.
- Fixed the review finding that the insert path could still rebuild a frozen minute from pruned raw rows. `late_write_into_a_pruned_minute_merges_instead_of_rebuilding` and `late_write_into_the_boundary_minute_merges_instead_of_rebuilding` move RED→GREEN from counts 1/17 to 41 by folding the existing bucket with the late sample whenever the raw minute is provably partial.
- Enforced promote-before-prune across enabled tiers. L2/L3 rows remain until the nearest enabled coarser watermark has passed them, a newly promoted watermark authorizes deletion only on the next maintenance tick, disabled tiers are neither written nor pruned, and L4 `0` retention means forever.
- Added late-write ancestor refolding, ongoing 500-row-bounded snapshot JSON stripping, 60-second typed filesystem/process detail sampling, per-tier coverage metadata, and the oldest JSON-bearing raw timestamp.

## 0.2.7 - 2026-08-28

- Added SQLite schema v1: nullable `metric_samples.snapshot_json`, minimum/root-maximum columns on one-minute rollups, five-minute and hourly rollup tables, migration state, and typed filesystem/process detail tables.
- Added fail-closed populated-v0 migration in the Rust store. Only this migration requires free space of at least 1.2× the database size; it creates a complete non-overwriting `<database>.pre-v0.sqlite` with `VACUUM INTO` before touching rows, rebuilds the schema in one transaction, retains JSON for the latest 60 minutes, runs the one automatic post-migration `VACUUM`, and records `schemaMigration` state plus a `schemaMigrated` marker. Fresh databases are created directly at v1 without the populated-v0 free-space check.
- Added reusable longest-mount-prefix free-space detection and JSON `history_state_get`/`history_state_set` store interfaces, with migration, refusal, headroom-boundary, and mount-selection tests using temp-directory databases only.
- Fixed Rust and Bun raw history reads to exclude rows whose retained `snapshot_json` is `NULL`, so `/api/history` and legacy `/history` expose the JSON keep-window horizon and `latestSnapshot` always returns a complete snapshot.
- Fixed Windows free-space lookup by canonicalizing both the database directory and each `sysinfo` mount point before component-aware longest-prefix matching; mounts that cannot be canonicalized are skipped.
- Expanded migration coverage to use the complete populated v0 schema, preserving a seeded one-minute rollup and app event while asserting all six additive rollup columns and every v1 index.
- Made post-schema migration completion crash-recoverable: the schema transaction records a pending `schemaMigration`, and later v1 connections idempotently finish the VACUUM, audit fields, and single migration marker when `vacuumedAtMs` is still `null`.
- Strengthened fail-closed pre-image refusal coverage to prove the existing pre-image's byte length and modification time remain unchanged and `user_version` stays 0.
- Improved undeterminable-free-space migration errors to name both the database byte count and required pre-image bytes.
- Corrected the architecture and release documentation for JSON-only raw reads, retryable VACUUM completion, the all-writers-stopped migration boundary, and the populated-v0-only 1.2× free-space rule.

## 0.2.6 - 2026-08-28

- Planning only, no runtime change: the **tiered history ladder** is designed and at Michel's gate.
  Spec `docs/superpowers/specs/2026-08-28-tiered-history-ladder-design.md`, plan
  `docs/plans/2026-08-28-tiered-history-ladder-plan.md` (11 hexe lanes across four phases),
  ADRs 0013 (ladder: raw → 1 min → 5 min → 1 h, fold-not-decimate, frozen completed buckets,
  promote-before-prune, `snapshot_json` kept for a recent window only, pre-imaged v0→v1
  migration), 0014 (queryable SQLite archive + cold verified `csv.gz`), 0015 (push-only OTLP
  metrics), 0016 (versioned settings export/import).
- Recorded defect (not yet fixed; fixed by plan Task 2): `prune_raw_history` rebuilds the boundary
  minute's rollup from its surviving tail every tick, so every 1-minute rollup older than
  `retentionHours` ends up with `sample_count` 1–2 — measured 4,274 of 4,289 buckets on the live
  database. Census: Fabulous `docs/reports/2026-08-28-tinytop-history-census.md`.

## 0.2.4 - 2026-07-05

- Deduplicated the dashboard: `agent/assets/dashboard/` is now the **single source** —
  embedded by the Rust agent at compile time (`include_bytes!`) and served from disk by
  the Bun server (`PUBLIC_DIR`). The `legacy/dashboard/` duplicate (previously kept
  byte-identical by a parity test) is removed; the test now asserts the duplicate stays
  gone instead of welding two copies together. No behavior change in either runtime —
  same files, one home. README/ARCHITECTURE/INSTALL/CLAUDE.md updated, including the
  rebuild-after-edit note (the Rust binary embeds the assets, so dashboard edits need a
  rebuild to reach the no-Bun runtime).

## 0.2.3 - 2026-07-05

- Fixed standalone dashboards behind a reverse-proxy sub-path (e.g. nginx `location /mon/`):
  `apiPath()` only derived a mount prefix for URLs ending in `/embed`, so a standalone
  dashboard at `/mon/` loaded its assets (base-relative since 0.2.2) but sent every API
  call to the domain root — shell rendered, all data 404'd. `dashboardBasePath(pathname)`
  now derives the prefix from the document location for **any** mount (`/` and `/embed` →
  ``, `/mon/` and `/mon/embed` → `/mon`, `/proxy/{id}/embed` → `/proxy/{id}`), applied
  identically in both dashboard copies.
- Added shipped-code unit tests: the tests extract `dashboardBasePath` from the actual
  `app.js` both runtimes serve and exercise 9 mount shapes, plus a guard that `apiPath`
  consumes it (no `/embed`-only derivation can silently return).
- Verified end-to-end in a browser behind a prefix-stripping subpath proxy at `/mon/`:
  `settings`/`version`/`snapshot`/`history` all resolve under `/mon/api/...` and return
  200; remaining 404s (favicon, `history/markers`, `history/coverage` on the legacy Bun
  runtime) reproduce identically root-mounted — pre-existing legacy-runtime gaps, not
  sub-path related.
- A standalone sub-path mount must be served **with a trailing slash** (nginx:
  `location /mon/ { ... }` plus a `/mon` → `/mon/` redirect) — same rule the relative
  asset URLs already require. First-class `--base-path` serving (no trailing-slash
  requirement) remains a backlog item (see PROGRESS, closed PR #1).

## 0.2.2 - 2026-07-04

- Made the dashboard's static asset references (`app.js`, `styles.css`, `vendor/echarts.min.js`, `favicon.svg`) **base-relative** instead of root-absolute, so `/embed` loads correctly when served behind a reverse-proxy sub-path (e.g. tutus-remotus embedding it at `/proxy/{id}/embed`). The standalone dashboard is unaffected — relative to `/` (or `/embed`) these resolve to `/app.js`, `/styles.css`, etc. exactly as before. API calls already resolved the sub-path via `apiPath()`; this closes the asset-loading gap so no root-absolute same-origin URLs remain in the embeddable view.
- Applied the change identically to both the legacy dashboard and the Rust-embedded dashboard copy, and added a `dashboard-assets` regression test that fails if any root-absolute same-origin asset ref is reintroduced.
- Documented the base-relative embed contract (and that a same-origin reverse-proxy embed needs no `TINYTOP_EMBED_FRAME_ANCESTORS` change) in `docs/INTEGRATION.md`.

## 0.2.1 - 2026-07-03

- Fixed a hang risk in the Bun collector: `runText` now enforces a 10s timeout and kills the child, so a stuck `df`/`ps`/`uname` (e.g. a stale mount) can no longer wedge a collection cycle (C1).
- Added rate-limited logging to the Bun collector: `readText`/`runText` failures are now logged at most once per 5 minutes per source, making permission errors and missing PSI distinguishable from idle metrics, while parsers still receive the empty-string fallback (M2).
- Fixed the Bun dashboard's writer proxy to time out each attempt with a 3s `AbortSignal.timeout`, so a stalled collector connection fails and retries instead of hanging every dashboard route (M3).
- Fixed a two-runtime contract drift: the Rust collector now populates per-filesystem inode fields via the `statvfs(2)` syscall (rustix) instead of leaving them permanently `null`, matching the Bun `df -i` output without shelling out (M1, ADR 0012).
- Fixed the Rust store to persist canonical `runtime_kind` values (`"WSL"`, `"macOS"`) that match the serde/JSON contract instead of Rust `Debug` spellings (`"Wsl"`, `"MacOs"`), added `RuntimeKind::as_str()` as the single source of truth, and added an idempotent migration that canonicalizes existing rows (M4).
- Added a `frame-ancestors 'self'` Content-Security-Policy to the top-level dashboard HTML routes (`/` and `/index.html`) in both runtimes, so the standalone dashboard cannot be framed by another origin; `/embed` keeps its configurable ancestors (D1).
- Hardened `/embed` frame-ancestors handling to fail closed: an invalid configured value now falls back to `'self'` instead of dropping the CSP header (Rust), rejected identically in both runtimes (D2).
- Added `rustix` (`=1.1.4`, `fs` feature, linux-collector only) as a vetted dependency for `statvfs(2)` inode collection.

## 0.2.0 - 2026-06-30

- Added `/embed`, an iframe-friendly dashboard view for host panels such as tutus-remotus.
- Added `?theme=dark` and `?theme=light` handling for the embedded dashboard view.
- Added `TINYTOP_EMBED_FRAME_ANCESTORS` to configure `/embed` frame permissions while leaving the standalone dashboard unchanged.
- Added `capabilities` to version/health metadata so integrators can detect `snapshot`, `history`, and `embed` support.
- Added `docs/INTEGRATION.md` with the stable TinyTop integration contract for `/api/version`, `/health`, `/api/snapshot`, and `/api/history/points`.
- Bumped product, command-center, PowerShell, and Rust crate versions to 0.2.0.

## 0.1.35 - 2026-06-29

- Fixed native Windows direct `tinytop-agent.exe serve` startup when `HOME` is not set by resolving the default SQLite database to `%LOCALAPPDATA%\TinyTop\state\history.sqlite`, with a `USERPROFILE\AppData\Local` fallback.
- Changed the native Windows dashboard default port to `127.0.0.1:4275` so it can run beside a WSL/Linux TinyTop daemon on `127.0.0.1:4274`.
- Fixed `tinytop.ps1 service install` under `Set-StrictMode` by preserving service subcommands as an array when exactly one rest argument is present.
- Added `tinytop.cmd` as a policy-safe Windows wrapper around `tinytop.ps1`; docs now recommend `Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass` for direct `.ps1` calls when scripts are disabled.
- Added Windows loopback-neighbor detection that warns when another TinyTop daemon is visible on the WSL/Linux default port.
- Added daemon OS, architecture, executable path, working directory, bind host/port, and SQLite URL/path metadata to Rust `/health`, Rust `/api/version`, and legacy Bun metadata surfaces.
- Added a dashboard runtime-origin notice so users can see when the browser is connected to native Windows versus WSL/Linux, including the reported SQLite location.
- Bumped product, command-center, PowerShell, and Rust crate versions to 0.1.35.

## 0.1.34 - 2026-06-27

- Added an on-demand GitHub Actions workflow for building TinyTop release binaries.
- The manual workflow can build Linux x86_64, Windows x86_64, macOS x86_64, macOS aarch64, or all supported release binaries in one run.
- Each build uploads the binary and `.sha256` checksum as workflow artifacts.
- The workflow can optionally attach built assets to an existing GitHub release tag with `gh release upload --clobber`.
- Added regression coverage for the workflow contract and documented the release-build process.

## 0.1.33 - 2026-06-27

- Bumped product, command-center, PowerShell, and Rust crate versions to 0.1.33.
- Added a shared PowerShell elevation/confirmation guard for mutating Windows service commands.
- `.\tinytop.ps1 service install|start|stop|restart|uninstall` now checks for elevated PowerShell before touching Windows Service Control Manager.
- Interactive non-elevated service mutations now warn and require explicit confirmation; non-interactive non-elevated service mutations fail with Administrator guidance.
- Refreshed Windows installation docs for the service elevation behavior.

## 0.1.32 - 2026-06-27

- Replaced the README dashboard screenshot with a fresh live capture from the connected Rust collector/dashboard daemon.
- The new screenshot shows real host, CPU, RAM, swap, load, history, health, and `Live` connection values instead of an empty or pre-hydration view.
- Bumped product and Rust crate versions to 0.1.32 for the screenshot documentation checkpoint.

## 0.1.31 - 2026-06-27

- Bumped product and Rust crate versions to 0.1.31.
- Fixed the Settings dialog effective-settings readout so compact chips no longer stretch into oversized ovals beside the taller daemon settings column.
- Changed daemon boolean settings from tall single-column checkboxes to compact responsive toggle controls while keeping the underlying checkbox semantics and IDs intact.
- Added a fresh rendered dashboard screenshot to the README.
- Rebuilt the embedded Rust collector/dashboard agent so the packaged dashboard includes the Settings layout fixes.
- Added a release verification report for the Settings layout, screenshot, and v0.1.31 closeout.

## 0.1.30 - 2026-06-26

- Bumped product version to 0.1.30.
- Re-verified embedded Rust dashboard runtime behavior and ensured current release files and crate metadata are aligned with the new patch version.

## 0.1.29 - 2026-06-26

- Added `tinytop.ps1` as a native Windows PowerShell command center for the Rust collector/dashboard daemon.
- Added Windows release-binary install, local Rust build, start, stop, restart, status, logs, and Windows service commands to the PowerShell path.
- Made Windows builds select `--no-default-features --features windows-collector`, and made the Bash command center print target-specific Rust build commands.
- Strengthened the dashboard operator strip so Critical, Warning, and Stale states are visually obvious through full-strip styling and a state pill, not only a subtle border.
- Cleaned the sidebar runtime identity so long WSL detection explanations are shown as compact runtime context instead of oversized brand text.
- Added Windows guide, verification report, and ADR 0011 for the PowerShell-first Windows packaging decision.

## 0.1.28 - 2026-06-26

- Added a TinyTop SVG favicon to both the legacy Bun dashboard asset tree and the Rust embedded dashboard asset tree.
- Replaced the blank favicon link with `/favicon.svg` and served it from the Rust collector/dashboard daemon with `image/svg+xml`.
- Expanded dashboard asset parity and Rust embedded serving regression coverage for the favicon.

## 0.1.27 - 2026-06-26

- Added an operator alert detail drawer explaining current state by metric, value, threshold, age, trend, and recent change.
- Added rollup-backed History ranges for 6h, 24h, 7d, and 30d through additive `/api/history/points`, while keeping `/api/history` raw-snapshot compatible.
- Added timeline markers through `/api/history/markers` for daemon starts, settings changes, and computed coverage gaps.
- Added SQLite-backed DB budget settings and coverage fields: `targetDatabaseBytes`, budget percentage, and rollup coverage timestamps.
- Polished Settings with validation, dirty-close warning, reset/defaults buttons, threshold presets, and an effective-settings readout.
- Upgraded process details with redacted copy-safe command text, parent PID/start time when available, RSS, and per-PID CPU/RAM trend.
- Started feature-gated native Rust collector modules for macOS and Windows while keeping Linux as the default reference collector.
- Added ADRs for the additive history points/markers API and feature-gated native platform collectors.
- Cleaned the stale handoff PID note.

## 0.1.26 - 2026-06-26

- Fixed native select dropdown contrast in the Settings dialog and process density control by assigning explicit readable option foreground/background colors for every dashboard theme.
- Added regression coverage for themed native dropdown option colors.
- Kept Rust embedded dashboard assets and legacy Bun dashboard assets byte-identical.

## 0.1.25 - 2026-06-26

- Added an operator status strip with Healthy, Warning, Critical, and Stale states computed from saved daemon thresholds.
- Replaced the native History range input with a canvas timeline rail, selected timestamp marker, visible-window shading, visible-series preferences, and history coverage display.
- Added Rust `/api/history/coverage`, raw-history pruning by `retentionHours`, and one-minute rollups pruned by `rollupRetentionDays`.
- Expanded settings thresholds to CPU/RAM/disk/load/pressure warning and critical values, and applied enabled-section settings to the dashboard layout.
- Added process search/sort/density controls, a process detail dialog, a root filesystem card, a system-mount toggle, and threshold-colored filesystem/pressure states.
- Kept Rust embedded dashboard assets and legacy Bun dashboard assets byte-identical.

## 0.1.24 - 2026-06-26

- Added a Load overview gauge next to CPU, RAM, and swap.
- Normalized the Load gauge from 1-minute load divided by CPU core count, matching the existing History chart load percentage.
- Added a Load sparkline to the overview row while keeping the raw 1m/5m/15m load tile for detail context.
- Kept Rust embedded dashboard assets and legacy Bun dashboard assets byte-identical.

## 0.1.23 - 2026-06-26

- Moved dashboard Settings out of the main metrics flow into an accessible modal dialog opened from the rail.
- Changed the rail Settings item from an anchor to a button so it opens the dialog instead of scrolling the dashboard.
- Kept the existing `This Browser` and `This Daemon` settings split, backed by localStorage and `/api/settings`.
- Kept Rust embedded dashboard assets and legacy Bun dashboard assets byte-identical.

## 0.1.22 - 2026-06-26

- Added `/api/version` to the Rust collector/dashboard daemon and legacy Bun dashboard, plus `/version` to collector-compatible APIs.
- Added SQLite-backed daemon dashboard defaults with `GET /api/settings` and `PUT /api/settings`.
- Added a Settings panel with separate `This Browser` local preferences and `This Daemon` daemon defaults.
- Added typed settings validation for theme, graph mode, history window, refresh interval, retention defaults, thresholds, and enabled sections.
- Added a dashboard sidebar version line so users can see whether Rust or legacy Bun is serving the page.
- Changed `./tinytop start` to auto-select the Rust collector/dashboard daemon when available, with `TINYTOP_RUNTIME=legacy` or `TINYTOP_RUNTIME=bun` as explicit legacy overrides.
- Updated `./tinytop status` to report the running daemon runtime, component, product version, and dashboard asset mode from `/api/version`.
- Added foreground `./tinytop stop`/`restart` awareness for Rust and legacy Bun processes when systemd units are not installed.
- Aligned Rust crate package versions with the product checkpoint version.

## 0.1.21 - 2026-06-26

- Saved the dashboard timeline/settings implementation plan under `docs/superpowers/plans/`.
- Added History range presets for Live, 15m, 1h, 6h, and 24h.
- Replaced index-based timeline state with timestamp-based selection.
- Changed dashboard history hydration to use explicit `since_ms` and `until_ms` windows, with client-side pagination for larger ranges.
- Persisted the selected history range in browser-local storage as `tinytop.historyWindow`.
- Added dashboard timeline regression coverage and refreshed docs for the new timeline behavior and settings roadmap.

## 0.1.20 - 2026-06-26

- Split verification scripts into runtime-specific `check:bun` and `check:rust` commands while keeping `bun run check` as the full maintainer suite.
- Updated the setup wizard to run only the selected collector's verification path: Rust choices avoid Bun tests, and legacy Bun choices avoid Rust tests.
- Made Rust release-binary systemd setup install the release binary before running the Rust smoke check.
- Added regression coverage for Rust release, Rust compile, and legacy Bun setup verification command selection.
- Updated docs and handoff notes for runtime-specific setup verification.

## 0.1.19 - 2026-06-26

- Clarified current history retention behavior across the README, user guide, install guide, API guide, operations guide, architecture docs, progress notes, and handoff.
- Documented that SQLite raw samples are retained until manual archive/reset because automatic retention is not implemented yet.
- Documented that `/api/history` windows and the dashboard's 120-sample rolling buffer are read/rendering limits, not database retention limits.
- Added a documentation report for the history-retention wording sweep.

## 0.1.18 - 2026-06-25

- Refreshed the current documentation and guides after the embedded Rust collector/dashboard asset move.
- Updated user-facing port, process, API, and operations wording to describe the Rust collector/dashboard daemon and the legacy Bun dashboard/collector fallback.
- Updated dependency and UI verification reports so current commands reference `agent/assets/dashboard/` and `legacy/dashboard/` instead of the removed root `public/` tree.
- Marked ADR 0001 as superseded in the ADR index while preserving the historical ADR file unchanged.

## 0.1.17 - 2026-06-25

- Moved the static dashboard assets from root `public/` into `legacy/dashboard/` for the legacy Bun runtime.
- Added a byte-identical Rust dashboard asset tree under `agent/assets/dashboard/`.
- Embedded the dashboard HTML, CSS, browser JavaScript, and ECharts bundle into `tinytop-agent serve`.
- Kept `--public-dir` and `TINYTOP_PUBLIC_DIR` as explicit development overrides while making embedded assets the default Rust path.
- Updated the Bun development server, command center, tests, docs, and handoff for embedded Rust dashboard ownership.
- Added regression coverage for embedded Rust serving without a dashboard directory and for legacy/Rust dashboard asset equality.
- Added ADR 0006 for embedded Rust dashboard assets and legacy dashboard asset ownership.

## 0.1.16 - 2026-06-25

- Moved the legacy Bun collector daemon from `src/collector-daemon.ts` to `legacy/bun-collector.ts`.
- Added `bun run collector` and `bun run collector:check`, keeping writer script aliases for compatibility.
- Updated the setup wizard to ask for `rust` or `bun` collector runtime; Rust means the single collector/dashboard daemon, while Bun means the legacy split collector/dashboard path.
- Renamed new legacy Bun systemd rendering/install output to `tinytop-collector.service`, while keeping cleanup and service actions aware of the older `tinytop-writer.service` name.
- Updated command-center, wizard, architecture, install, API, operations, and README wording from writer-first language to collector-first language.
- Added regression tests for the legacy collector path, setup wizard collector selection, and systemd unit rendering.

## 0.1.15 - 2026-06-25

- Added `HANDOFF.md` as the current TinyTop restart point.
- Recorded the live Rust daemon state, Rust collector confirmation, recent verification evidence, and next useful work.
- Bumped the docs-only checkpoint version so the handoff can be committed, tagged, and pulled cleanly.

## 0.1.14 - 2026-06-25

- Replaced the alert-named inline fetch-error surface with `status-message` naming.
- Added a reusable accessible in-app confirmation dialog for browser UI actions.
- Added a confirmed `Clear` action for the browser-local Live History session buffer without deleting SQLite history or changing system data.
- Added regression coverage that scans the public web UI for browser-native `alert`, `confirm`, and `prompt` calls.
- Documented the no-native-dialog web UI policy and verification evidence.

## 0.1.13 - 2026-06-25

- Added `tinytop-agent serve`, a Rust daemon that serves the dashboard, owns SQLite, collects on an interval, and exposes both public `/api/*` and legacy collector-compatible routes.
- Updated systemd defaults to install a single Rust `tinytop.service`; kept the legacy Bun split services behind `./tinytop systemd install --bun`.
- Added `./tinytop rust` commands for release-binary install, local build, collect, serve, serve-writer, test, and check.
- Updated the setup wizard to ask whether the Rust collector binary should come from a GitHub release binary or a local Cargo compile.
- Added Rust-backed DB `stats`, `check`, and `vacuum` paths so the command center can manage SQLite without Bun when a Rust binary or Cargo is available.
- Vendored the Apache ECharts browser bundle with upstream license and notice files so the Rust daemon can run without `node_modules`.
- Added Axum-based daemon tests, Rust history JSON contract tests, SQLite file-creation regression coverage, and Bash command-center tests for the Rust systemd path.
- Documented the Rust single-daemon runtime, Axum dependency decision, vendored asset provenance, and no-Bun install path.

## 0.1.12 - 2026-06-24

- Added an additive Rust workspace under `agent/` without removing or replacing the existing Bun collector.
- Added shared Rust snapshot types that serialize to the current dashboard JSON contract.
- Added a Rust Linux/WSL collector with parser, fixture, live-host, and no-shell-command tests.
- Added a SQLx-backed SQLite history store proof point for the Rust collector path.
- Added `tinytop-agent collect --json` and optional `--sqlite` collect-and-store mode.
- Documented the Rust collector preview, SQLx decision, dependency vetting, crate-backed host collection, and Rust `1.95.0` requirement.

## 0.1.11 - 2026-06-24

- Changed the project license from MIT to Apache License 2.0.
- Added package license metadata and a NOTICE file for Apache-2.0 attribution.
- Prepared the repository for a private GitHub release before public conversion.

## 0.1.10 - 2026-06-24

- Added a README hero image and inline new-user install guide.
- Removed public-doc references to local home paths, host names, and personalized implementation notes.
- Removed the old generated UI concept image that contained host-like demo strings.

## 0.1.9 - 2026-06-24

- Implemented the root `./tinytop` Bash command center with help, Bun install guidance, doctor/status, dependency install, verification, foreground start, split start, logs, monitor, and restart/stop wrappers.
- Added `bun run setup` as a real Bun setup wizard launched by `./tinytop setup`, with noninteractive automation flags and systemd mode.
- Added user-space systemd rendering and management for `tinytop-writer.service` and `tinytop-dashboard.service`.
- Added SQLite operations for stats, integrity check, backup, vacuum, and guarded reset.
- Added tests for the Bash command center, setup wizard, systemd unit rendering, and SQLite operations.

## 0.1.8 - 2026-06-24

- Recorded the approved Telecode-style install wizard design for TinyTop.
- Chose a two-layer installer: a zero-dependency `./tinytop` Bash command center that can bootstrap Bun, then a richer `bun run setup` wizard once Bun exists.
- Added ADR 0003 for the Bash bootstrap plus Bun wizard architecture.
- Documented the planned command surface for setup, start, restart, stop, status, logs, monitor, stats, SQLite maintenance, backups, and systemd user services.

## 0.1.7 - 2026-06-24

- Renamed the project to TinyTop, including package name, app title, default SQLite data directory, browser storage keys, documentation, and local port claim.
- Rewrote the root `README.md`, `INSTALL.md`, `GUIDE.md`, `ARCHITECTURE.md`, `PROGRESS.md`, and `CHANGELOG.md` documentation set.
- Added operations and API guides under `docs/guides/`.
- Documented ports, environment variables, SQLite location, runtime modes, verification commands, troubleshooting, and current persistence limitations.

## 0.1.6 - 2026-06-24

- Implemented SQLite-backed recent history through a dedicated Bun collector/writer process on `127.0.0.1:4276`.
- Added `/api/history` hydration so refreshing the dashboard refills the Live History chart instead of starting from scratch.
- Made frontend history insertion timestamp-aware so repeated latest samples update in place rather than duplicating bars.
- Added tests for persistent history storage and the dashboard history API.

## 0.1.5 - 2026-06-24

- Made stacked bar history use a viewport-derived visible sample count so bars keep a minimum width and the live window rolls left.
- Added a SQLite history architecture plan and ADR for a dedicated collector/writer process and dashboard read path.
- Kept dashboard display settings as browser-local preferences.

## 0.1.4 - 2026-06-24

- Replaced the hand-rolled Live History canvas chart with Apache ECharts served from the local dependency tree.
- Added ECharts-backed stacked area, stacked bar, heatmap, and treemap graph modes.
- Added a local `/vendor/echarts.min.js` route and coverage for serving that bundle.
- Kept visible-window sample counts, chart sample selection, and compact selected-sample metric chips.

## 0.1.3 - 2026-06-24

- Restored the Live History bar graph mode.
- Moved graph-type controls into the Live History top nav.
- Moved the timeline into its own row under the chart with selected datetime context.
- Added selected-sample metric values and percent-axis labels so bar, line, and area modes have numeric context.
- Added latest-value labels to heatmap lanes so the view has numeric context.
- Kept area mode as a filled-under-line chart for the independent CPU, RAM, swap, and load series.

## 0.1.2 - 2026-06-24

- Moved Live History directly below the CPU, RAM, and swap gauges.
- Removed the duplicate bar history mode.
- Added a timeline scrubber that lets the main gauges inspect older local samples.
- Added a Live control that returns the gauges to the newest sample.

## 0.1.1 - 2026-06-24

- Added five selectable dashboard themes: Midnight, Matrix, Aurora, Solar, and Ember.
- Added four live history graph modes: line, area, bars, and heatmap.
- Persisted theme and graph preferences in browser-local storage.
- Updated chart rendering so theme changes recolor canvas graphs immediately.

## 0.1.0 - 2026-06-24

- Added the initial standalone Bun dashboard project.
- Claimed local port `127.0.0.1:4274`.
- Added read-only live collectors for `/proc`, `df`, `ps`, `uname`, and OS release data.
- Added automatic WSL versus real Linux runtime detection.
- Added dark operations dashboard UI with gauges, stat tiles, charts, filesystem bars, pressure meters, and process rows.
- Added Bun unit tests and rendered Playwright QA coverage.
