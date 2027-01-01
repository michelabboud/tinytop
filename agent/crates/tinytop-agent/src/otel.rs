use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Arc, Weak},
    time::Duration,
};

use opentelemetry::{
    KeyValue,
    metrics::{Gauge, MeterProvider as _},
};
use opentelemetry_otlp::{MetricExporter, Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::{
    Resource,
    error::OTelSdkResult,
    metrics::{
        InstrumentKind, ManualReader, Pipeline, SdkMeterProvider, Temporality,
        data::ResourceMetrics, exporter::PushMetricExporter, reader::MetricReader,
    },
};
use serde::Serialize;
use tinytop_store::{SystemSnapshot, otel_settings::OtelSettings};

const WARN_INTERVAL_MS: i64 = 60_000;
const MAX_ERROR_CHARS: usize = 200;
const FIXED_RESOURCE_KEYS: [&str; 3] = ["service.name", "service.version", "host.name"];
const OTLP_METRICS_HEADERS_ENV: &str = "OTEL_EXPORTER_OTLP_METRICS_HEADERS";
const OTLP_HEADERS_ENV: &str = "OTEL_EXPORTER_OTLP_HEADERS";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricDescriptor {
    pub name: &'static str,
    pub unit: &'static str,
    pub family: &'static str,
    pub description: &'static str,
    pub semantic_convention: bool,
}

pub const METRIC_REGISTRY: [MetricDescriptor; 21] = [
    MetricDescriptor {
        name: "system.cpu.utilization",
        unit: "1",
        family: "cpu",
        description: "CPU utilization as a fraction of capacity.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.memory.utilization",
        unit: "1",
        family: "memory",
        description: "Used memory as a fraction of total memory.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.memory.usage",
        unit: "By",
        family: "memory",
        description: "Used memory in bytes.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.memory.limit",
        unit: "By",
        family: "memory",
        description: "Total memory limit in bytes.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.paging.utilization",
        unit: "1",
        family: "swap",
        description: "Used swap as a fraction of total swap.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.cpu.load_average.1m",
        unit: "{thread}",
        family: "cpu",
        description: "One-minute system load average.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.cpu.load_average.5m",
        unit: "{thread}",
        family: "cpu",
        description: "Five-minute system load average.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.cpu.load_average.15m",
        unit: "{thread}",
        family: "cpu",
        description: "Fifteen-minute system load average.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.filesystem.utilization",
        unit: "1",
        family: "filesystem",
        description: "Used filesystem capacity as a fraction of total capacity.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "system.filesystem.usage",
        unit: "By",
        family: "filesystem",
        description: "Used and free filesystem capacity in bytes.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "tinytop.load.percent",
        unit: "%",
        family: "load",
        description: "One-minute load average as a percentage of CPU capacity.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "tinytop.pressure.some",
        unit: "%",
        family: "pressure",
        description: "Ten-second Linux PSI some-stall percentage by resource.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "tinytop.pressure.full",
        unit: "%",
        family: "pressure",
        description: "Ten-second Linux PSI full-stall percentage by resource.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "tinytop.disk.io.read_bytes_per_sec",
        unit: "By/s",
        family: "disk_io",
        description: "Aggregate whole-disk read throughput in bytes per second.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "tinytop.disk.io.write_bytes_per_sec",
        unit: "By/s",
        family: "disk_io",
        description: "Aggregate whole-disk write throughput in bytes per second.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "tinytop.network.io.rx_bytes_per_sec",
        unit: "By/s",
        family: "network_io",
        description: "Aggregate non-loopback network receive throughput in bytes per second.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "tinytop.network.io.tx_bytes_per_sec",
        unit: "By/s",
        family: "network_io",
        description: "Aggregate non-loopback network transmit throughput in bytes per second.",
        semantic_convention: false,
    },
    MetricDescriptor {
        name: "hw.temperature",
        unit: "Cel",
        family: "hardware",
        description: "Temperature by chip, channel or graphics adapter.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "hw.gpu.utilization",
        unit: "1",
        family: "hardware",
        description: "Fraction of graphics processing capacity in use.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "hw.gpu.memory.utilization",
        unit: "1",
        family: "hardware",
        description: "Fraction of graphics memory in use.",
        semantic_convention: true,
    },
    MetricDescriptor {
        name: "hw.gpu.memory.usage",
        unit: "By",
        family: "hardware",
        description: "Graphics memory in use in bytes.",
        semantic_convention: true,
    },
];

fn descriptor(name: &str) -> &'static MetricDescriptor {
    METRIC_REGISTRY
        .iter()
        .find(|descriptor| descriptor.name == name)
        .unwrap_or_else(|| panic!("metric registry is missing {name}"))
}

/// Operational state exposed by the daemon without retaining exporter secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OtelStatus {
    pub enabled: bool,
    pub endpoint: String,
    pub interval_sec: i64,
    pub last_success_ms: Option<i64>,
    pub last_failure_ms: Option<i64>,
    pub failures: u64,
    pub last_error: Option<String>,
}

impl OtelStatus {
    pub fn new(enabled: bool, endpoint: impl Into<String>, interval_sec: i64) -> Self {
        Self {
            enabled,
            endpoint: endpoint.into(),
            interval_sec,
            last_success_ms: None,
            last_failure_ms: None,
            failures: 0,
            last_error: None,
        }
    }

    pub fn from_settings(settings: &OtelSettings) -> Self {
        Self::new(
            settings.enabled,
            settings.endpoint.clone(),
            settings.interval_sec,
        )
    }
}

/// Mark an export failure and report whether the caller may emit its warning.
///
/// The warning clock remains separate from [`OtelStatus`] so it is never part of
/// the status or settings JSON contract.
pub fn record_failure(
    status: &mut OtelStatus,
    last_warn_ms: &mut Option<i64>,
    now_ms: i64,
    error: &(impl fmt::Display + ?Sized),
) -> bool {
    status.last_failure_ms = Some(now_ms);
    status.failures = status.failures.saturating_add(1);
    status.last_error = Some(sanitize_error(error));

    let warning_due =
        last_warn_ms.is_none_or(|last| now_ms.saturating_sub(last) >= WARN_INTERVAL_MS);
    if warning_due {
        *last_warn_ms = Some(now_ms);
    }
    warning_due
}

/// Mark an export success, returning whether it recovered from a prior error.
pub fn record_success(status: &mut OtelStatus, now_ms: i64) -> bool {
    let recovered = status.last_failure_ms.is_some_and(|last_failure| {
        status
            .last_success_ms
            .is_none_or(|last_success| last_failure > last_success)
    });
    status.last_success_ms = Some(now_ms);
    recovered
}

pub fn mark_disabled(status: &mut OtelStatus, settings: &OtelSettings) {
    status.enabled = false;
    status.endpoint.clone_from(&settings.endpoint);
    status.interval_sec = settings.interval_sec;
}

pub(crate) fn disable_pipeline(status: &mut OtelStatus, settings: &OtelSettings) {
    mark_disabled(status, settings);
}

fn sanitize_error(error: &(impl fmt::Display + ?Sized)) -> String {
    error
        .to_string()
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(MAX_ERROR_CHARS)
        .collect()
}

/// Parse the OTLP header environment variable without echoing values in errors.
pub fn parse_otlp_headers(value: Option<&str>) -> Result<HashMap<String, String>, String> {
    let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
        return Ok(HashMap::new());
    };

    value
        .split(',')
        .enumerate()
        .try_fold(HashMap::new(), |mut headers, (index, entry)| {
            let display_index = index + 1;
            let Some((key, value)) = entry.split_once('=') else {
                return Err(format!("header entry {display_index} is not key=value"));
            };
            let key = key.trim();
            if key.is_empty() {
                return Err(format!("header entry {display_index} is not key=value"));
            }
            let value = value.trim();
            let decoded = if value.contains('%') {
                percent_decode(value).ok_or_else(|| {
                    format!("header entry {display_index} has invalid percent encoding")
                })?
            } else {
                value.to_string()
            };
            headers.insert(key.to_string(), decoded);
            Ok(headers)
        })
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).copied().and_then(hex_value)?;
            let low = bytes.get(index + 2).copied().and_then(hex_value)?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

