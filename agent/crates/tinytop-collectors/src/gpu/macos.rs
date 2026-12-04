//! Native macOS GPU backend using IOKit `IOAccelerator` registry properties
//! (Apple Silicon `AGXAccelerator` and Intel/AMD PCI GPUs), per ADR 0042.

use super::GpuBackend;

#[cfg(not(feature = "macos-collector"))]
pub fn detect_backend() -> Option<Box<dyn GpuBackend>> {
    None
}

#[cfg(feature = "macos-collector")]
mod native {
    use std::{collections::HashMap, ptr::NonNull, time::Instant};

    use objc2_core_foundation::{
        CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, kCFAllocatorDefault,
    };
    use objc2_io_kit::{
        IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty,
        IOServiceGetMatchingServices, IOServiceMatching, io_iterator_t, io_object_t,
        io_registry_entry_t, kIOMainPortDefault, kIOReturnSuccess,
    };

    use super::super::{
        GpuAdapter, GpuBackend, GpuSample, GpuScanStats,
        parsers::{normalize_macos_perf_stats, normalize_macos_vendor},
    };

    struct IoObjectGuard(io_object_t);

    impl IoObjectGuard {
        fn new(handle: io_object_t) -> Option<Self> {
            if handle == 0 {
                None
            } else {
                Some(Self(handle))
            }
        }

        fn raw(&self) -> io_object_t {
            self.0
        }
    }

    impl Drop for IoObjectGuard {
        fn drop(&mut self) {
            let _ = IOObjectRelease(self.0);
        }
    }

    fn read_cf_property(
        entry: io_registry_entry_t,
        key: &'static str,
    ) -> Option<CFRetained<CFType>> {
        let cf_key = CFString::from_static_str(key);
        unsafe { IORegistryEntryCreateCFProperty(entry, Some(&cf_key), kCFAllocatorDefault, 0) }
    }

    fn read_string_property(entry: io_registry_entry_t, key: &'static str) -> Option<String> {
        let value = read_cf_property(entry, key)?;
        if let Ok(text) = value.clone().downcast::<CFString>() {
            let trimmed = text.to_string().trim().to_string();
            return (!trimmed.is_empty()).then_some(trimmed);
        }
        if let Ok(data) = value.downcast::<CFData>() {
            let bytes = data.to_vec();
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            let trimmed = String::from_utf8_lossy(&bytes[..end]).trim().to_string();
            return (!trimmed.is_empty()).then_some(trimmed);
        }
        None
    }

    fn read_vendor_bytes(entry: io_registry_entry_t) -> Option<Vec<u8>> {
        let value = read_cf_property(entry, "vendor-id")?;
        if let Ok(data) = value.clone().downcast::<CFData>() {
            return Some(data.to_vec());
        }
        if let Ok(number) = value.downcast::<CFNumber>()
            && let Some(val) = number.as_i64()
            && val > 0
        {
            return Some((val as u32).to_le_bytes().to_vec());
        }
        None
    }

    fn dict_number_f64(dict: &CFDictionary, key: &'static str) -> Option<f64> {
        let cf_key = CFString::from_static_str(key);
        let key_ptr: *const std::ffi::c_void = (&*cf_key as *const CFString).cast();
        let raw_val = unsafe { dict.value(key_ptr) };
        let non_null = NonNull::new(raw_val.cast_mut())?;
        let cf_type: &CFType = unsafe { non_null.cast::<CFType>().as_ref() };
        let number = cf_type.downcast_ref::<CFNumber>()?;
        number
            .as_f64()
            .or_else(|| number.as_i64().map(|v| v as f64))
    }

    fn dict_number_u64(dict: &CFDictionary, key: &'static str) -> Option<u64> {
        let cf_key = CFString::from_static_str(key);
        let key_ptr: *const std::ffi::c_void = (&*cf_key as *const CFString).cast();
        let raw_val = unsafe { dict.value(key_ptr) };
        let non_null = NonNull::new(raw_val.cast_mut())?;
        let cf_type: &CFType = unsafe { non_null.cast::<CFType>().as_ref() };
        let number = cf_type.downcast_ref::<CFNumber>()?;
        number
            .as_i64()
            .and_then(|v| u64::try_from(v).ok())
            .or_else(|| number.as_f64().filter(|v| *v >= 0.0).map(|v| v as u64))
    }

