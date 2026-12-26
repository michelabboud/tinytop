use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeKind {
    #[serde(rename = "WSL")]
    Wsl,
    Linux,
    Windows,
    #[serde(rename = "macOS")]
    MacOs,
    Unknown,
}

impl RuntimeKind {
    /// Canonical string form of the runtime kind.
    ///
    /// This is the single source of truth shared with anything that persists or
    /// compares runtime kinds as text (e.g. the SQLite store's `runtime_kind`
    /// column). It intentionally mirrors the serde `rename` values above — not
    /// the `Debug` variant names — so a stored value always matches the JSON
    /// contract (`"WSL"`, not `"Wsl"`). The `runtime_kind_as_str_matches_serde`
    /// test in this crate asserts that parity for every variant.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Wsl => "WSL",
            Self::Linux => "Linux",
            Self::Windows => "Windows",
            Self::MacOs => "macOS",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuntimeConfidence {
    High,
    Medium,
    Low,
}

impl RuntimeConfidence {
    /// Canonical string form matching this type's serde representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDetection {
    pub kind: RuntimeKind,
    pub confidence: RuntimeConfidence,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentitySnapshot {
    pub hostname: String,
    pub platform: String,
    pub arch: String,
    pub distro: String,
    pub kernel: String,
    pub runtime: RuntimeDetection,
    pub uptime_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CpuTimes {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
    pub guest: u64,
    pub guest_nice: u64,
    pub total: u64,
    pub idle_total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CpuSnapshot {
    pub usage_percent: f64,
    pub cores: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub times: Option<CpuTimes>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemorySnapshot {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwapSnapshot {
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
    pub used_percent: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadSnapshot {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runnable: Option<u64>,
    /// Kernel task total from Linux `/proc/loadavg`, when that source exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_threads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_pid: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PressureLine {
    pub avg10: f64,
    pub avg60: f64,
    pub avg300: f64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PressureSnapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub some: Option<PressureLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full: Option<PressureLine>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PressureGroup {
    pub cpu: PressureSnapshot,
    pub memory: PressureSnapshot,
    pub io: PressureSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesystemSnapshot {
    pub filesystem: String,
    #[serde(rename = "type")]
    pub fs_type: String,
    pub size_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub used_percent: f64,
    pub mount: String,
    /// True when the operating system reports this mount as read-only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    pub inode_used_percent: Option<f64>,
    pub inode_used: Option<u64>,
    pub inode_total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuSnapshot {
    pub id: String,
    pub vendor: String,
    pub name: String,
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_c: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SensorKind {
    Temp,
    Fan,
    Pwm,
    Power,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReading {
    pub stable_id: String,
    pub chip: String,
    pub kind: SensorKind,
    pub label: String,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crit: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessSnapshot {
    pub pid: u32,
    /// The executable's file name, for example `python3` or `Code.exe`, from the
    /// operating system. Never worked out from `command`, whose parts can't be
    /// told apart when a path holds a space. `None` when it is unknown, and in
    /// stored history, which does not keep it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub command: String,
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub rss_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_percent: Option<f64>,
    /// Bytes of this process held in swap. `None` means unknown (a platform
    /// that does not expose it, a kernel thread, or a process that could not
    /// be read this tick), never zero.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swap_bytes: Option<u64>,
    /// Zero-based position in the sample's top-by-CPU list; `None` when the
    /// process is in the sample only because of its memory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_rank: Option<u32>,
    /// Zero-based position in the sample's top-by-memory list, where memory is
    /// `rss_bytes` plus `swap_bytes` (unknown swap counts as zero); `None`
    /// when the process is in the sample only because of its CPU.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_rank: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiskIoSnapshot {
    pub read_bytes_per_sec: f64,
    pub write_bytes_per_sec: f64,
    pub read_iops: f64,
    pub write_iops: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkIoSnapshot {
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub rx_packets_per_sec: f64,
    pub tx_packets_per_sec: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemSnapshot {
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystems_captured_at_ms: Option<i64>,
    pub identity: IdentitySnapshot,
    pub cpu: CpuSnapshot,
    pub memory: MemorySnapshot,
    pub swap: SwapSnapshot,
    pub load: LoadSnapshot,
    pub pressure: PressureGroup,
    pub filesystems: Vec<FilesystemSnapshot>,
    pub processes: Vec<ProcessSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpus: Vec<GpuSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sensors: Vec<SensorReading>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_io: Option<DiskIoSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_io: Option<NetworkIoSnapshot>,
}

#[cfg(test)]
mod tests {
    use super::{
        FilesystemSnapshot, LoadSnapshot, ProcessSnapshot, RuntimeKind, SensorKind, SensorReading,
        SystemSnapshot,
    };
    use serde_json::json;

    /// Every `RuntimeKind` variant's canonical `as_str()` must equal its serde
    /// JSON serialization, so persisted text and the JSON contract never diverge
    /// (the M4 bug: `format!("{:?}", ..)` stored `"Wsl"` where JSON says `"WSL"`).
    #[test]
    fn runtime_kind_as_str_matches_serde() {
        for kind in [
            RuntimeKind::Wsl,
            RuntimeKind::Linux,
            RuntimeKind::Windows,
            RuntimeKind::MacOs,
            RuntimeKind::Unknown,
        ] {
            let serialized = serde_json::to_string(&kind).expect("serialize runtime kind");
            let expected = format!("\"{}\"", kind.as_str());
            assert_eq!(
                serialized, expected,
                "as_str() must match serde serialization for {kind:?}"
            );
        }
    }

    #[test]
    fn sensor_kinds_round_trip_to_lowercase_strings() {
        for (kind, expected) in [
            (SensorKind::Temp, "temp"),
            (SensorKind::Fan, "fan"),
            (SensorKind::Pwm, "pwm"),
            (SensorKind::Power, "power"),
        ] {
            let serialized = serde_json::to_string(&kind).expect("serialize sensor kind");
            assert_eq!(serialized, format!("\"{expected}\""));
            assert_eq!(
                serde_json::from_str::<SensorKind>(&serialized).expect("deserialize sensor kind"),
                kind
            );
        }
    }

    #[test]
    fn sensor_reading_round_trips_non_empty_stable_id() {
        let expected = json!({
            "stableId": "hwmon-coretemp-0-temp1",
            "chip": "coretemp",
            "kind": "temp",
            "label": "Package id 0",
            "value": 54.0
        });

        let reading: SensorReading =
            serde_json::from_value(expected.clone()).expect("deserialize sensor reading");
        let serialized = serde_json::to_value(reading).expect("serialize sensor reading");

        assert_eq!(serialized, expected);
        assert_eq!(serialized["stableId"], "hwmon-coretemp-0-temp1");
        assert_ne!(serialized["stableId"], "");
    }

    #[test]
    fn absent_sensor_thresholds_are_omitted() {
        let reading = SensorReading {
            stable_id: "hwmon-coretemp-0-temp1".to_string(),
            chip: "coretemp".to_string(),
            kind: SensorKind::Temp,
            label: "Package id 0".to_string(),
            value: 54.0,
            max: None,
            crit: None,
        };

        let serialized = serde_json::to_value(reading).expect("serialize sensor reading");
        assert!(serialized.get("max").is_none());
        assert!(serialized.get("crit").is_none());
    }

    #[test]
    fn load_source_fields_are_optional_absent_and_round_trip_when_present() {
        let without_source_fields = json!({
            "one": 0.1,
            "five": 0.2,
            "fifteen": 0.3
        });
        let load: LoadSnapshot = serde_json::from_value(without_source_fields.clone())
            .expect("load source fields may be absent");
        let serialized = serde_json::to_value(load).expect("serialize load without sources");
        assert!(serialized.get("runnable").is_none());
        assert!(serialized.get("totalThreads").is_none());
        assert!(serialized.get("lastPid").is_none());
        assert_eq!(serialized, without_source_fields);

        let with_source_fields = json!({
            "one": 0.1,
            "five": 0.2,
            "fifteen": 0.3,
            "runnable": 7,
            "totalThreads": 890,
            "lastPid": 12_345
        });
        let load: LoadSnapshot = serde_json::from_value(with_source_fields.clone())
            .expect("load source fields may be present");
        assert_eq!(
            serde_json::to_value(load).expect("serialize load with sources"),
            with_source_fields
        );
    }

    #[test]
    fn filesystem_read_only_flag_is_additive() {
        let mut json = json!({
            "filesystem": "example",
            "type": "ext4",
            "sizeBytes": 1_000,
            "usedBytes": 1_000,
            "availableBytes": 0,
            "usedPercent": 100.0,
            "mount": "/mnt/example",
            "inodeUsedPercent": null,
            "inodeUsed": null,
            "inodeTotal": null
        });
        let snapshot: FilesystemSnapshot =
            serde_json::from_value(json.clone()).expect("older filesystem snapshot");
        assert!(!snapshot.read_only);
        assert_eq!(serde_json::to_value(snapshot).unwrap(), json);

        json["readOnly"] = json!(true);
        let snapshot: FilesystemSnapshot =
            serde_json::from_value(json.clone()).expect("read-only filesystem snapshot");
        assert!(snapshot.read_only);
        assert_eq!(serde_json::to_value(snapshot).unwrap(), json);
    }

    #[test]
    fn cpu_times_and_filesystems_captured_at_are_optional_and_additive() {
        let without_optional_fields = json!({
            "timestamp": "2026-08-29T12:00:00Z",
            "identity": {
                "hostname": "fixture-host",
                "platform": "linux",
                "arch": "x86_64",
                "distro": "Fixture Linux",
                "kernel": "6.8.0",
                "runtime": {
                    "kind": "Linux",
                    "confidence": "high",
                    "reason": "fixture"
                },
                "uptimeSeconds": 60
            },
            "cpu": { "usagePercent": 12.5, "cores": 4 },
            "memory": {
                "totalBytes": 100,
                "availableBytes": 40,
                "usedBytes": 60,
                "usedPercent": 60.0
            },
            "swap": {
                "totalBytes": 20,
                "freeBytes": 15,
                "usedBytes": 5,
                "usedPercent": 25.0
            },
            "load": {
                "one": 0.1,
                "five": 0.2,
                "fifteen": 0.3,
                "runnable": 1,
                "totalThreads": 2,
                "lastPid": 3
            },
            "pressure": { "cpu": {}, "memory": {}, "io": {} },
            "filesystems": [],
            "processes": []
        });

        let snapshot: SystemSnapshot = serde_json::from_value(without_optional_fields.clone())
            .expect("optional fields may be absent");
        assert_eq!(snapshot.cpu.times, None);
        assert_eq!(snapshot.filesystems_captured_at_ms, None);
        assert_eq!(
            serde_json::to_value(&snapshot).expect("serialize snapshot"),
            without_optional_fields
        );

        let mut with_optional_fields = without_optional_fields;
        with_optional_fields["cpu"]["times"] = json!({
            "user": 1,
            "nice": 2,
            "system": 3,
            "idle": 4,
            "iowait": 5,
            "irq": 6,
            "softirq": 7,
            "steal": 8,
            "guest": 9,
            "guestNice": 10,
            "total": 55,
            "idleTotal": 9
        });
        with_optional_fields["filesystemsCapturedAtMs"] = json!(1_777_777_777_777_i64);

        let snapshot: SystemSnapshot = serde_json::from_value(with_optional_fields.clone())
            .expect("optional fields may be present");
        assert!(snapshot.cpu.times.is_some());
        assert_eq!(snapshot.filesystems_captured_at_ms, Some(1_777_777_777_777));
        assert_eq!(
            serde_json::to_value(snapshot).expect("serialize additive snapshot"),
            with_optional_fields
        );
    }

    #[test]
    fn gpus_are_absent_when_empty_and_round_trip_when_present() {
        let base = json!({
            "timestamp": "2026-08-29T12:00:00Z",
            "identity": {
                "hostname": "fixture-host", "platform": "linux", "arch": "x86_64",
                "distro": "Fixture Linux", "kernel": "6.8.0",
                "runtime": { "kind": "Linux", "confidence": "high", "reason": "fixture" },
                "uptimeSeconds": 60
            },
            "cpu": { "usagePercent": 12.5, "cores": 4 },
            "memory": { "totalBytes": 100, "availableBytes": 40, "usedBytes": 60, "usedPercent": 60.0 },
            "swap": { "totalBytes": 20, "freeBytes": 15, "usedBytes": 5, "usedPercent": 25.0 },
            "load": { "one": 0.1, "five": 0.2, "fifteen": 0.3 },
            "pressure": { "cpu": {}, "memory": {}, "io": {} },
            "filesystems": [], "processes": []
        });
        let snapshot: SystemSnapshot =
            serde_json::from_value(base.clone()).expect("gpus may be absent");
        assert!(snapshot.gpus.is_empty());
        assert!(
            serde_json::to_value(snapshot)
                .unwrap()
                .get("gpus")
                .is_none()
        );

        let mut complete = base.clone();
        complete["gpus"] = json!([{
            "id": "pci-0000:02:00.0", "vendor": "amd", "name": "0x1002:0x6810",
            "driver": "amdgpu", "busyPercent": 37.0, "memoryUsedBytes": 6_000_640_u64,
            "memoryTotalBytes": 2_147_483_648_u64, "temperatureC": 44.0
        }]);
        let snapshot: SystemSnapshot = serde_json::from_value(complete.clone()).unwrap();
        assert_eq!(serde_json::to_value(snapshot).unwrap(), complete);

        let mut identity_only = base;
        identity_only["gpus"] = json!([{
            "id": "pci-0000:01:00.0", "vendor": "nvidia", "name": "Fixture GPU", "driver": "nvidia"
        }]);
        let snapshot: SystemSnapshot = serde_json::from_value(identity_only).unwrap();
        let gpu = &snapshot.gpus[0];
        assert_eq!(gpu.busy_percent, None);
        assert_eq!(gpu.memory_used_bytes, None);
        assert_eq!(gpu.memory_total_bytes, None);
        assert_eq!(gpu.temperature_c, None);
    }

    #[test]
    fn sensors_are_absent_when_empty_and_default_when_missing() {
        let base = json!({
            "timestamp": "2026-08-30T12:00:00Z",
            "identity": {
                "hostname": "fixture-host", "platform": "linux", "arch": "x86_64",
                "distro": "Fixture Linux", "kernel": "6.8.0",
                "runtime": { "kind": "Linux", "confidence": "high", "reason": "fixture" },
                "uptimeSeconds": 60
            },
            "cpu": { "usagePercent": 12.5, "cores": 4 },
            "memory": { "totalBytes": 100, "availableBytes": 40, "usedBytes": 60, "usedPercent": 60.0 },
            "swap": { "totalBytes": 20, "freeBytes": 15, "usedBytes": 5, "usedPercent": 25.0 },
            "load": { "one": 0.1, "five": 0.2, "fifteen": 0.3 },
            "pressure": { "cpu": {}, "memory": {}, "io": {} },
            "filesystems": [], "processes": []
        });

        let snapshot: SystemSnapshot =
            serde_json::from_value(base).expect("sensors may be absent from snapshot JSON");
        assert!(snapshot.sensors.is_empty());
        assert!(
            serde_json::to_value(snapshot)
                .expect("serialize snapshot")
                .get("sensors")
                .is_none()
        );
    }

    #[test]
    fn process_gpu_percent_is_optional() {
        let absent = json!({
            "pid": 42, "command": "fixture", "cpuPercent": 1.0,
            "memoryPercent": 2.0, "rssBytes": 3
        });
        let process: ProcessSnapshot = serde_json::from_value(absent.clone()).unwrap();
        assert_eq!(process.gpu_percent, None);
        assert_eq!(serde_json::to_value(process).unwrap(), absent);

        let present = json!({
            "pid": 42, "command": "fixture", "cpuPercent": 1.0,
            "memoryPercent": 2.0, "rssBytes": 3, "gpuPercent": 12.5
        });
        let process: ProcessSnapshot = serde_json::from_value(present.clone()).unwrap();
        assert_eq!(process.gpu_percent, Some(12.5));
        assert_eq!(serde_json::to_value(process).unwrap(), present);
    }

    #[test]
    fn process_swap_and_ranks_are_optional_and_round_trip() {
        // Break caught: a required field (or a missing `default`) makes every
        // snapshot stored before these fields existed fail to deserialize.
        let older = json!({
            "pid": 42, "command": "fixture", "cpuPercent": 1.0,
            "memoryPercent": 2.0, "rssBytes": 3
        });
        let process: ProcessSnapshot =
            serde_json::from_value(older.clone()).expect("older process JSON deserializes");
        assert_eq!(process.swap_bytes, None);
        assert_eq!(process.cpu_rank, None);
        assert_eq!(process.memory_rank, None);
        // Unknown is omitted, never written as `null` or `0`.
        assert_eq!(serde_json::to_value(process).unwrap(), older);

        let newer = json!({
            "pid": 42, "command": "fixture", "cpuPercent": 1.0,
            "memoryPercent": 2.0, "rssBytes": 3,
            "swapBytes": 2_791_728_742_u64, "cpuRank": 0, "memoryRank": 11
        });
        let process: ProcessSnapshot =
            serde_json::from_value(newer.clone()).expect("newer process JSON deserializes");
        assert_eq!(process.swap_bytes, Some(2_791_728_742));
        assert_eq!(process.cpu_rank, Some(0));
        assert_eq!(process.memory_rank, Some(11));
        assert_eq!(serde_json::to_value(process).unwrap(), newer);
    }

    #[test]
    fn a_known_zero_is_written_and_differs_from_unknown() {
        // Break caught: `skip_serializing_if` on a zero test instead of on
        // `None` would drop rank 0 (the top of a list) and a known-zero swap.
        let memory_only = json!({
            "pid": 7, "command": "fixture", "cpuPercent": 0.0,
            "memoryPercent": 0.1, "rssBytes": 4096,
            "swapBytes": 0, "memoryRank": 0
        });
        let process: ProcessSnapshot =
            serde_json::from_value(memory_only.clone()).expect("memory-only process JSON");
        assert_eq!(process.swap_bytes, Some(0));
        assert_eq!(process.cpu_rank, None);
        assert_eq!(process.memory_rank, Some(0));
        let written = serde_json::to_value(process).unwrap();
        assert_eq!(written, memory_only);
        assert!(written.get("cpuRank").is_none());
    }

    #[test]
    fn a_malformed_new_field_is_refused_not_silently_dropped() {
        for (field, value) in [
            ("swapBytes", json!(-1)),
            ("swapBytes", json!("12")),
            ("cpuRank", json!(-1)),
            ("memoryRank", json!(1.5)),
        ] {
            let mut process = json!({
                "pid": 42, "command": "fixture", "cpuPercent": 1.0,
                "memoryPercent": 2.0, "rssBytes": 3
            });
            process[field] = value.clone();
            assert!(
                serde_json::from_value::<ProcessSnapshot>(process).is_err(),
                "{field}={value} must not deserialize"
            );
        }
    }
}