// `opentelemetry-otlp` URL-decodes values supplied through `with_headers`.
// F4 already decoded the operator's value, so protect literal percent signs
// from an unintended second decoding pass.
fn headers_for_otlp_builder(headers: HashMap<String, String>) -> HashMap<String, String> {
    headers
        .into_iter()
        .map(|(key, value)| (key, value.replace('%', "%25")))
        .collect()
}

fn preflight_standard_header_env(
    metrics_headers_present: bool,
    general_headers_present: bool,
) -> Result<(), String> {
    for (name, present) in [
        (OTLP_METRICS_HEADERS_ENV, metrics_headers_present),
        (OTLP_HEADERS_ENV, general_headers_present),
    ] {
        if present {
            return Err(format!(
                "{name} is present; tinytop reads OTLP headers only from otel.headersEnvVar"
            ));
        }
    }
    Ok(())
}

fn preflight_process_header_env() -> Result<(), String> {
    preflight_standard_header_env(
        std::env::var_os(OTLP_METRICS_HEADERS_ENV).is_some(),
        std::env::var_os(OTLP_HEADERS_ENV).is_some(),
    )
}

#[derive(Debug, Clone)]
struct SharedManualReader(Arc<ManualReader>);

impl SharedManualReader {
    fn new(reader: ManualReader) -> Self {
        Self(Arc::new(reader))
    }
}

impl MetricReader for SharedManualReader {
    fn register_pipeline(&self, pipeline: Weak<Pipeline>) {
        self.0.register_pipeline(pipeline);
    }

    fn collect(&self, resource_metrics: &mut ResourceMetrics) -> OTelSdkResult {
        self.0.collect(resource_metrics)
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.0.force_flush()
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.0.shutdown_with_timeout(timeout)
    }

    fn temporality(&self, kind: InstrumentKind) -> Temporality {
        self.0.temporality(kind)
    }
}

#[derive(Debug)]
struct Instruments {
    gpu_bytes: Gauge<u64>,
    gpu_ratio: Gauge<f64>,
    gpu_busy: Gauge<f64>,
    temperature: Gauge<f64>,
    cpu_utilization: Gauge<f64>,
    memory_utilization: Gauge<f64>,
    memory_usage: Gauge<u64>,
    memory_limit: Gauge<u64>,
    paging_utilization: Gauge<f64>,
    load_average_1m: Gauge<f64>,
    load_average_5m: Gauge<f64>,
    load_average_15m: Gauge<f64>,
    filesystem_utilization: Gauge<f64>,
    filesystem_usage: Gauge<u64>,
    load_percent: Gauge<f64>,
    pressure_some: Gauge<f64>,
    pressure_full: Gauge<f64>,
    disk_io_read_bytes_per_sec: Gauge<f64>,
    disk_io_write_bytes_per_sec: Gauge<f64>,
    network_io_rx_bytes_per_sec: Gauge<f64>,
    network_io_tx_bytes_per_sec: Gauge<f64>,
}

impl Instruments {
    fn new(provider: &SdkMeterProvider) -> Self {
        let meter = provider.meter("tinytop-agent");
        let cpu_utilization = descriptor("system.cpu.utilization");
        let memory_utilization = descriptor("system.memory.utilization");
        let memory_usage = descriptor("system.memory.usage");
        let memory_limit = descriptor("system.memory.limit");
        let paging_utilization = descriptor("system.paging.utilization");
        let load_average_1m = descriptor("system.cpu.load_average.1m");
        let load_average_5m = descriptor("system.cpu.load_average.5m");
        let load_average_15m = descriptor("system.cpu.load_average.15m");
        let filesystem_utilization = descriptor("system.filesystem.utilization");
        let filesystem_usage = descriptor("system.filesystem.usage");
        let load_percent = descriptor("tinytop.load.percent");
        let pressure_some = descriptor("tinytop.pressure.some");
        let pressure_full = descriptor("tinytop.pressure.full");
        let disk_io_read = descriptor("tinytop.disk.io.read_bytes_per_sec");
        let disk_io_write = descriptor("tinytop.disk.io.write_bytes_per_sec");
        let network_io_rx = descriptor("tinytop.network.io.rx_bytes_per_sec");
        let network_io_tx = descriptor("tinytop.network.io.tx_bytes_per_sec");
        Self {
            temperature: meter
                .f64_gauge("hw.temperature")
                .with_unit(descriptor("hw.temperature").unit)
                .build(),
            gpu_busy: meter
                .f64_gauge("hw.gpu.utilization")
                .with_unit(descriptor("hw.gpu.utilization").unit)
                .build(),
            gpu_ratio: meter
                .f64_gauge("hw.gpu.memory.utilization")
                .with_unit(descriptor("hw.gpu.memory.utilization").unit)
                .build(),
            gpu_bytes: meter
                .u64_gauge("hw.gpu.memory.usage")
                .with_unit(descriptor("hw.gpu.memory.usage").unit)
                .build(),
            cpu_utilization: meter
                .f64_gauge(cpu_utilization.name)
                .with_unit(cpu_utilization.unit)
                .build(),
            memory_utilization: meter
                .f64_gauge(memory_utilization.name)
                .with_unit(memory_utilization.unit)
                .build(),
            memory_usage: meter
                .u64_gauge(memory_usage.name)
                .with_unit(memory_usage.unit)
                .build(),
            memory_limit: meter
                .u64_gauge(memory_limit.name)
                .with_unit(memory_limit.unit)
                .build(),
            paging_utilization: meter
                .f64_gauge(paging_utilization.name)
                .with_unit(paging_utilization.unit)
                .build(),
            load_average_1m: meter
                .f64_gauge(load_average_1m.name)
                .with_unit(load_average_1m.unit)
                .build(),
            load_average_5m: meter
                .f64_gauge(load_average_5m.name)
                .with_unit(load_average_5m.unit)
                .build(),
            load_average_15m: meter
                .f64_gauge(load_average_15m.name)
                .with_unit(load_average_15m.unit)
                .build(),
            filesystem_utilization: meter
                .f64_gauge(filesystem_utilization.name)
                .with_unit(filesystem_utilization.unit)
                .build(),
            filesystem_usage: meter
                .u64_gauge(filesystem_usage.name)
                .with_unit(filesystem_usage.unit)
                .build(),
            load_percent: meter
                .f64_gauge(load_percent.name)
                .with_unit(load_percent.unit)
                .build(),
            pressure_some: meter
                .f64_gauge(pressure_some.name)
                .with_unit(pressure_some.unit)
                .build(),
            pressure_full: meter
                .f64_gauge(pressure_full.name)
                .with_unit(pressure_full.unit)
                .build(),
            disk_io_read_bytes_per_sec: meter
                .f64_gauge(disk_io_read.name)
                .with_unit(disk_io_read.unit)
                .build(),
            disk_io_write_bytes_per_sec: meter
                .f64_gauge(disk_io_write.name)
                .with_unit(disk_io_write.unit)
                .build(),
            network_io_rx_bytes_per_sec: meter
                .f64_gauge(network_io_rx.name)
                .with_unit(network_io_rx.unit)
                .build(),
            network_io_tx_bytes_per_sec: meter
                .f64_gauge(network_io_tx.name)
                .with_unit(network_io_tx.unit)
                .build(),
        }
    }
}

/// A caller-driven metrics pipeline. Collection and export happen only when
/// the daemon invokes [`Self::collect_and_export`].
#[derive(Debug)]
pub struct OtelPipeline {
    provider: SdkMeterProvider,
    reader: SharedManualReader,
    exporter: MetricExporter,
    instruments: Instruments,
}

