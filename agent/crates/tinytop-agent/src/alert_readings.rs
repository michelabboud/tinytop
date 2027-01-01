//! What the alert evaluator watches on each tick (ADR 0041, ADR 0047): host
//! totals, one reading per volume, and the hottest sensor of each chip.
//!
//! Which mounts count as a disk and how hot is too hot follow the dashboard, so
//! a webhook reports what the page shows in red. The lists are copies of the
//! ones in `ladder-rules.js`, and a test fails when they differ.

use std::collections::BTreeMap;

use tinytop_store::{
    AlertSettings, DashboardThresholds, FilesystemSnapshot, SensorKind, SensorReading,
    SystemSnapshot, load_percent,
};

const DISK: &str = "disk";
const TEMPERATURE: &str = "temperature";
const PERCENT: &str = "%";
const CELSIUS: &str = "°C";

const SYSTEM_FILESYSTEM_TYPES: &[&str] = &[
    "autofs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fuse.portal",
    "fusectl",
    "mqueue",
    "proc",
    "pstore",
    "securityfs",
    "squashfs",
    "sysfs",
    "tmpfs",
    "tracefs",
];
const SYSTEM_MOUNT_ROOTS: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/run",
    "/snap",
    "/mnt/wslg",
    "/mnt/wsl",
    "/usr/lib/wsl",
    "/usr/lib/modules",
    "/Docker",
];
/// Read-only images are always full.
const IMAGE_FILESYSTEM_TYPES: &[&str] = &["iso9660", "udf", "cdfs", "erofs", "cramfs"];
/// macOS splits its system disk into volumes that share the space of `/`.
const MACOS_SYSTEM_VOLUMES: &str = "/System/Volumes";
const MACOS_DATA_VOLUME: &str = "/System/Volumes/Data";

/// Chip names that say nothing about the part, so the label decides.
const GENERIC_CHIPS: &[&str] = &["macos", "apple", "windows", "sysinfo", "unknown", ""];
const SUBSYSTEM_CRITICAL_C: &[(&str, f64)] = &[
    ("CPU / PMU", 95.0),
    ("GPU", 88.0),
    ("SoC / Die", 100.0),
    ("Storage / NAND", 80.0),
    ("Battery", 55.0),
    ("Power / VRM", 110.0),
    ("System / Board", 75.0),
];
const DEFAULT_CRITICAL_C: f64 = 95.0;
/// Added to a sensor's own `max` when it reports no critical limit.
const MARGIN_ABOVE_MAX_C: f64 = 10.0;
const HIGHEST_USABLE_LIMIT_C: f64 = 200.0;
/// A sensor that is not connected often reads a constant far above this.
const HIGHEST_PLAUSIBLE_C: f64 = 150.0;
/// For the temperature that a GPU adapter reports itself, without a limit.
const GPU_CRITICAL_C: f64 = 92.0;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Reading {
    pub metric: &'static str,
    /// The disk, chip or adapter, for a metric that has several.
    pub resource: Option<String>,
    /// The sensor that `value` came from, when the resource has several.
    pub sensor: Option<String>,
    pub unit: &'static str,
    pub value: Option<f64>,
    pub critical: f64,
}

impl Reading {
    pub(crate) fn percent(metric: &'static str, value: Option<f64>, critical: i64) -> Self {
        Self {
            metric,
            resource: None,
            sensor: None,
            unit: PERCENT,
            value,
            critical: critical as f64,
        }
    }
}

/// Whether the settings ask for alerts about this metric.
pub(crate) fn is_watched(settings: &AlertSettings, metric: &str) -> bool {
    match metric {
        DISK => settings.disks,
        TEMPERATURE => settings.temperature,
        _ => true,
    }
}