    fn scan_io_accelerators() -> Vec<(GpuAdapter, GpuSample)> {
        let Some(matching) = (unsafe { IOServiceMatching(c"IOAccelerator".as_ptr().cast()) })
        else {
            return Vec::new();
        };
        let matching = CFRetained::<CFDictionary>::from(&matching);
        let mut iterator: io_iterator_t = 0;
        let status = unsafe {
            IOServiceGetMatchingServices(kIOMainPortDefault, Some(matching), &mut iterator)
        };
        if status != kIOReturnSuccess {
            return Vec::new();
        }
        let Some(iterator) = IoObjectGuard::new(iterator) else {
            return Vec::new();
        };

        let mut results = Vec::new();
        let mut index: usize = 0;
        while let Some(entry) = IoObjectGuard::new(IOIteratorNext(iterator.raw())) {
            let io_class = read_string_property(entry.raw(), "IOClass")
                .unwrap_or_else(|| "IOAccelerator".to_string());
            let model =
                read_string_property(entry.raw(), "model").unwrap_or_else(|| io_class.clone());
            let vendor_bytes = read_vendor_bytes(entry.raw());
            let vendor = normalize_macos_vendor(&io_class, &model, vendor_bytes.as_deref());
            let adapter_id = format!("iokit:accel{index}");
            index += 1;

            let (busy_percent, memory_used_bytes, memory_total_bytes, temperature_c) =
                read_cf_property(entry.raw(), "PerformanceStatistics")
                    .and_then(|value| value.downcast::<CFDictionary>().ok())
                    .map(|stats| {
                        normalize_macos_perf_stats(
                            dict_number_f64(&stats, "Device Utilization %"),
                            dict_number_u64(&stats, "vramUsedBytes"),
                            dict_number_u64(&stats, "In use system memory"),
                            dict_number_u64(&stats, "vramTotalBytes"),
                            dict_number_u64(&stats, "Alloc system memory"),
                            dict_number_f64(&stats, "Temperature(C)"),
                        )
                    })
                    .unwrap_or((None, None, None, None));

            results.push((
                GpuAdapter {
                    id: adapter_id.clone(),
                    vendor,
                    name: model,
                    driver: io_class,
                },
                GpuSample {
                    adapter_id,
                    busy_percent,
                    memory_used_bytes,
                    memory_total_bytes,
                    temperature_c,
                },
            ));
        }

        results
    }

    pub struct MacOsGpuBackend {
        adapters: Vec<GpuAdapter>,
        last_scan: Option<GpuScanStats>,
    }

    impl MacOsGpuBackend {
        pub fn detect_default() -> Option<Box<dyn GpuBackend>> {
            let discovered = scan_io_accelerators();
            if discovered.is_empty() {
                return None;
            }
            let adapters = discovered.into_iter().map(|(adapter, _)| adapter).collect();
            Some(Box::new(Self {
                adapters,
                last_scan: None,
            }))
        }
    }

    impl GpuBackend for MacOsGpuBackend {
        fn detect(&mut self) -> Vec<GpuAdapter> {
            self.adapters.clone()
        }

        fn sample(&mut self) -> Vec<GpuSample> {
            let started = Instant::now();
            let samples = scan_io_accelerators()
                .into_iter()
                .map(|(_, sample)| sample)
                .collect::<Vec<_>>();
            self.last_scan = Some(GpuScanStats {
                duration: started.elapsed(),
                pids_scanned: 0,
                pids_denied: 0,
                clients: 0,
            });
            samples
        }

        fn process_busy(&mut self) -> HashMap<u32, f64> {
            HashMap::new()
        }

        fn last_scan(&self) -> Option<GpuScanStats> {
            self.last_scan.clone()
        }
    }
}

#[cfg(feature = "macos-collector")]
pub fn detect_backend() -> Option<Box<dyn GpuBackend>> {
    native::MacOsGpuBackend::detect_default()
}