pub fn build_pipeline(
    settings: &OtelSettings,
    headers: HashMap<String, String>,
    hostname: &str,
    timeout: Duration,
) -> Result<OtelPipeline, String> {
    preflight_process_header_env()?;
    let exporter = MetricExporter::builder()
        .with_http()
        .with_endpoint(settings.endpoint.clone())
        .with_protocol(Protocol::HttpBinary)
        .with_timeout(timeout)
        .with_headers(headers_for_otlp_builder(headers))
        .with_temporality(Temporality::Delta)
        .build()
        .map_err(|error| sanitize_error(&error))?;
    let reader = SharedManualReader::new(
        ManualReader::builder()
            .with_temporality(Temporality::Delta)
            .build(),
    );
    let resource = fixed_resource(settings, hostname);
    let provider = SdkMeterProvider::builder()
        .with_reader(reader.clone())
        .with_resource(resource)
        .build();
    let instruments = Instruments::new(&provider);

    Ok(OtelPipeline {
        provider,
        reader,
        exporter,
        instruments,
    })
}

fn fixed_resource(settings: &OtelSettings, hostname: &str) -> Resource {
    let mut attributes = settings
        .resource_attributes
        .iter()
        .filter(|(key, _)| !FIXED_RESOURCE_KEYS.contains(&key.as_str()))
        .map(|(key, value)| KeyValue::new(key.clone(), value.clone()))
        .collect::<Vec<_>>();
    attributes.extend([
        KeyValue::new("service.name", settings.service_name.clone()),
        KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
        KeyValue::new("host.name", hostname.to_string()),
    ]);
    Resource::builder_empty()
        .with_attributes(attributes)
        .build()
}

const MAX_SENSOR_POINTS: usize = 32;
const MAX_GPU_DEVICES: usize = 8;

fn hardware_sensor_id(key: &str) -> String {
    if key.starts_with("hwmon-") || key.starts_with("drive-") {
        format!("sensor:{key}")
    } else {
        // Platform IDs can be derived from a display label or device path.
        format!("sensor:{}", crate::exporter::sha256_hex(key.as_bytes()))
    }
}

fn sensor_key(sensor: &tinytop_store::SensorReading, all: bool) -> &str {
    let id = sensor.stable_id.as_str();
    if all {
        return id;
    }
    if id.starts_with("hwmon-") || id.starts_with("drive-") {
        return id.rsplit_once("-temp").map_or(id, |(chip, _)| chip);
    }
    &sensor.chip
}

impl OtelPipeline {
    fn record_hardware(
        &self,
        snapshot: &SystemSnapshot,
        disabled: &HashSet<&str>,
        all: bool,
        drives: &[tinytop_store::SensorReading],
    ) {
        use std::collections::BTreeMap;
        let emit_temp = !disabled.contains("hw.temperature");
        if emit_temp {
            let mut readings = BTreeMap::<&str, f64>::new();
            for sensor in snapshot
                .sensors
                .iter()
                .filter(|s| !s.stable_id.starts_with("drive-"))
                .chain(drives)
            {
                if sensor.kind != tinytop_store::SensorKind::Temp || !sensor.value.is_finite() {
                    continue;
                }
                let key = sensor_key(sensor, all);
                if key.is_empty() {
                    continue;
                }
                readings
                    .entry(key)
                    .and_modify(|v| *v = v.max(sensor.value))
                    .or_insert(sensor.value);
                if readings.len() > MAX_SENSOR_POINTS {
                    readings.pop_last();
                }
            }
            for (key, value) in readings {
                self.instruments
                    .temperature
                    .record(value, &[KeyValue::new("hw.id", hardware_sensor_id(key))]);
            }
        }
        let mut adapters = snapshot
            .gpus
            .iter()
            .filter(|gpu| !gpu.id.is_empty())
            .collect::<Vec<_>>();
        adapters.sort_by_key(|g| &g.id);
        adapters.dedup_by_key(|g| &g.id);
        for gpu in adapters.into_iter().take(MAX_GPU_DEVICES) {
            let attrs = [KeyValue::new("hw.id", format!("gpu:{}", gpu.id))];
            if emit_temp && let Some(temp) = gpu.temperature_c.filter(|v| v.is_finite()) {
                self.instruments.temperature.record(temp, &attrs);
            }
            if !disabled.contains("hw.gpu.utilization")
                && let Some(busy) = gpu.busy_percent.filter(|v| (0.0..=100.0).contains(v))
            {
                self.instruments.gpu_busy.record(busy / 100.0, &attrs);
            }
            if let Some(used) = gpu.memory_used_bytes {
                if !disabled.contains("hw.gpu.memory.usage") {
                    self.instruments.gpu_bytes.record(used, &attrs);
                }
                if !disabled.contains("hw.gpu.memory.utilization")
                    && let Some(total) = gpu
                        .memory_total_bytes
                        .filter(|&total| total > 0 && used <= total)
                {
                    self.instruments
                        .gpu_ratio
                        .record(used as f64 / total as f64, &attrs);
                }
            }
        }
    }

    fn record_snapshot(&self, snapshot: &SystemSnapshot, disabled: &HashSet<&str>) {
        if !disabled.contains(descriptor("system.cpu.utilization").name) {
            self.instruments
                .cpu_utilization
                .record(snapshot.cpu.usage_percent / 100.0, &[]);
        }
        if !disabled.contains(descriptor("system.memory.utilization").name) {
            self.instruments
                .memory_utilization
                .record(snapshot.memory.used_percent / 100.0, &[]);
        }
        if !disabled.contains(descriptor("system.memory.usage").name) {
            self.instruments.memory_usage.record(
                snapshot.memory.used_bytes,
                &[KeyValue::new("state", "used")],
            );
        }
        if !disabled.contains(descriptor("system.memory.limit").name) {
            self.instruments
                .memory_limit
                .record(snapshot.memory.total_bytes, &[]);
        }
        let paging_utilization = if snapshot.swap.total_bytes == 0 {
            0.0
        } else {
            snapshot.swap.used_percent / 100.0
        };
        if !disabled.contains(descriptor("system.paging.utilization").name) {
            self.instruments
                .paging_utilization
                .record(paging_utilization, &[KeyValue::new("state", "used")]);
        }
        if !disabled.contains(descriptor("system.cpu.load_average.1m").name) {
            self.instruments
                .load_average_1m
                .record(snapshot.load.one, &[]);
        }
        if !disabled.contains(descriptor("system.cpu.load_average.5m").name) {
            self.instruments
                .load_average_5m
                .record(snapshot.load.five, &[]);
        }
        if !disabled.contains(descriptor("system.cpu.load_average.15m").name) {
            self.instruments
                .load_average_15m
                .record(snapshot.load.fifteen, &[]);
        }

        for filesystem in &snapshot.filesystems {
            let dimensions = [
                KeyValue::new("mountpoint", filesystem.mount.clone()),
                KeyValue::new("type", filesystem.fs_type.clone()),
            ];
            if !disabled.contains(descriptor("system.filesystem.utilization").name) {
                self.instruments
                    .filesystem_utilization
                    .record(filesystem.used_percent / 100.0, &dimensions);
            }
            if !disabled.contains(descriptor("system.filesystem.usage").name) {
                let mut used_dimensions = dimensions.to_vec();
                used_dimensions.push(KeyValue::new("state", "used"));
                self.instruments
                    .filesystem_usage
                    .record(filesystem.used_bytes, &used_dimensions);
                let mut free_dimensions = dimensions.to_vec();
                free_dimensions.push(KeyValue::new("state", "free"));
                self.instruments
                    .filesystem_usage
                    .record(filesystem.available_bytes, &free_dimensions);
            }
        }

        if !disabled.contains(descriptor("tinytop.load.percent").name) {
            self.instruments
                .load_percent
                .record(tinytop_store::load_percent(snapshot), &[]);
        }
        if !disabled.contains(descriptor("tinytop.pressure.some").name) {
            record_pressure(
                &self.instruments.pressure_some,
                "cpu",
                snapshot.pressure.cpu.some.as_ref().map(|line| line.avg10),
            );
            record_pressure(
                &self.instruments.pressure_some,
                "memory",
                snapshot
                    .pressure
                    .memory
                    .some
                    .as_ref()
                    .map(|line| line.avg10),
            );
            record_pressure(
                &self.instruments.pressure_some,
                "io",
                snapshot.pressure.io.some.as_ref().map(|line| line.avg10),
            );
        }
        if !disabled.contains(descriptor("tinytop.pressure.full").name) {
            record_pressure(
                &self.instruments.pressure_full,
                "cpu",
                snapshot.pressure.cpu.full.as_ref().map(|line| line.avg10),
            );
            record_pressure(
                &self.instruments.pressure_full,
                "memory",
                snapshot
                    .pressure
                    .memory
                    .full
                    .as_ref()
                    .map(|line| line.avg10),
            );
            record_pressure(
                &self.instruments.pressure_full,
                "io",
                snapshot.pressure.io.full.as_ref().map(|line| line.avg10),
            );
        }
        if let Some(disk_io) = &snapshot.disk_io {
            if !disabled.contains(descriptor("tinytop.disk.io.read_bytes_per_sec").name) {
                self.instruments
                    .disk_io_read_bytes_per_sec
                    .record(disk_io.read_bytes_per_sec, &[]);
            }
            if !disabled.contains(descriptor("tinytop.disk.io.write_bytes_per_sec").name) {
                self.instruments
                    .disk_io_write_bytes_per_sec
                    .record(disk_io.write_bytes_per_sec, &[]);
            }
        }
        if let Some(network_io) = &snapshot.network_io {
            if !disabled.contains(descriptor("tinytop.network.io.rx_bytes_per_sec").name) {
                self.instruments
                    .network_io_rx_bytes_per_sec
                    .record(network_io.rx_bytes_per_sec, &[]);
            }
            if !disabled.contains(descriptor("tinytop.network.io.tx_bytes_per_sec").name) {
                self.instruments
                    .network_io_tx_bytes_per_sec
                    .record(network_io.tx_bytes_per_sec, &[]);
            }
        }
    }