/// Critical-level readings for everything the alert evaluator watches.
pub(crate) fn readings_from(
    snapshot: &SystemSnapshot,
    thresholds: &DashboardThresholds,
    settings: &AlertSettings,
) -> Vec<Reading> {
    let pressure = [
        &snapshot.pressure.cpu,
        &snapshot.pressure.memory,
        &snapshot.pressure.io,
    ]
    .iter()
    .filter_map(|group| group.some.as_ref().map(|line| line.avg10))
    .fold(None, |best: Option<f64>, value| {
        Some(best.map_or(value, |current| current.max(value)))
    });
    let mut readings = vec![
        Reading::percent(
            "cpu",
            Some(snapshot.cpu.usage_percent),
            thresholds.cpu_critical,
        ),
        Reading::percent(
            "memory",
            Some(snapshot.memory.used_percent),
            thresholds.memory_critical,
        ),
        Reading::percent(
            "load",
            Some(load_percent(snapshot)),
            thresholds.load_critical,
        ),
        Reading::percent("pressure", pressure, thresholds.pressure_critical),
    ];
    readings.extend(
        volumes(&snapshot.filesystems)
            .into_iter()
            .map(|volume| Reading {
                resource: Some(volume.mount.clone()),
                ..Reading::percent(DISK, Some(volume.used_percent), thresholds.disk_critical)
            }),
    );
    readings.extend(sensor_readings(&snapshot.sensors));
    readings.extend(snapshot.gpus.iter().filter_map(|gpu| {
        Some(Reading {
            metric: TEMPERATURE,
            resource: Some(format!("{} ({})", gpu.name, gpu.id)),
            sensor: None,
            unit: CELSIUS,
            value: Some(gpu.temperature_c.filter(|value| is_plausible(*value))?),
            critical: GPU_CRITICAL_C,
        })
    }));
    readings.retain(|reading| is_watched(settings, reading.metric));
    readings
}

/// One entry per writable volume. The shortest eligible mount path stands for
/// all writable mounts of the same volume.
fn volumes(filesystems: &[FilesystemSnapshot]) -> Vec<&FilesystemSnapshot> {
    let has_writable_root = filesystems
        .iter()
        .any(|entry| entry.mount == "/" && !entry.read_only);
    let mut volumes = BTreeMap::new();
    for filesystem in filesystems
        .iter()
        .filter(|entry| is_disk(entry, has_writable_root))
    {
        let key = (
            &filesystem.filesystem,
            &filesystem.fs_type,
            filesystem.size_bytes,
        );
        volumes
            .entry(key)
            .and_modify(|kept: &mut &FilesystemSnapshot| {
                let rank = |entry: &FilesystemSnapshot| (entry.mount.len(), entry.mount.clone());
                if rank(filesystem) < rank(kept) {
                    *kept = filesystem;
                }
            })
            .or_insert(filesystem);
    }
    let mut volumes: Vec<_> = volumes.into_values().collect();
    volumes.sort_by(|left, right| left.mount.cmp(&right.mount));
    volumes
}

fn is_disk(filesystem: &FilesystemSnapshot, has_writable_root: bool) -> bool {
    if filesystem.read_only {
        return false;
    }
    let mount = filesystem.mount.as_str();
    if mount == "/" {
        return true;
    }
    let fs_type = filesystem.fs_type.as_str();
    // On a sealed macOS system, Data is the writable startup volume.
    if !has_writable_root && mount == MACOS_DATA_VOLUME && fs_type == "apfs" {
        return filesystem.size_bytes > 0;
    }
    filesystem.size_bytes > 0
        && fs_type != "overlay"
        && !SYSTEM_FILESYSTEM_TYPES.contains(&fs_type)
        && !IMAGE_FILESYSTEM_TYPES
            .iter()
            .any(|image| fs_type.eq_ignore_ascii_case(image))
        && !mount.starts_with("/usr/src/linux-headers-")
        && !SYSTEM_MOUNT_ROOTS
            .iter()
            .chain([&MACOS_SYSTEM_VOLUMES])
            .any(|root| is_at_or_below(mount, root))
}

