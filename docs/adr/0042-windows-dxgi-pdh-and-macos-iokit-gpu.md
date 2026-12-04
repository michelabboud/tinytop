# ADR 0042: Native Windows (DXGI + PDH) and macOS (IOKit) GPU Backends

- **Status:** Accepted
- **Date:** 2026-12-04
- **Related:** `docs/plans/2026-12-04-track-4-windows-macos-plan.md` (Phase 4B), `agent/crates/tinytop-collectors/src/gpu/`

## Context

TinyTop's `GpuBackend` trait (`tinytop-collectors/src/gpu/mod.rs`) already supports adapter enumeration, adapter telemetry (`busy_percent`, VRAM used/total, temperature), and per-PID GPU utilization, with a production implementation on Linux (`gpu/linux.rs`, DRM sysfs + `/proc/<pid>/fdinfo`). On Windows and macOS, `gpu/windows.rs` and `gpu/macos.rs` were placeholder stubs returning `None`, leaving the GPU panel and per-process GPU column empty on native desktop builds.

## Decision

1. **Windows backend (`gpu/windows.rs`, `WindowsGpuBackend`):**
   - **Adapter identity & VRAM (DXGI):** Enumerates hardware adapters via `CreateDXGIFactory1::<IDXGIFactory1>()` → `EnumAdapters1`, skips software WARP adapters (`DXGI_ADAPTER_FLAG_SOFTWARE`), maps `VendorId` via `GpuVendor::from_pci_vendor`, formats stable adapter IDs by adapter LUID (`dxgi:luid_0x{high:08x}_0x{low:08x}`), and queries live local VRAM usage via `IDXGIAdapter3::QueryVideoMemoryInfo(..., DXGI_MEMORY_SEGMENT_GROUP_LOCAL)`.
   - **Adapter & per-PID utilization (PDH):** Opens a single RAII-guarded PDH query (`PdhOpenQueryW` + `PdhAddEnglishCounterW` for `\GPU Engine(*)\Utilization Percentage`) using `PdhGetFormattedCounterArrayW` two-pass buffer sizing. Instance names (`pid_<N>_luid_0x<H>_0x<L>_phys_<P>_eng_<E>_engtype_<T>`) are parsed by pure cross-platform helper `gpu::parsers::aggregate_pdh_gpu_samples` to produce per-adapter busy % (busiest engine type, matching Linux fdinfo semantics) and per-PID busy %.
   - **Graceful degradation:** If DXGI finds no hardware adapters (e.g. headless VM / CI runner), `detect_backend()` returns `None` and the dashboard hides the GPU panel cleanly.

2. **macOS backend (`gpu/macos.rs`, `MacOsGpuBackend`):**
   - **Adapter identity & telemetry (IOKit `IOAccelerator`):** Queries `IOServiceMatching("IOAccelerator")` with RAII `IOObjectRelease` guards on every `io_object_t` / `io_iterator_t`. Reads `IOClass`, `model`, `vendor-id` (`CFData` 4-byte LE PCI vendor ID or `CFNumber`), and `PerformanceStatistics` (`CFDictionary`) to extract `Device Utilization %`, `vramUsedBytes` / `In use system memory`, `vramTotalBytes` / `Alloc system memory`, and `Temperature(C)`.
   - **Apple Silicon & Intel:** Recognizes Apple Silicon (`AGXAccelerator` / `Apple*` → `GpuVendor::Apple`) alongside discrete/integrated AMD, Intel, and NVIDIA PCI adapters.
   - **Per-process GPU on macOS:** IOKit `IOAccelerator` exposes adapter-level telemetry without requiring root privileges; per-PID GPU busy remains empty (`HashMap::new()`) rather than invoking privileged `powermetrics`.
   - **Graceful degradation:** If no `IOAccelerator` entries exist (e.g. virtualized CI runners), `detect_backend()` returns `None`.

3. **Shared pure parsers & normalizers (`gpu/parsers.rs`):**
   - Compiled unconditionally on all targets so Linux CI tests PDH instance parsing, engine aggregation, clamping, and macOS vendor/statistics normalization on every run.

## Dependency Vetting (Rule 1.5)

- **Windows direct target-gated dep:** `windows = "=0.62.2"` (`Win32_Foundation`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_System_Performance`) under `[target.'cfg(target_os = "windows")'.dependencies]`.
- **macOS direct target-gated deps:** `objc2-io-kit = "=0.3.2"` (`std`, `libc`) and `objc2-core-foundation = "=0.3.2"` (`std`, `CFBase`, `CFData`, `CFDictionary`, `CFNumber`, `CFString`) under `[target.'cfg(target_os = "macos")'.dependencies]`.
- **Vetting (2026-12-04):** All three crates are **already present at these exact versions in `agent/Cargo.lock`** as transitive dependencies of `sysinfo = "=0.39.5"`. Promoting them to target-gated direct dependencies of `tinytop-collectors` adds **zero** new third-party crates to `agent/Cargo.lock`, uses Microsoft's official `windows` crate and the standard `objc2` bindings, and avoids shelling out to `nvidia-smi`, `powershell`, or `ioreg`.

## Consequences

- Native Windows and macOS builds gain real GPU adapter identity, utilization, and VRAM telemetry with zero subprocesses and zero new crates.
- All unsafe FFI is localized to `gpu/windows.rs` and `gpu/macos.rs` behind RAII handle guards, while parser/aggregation logic is 100% safe Rust tested on every CI run.