    pub fn collect(&self) -> Result<ResourceMetrics, String> {
        let mut metrics = ResourceMetrics::default();
        self.reader
            .collect(&mut metrics)
            .map_err(|error| sanitize_error(&error))?;
        Ok(metrics)
    }

    pub async fn collect_and_export(
        &self,
        snapshot: &SystemSnapshot,
        settings: &OtelSettings,
        drives: &[tinytop_store::SensorReading],
    ) -> Result<(), String> {
        let disabled = settings
            .disabled_metrics
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        self.record_snapshot(snapshot, &disabled);
        self.record_hardware(snapshot, &disabled, settings.all_sensors, drives);
        let metrics = self.collect()?;
        self.exporter
            .export(&metrics)
            .await
            .map_err(|error| sanitize_error(&error))
    }

    /// Shut down both halves of the manually-driven pipeline without making
    /// daemon shutdown contingent on telemetry cleanup.
    pub fn shutdown_best_effort(&self, timeout: Duration) {
        let _ = self.provider.shutdown_with_timeout(timeout);
        let _ = self.exporter.shutdown_with_timeout(timeout);
    }
}

fn record_pressure(gauge: &Gauge<f64>, resource: &'static str, value: Option<f64>) {
    if let Some(value) = value {
        gauge.record(value, &[KeyValue::new("resource", resource)]);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, HashMap},
        time::{Duration, Instant},
    };

    use axum::{
        Router as AxumRouter,
        body::Bytes,
        extract::State as AxumState,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use opentelemetry_proto::tonic::collector::metrics::v1::ExportMetricsServiceRequest;
    use prost::Message as _;
    use serde_json::json;
    use tinytop_store::{SystemSnapshot, otel_settings::OtelSettings};

    use super::*;

    fn fixture_snapshot() -> SystemSnapshot {
        serde_json::from_value(json!({
            "timestamp": "2026-08-29T12:00:00Z",
            "identity": {
                "hostname": "fixture-host",
                "platform": "linux",
                "arch": "x86_64",
                "distro": "test",
                "kernel": "test",
                "runtime": { "kind": "Linux", "confidence": "high", "reason": "fixture" },
                "uptimeSeconds": 60
            },
            "cpu": {
                "usagePercent": 25.0,
                "cores": 4,
                "times": {
                    "user": 0, "nice": 0, "system": 0, "idle": 0, "iowait": 0,
                    "irq": 0, "softirq": 0, "steal": 0, "guest": 0, "guestNice": 0,
                    "total": 0, "idleTotal": 0
                }
            },
            "memory": {
                "totalBytes": 1_000, "availableBytes": 400, "usedBytes": 600,
                "usedPercent": 60.0
            },
            "swap": {
                "totalBytes": 0, "freeBytes": 0, "usedBytes": 0, "usedPercent": 99.0
            },
            "load": {
                "one": 2.0, "five": 1.5, "fifteen": 1.0, "runnable": 1,
                "totalThreads": 2, "lastPid": 3
            },
            "pressure": {
                "cpu": {
                    "some": { "avg10": 0.25, "avg60": 0.2, "avg300": 0.1, "total": 10 }
                },
                "memory": {
                    "full": { "avg10": 0.5, "avg60": 0.4, "avg300": 0.3, "total": 20 }
                },
                "io": {}
            },
            "filesystems": [{
                "filesystem": "/dev/root", "type": "ext4", "sizeBytes": 1_000,
                "usedBytes": 700, "availableBytes": 300, "usedPercent": 70.0,
                "mount": "/", "inodeUsedPercent": 10.0, "inodeUsed": 1,
                "inodeTotal": 10
            }],
            "processes": [],
            "diskIo": {
                "readBytesPerSec": 1024.0,
                "writeBytesPerSec": 512.0,
                "readIops": 10.0,
                "writeIops": 5.0
            },
            "networkIo": {
                "rxBytesPerSec": 2048.0,
                "txBytesPerSec": 768.0,
                "rxPacketsPerSec": 20.0,
                "txPacketsPerSec": 8.0
            }
        }))
        .expect("fixture should match SystemSnapshot")
    }

    fn metric<'a>(
        request: &'a ExportMetricsServiceRequest,
        name: &str,
    ) -> &'a opentelemetry_proto::tonic::metrics::v1::Metric {
        request.resource_metrics[0].scope_metrics[0]
            .metrics
            .iter()
            .find(|metric| metric.name == name)
            .unwrap_or_else(|| panic!("missing metric {name}"))
    }

    fn attribute_map(
        attributes: &[opentelemetry_proto::tonic::common::v1::KeyValue],
    ) -> BTreeMap<String, String> {
        attributes
            .iter()
            .map(|attribute| {
                let value = attribute
                    .value
                    .as_ref()
                    .and_then(|value| value.value.as_ref())
                    .and_then(|value| match value {
                        opentelemetry_proto::tonic::common::v1::any_value::Value::StringValue(
                            value,
                        ) => Some(value.clone()),
                        _ => None,
                    })
                    .expect("fixture attributes should be strings");
                (attribute.key.clone(), value)
            })
            .collect()
    }

    fn gauge_data_points(
        metric: &opentelemetry_proto::tonic::metrics::v1::Metric,
    ) -> &[opentelemetry_proto::tonic::metrics::v1::NumberDataPoint] {
        match metric.data.as_ref().expect("metric should carry data") {
            opentelemetry_proto::tonic::metrics::v1::metric::Data::Gauge(gauge) => {
                &gauge.data_points
            }
            other => panic!("expected gauge data, got {other:?}"),
        }
    }

    fn first_f64_value(request: &ExportMetricsServiceRequest, name: &str) -> f64 {
        let point = &gauge_data_points(metric(request, name))[0];
        match point
            .value
            .as_ref()
            .expect("data point should carry a value")
        {
            opentelemetry_proto::tonic::metrics::v1::number_data_point::Value::AsDouble(value) => {
                *value
            }
            other => panic!("expected an f64 gauge value, got {other:?}"),
        }
    }

    fn metric_attribute_maps(
        request: &ExportMetricsServiceRequest,
        name: &str,
    ) -> Vec<BTreeMap<String, String>> {
        let mut maps = gauge_data_points(metric(request, name))
            .iter()
            .map(|point| attribute_map(&point.attributes))
            .collect::<Vec<_>>();
        maps.sort();
        maps
    }

    type CaptureSender =
        Arc<tokio::sync::Mutex<Option<tokio::sync::oneshot::Sender<(HeaderMap, Bytes)>>>>;

    async fn capture(
        AxumState(sender): AxumState<CaptureSender>,
        headers: HeaderMap,
        body: Bytes,
    ) -> StatusCode {
        if let Some(sender) = sender.lock().await.take() {
            let _ = sender.send((headers, body));
        }
        StatusCode::OK
    }

    struct CapturedExport {
        headers: HeaderMap,
        body: Bytes,
        request: ExportMetricsServiceRequest,
    }

    async fn capture_export(
        settings: OtelSettings,
        headers: HashMap<String, String>,
    ) -> CapturedExport {
        capture_snapshot(settings, headers, fixture_snapshot()).await
    }

    async fn capture_snapshot(
        mut settings: OtelSettings,
        headers: HashMap<String, String>,
        snapshot: SystemSnapshot,
    ) -> CapturedExport {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("OTLP receiver tests require sandbox permission to bind loopback");
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        settings.enabled = true;
        settings.endpoint = format!("http://{address}/v1/metrics");
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let sender = Arc::new(tokio::sync::Mutex::new(Some(sender)));
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                AxumRouter::new()
                    .route("/v1/metrics", post(capture))
                    .with_state(sender),
            )
            .await
        });
        let pipeline = build_pipeline(&settings, headers, "fixture-host", Duration::from_secs(2))
            .expect("receiver pipeline should build");

        pipeline
            .collect_and_export(&snapshot, &settings, &[])
            .await
            .expect("loopback receiver should accept one export");
        let (headers, body) = receiver.await.expect("receiver should capture one request");
        server.abort();
        let request = ExportMetricsServiceRequest::decode(body.clone())
            .expect("request body should be OTLP protobuf");
        CapturedExport {
            headers,
            body,
            request,
        }
    }

    fn sorted_metric_names(request: &ExportMetricsServiceRequest) -> Vec<&str> {
        let mut names = request
            .resource_metrics
            .iter()
            .flat_map(|resource| &resource.scope_metrics)
            .flat_map(|scope| &scope.metrics)
            .map(|metric| metric.name.as_str())
            .collect::<Vec<_>>();
        names.sort_unstable();
        names
    }

    fn request_body_contains(body: &[u8], value: &str) -> bool {
        body.windows(value.len())
            .any(|window| window == value.as_bytes())
    }

    fn sample_temp(id: &str, value: f64) -> tinytop_store::SensorReading {
        tinytop_store::SensorReading {
            stable_id: id.into(),
            chip: "adapter".into(),
            label: "private-label".into(),
            kind: tinytop_store::SensorKind::Temp,
            value,
            max: None,
            crit: None,
        }
    }

    #[tokio::test]
    async fn platform_channel_labels_do_not_enter_hardware_attributes() {
        let mut sample = fixture_snapshot();
        sample.sensors = vec![sample_temp("windows_sensors:private_label", 46.0)];
        let out = capture_snapshot(
            OtelSettings {
                all_sensors: true,
                ..Default::default()
            },
            HashMap::new(),
            sample,
        )
        .await;
        assert_eq!(first_f64_value(&out.request, "hw.temperature"), 46.0);
        assert!(!request_body_contains(&out.body, "private_label"));
    }

    #[tokio::test]
    async fn hardware_hottest_per_device_uses_stable_identity_and_respects_disabled_metrics() {
        let mut s = fixture_snapshot();
        s.sensors = vec![
            sample_temp("hwmon-test-0-temp1", 40.0),
            sample_temp("hwmon-test-0-temp2", 54.0),
            tinytop_store::SensorReading {
                kind: tinytop_store::SensorKind::Fan,
                ..sample_temp("fan1", 1800.0)
            },
        ];
        s.gpus = vec![tinytop_types::GpuSnapshot {
            id: "pci-0".into(),
            vendor: "vendor".into(),
            name: "private-label".into(),
            driver: "driver".into(),
            busy_percent: Some(0.0),
            memory_used_bytes: Some(32),
            memory_total_bytes: Some(128),
            temperature_c: None,
        }];
        let out = capture_snapshot(OtelSettings::default(), HashMap::new(), s.clone()).await;
        assert_eq!(first_f64_value(&out.request, "hw.temperature"), 54.0);
        assert_eq!(
            metric_attribute_maps(&out.request, "hw.temperature"),
            vec![BTreeMap::from([(
                "hw.id".into(),
                "sensor:hwmon-test-0".into()
            )])]
        );
        assert_eq!(first_f64_value(&out.request, "hw.gpu.utilization"), 0.0);
        assert_eq!(
            first_f64_value(&out.request, "hw.gpu.memory.utilization"),
            0.25
        );
        assert_eq!(metric(&out.request, "hw.gpu.memory.usage").unit, "By");
        assert!(!request_body_contains(&out.body, "private-label"));
        s.gpus[0].memory_total_bytes = Some(0);
        s.gpus[0].busy_percent = None;
        let out = capture_snapshot(
            OtelSettings {
                disabled_metrics: vec!["hw.temperature".into(), "hw.gpu.memory.usage".into()],
                ..Default::default()
            },
            HashMap::new(),
            s,
        )
        .await;
        assert!(
            !sorted_metric_names(&out.request)
                .iter()
                .any(|n| n.starts_with("hw."))
        );
    }

    #[tokio::test]
    async fn hardware_limits_survive_reordering_and_individual_channel_selection() {
        let mut s = fixture_snapshot();
        s.sensors = (0..60)
            .map(|i| sample_temp(&format!("hwmon-test-0-temp{i:02}"), 60.0))
            .collect();
        s.gpus = (0..12)
            .map(|i| tinytop_types::GpuSnapshot {
                id: format!("pci-{i:02}"),
                vendor: "vendor".into(),
                name: "GPU".into(),
                driver: "driver".into(),
                busy_percent: Some(50.0),
                memory_used_bytes: Some(0),
                memory_total_bytes: Some(16),
                temperature_c: Some(43.0),
            })
            .collect();
        let settings = OtelSettings {
            all_sensors: true,
            ..Default::default()
        };
        let out = capture_snapshot(settings.clone(), HashMap::new(), s.clone()).await;
        s.gpus.reverse();
        s.sensors.reverse();
        let reversed = capture_snapshot(settings, HashMap::new(), s).await;
        for (name, count) in [
            ("hw.temperature", 40),
            ("hw.gpu.memory.utilization", 8),
            ("hw.gpu.utilization", 8),
            ("hw.gpu.memory.usage", 8),
        ] {
            let ids = metric_attribute_maps(&out.request, name);
            assert_eq!(ids.len(), count);
            assert_eq!(ids, metric_attribute_maps(&reversed.request, name));
        }
    }

    #[test]
    fn metric_registry_is_complete_unique_and_well_formed() {
        // Keep this count beside the complete field list so adding or removing an
        // instrument cannot leave the registry and Instruments out of sync:
        // cpu_utilization, memory_utilization, memory_usage, memory_limit,
        // paging_utilization, load_average_1m, load_average_5m, load_average_15m,
        // filesystem_utilization, filesystem_usage, load_percent, pressure_some,
        // pressure_full.
        assert_eq!(METRIC_REGISTRY.len(), 21);

        let names = METRIC_REGISTRY
            .iter()
            .map(|metric| metric.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names.len(),
            METRIC_REGISTRY.len(),
            "metric names must be unique"
        );

        for metric in METRIC_REGISTRY {
            let mut characters = metric.name.chars();
            assert!(
                characters
                    .next()
                    .is_some_and(|first| first.is_ascii_lowercase())
                    && characters.all(|character| {
                        character.is_ascii_lowercase()
                            || character.is_ascii_digit()
                            || matches!(character, '.' | '_')
                    }),
                "metric name {} must match ^[a-z][a-z0-9._]*$",
                metric.name
            );
            assert!(
                matches!(
                    metric.family,
                    "cpu"
                        | "memory"
                        | "swap"
                        | "filesystem"
                        | "pressure"
                        | "load"
                        | "disk_io"
                        | "network_io"
                        | "hardware"
                ),
                "metric {} has an unsupported family {}",
                metric.name,
                metric.family
            );
            assert!(
                !metric.description.is_empty(),
                "metric {} must have a description",
                metric.name
            );
        }
    }

    #[test]
    fn metric_registry_preserves_units_and_semantic_convention_split() {
        let units = METRIC_REGISTRY
            .iter()
            .map(|metric| (metric.name, metric.unit))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            units,
            BTreeMap::from([
                ("hw.temperature", "Cel"),
                ("hw.gpu.utilization", "1"),
                ("hw.gpu.memory.utilization", "1"),
                ("hw.gpu.memory.usage", "By"),
                ("system.cpu.load_average.15m", "{thread}"),
                ("system.cpu.load_average.1m", "{thread}"),
                ("system.cpu.load_average.5m", "{thread}"),
                ("system.cpu.utilization", "1"),
                ("system.filesystem.usage", "By"),
                ("system.filesystem.utilization", "1"),
                ("system.memory.limit", "By"),
                ("system.memory.usage", "By"),
                ("system.memory.utilization", "1"),
                ("system.paging.utilization", "1"),
                ("tinytop.disk.io.read_bytes_per_sec", "By/s"),
                ("tinytop.disk.io.write_bytes_per_sec", "By/s"),
                ("tinytop.load.percent", "%"),
                ("tinytop.network.io.rx_bytes_per_sec", "By/s"),
                ("tinytop.network.io.tx_bytes_per_sec", "By/s"),
                ("tinytop.pressure.full", "%"),
                ("tinytop.pressure.some", "%"),
            ])
        );

        let semantic_names = METRIC_REGISTRY
            .iter()
            .filter(|metric| metric.semantic_convention)
            .map(|metric| metric.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            semantic_names,
            std::collections::BTreeSet::from([
                "hw.gpu.utilization",
                "hw.gpu.memory.utilization",
                "hw.gpu.memory.usage",
                "hw.temperature",
                "system.cpu.load_average.15m",
                "system.cpu.load_average.1m",
                "system.cpu.load_average.5m",
                "system.cpu.utilization",
                "system.filesystem.usage",
                "system.filesystem.utilization",
                "system.memory.limit",
                "system.memory.usage",
                "system.memory.utilization",
                "system.paging.utilization",
            ])
        );

        let product_names = METRIC_REGISTRY
            .iter()
            .filter(|metric| !metric.semantic_convention)
            .map(|metric| metric.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            product_names,
            std::collections::BTreeSet::from([
                "tinytop.disk.io.read_bytes_per_sec",
                "tinytop.disk.io.write_bytes_per_sec",
                "tinytop.load.percent",
                "tinytop.network.io.rx_bytes_per_sec",
                "tinytop.network.io.tx_bytes_per_sec",
                "tinytop.pressure.full",
                "tinytop.pressure.some",
            ])
        );
    }

    #[tokio::test]
    async fn empty_disabled_set_exports_all_thirteen_metric_names() {
        // Break caught: the default disabled set suppresses a registered metric.
        let captured = capture_export(OtelSettings::default(), HashMap::new()).await;
        assert_eq!(
            sorted_metric_names(&captured.request),
            [
                "system.cpu.load_average.15m",
                "system.cpu.load_average.1m",
                "system.cpu.load_average.5m",
                "system.cpu.utilization",
                "system.filesystem.usage",
                "system.filesystem.utilization",
                "system.memory.limit",
                "system.memory.usage",
                "system.memory.utilization",
                "system.paging.utilization",
                "tinytop.disk.io.read_bytes_per_sec",
                "tinytop.disk.io.write_bytes_per_sec",
                "tinytop.load.percent",
                "tinytop.network.io.rx_bytes_per_sec",
                "tinytop.network.io.tx_bytes_per_sec",
                "tinytop.pressure.full",
                "tinytop.pressure.some",
            ]
        );
    }

    #[tokio::test]
    async fn disabled_filesystem_metrics_are_absent_from_the_entire_request() {
        // Break caught: disabled metrics are recorded as empty or zero-valued entries.
        let disabled = ["system.filesystem.utilization", "system.filesystem.usage"];
        let settings = OtelSettings {
            disabled_metrics: disabled.iter().map(|name| (*name).to_string()).collect(),
            ..OtelSettings::default()
        };
        let captured = capture_export(settings, HashMap::new()).await;

        assert_eq!(sorted_metric_names(&captured.request).len(), 15);
        for name in disabled {
            assert!(
                !request_body_contains(&captured.body, name),
                "disabled metric {name} remained in the OTLP request"
            );
        }
    }

    #[tokio::test]
    async fn unknown_disabled_metric_is_inert_during_export() {
        // Break caught: a future metric name suppresses an unrelated current metric.
        let settings = OtelSettings {
            disabled_metrics: vec!["system.future.metric".to_string()],
            ..OtelSettings::default()
        };
        let captured = capture_export(settings, HashMap::new()).await;
        assert_eq!(sorted_metric_names(&captured.request).len(), 17);
    }

    #[tokio::test]
    async fn disabling_all_metrics_exports_empty_without_a_failure() {
        // Break caught: a deliberately empty export is treated as an exporter error.
        let settings = OtelSettings {
            disabled_metrics: METRIC_REGISTRY
                .iter()
                .map(|metric| metric.name.to_string())
                .collect(),
            ..OtelSettings::default()
        };
        let mut status = OtelStatus::from_settings(&settings);
        let captured = capture_export(settings, HashMap::new()).await;
        record_success(&mut status, 1_000);

        assert!(sorted_metric_names(&captured.request).is_empty());
        assert_eq!(status.failures, 0);
    }

    #[test]
    fn parse_otlp_headers_matches_the_environment_contract() {
        assert!(parse_otlp_headers(None).unwrap().is_empty());
        assert!(parse_otlp_headers(Some("")).unwrap().is_empty());
        assert!(parse_otlp_headers(Some("   ")).unwrap().is_empty());

        assert_eq!(
            parse_otlp_headers(Some("authorization=Bearer%20abc, x-tenant = team-a")).unwrap(),
            HashMap::from([
                ("authorization".to_string(), "Bearer abc".to_string()),
                ("x-tenant".to_string(), "team-a".to_string()),
            ])
        );
        assert_eq!(
            parse_otlp_headers(Some("trace=a=b=c")).unwrap()["trace"],
            "a=b=c"
        );

        let refusal = parse_otlp_headers(Some("authorization=sekrit-value,not-a-pair"))
            .expect_err("entry without equals should be refused");
        assert_eq!(refusal, "header entry 2 is not key=value");
        assert!(!refusal.contains("sekrit-value"));
    }

    #[test]
    fn malformed_percent_encoding_is_refused_without_echoing_the_value() {
        let refusal = parse_otlp_headers(Some("authorization=sekrit%QZ"))
            .expect_err("malformed percent encoding should be refused");

        assert_eq!(refusal, "header entry 1 has invalid percent encoding");
        assert!(!refusal.contains("sekrit"));
    }

    #[test]
    fn decoded_percent_is_preserved_through_the_otlp_builder() {
        let parsed = parse_otlp_headers(Some("x-value=%2520")).unwrap();
        assert_eq!(parsed["x-value"], "%20");

        let prepared = headers_for_otlp_builder(parsed);
        assert_eq!(prepared["x-value"], "%2520");
    }

    #[test]
    fn standard_header_environment_is_fail_closed() {
        assert!(preflight_standard_header_env(false, false).is_ok());

        let refusal = preflight_standard_header_env(true, false)
            .expect_err("the metrics standard variable must always be refused");
        assert_eq!(
            refusal,
            "OTEL_EXPORTER_OTLP_METRICS_HEADERS is present; tinytop reads OTLP headers only from otel.headersEnvVar"
        );

        let refusal = preflight_standard_header_env(false, true)
            .expect_err("the general standard variable must always be refused");
        assert_eq!(
            refusal,
            "OTEL_EXPORTER_OTLP_HEADERS is present; tinytop reads OTLP headers only from otel.headersEnvVar"
        );

        let refusal = preflight_standard_header_env(true, true)
            .expect_err("the metrics variable must be reported first when both are present");
        assert_eq!(
            refusal,
            "OTEL_EXPORTER_OTLP_METRICS_HEADERS is present; tinytop reads OTLP headers only from otel.headersEnvVar"
        );
        assert!(!refusal.contains('=') && !refusal.contains("value"));
    }

    #[test]
    fn metric_request_carries_the_spec_names_units_and_resource() {
        let settings = OtelSettings {
            endpoint: "http://127.0.0.1:1/v1/metrics".to_string(),
            service_name: "fixture-service".to_string(),
            resource_attributes: BTreeMap::from([
                ("deployment.environment".to_string(), "test".to_string()),
                ("service.name".to_string(), "must-not-win".to_string()),
            ]),
            ..OtelSettings::default()
        };
        let pipeline = build_pipeline(
            &settings,
            HashMap::new(),
            "fixture-host",
            Duration::from_secs(2),
        )
        .expect("pipeline should build without contacting the endpoint");

        pipeline.record_snapshot(&fixture_snapshot(), &HashSet::new());
        let resource_metrics = pipeline
            .collect()
            .expect("manual collection should succeed");
        let request = ExportMetricsServiceRequest::from(&resource_metrics);

        let mut names = request.resource_metrics[0].scope_metrics[0]
            .metrics
            .iter()
            .map(|metric| metric.name.as_str())
            .collect::<Vec<_>>();
        names.sort_unstable();
        eprintln!("sorted OTLP metric names: {names:?}");
        assert_eq!(
            names,
            [
                "system.cpu.load_average.15m",
                "system.cpu.load_average.1m",
                "system.cpu.load_average.5m",
                "system.cpu.utilization",
                "system.filesystem.usage",
                "system.filesystem.utilization",
                "system.memory.limit",
                "system.memory.usage",
                "system.memory.utilization",
                "system.paging.utilization",
                "tinytop.disk.io.read_bytes_per_sec",
                "tinytop.disk.io.write_bytes_per_sec",
                "tinytop.load.percent",
                "tinytop.network.io.rx_bytes_per_sec",
                "tinytop.network.io.tx_bytes_per_sec",
                "tinytop.pressure.full",
                "tinytop.pressure.some",
            ]
        );

        let units = request.resource_metrics[0].scope_metrics[0]
            .metrics
            .iter()
            .map(|metric| (metric.name.as_str(), metric.unit.as_str()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            units,
            BTreeMap::from([
                ("system.cpu.load_average.15m", "{thread}"),
                ("system.cpu.load_average.1m", "{thread}"),
                ("system.cpu.load_average.5m", "{thread}"),
                ("system.cpu.utilization", "1"),
                ("system.filesystem.usage", "By"),
                ("system.filesystem.utilization", "1"),
                ("system.memory.limit", "By"),
                ("system.memory.usage", "By"),
                ("system.memory.utilization", "1"),
                ("system.paging.utilization", "1"),
                ("tinytop.disk.io.read_bytes_per_sec", "By/s"),
                ("tinytop.disk.io.write_bytes_per_sec", "By/s"),
                ("tinytop.load.percent", "%"),
                ("tinytop.network.io.rx_bytes_per_sec", "By/s"),
                ("tinytop.network.io.tx_bytes_per_sec", "By/s"),
                ("tinytop.pressure.full", "%"),
                ("tinytop.pressure.some", "%"),
            ])
        );
        assert_eq!(first_f64_value(&request, "system.cpu.utilization"), 0.25);
        assert_eq!(first_f64_value(&request, "system.paging.utilization"), 0.0);
        assert_eq!(first_f64_value(&request, "tinytop.load.percent"), 50.0);

        let filesystem_points = gauge_data_points(metric(&request, "system.filesystem.usage"));
        let filesystem_attributes = filesystem_points
            .iter()
            .map(|point| attribute_map(&point.attributes))
            .collect::<Vec<_>>();
        assert_eq!(filesystem_attributes.len(), 2);
        assert!(filesystem_attributes.contains(&BTreeMap::from([
            ("mountpoint".to_string(), "/".to_string()),
            ("state".to_string(), "used".to_string()),
            ("type".to_string(), "ext4".to_string()),
        ])));
        assert!(filesystem_attributes.contains(&BTreeMap::from([
            ("mountpoint".to_string(), "/".to_string()),
            ("state".to_string(), "free".to_string()),
            ("type".to_string(), "ext4".to_string()),
        ])));

        let some_resources = gauge_data_points(metric(&request, "tinytop.pressure.some"))
            .iter()
            .map(|point| attribute_map(&point.attributes)["resource"].clone())
            .collect::<Vec<_>>();
        let full_resources = gauge_data_points(metric(&request, "tinytop.pressure.full"))
            .iter()
            .map(|point| attribute_map(&point.attributes)["resource"].clone())
            .collect::<Vec<_>>();
        assert_eq!(some_resources, ["cpu"]);
        assert_eq!(full_resources, ["memory"]);

        for name in [
            "system.cpu.utilization",
            "system.memory.utilization",
            "system.memory.limit",
            "system.cpu.load_average.1m",
            "system.cpu.load_average.5m",
            "system.cpu.load_average.15m",
            "tinytop.load.percent",
        ] {
            assert_eq!(metric_attribute_maps(&request, name), [BTreeMap::new()]);
        }
        assert_eq!(
            metric_attribute_maps(&request, "system.memory.usage"),
            [BTreeMap::from([("state".to_string(), "used".to_string())])]
        );
        assert_eq!(
            metric_attribute_maps(&request, "system.paging.utilization"),
            [BTreeMap::from([("state".to_string(), "used".to_string())])]
        );
        assert_eq!(
            metric_attribute_maps(&request, "system.filesystem.utilization"),
            [BTreeMap::from([
                ("mountpoint".to_string(), "/".to_string()),
                ("type".to_string(), "ext4".to_string()),
            ])]
        );

        let resource = request.resource_metrics[0]
            .resource
            .as_ref()
            .expect("request should carry a resource");
        let resource_attributes = attribute_map(&resource.attributes);
        assert_eq!(resource_attributes["service.name"], "fixture-service");
        assert_eq!(
            resource_attributes["service.version"],
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(resource_attributes["host.name"], "fixture-host");
        assert_eq!(resource_attributes["deployment.environment"], "test");
        assert_eq!(resource_attributes.len(), 4);
    }

    #[test]
    fn successive_snapshots_export_only_the_latest_attribute_series() {
        let settings = OtelSettings::default();
        let pipeline = build_pipeline(
            &settings,
            HashMap::new(),
            "fixture-host",
            Duration::from_secs(2),
        )
        .expect("pipeline should build");
        let first = fixture_snapshot();
        pipeline.record_snapshot(&first, &HashSet::new());
        pipeline.collect().expect("first collection should succeed");

        let mut second = first;
        second.cpu.usage_percent = 80.0;
        second.filesystems.clear();
        second.pressure.cpu.some = None;
        second.pressure.memory.full = None;
        pipeline.record_snapshot(&second, &HashSet::new());
        let second_metrics = pipeline
            .collect()
            .expect("second collection should succeed");
        let request = ExportMetricsServiceRequest::from(&second_metrics);

        assert_eq!(first_f64_value(&request, "system.cpu.utilization"), 0.8);
        for stale_name in [
            "system.filesystem.utilization",
            "system.filesystem.usage",
            "tinytop.pressure.some",
            "tinytop.pressure.full",
        ] {
            let stale_points = request.resource_metrics[0].scope_metrics[0]
                .metrics
                .iter()
                .find(|metric| metric.name == stale_name)
                .map(gauge_data_points)
                .unwrap_or_default();
            assert!(
                stale_points.is_empty(),
                "stale series remained for {stale_name}"
            );
        }
    }

    #[test]
    fn success_recovery_uses_timestamps_and_preserves_last_error() {
        let mut status = OtelStatus::new(true, "endpoint", 60);
        status.last_failure_ms = Some(10);
        status.last_error = Some("preserved diagnostic".to_string());

        assert!(record_success(&mut status, 20));
        assert_eq!(status.last_success_ms, Some(20));
        assert_eq!(status.last_error.as_deref(), Some("preserved diagnostic"));
        assert!(!record_success(&mut status, 30));

        status.last_failure_ms = Some(40);
        assert!(record_success(&mut status, 50));
        assert_eq!(status.last_error.as_deref(), Some("preserved diagnostic"));
        status.last_failure_ms = Some(50);
        assert!(!record_success(&mut status, 60));
    }

    #[test]
    fn warn_is_rate_limited() {
        let mut status = OtelStatus::new(true, "https://collector.example/v1/metrics", 60);
        let mut last_warn_ms = None;

        assert!(record_failure(
            &mut status,
            &mut last_warn_ms,
            1_000,
            "first failure",
        ));
        assert!(!record_failure(
            &mut status,
            &mut last_warn_ms,
            30_000,
            "second failure",
        ));
        assert!(record_failure(
            &mut status,
            &mut last_warn_ms,
            61_000,
            "third failure",
        ));

        assert_eq!(status.failures, 3);
        assert_eq!(status.last_failure_ms, Some(61_000));
        assert_eq!(status.last_error.as_deref(), Some("third failure"));
    }

    #[test]
    fn status_failure_is_sanitized_and_truncated() {
        let unsafe_error = format!("line one\n{}", "é".repeat(250));
        let mut long_status = OtelStatus::new(true, "endpoint", 60);
        let mut separate_warn = None;
        record_failure(&mut long_status, &mut separate_warn, 1_000, &unsafe_error);
        let sanitized = long_status.last_error.expect("failure should be stored");
        assert_eq!(sanitized.chars().count(), 200);
        assert!(!sanitized.contains('\n'));
        assert!(sanitized.is_char_boundary(sanitized.len()));
    }

    #[tokio::test]
    async fn export_failure_increments_the_counter_and_sanitizes_the_error() {
        // Break caught: an immediate connection refusal is not counted or leaks a header value.
        let settings = OtelSettings {
            enabled: true,
            endpoint: "http://127.0.0.1:1/v1/metrics".to_string(),
            ..OtelSettings::default()
        };
        let headers = parse_otlp_headers(Some("authorization=sekrit-value"))
            .expect("fixture header should parse");
        let pipeline = build_pipeline(&settings, headers, "fixture-host", Duration::from_secs(2))
            .expect("pipeline should build without connecting");
        let (_fixture, state) = crate::writer::tests::test_state("otel-failure-collection").await;
        let snapshot = fixture_snapshot();

        let (failure, collections) = tokio::join!(
            pipeline.collect_and_export(&snapshot, &settings, &[]),
            async {
                crate::writer::collect_and_store(&state)
                    .await
                    .expect("first collection should complete");
                crate::writer::collect_and_store(&state)
                    .await
                    .expect("second collection should complete");
                crate::writer::tests::test_store(&state)
                    .stats()
                    .await
                    .expect("store stats should read")
            }
        );

        let failure = failure.expect_err("port 1 should refuse the export");
        let mut status = OtelStatus::from_settings(&settings);
        let mut last_warn_ms = None;
        assert!(record_failure(
            &mut status,
            &mut last_warn_ms,
            1_000,
            &failure,
        ));
        assert_eq!(status.failures, 1);
        assert!(status.last_error.is_some());
        assert!(
            !status
                .last_error
                .as_deref()
                .unwrap()
                .contains("sekrit-value")
        );
        assert_eq!(collections.sample_count, 2);
    }

    #[tokio::test]
    async fn serve_otel_hung_receiver_never_stalls_collection() {
        // Break caught: an export awaiting a hung receiver stalls the independent
        // collector/store path or preserves request-header data in status.
        let listener = Arc::new(
            tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("serve_ tests require sandbox permission to bind loopback"),
        );
        let address = listener
            .local_addr()
            .expect("listener should have an address");
        let held_sockets = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let acceptor_listener = Arc::clone(&listener);
        let acceptor_sockets = Arc::clone(&held_sockets);
        let acceptor = tokio::spawn(async move {
            loop {
                let (socket, _) = acceptor_listener
                    .accept()
                    .await
                    .expect("hung receiver should accept connections");
                acceptor_sockets.lock().await.push(socket);
            }
        });

        let settings = OtelSettings {
            enabled: true,
            endpoint: format!("http://{address}/v1/metrics"),
            ..OtelSettings::default()
        };
        let header_name = "x-tinytop-test-header";
        let headers = parse_otlp_headers(Some(&format!("{header_name}=sekrit-value")))
            .expect("fixture header should parse");
        let pipeline = build_pipeline(&settings, headers, "fixture-host", Duration::from_secs(5))
            .expect("pipeline should build without exporting");
        let (_fixture, state) = crate::writer::tests::test_state("otel-hung-collection").await;
        let export_started = Instant::now();

        let ((failure, export_resolved), (second_collection_completed, stats)) = tokio::join!(
            async {
                let failure = pipeline
                    .collect_and_export(&fixture_snapshot(), &settings, &[])
                    .await;
                (failure, Instant::now())
            },
            async {
                crate::writer::collect_and_store(&state)
                    .await
                    .expect("first collection should complete");
                crate::writer::collect_and_store(&state)
                    .await
                    .expect("second collection should complete");
                let completed = Instant::now();
                let stats = crate::writer::tests::test_store(&state)
                    .stats()
                    .await
                    .expect("store stats should read");
                (completed, stats)
            }
        );

        acceptor.abort();
        let _ = acceptor.await;
        drop(listener);
        drop(held_sockets);

        let failure = failure.expect_err("the hung receiver must time out the export");
        assert!(second_collection_completed < export_resolved);
        assert!(export_resolved.duration_since(export_started) >= Duration::from_secs(5));
        assert_eq!(stats.sample_count, 2);
        let mut status = OtelStatus::from_settings(&settings);
        let mut last_warn_ms = None;
        record_failure(&mut status, &mut last_warn_ms, 1_000, &failure);
        let last_error = status.last_error.expect("failure should be recorded");
        assert!(!last_error.contains("sekrit-value"));
        assert!(!last_error.contains(header_name));
    }

    #[test]
    fn disabled_block_tears_the_pipeline_down() {
        // Break caught: disabling a configured exporter leaves a live pipeline or enabled status.
        let enabled = OtelSettings {
            enabled: true,
            endpoint: "http://127.0.0.1:1/v1/metrics".to_string(),
            ..OtelSettings::default()
        };
        let mut pipeline = Some(
            build_pipeline(
                &enabled,
                HashMap::new(),
                "fixture-host",
                Duration::from_millis(10),
            )
            .expect("pipeline should build"),
        );
        let disabled = OtelSettings {
            enabled: false,
            ..enabled.clone()
        };
        let mut status = OtelStatus::from_settings(&enabled);

        if let Some(existing) = pipeline.take() {
            existing.shutdown_best_effort(Duration::from_millis(10));
        }
        disable_pipeline(&mut status, &disabled);

        assert!(pipeline.is_none());
        assert!(!status.enabled);
        assert_eq!(status.failures, 0, "disable must not attempt an export");
    }

    #[tokio::test]
    async fn serve_otel_receiver_decodes_one_request() {
        // Break caught: real OTLP/HTTP output is not protobuf or changes decoded headers/metrics.
        let headers = parse_otlp_headers(Some("authorization=Bearer%20fixture%2525"))
            .expect("encoded fixture header should parse once");
        let captured = capture_export(OtelSettings::default(), headers).await;

        assert_eq!(
            captured
                .headers
                .get("authorization")
                .expect("authorization header should be present"),
            "Bearer fixture%25"
        );
        assert_eq!(
            sorted_metric_names(&captured.request),
            [
                "system.cpu.load_average.15m",
                "system.cpu.load_average.1m",
                "system.cpu.load_average.5m",
                "system.cpu.utilization",
                "system.filesystem.usage",
                "system.filesystem.utilization",
                "system.memory.limit",
                "system.memory.usage",
                "system.memory.utilization",
                "system.paging.utilization",
                "tinytop.disk.io.read_bytes_per_sec",
                "tinytop.disk.io.write_bytes_per_sec",
                "tinytop.load.percent",
                "tinytop.network.io.rx_bytes_per_sec",
                "tinytop.network.io.tx_bytes_per_sec",
                "tinytop.pressure.full",
                "tinytop.pressure.some",
            ]
        );
    }
}
