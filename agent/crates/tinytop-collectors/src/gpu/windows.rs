//! Native Windows GPU backend using DXGI (adapter identity + VRAM) and PDH
//! (`\GPU Engine(*)\Utilization Percentage` for adapter and per-PID busy %),
//! per ADR 0042.

use super::GpuBackend;

#[cfg(not(feature = "windows-collector"))]
pub fn detect_backend() -> Option<Box<dyn GpuBackend>> {
    None
}

#[cfg(feature = "windows-collector")]
mod native {
    use std::{collections::HashMap, time::Instant};

    use windows::{
        Win32::{
            Foundation::ERROR_SUCCESS,
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_MEMORY_SEGMENT_GROUP_LOCAL,
                DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3, IDXGIFactory1,
            },
            System::Performance::{
                PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
                PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
                PdhGetFormattedCounterArrayW, PdhOpenQueryW,
            },
        },
        core::{Interface, PCWSTR, w},
    };

    use super::super::{
        GpuAdapter, GpuBackend, GpuSample, GpuScanStats, GpuVendor,
        parsers::{aggregate_pdh_gpu_samples, format_luid_key},
    };

    struct AdapterInfo {
        adapter: GpuAdapter,
        luid_key: String,
        dedicated_vram_bytes: u64,
    }

    struct PdhGpuQuery {
        query: PDH_HQUERY,
        counter: PDH_HCOUNTER,
        primed: bool,
    }

    // PDH query handles are process-global opaque handles safe to move between
    // threads as long as all accesses are serialized (`&mut self` on GpuBackend).
    unsafe impl Send for PdhGpuQuery {}

    impl Drop for PdhGpuQuery {
        fn drop(&mut self) {
            if !self.query.is_invalid() {
                unsafe {
                    let _ = PdhCloseQuery(self.query);
                }
            }
        }
    }

    impl PdhGpuQuery {
        fn open() -> Option<Self> {
            let mut query = PDH_HQUERY::default();
            let status = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) };
            if status != ERROR_SUCCESS.0 {
                return None;
            }
            let mut counter = PDH_HCOUNTER::default();
            let add_status = unsafe {
                PdhAddEnglishCounterW(
                    query,
                    w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut counter,
                )
            };
            if add_status != ERROR_SUCCESS.0 {
                unsafe {
                    let _ = PdhCloseQuery(query);
                }
                return None;
            }
            // Prime the first PDH rate snapshot; the next collect produces real % values.
            let _ = unsafe { PdhCollectQueryData(query) };
            Some(Self {
                query,
                counter,
                primed: true,
            })
        }

        fn sample(&mut self) -> (HashMap<String, f64>, HashMap<u32, f64>) {
            let status = unsafe { PdhCollectQueryData(self.query) };
            if status != ERROR_SUCCESS.0 {
                return (HashMap::new(), HashMap::new());
            }
            if !self.primed {
                self.primed = true;
                return (HashMap::new(), HashMap::new());
            }

            let mut buffer_size: u32 = 0;
            let mut item_count: u32 = 0;
            let probe = unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut buffer_size,
                    &mut item_count,
                    None,
                )
            };
            if probe != PDH_MORE_DATA || buffer_size == 0 || item_count == 0 {
                return (HashMap::new(), HashMap::new());
            }

            // Allocate a Vec aligned for `PDH_FMT_COUNTERVALUE_ITEM_W` covering
            // the trailing UTF-16 instance name strings reported by `buffer_size`.
            let item_size = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            let len = (buffer_size as usize)
                .div_ceil(item_size)
                .max(item_count as usize);
            let mut buffer = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); len];
            let status = unsafe {
                PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut buffer_size,
                    &mut item_count,
                    Some(buffer.as_mut_ptr()),
                )
            };
            if status != ERROR_SUCCESS.0 {
                return (HashMap::new(), HashMap::new());
            }

            let count = (item_count as usize).min(buffer.len());
            let mut rows = Vec::with_capacity(count);
            for item in &buffer[..count] {
                if item.FmtValue.CStatus != ERROR_SUCCESS.0 || item.szName.is_null() {
                    continue;
                }
                let name = unsafe { item.szName.to_string() }.unwrap_or_default();
                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                rows.push((name, value));
            }
            aggregate_pdh_gpu_samples(&rows)
        }
    }

    pub struct WindowsGpuBackend {
        adapters: Vec<AdapterInfo>,
        pdh: Option<PdhGpuQuery>,
        last_process_busy: HashMap<u32, f64>,
        last_scan: Option<GpuScanStats>,
    }

    fn utf16_array_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len]).trim().to_string()
    }

    fn enumerate_dxgi_adapters() -> Vec<(AdapterInfo, Option<u64>)> {
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return Vec::new();
        };

        let mut results = Vec::new();
        let mut index: u32 = 0;
        loop {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            index = index.saturating_add(1);
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                continue;
            }
            let luid_key = format_luid_key(desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart);
            let name = utf16_array_to_string(&desc.Description);
            let vendor = GpuVendor::from_pci_vendor(desc.VendorId as u16);
            let used_bytes = adapter.cast::<IDXGIAdapter3>().ok().and_then(|adapter3| {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                unsafe {
                    adapter3
                        .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                        .ok()
                        .map(|()| info.CurrentUsage)
                }
            });
            let dedicated_vram_bytes = desc.DedicatedVideoMemory as u64;
            results.push((
                AdapterInfo {
                    adapter: GpuAdapter {
                        id: format!("dxgi:luid_{luid_key}"),
                        vendor,
                        name: if name.is_empty() {
                            format!("GPU {index}")
                        } else {
                            name
                        },
                        driver: "dxgi".to_string(),
                    },
                    luid_key,
                    dedicated_vram_bytes,
                },
                used_bytes,
            ));
        }
        results
    }

    impl WindowsGpuBackend {
        pub fn detect_default() -> Option<Box<dyn GpuBackend>> {
            let discovered = enumerate_dxgi_adapters();
            if discovered.is_empty() {
                return None;
            }
            let adapters = discovered.into_iter().map(|(info, _)| info).collect();
            let pdh = PdhGpuQuery::open();
            Some(Box::new(Self {
                adapters,
                pdh,
                last_process_busy: HashMap::new(),
                last_scan: None,
            }))
        }
    }

    impl GpuBackend for WindowsGpuBackend {
        fn detect(&mut self) -> Vec<GpuAdapter> {
            self.adapters
                .iter()
                .map(|entry| entry.adapter.clone())
                .collect()
        }

        fn sample(&mut self) -> Vec<GpuSample> {
            let started = Instant::now();
            let (per_adapter_busy, per_pid_busy) = self
                .pdh
                .as_mut()
                .map(PdhGpuQuery::sample)
                .unwrap_or_default();
            let vram_used_by_luid: HashMap<String, u64> = enumerate_dxgi_adapters()
                .into_iter()
                .filter_map(|(info, used)| used.map(|bytes| (info.luid_key, bytes)))
                .collect();

            let clients = per_pid_busy.len();
            self.last_process_busy = per_pid_busy;
            self.last_scan = Some(GpuScanStats {
                duration: started.elapsed(),
                pids_scanned: clients,
                pids_denied: 0,
                clients,
            });

            self.adapters
                .iter()
                .map(|entry| GpuSample {
                    adapter_id: entry.adapter.id.clone(),
                    busy_percent: per_adapter_busy.get(&entry.luid_key).copied(),
                    memory_used_bytes: vram_used_by_luid.get(&entry.luid_key).copied(),
                    memory_total_bytes: (entry.dedicated_vram_bytes > 0)
                        .then_some(entry.dedicated_vram_bytes),
                    temperature_c: None,
                })
                .collect()
        }

        fn process_busy(&mut self) -> HashMap<u32, f64> {
            self.last_process_busy.clone()
        }

        fn last_scan(&self) -> Option<GpuScanStats> {
            self.last_scan.clone()
        }
    }
}

#[cfg(feature = "windows-collector")]
pub fn detect_backend() -> Option<Box<dyn GpuBackend>> {
    native::WindowsGpuBackend::detect_default()
}