fn is_at_or_below(mount: &str, root: &str) -> bool {
    mount
        .strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The sensor closest to its limit, for each chip or part. One message per chip
/// is enough: the cores of a hot processor cross their limits together.
fn sensor_readings(sensors: &[SensorReading]) -> Vec<Reading> {
    let mut worst: BTreeMap<String, Reading> = BTreeMap::new();
    for sensor in sensors {
        if sensor.kind != SensorKind::Temp || !is_plausible(sensor.value) {
            continue;
        }
        let part = part_of(sensor);
        let reading = Reading {
            metric: TEMPERATURE,
            critical: critical_c(sensor, &part),
            resource: Some(part.clone()),
            sensor: Some(sensor.label.clone()).filter(|label| !label.is_empty()),
            unit: CELSIUS,
            value: Some(sensor.value),
        };
        let headroom = |entry: &Reading| entry.critical - entry.value.unwrap_or(f64::NEG_INFINITY);
        match worst.get(&part) {
            Some(kept) if headroom(kept) <= headroom(&reading) => {}
            _ => {
                worst.insert(part, reading);
            }
        }
    }
    worst.into_values().collect()
}

fn is_plausible(value: f64) -> bool {
    value.is_finite() && value > 0.0 && value <= HIGHEST_PLAUSIBLE_C
}

fn critical_c(sensor: &SensorReading, part: &str) -> f64 {
    let part = if part.starts_with("drive-") {
        "Storage / NAND"
    } else {
        part
    };
    let usable = |limit: Option<f64>| {
        limit.filter(|limit| limit.is_finite() && *limit > 0.0 && *limit <= HIGHEST_USABLE_LIMIT_C)
    };
    usable(sensor.crit)
        .or_else(|| usable(sensor.max).map(|max| max + MARGIN_ABOVE_MAX_C))
        .or_else(|| {
            SUBSYSTEM_CRITICAL_C
                .iter()
                .find(|(name, _)| *name == part)
                .map(|(_, critical)| *critical)
        })
        .unwrap_or(DEFAULT_CRITICAL_C)
}

fn part_of(sensor: &SensorReading) -> String {
    if sensor.stable_id.starts_with("drive-")
        && let Some((slot, _)) = sensor.stable_id.rsplit_once("-temp")
    {
        return slot.to_owned();
    }
    let chip = sensor.chip.trim();
    if !GENERIC_CHIPS.contains(&chip.to_lowercase().as_str()) {
        return chip.to_string();
    }
    let label = sensor.label.to_lowercase();
    let words: Vec<&str> = label
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
        .collect();
    let matches = |whole: &[&str], within: &[&str]| {
        words.iter().any(|word| whole.contains(word))
            || within.iter().any(|text| label.contains(text))
    };
    let part = if matches(&["gpu"], &["agx", "radeon", "amdgpu", "nvidia", "gfx"]) {
        "GPU"
    } else if matches(
        &["cpu", "core"],
        &[
            "package",
            "tdie",
            "tctl",
            "tccd",
            "pcore",
            "p-core",
            "ecore",
            "e-core",
            "peci",
            "efficiency",
            "performance",
        ],
    ) {
        "CPU / PMU"
    } else if matches(
        &["soc", "mtr", "ane", "isp", "die"],
        &["disp", "tdev", "pmgr"],
    ) {
        "SoC / Die"
    } else if matches(&["nand", "nvme", "ssd", "disk", "drive"], &["composite"]) {
        "Storage / NAND"
    } else if words.iter().any(|word| word.starts_with("batt"))
        || matches(&[], &["charger", "gas gauge"])
    {
        "Battery"
    } else if matches(&["power", "vrm", "psu", "pmu"], &[]) {
        "Power / VRM"
    } else {
        "System / Board"
    };
    part.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DASHBOARD_RULES: &str = include_str!("../../../assets/dashboard/ladder-rules.js");

    fn filesystem(device: &str, fs_type: &str, mount: &str, used: f64) -> FilesystemSnapshot {
        FilesystemSnapshot {
            filesystem: device.to_string(),
            fs_type: fs_type.to_string(),
            size_bytes: 1_000,
            used_bytes: (used * 10.0) as u64,
            available_bytes: 1_000 - (used * 10.0) as u64,
            used_percent: used,
            mount: mount.to_string(),
            read_only: false,
            inode_used_percent: None,
            inode_used: None,
            inode_total: None,
        }
    }

    fn sensor(chip: &str, label: &str, value: f64) -> SensorReading {
        SensorReading {
            stable_id: format!("{chip}-{label}"),
            chip: chip.to_string(),
            kind: SensorKind::Temp,
            label: label.to_string(),
            value,
            max: None,
            crit: None,
        }
    }

    #[test]
    fn every_real_volume_is_watched_once() {
        let filesystems = [
            filesystem("/dev/sda2", "ext4", "/", 40.0),
            filesystem("/dev/sda2", "ext4", "/var/lib/bind", 40.0),
            filesystem("/dev/sda1", "vfat", "/boot/efi", 10.0),
            filesystem("/dev/sdb1", "xfs", "/srv/data", 97.0),
            filesystem("/dev/sdb1", "xfs", "/data", 97.0),
            filesystem("nas:/share", "nfs4", "/mnt/nas", 50.0),
            filesystem("C:\\", "9p", "/mnt/c", 80.0),
            filesystem("Windows", "NTFS", "D:\\", 80.0),
            // not disks
            filesystem("tmpfs", "tmpfs", "/tmp", 99.0),
            filesystem("/dev/loop1", "squashfs", "/snap/core/1", 100.0),
            filesystem("/dev/sr0", "iso9660", "/media/cdrom", 100.0),
            filesystem("E:\\", "UDF", "E:\\", 100.0),
            filesystem("overlay", "overlay", "/srv/container/merged", 99.0),
            filesystem("/dev/sdc", "ext4", "/mnt/wsl/docker", 99.0),
            filesystem("disk3s6", "apfs", "/System/Volumes/VM", 99.0),
        ];
        let mounts: Vec<_> = volumes(&filesystems)
            .into_iter()
            .map(|volume| volume.mount.as_str())
            .collect();
        assert_eq!(
            mounts,
            ["/", "/boot/efi", "/data", "/mnt/c", "/mnt/nas", "D:\\"]
        );
    }

    #[test]
    fn a_container_root_counts_as_a_disk() {
        let filesystems = [filesystem("overlay", "overlay", "/", 97.0)];
        assert_eq!(volumes(&filesystems).len(), 1);
    }

    #[test]
    fn a_read_only_alias_does_not_hide_its_writable_volume() {
        let filesystems = [
            FilesystemSnapshot {
                read_only: true,
                ..filesystem("/dev/sdb1", "ext4", "/data", 100.0)
            },
            filesystem("/dev/sdb1", "ext4", "/srv/data", 100.0),
        ];
        let watched = volumes(&filesystems);
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].mount, "/srv/data");
    }

    #[test]
    fn a_sealed_macos_root_leaves_its_writable_data_volume_watched() {
        let mut filesystems = [
            FilesystemSnapshot {
                read_only: true,
                ..filesystem("disk3s1s1", "apfs", "/", 100.0)
            },
            filesystem("disk3s5", "apfs", "/System/Volumes/Data", 98.0),
            filesystem("disk3s6", "apfs", "/System/Volumes/VM", 99.0),
        ];
        let watched = volumes(&filesystems);
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].mount, "/System/Volumes/Data");

        filesystems[0].read_only = false;
        let watched = volumes(&filesystems);
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].mount, "/");
    }

    #[test]
    fn drive_alerts_are_per_slot_not_per_chip_or_channel() {
        let drive = |slot, channel, value| SensorReading {
            stable_id: format!("drive-nvme-{slot}-temp{channel}"),
            ..sensor("nvme", "Composite", value)
        };
        let readings =
            sensor_readings(&[drive("a", 1, 95.), drive("a", 2, 96.), drive("b", 1, 98.)]);
        assert_eq!(readings.len(), 2);
        assert_eq!(readings[0].resource.as_deref(), Some("drive-nvme-a"));
        assert_eq!(readings[0].value, Some(96.));
        assert_eq!(readings[0].critical, 80.);
        assert_eq!(readings[1].resource.as_deref(), Some("drive-nvme-b"));
    }

    #[test]
    fn each_chip_reports_the_sensor_closest_to_its_limit() {
        let sensors = [
            SensorReading {
                crit: Some(100.0),
                ..sensor("coretemp", "Core 0", 91.0)
            },
            SensorReading {
                crit: Some(90.0),
                ..sensor("coretemp", "Core 1", 88.0)
            },
            SensorReading {
                max: Some(70.0),
                ..sensor("nvme", "Composite", 60.0)
            },
            SensorReading {
                crit: Some(65_261.0),
                ..sensor("acpitz", "", 50.0)
            },
            // not temperatures that can be judged
            SensorReading {
                kind: SensorKind::Fan,
                ..sensor("nct6775", "fan1", 1_200.0)
            },
            sensor("nct6775", "AUXTIN1", 0.0),
            sensor("nct6775", "AUXTIN2", 255.0),
        ];
        let readings: Vec<_> = sensor_readings(&sensors)
            .into_iter()
            .map(|reading| {
                (
                    reading.resource.unwrap_or_default(),
                    reading.sensor,
                    reading.value,
                    reading.critical,
                )
            })
            .collect();
        assert_eq!(
            readings,
            [
                ("acpitz".to_string(), None, Some(50.0), 95.0),
                (
                    "coretemp".to_string(),
                    Some("Core 1".to_string()),
                    Some(88.0),
                    90.0
                ),
                (
                    "nvme".to_string(),
                    Some("Composite".to_string()),
                    Some(60.0),
                    80.0
                ),
            ]
        );
    }

    /// The same table runs against `classifySensorSubsystem` in
    /// `tests/dashboard-thermal.test.ts`, so the two cannot drift apart.
    #[test]
    fn labels_are_classified_as_the_dashboard_does() {
        #[derive(serde::Deserialize)]
        struct Case {
            chip: String,
            label: String,
            part: String,
            critical: f64,
        }
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/sensor-labels.json"))
                .expect("label table");
        for case in cases {
            let sensor = sensor(&case.chip, &case.label, 40.0);
            let part = part_of(&sensor);
            assert_eq!(part, case.part, "{:?} {:?}", case.chip, case.label);
            assert_eq!(
                critical_c(&sensor, &part),
                case.critical,
                "{:?}",
                case.label
            );
        }
    }

    #[test]
    fn disks_and_temperature_have_their_own_switches() {
        let mut snapshot = tinytop_collectors::Collector::collect(
            &mut tinytop_collectors::NativeCollector::default(),
        )
        .expect("snapshot");
        snapshot.filesystems = vec![
            filesystem("/dev/sda2", "ext4", "/", 97.0),
            FilesystemSnapshot {
                read_only: true,
                ..filesystem("app", "fuse.AppImage", "/tmp/.mount_app", 100.0)
            },
            FilesystemSnapshot {
                read_only: true,
                ..filesystem("image", "hfs", "/Volumes/Image", 100.0)
            },
            FilesystemSnapshot {
                read_only: true,
                ..filesystem("image", "NTFS", "E:\\", 100.0)
            },
        ];
        snapshot.sensors = vec![sensor("coretemp", "Core 0", 99.0)];
        snapshot.gpus = vec![tinytop_types::GpuSnapshot {
            id: "gpu0".to_string(),
            name: "Test GPU".to_string(),
            vendor: "test".to_string(),
            driver: "test".to_string(),
            busy_percent: None,
            memory_used_bytes: None,
            memory_total_bytes: None,
            temperature_c: Some(95.0),
        }];
        let watched = |disks: bool, temperature: bool| {
            let settings = AlertSettings {
                disks,
                temperature,
                ..AlertSettings::default()
            };
            readings_from(&snapshot, &DashboardThresholds::default(), &settings)
                .into_iter()
                .filter_map(|reading| reading.resource)
                .collect::<Vec<_>>()
        };
        assert!(watched(false, false).is_empty());
        assert_eq!(watched(true, false), ["/"]);
        assert_eq!(watched(false, true), ["coretemp", "Test GPU (gpu0)"]);
        assert_eq!(watched(true, true), ["/", "coretemp", "Test GPU (gpu0)"]);
    }

    /// The quoted strings between `start` and the next `]`.
    fn dashboard_list(start: &str) -> Vec<&'static str> {
        let (_, rest) = DASHBOARD_RULES.split_once(start).expect("list start");
        let (list, _) = rest.split_once(']').expect("list end");
        list.split('"').skip(1).step_by(2).collect()
    }

    #[test]
    fn the_rules_match_the_dashboard() {
        assert_eq!(
            dashboard_list("const SYSTEM_FILESYSTEM_TYPES = new Set(["),
            SYSTEM_FILESYSTEM_TYPES
        );
        assert_eq!(
            dashboard_list("const SYSTEM_MOUNT_ROOTS = ["),
            SYSTEM_MOUNT_ROOTS
        );
        assert_eq!(
            dashboard_list("const GENERIC_THERMAL_CHIPS = new Set(["),
            GENERIC_CHIPS
        );
        for (part, critical) in SUBSYSTEM_CRITICAL_C
            .iter()
            .chain([&("default", DEFAULT_CRITICAL_C)])
        {
            let line = DASHBOARD_RULES
                .lines()
                .find(|line| {
                    let name = line.trim_start().trim_start_matches('"');
                    name.starts_with(part) && line.contains("Object.freeze({ warn:")
                })
                .unwrap_or_else(|| panic!("no limits for {part}"));
            assert!(line.contains(&format!("crit: {critical} }}")), "{line}");
        }
        assert!(DASHBOARD_RULES.contains(&format!("gTemp >= {GPU_CRITICAL_C};")));
    }
}
