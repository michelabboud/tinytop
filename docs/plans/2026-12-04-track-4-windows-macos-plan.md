# Track 4 Plan — Windows & macOS Native Full Hardware Parity (`0.23.0` → `0.26.0`)

- **Status:** active (authorized by Michel 2026-12-04: Option C — Full Hardware Parity)
- **Written / approved / last updated:** 2026-12-04 / 2026-12-04 / 2026-12-04
- **Dev mode:** mvp
- **Execution order:** Sequential back-to-back phases (rule 7.1), each verified with Bun tests + Rust tests + cross-target `cargo check` for `x86_64-pc-windows-msvc` and `aarch64-apple-darwin`, version-bumped, committed, tagged `checkpoint/<VERSION>`, and pushed. Final step dispatches `.github/workflows/build-binaries.yml` (`platform=all`, `upload_to_release=false`) on native `ubuntu-24.04`, `windows-2025`, `macos-15-intel`, and `macos-15` runners to confirm real compilation, linking, and binary smoke checks.

## Threat sketch (rule 14.8)

Mode: `mvp`. Native Windows and macOS daemons remain loopback-only (`127.0.0.1:4275` on Windows to avoid WSL loopback collision on `4274`, `127.0.0.1:4274` on macOS).
- **What is worth protecting:** host stability under unsafe OS API calls (Win32 DXGI/PDH, macOS IOKit FFI), XML/plist escaping for generated Scheduled Task / `launchd` descriptors, and zero secret leakage.
- **New/changed surfaces:**
  - Safe RAII wrappers around Win32 DXGI/PDH handles and macOS IOKit `io_object_t` / `CFTypeRef` objects (no leaked kernel handles, bounded buffers, graceful fallback to `None` on VMs or denied access).
  - XML-escaped `launchd` plist generation in `tinytop` (rejecting newlines/control chars, matching systemd hardening `B2`).
  - Per-user Windows Scheduled Task registration in `tinytop.ps1` (no admin elevation required, fixes `New-Service` Error 1053 on non-SCM binaries).
- **Zero new third-party crates:** Reuses `sysinfo =0.39.5` (`network`, `component`, `disk`, `system`), `windows =0.62.2`, `objc2-io-kit =0.3.2`, and `objc2-core-foundation =0.3.2` — all already locked in `agent/Cargo.lock`.

## Phases

| Phase | Scope | Key files | Version |
|---|---|---|---|
| **4A** | **Cross-platform collector parity (`common.rs`).** Fix `B8`/`A-HIGH2` CPU list rebuild + `200 ms` first-tick window, sanitize process command newlines (`B9`), add Disk I/O (`Disk::usage()`), Network I/O (`sysinfo::Networks`, non-loopback), and opt-in Thermals (`sysinfo::Components`, off unless `thermal_enabled`) on Windows & macOS. | `agent/Cargo.toml`, `agent/crates/tinytop-collectors/src/{common.rs,windows.rs,macos.rs}` | `0.23.0` |
| **4B** | **Native Windows GPU (DXGI + PDH) & macOS GPU (IOKit `IOAccelerator`) — ADR 0042.** Implement `WindowsGpuBackend` (adapter identity, VRAM, PDH adapter + per-PID utilization) and `MacOsGpuBackend` (`IOAccelerator` / `AGXAccelerator` identity, device utilization %, VRAM/allocated memory, temperature), wire into `SysinfoCollector`, with cross-platform unit tests for parsers/normalizers. | `agent/crates/tinytop-collectors/src/gpu/{windows.rs,macos.rs,mod.rs}`, `common.rs`, `docs/adr/0042-*.md` | `0.24.0` |
| **4C** | **Native service & lifecycle UX — ADR 0043.** Replace broken `New-Service` (Error 1053) in `tinytop.ps1` with a per-user Windows Scheduled Task (`AtLogOn`, restart on failure, no admin required); add `./tinytop launchd render|install|uninstall|start|stop|restart|status|logs` for macOS LaunchAgents (`~/Library/LaunchAgents/io.tinytop.agent.plist`). | `tinytop.ps1`, `tinytop`, `tests/tinytop-powershell.test.ts`, `tests/tinytop-macos-launchd.test.ts`, `docs/adr/0043-*.md` | `0.25.0` |
| **4D** | **Packaging (Homebrew + Scoop), docs, and native 4-platform CI build verification.** Add `packaging/homebrew/tinytop.rb` and `packaging/scoop/tinytop.json`, update `README.md` and guides, and verify native builds on `ubuntu-24.04`, `windows-2025`, `macos-15-intel`, and `macos-15` via `.github/workflows/build-binaries.yml`. | `packaging/homebrew/tinytop.rb`, `packaging/scoop/tinytop.json`, `README.md`, `CHANGELOG.md`, `PROGRESS.md` | `0.26.0` |

## Hardware verification boundary (honest disclosure)

- **Compiled & smoke-tested on real native OS runners:** Linux `x86_64` (`ubuntu-24.04`), Windows `x86_64` (`windows-2025`), macOS Intel (`macos-15-intel`), macOS Apple Silicon (`macos-15`).
- **Real GPU/thermal hardware note:** Hosted GitHub CI runners are virtualized, so DXGI/PDH and IOKit GPU/thermal backends degrade gracefully when no physical GPU/sensor is exposed; parser/normalization logic is verified by deterministic unit tests, and live GPU/thermal hardware verification on a physical Mac or Windows desktop remains a post-build check.
