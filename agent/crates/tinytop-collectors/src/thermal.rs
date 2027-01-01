use std::{collections::HashMap, ffi::OsString, fs, path::Path};

use tinytop_types::{SensorKind, SensorReading};

pub const CPU_CHIP_ALLOW_LIST: [&str; 2] = ["coretemp", "k10temp"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThermalSensor {
    pub stable_id: String,
    pub chip: String,
    pub label: String,
    pub attr: String,
    kind: SensorKind,
    hwmon_entry: OsString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThermalScan {
    pub sensors: Vec<ThermalSensor>,
    pub skipped_unnamed_chips: usize,
    pub skipped_chips: usize,
}

pub fn scan(hwmon_root: &Path, extra_chips: &[String]) -> ThermalScan {
    scan_selected(hwmon_root, true, extra_chips, &[], false)
}

/// Discover fast sensors. Dedicated drive channels never enter this cache.
pub(crate) fn scan_selected(
    hwmon_root: &Path,
    thermal_enabled: bool,
    extra_chips: &[String],
    fan_chips: &[String],
    dedicated_sata: bool,
) -> ThermalScan {
    let mut scan = ThermalScan {
        sensors: Vec::new(),
        skipped_unnamed_chips: 0,
        skipped_chips: 0,
    };
    if !thermal_enabled && fan_chips.is_empty() {
        return scan;
    }
    let mut chip_occurrences = HashMap::<String, usize>::new();
    let mut chip_entries = read_dir_sorted(hwmon_root);

    for chip_entry in chip_entries.drain(..) {
        let mut chip_root = chip_entry.path();
        let mut hwmon_entry = std::path::PathBuf::from(chip_entry.file_name());
        // Older applesmc drivers expose fan inputs on the device link.
        // Only inspect this layout for explicitly requested Apple fans.
        if !chip_root.join("name").exists()
            && fan_chips.iter().any(|name| name == "applesmc")
            && read_trimmed_nonempty(&chip_root.join("device/name")).as_deref() == Some("applesmc")
        {
            chip_root.push("device");
            hwmon_entry.push("device");
        }
        let Some(chip) = read_trimmed_nonempty(&chip_root.join("name")) else {
            scan.skipped_unnamed_chips += 1;
            continue;
        };
        let occurrence = chip_occurrences.entry(chip.clone()).or_default();
        let chip_index = *occurrence;
        *occurrence += 1;

        let temperatures = thermal_enabled
            && chip != "nvme"
            && !(dedicated_sata && chip == "drivetemp")
            && (CPU_CHIP_ALLOW_LIST.contains(&chip.as_str()) || extra_chips.contains(&chip));
        let fans = fan_chips.contains(&chip);
        if !temperatures && !fans {
            scan.skipped_chips += 1;
            continue;
        }
        for (kind, attr) in attributes(&chip_root, temperatures, fans) {
            let label = read_trimmed_nonempty(&chip_root.join(format!("{attr}_label")))
                .unwrap_or_else(|| attr.clone());
            scan.sensors.push(ThermalSensor {
                stable_id: format!("hwmon-{chip}-{chip_index}-{attr}"),
                kind,
                chip: chip.clone(),
                label,
                attr,
                hwmon_entry: hwmon_entry.clone().into_os_string(),
            });
        }
    }

    scan
}

pub fn read_values(hwmon_root: &Path, sensors: &[ThermalSensor]) -> Vec<SensorReading> {
    sensors
        .iter()
        .filter_map(|sensor| {
            let chip_root = hwmon_root.join(&sensor.hwmon_entry);
            // A hot-plugged replacement may now occupy the cached hwmon index.
            if read_trimmed_nonempty(&chip_root.join("name")).as_deref() != Some(&sensor.chip) {
                return None;
            }
            let value = match sensor.kind {
                SensorKind::Temp => {
                    read_millidegrees(&chip_root.join(format!("{}_input", sensor.attr)))?
                }
                SensorKind::Fan => f64::from(
                    read_trimmed_nonempty(&chip_root.join(format!("{}_input", sensor.attr)))?
                        .parse::<u32>()
                        .ok()?,
                ),
                SensorKind::Pwm => f64::from(
                    read_trimmed_nonempty(&chip_root.join(&sensor.attr))?
                        .parse::<u8>()
                        .ok()?,
                ),
                SensorKind::Power => return None,
            };
            let limit = |suffix: &str| {
                if sensor.kind == SensorKind::Temp {
                    read_sane_threshold(&chip_root.join(format!("{}_{suffix}", sensor.attr)))
                } else {
                    None
                }
            };
            Some(SensorReading {
                stable_id: sensor.stable_id.clone(),
                chip: sensor.chip.clone(),
                kind: sensor.kind,
                label: sensor.label.clone(),
                value,
                max: limit("max"),
                crit: limit("crit"),
            })
        })
        .collect()
}

fn attributes(root: &Path, temperatures: bool, fans: bool) -> Vec<(SensorKind, String)> {
    let mut attrs = Vec::new();
    for file in read_dir_sorted(root) {
        let filename = file.file_name();
        let Some(name) = filename.to_str() else {
            continue;
        };
        let (kind, attr, prefix) = match name.strip_suffix("_input") {
            Some(attr) if temperatures && attr.starts_with("temp") => {
                (SensorKind::Temp, attr, "temp")
            }
            Some(attr) if fans && attr.starts_with("fan") => (SensorKind::Fan, attr, "fan"),
            None if fans && name.starts_with("pwm") => (SensorKind::Pwm, name, "pwm"),
            _ => continue,
        };
        let Ok(number) = attr[prefix.len()..].parse::<u32>() else {
            continue;
        };
        if number > 0 && attr == format!("{prefix}{number}") {
            attrs.push((prefix, number, kind, attr.to_string()));
        }
    }
    attrs.sort_by_key(|(prefix, n, _, _)| (*prefix, *n));
    attrs
        .into_iter()
        .map(|(_, _, kind, attr)| (kind, attr))
        .collect()
}

fn numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn pci_address(name: &str) -> bool {
    name.len() == 12
        && name.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b':',
            10 => b == b'.',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Only structural components can leave sysfs. Never use the full path or serial.
fn drive_slot(device: &Path, nvme: bool) -> Option<(String, String)> {
    let parts = || device.ancestors().filter_map(|p| p.file_name()?.to_str());
    let pci = parts()
        .find(|name| pci_address(name))?
        .replace([':', '.'], "_");
    if nvme {
        let controller = parts().find(|name| numbered(name, "nvme"))?;
        let prefix = format!("{controller}n");
        let name = read_dir_sorted(device)
            .into_iter()
            .filter_map(|e| e.file_name().into_string().ok())
            .find(|n| numbered(n, &prefix))
            .unwrap_or_else(|| controller.to_owned());
        Some((format!("drive-nvme-{pci}"), name))
    } else {
        let port = parts().find(|name| numbered(name, "ata"))?;
        let name = read_dir_sorted(&device.join("block"))
            .into_iter()
            .filter_map(|e| e.file_name().into_string().ok())
            .find(|n| n.starts_with("sd") && n.bytes().all(|b| b.is_ascii_lowercase()))
            .unwrap_or_else(|| port.to_owned());
        Some((format!("drive-sata-{pci}-{port}"), name))
    }
}

pub(crate) fn read_drives(root: &Path, nvme: bool, sata: bool) -> Vec<SensorReading> {
    if !nvme && !sata {
        return Vec::new();
    }
    let mut readings = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in read_dir_sorted(root) {
        let path = entry.path();
        let Some(chip) = read_trimmed_nonempty(&path.join("name")) else {
            continue;
        };
        if !(nvme && chip == "nvme" || sata && chip == "drivetemp") {
            continue;
        }
        let Ok(device) = path.join("device").canonicalize() else {
            continue;
        };
        let Some((slot, mut name)) = drive_slot(&device, chip == "nvme") else {
            continue;
        };
        if let Some(model) = read_trimmed_nonempty(&device.join("model")) {
            let model: String = model.chars().filter(|c| !c.is_control()).take(64).collect();
            name.push_str(" · ");
            name.push_str(&model);
        }
        for (_, attr) in attributes(&path, true, false) {
            let stable_id = format!("{slot}-{attr}");
            if !seen.insert(stable_id.clone()) {
                continue;
            }
            let Some(value) = read_millidegrees(&path.join(format!("{attr}_input"))) else {
                continue;
            };
            let channel = read_trimmed_nonempty(&path.join(format!("{attr}_label")))
                .unwrap_or_else(|| attr.clone());
            readings.push(SensorReading {
                stable_id,
                chip: chip.clone(),
                kind: SensorKind::Temp,
                label: format!("{name} · {channel}"),
                value,
                max: read_sane_threshold(&path.join(format!("{attr}_max"))),
                crit: read_sane_threshold(&path.join(format!("{attr}_crit"))),
            });
        }
    }
    readings.sort_by(|a, b| a.stable_id.cmp(&b.stable_id));
    readings
}

fn read_sane_threshold(path: &Path) -> Option<f64> {
    read_millidegrees(path).filter(|value| 0.0 < *value && *value <= 200.0)
}

fn read_millidegrees(path: &Path) -> Option<f64> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<i64>()
        .ok()
        .map(|value| value as f64 / 1000.0)
}

fn read_trimmed_nonempty(path: &Path) -> Option<String> {
    let value = fs::read_to_string(path).ok()?;
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn read_dir_sorted(path: &Path) -> Vec<fs::DirEntry> {
    let mut entries = fs::read_dir(path)
        .map(|entries| entries.flatten().collect::<Vec<_>>())
        .unwrap_or_default();
    entries.sort_by_key(|entry| entry.file_name());
    entries
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::{read_values, scan};

    static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let serial = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("hexe-thermal-{name}-{serial}"));
            fs::create_dir_all(&root).expect("create thermal fixture root");
            Self { root }
        }

        fn write(&self, relative: &str, contents: impl AsRef<[u8]>) {
            let path = self.root.join(relative);
            fs::create_dir_all(path.parent().expect("fixture file parent"))
                .expect("create fixture directory");
            fs::write(path, contents).expect("write fixture file");
        }

        fn root(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).expect("remove thermal fixture root");
        }
    }

    #[test]
    fn legacy_apple_fans_are_opt_in_and_recheck_identity() {
        let tree = Fixture::new("apple-fans");
        tree.write("hwmon1/device/name", "applesmc");
        tree.write("hwmon1/device/fan1_input", "790");
        tree.write("hwmon1/device/fan1_output", "2300");
        assert!(scan(tree.root(), &[]).sensors.is_empty());
        let scan = super::scan_selected(tree.root(), false, &[], &["applesmc".into()], false);
        let values = read_values(tree.root(), &scan.sensors);
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].value, 790.);
        tree.write("hwmon1/device/name", "replacement");
        assert!(read_values(tree.root(), &scan.sensors).is_empty());
    }

    #[test]
    fn fan_allowlist_and_pwm_never_misinterpret_celsius_or_control_attributes() {
        let tree = Fixture::new("fans");
        for (attr, value) in [
            ("name", "nct6775"),
            ("fan1_input", "0"),
            ("fan1_label", "Case"),
            ("fan1_max", "7000"),
            ("fan2_input", "1450"),
            ("fan3_input", "-1"),
            ("pwm1", "0"),
            ("pwm2", "255"),
            ("pwm3", "256"),
            ("pwm4_enable", "1"),
            ("power1_input", "2000"),
            ("temp1_input", "82000"),
        ] {
            tree.write(&format!("hwmon0/{attr}"), value);
        }
        tree.write("hwmon1/name", "other");
        tree.write("hwmon1/fan1_input", "1234");
        let scan = super::scan_selected(tree.root(), false, &[], &["nct6775".into()], false);
        let readings = read_values(tree.root(), &scan.sensors);
        use tinytop_types::SensorKind::{Fan, Pwm};
        assert_eq!(
            readings
                .iter()
                .map(|s| (s.kind, s.value))
                .collect::<Vec<_>>(),
            [(Fan, 0.), (Fan, 1450.), (Pwm, 0.), (Pwm, 255.)]
        );
        assert_eq!(readings[0].label, "Case");
        assert_eq!(readings[1].label, "fan2");
        assert!(readings.iter().all(|s| s.max.is_none() && s.crit.is_none()));
        assert_eq!(
            fs::read_to_string(tree.root().join("hwmon0/pwm2")).unwrap(),
            "255"
        );
        assert!(
            super::scan_selected(tree.root(), false, &[], &[], false)
                .sensors
                .is_empty()
        );
        tree.write("hwmon0/name", "other");
        assert!(read_values(tree.root(), &scan.sensors).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn drive_slots_survive_hwmon_and_controller_renumbering_without_serials() {
        let tree = Fixture::new("slots");
        for (index, pci, controller, value) in [
            (0, "0000:01:00.0", "nvme1", "47000"),
            (1, "0000:02:00.0", "nvme0", "53000"),
        ] {
            let device = format!("{pci}/nvme/{controller}");
            tree.write(&format!("{device}/model"), "Model");
            tree.write(&format!("{device}/serial"), "NEVER_INCLUDE_THIS");
            tree.write(&format!("{device}/{controller}n1/device"), "");
            let chip = format!("hwmon{index}");
            tree.write(&format!("{chip}/name"), "nvme");
            tree.write(&format!("{chip}/temp1_input"), value);
            tree.write(&format!("{chip}/temp1_max"), "65261000");
            tree.write(&format!("{chip}/temp1_crit"), "80000");
            std::os::unix::fs::symlink(
                tree.root().join(device),
                tree.root().join(chip).join("device"),
            )
            .unwrap();
        }
        tree.write("hwmon2/name", "drivetemp");
        tree.write("hwmon2/temp1_input", "41000");
        let sata = tree.root().join("0000:00:17.0/ata3/host1");
        fs::create_dir_all(sata.join("block/sda")).unwrap();
        std::os::unix::fs::symlink(&sata, tree.root().join("hwmon2/device")).unwrap();
        tree.write("hwmon3/name", "nvme");
        tree.write("hwmon3/temp1_input", "100000");
        assert!(super::read_drives(tree.root(), false, false).is_empty());
        let first = super::read_drives(tree.root(), true, false);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].stable_id, "drive-nvme-0000_01_00_0-temp1");
        assert!(first[0].label.starts_with("nvme1n1 · Model"));
        assert_eq!(first[0].value, 47.);
        assert_eq!(first[0].max, None);
        assert_eq!(first[0].crit, Some(80.));
        assert!(
            !serde_json::to_string(&first)
                .unwrap()
                .contains("NEVER_INCLUDE_THIS")
        );
        fs::rename(tree.root().join("hwmon0"), tree.root().join("hwmon9")).unwrap();
        assert_eq!(first, super::read_drives(tree.root(), true, false));
        let sata_only = super::read_drives(tree.root(), false, true);
        assert_eq!(sata_only.len(), 1);
        assert_eq!(sata_only[0].stable_id, "drive-sata-0000_00_17_0-ata3-temp1");
        assert!(sata_only[0].label.starts_with("sda"));
        let extra = ["drivetemp".into()];
        assert_eq!(
            scan(tree.root(), &extra).sensors[0].stable_id,
            "hwmon-drivetemp-0-temp1"
        );
        assert!(
            super::scan_selected(tree.root(), true, &extra, &[], true)
                .sensors
                .is_empty()
        );
    }

    fn write_sensor(
        fixture: &Fixture,
        chip_dir: &str,
        number: usize,
        label: Option<&str>,
        input: &str,
        max: Option<&str>,
        crit: Option<&str>,
    ) {
        fixture.write(&format!("{chip_dir}/temp{number}_input"), input);
        if let Some(label) = label {
            fixture.write(&format!("{chip_dir}/temp{number}_label"), label);
        }
        if let Some(max) = max {
            fixture.write(&format!("{chip_dir}/temp{number}_max"), max);
        }
        if let Some(crit) = crit {
            fixture.write(&format!("{chip_dir}/temp{number}_crit"), crit);
        }
    }

    fn sheep_fixture() -> Fixture {
        let fixture = Fixture::new("sheep");
        fixture.write("hwmon0/name", "nvme\n");
        write_sensor(
            &fixture,
            "hwmon0",
            1,
            Some("Composite\n"),
            "52850\n",
            Some("74850\n"),
            Some("84850\n"),
        );
        write_sensor(
            &fixture,
            "hwmon0",
            2,
            Some("Sensor 1\n"),
            "53850\n",
            Some("65261850\n"),
            None,
        );
        write_sensor(
            &fixture,
            "hwmon0",
            3,
            Some("Sensor 2\n"),
            "52850\n",
            Some("65261850\n"),
            None,
        );
        write_sensor(
            &fixture,
            "hwmon0",
            4,
            Some("Sensor 3\n"),
            "52850\n",
            None,
            None,
        );

        fixture.write("hwmon1/name", "coretemp\n");
        for (number, label, input) in [
            (1, "Package id 0", "54000\n"),
            (2, "Core 0", "54000\n"),
            (3, "Core 1", "53000\n"),
            (4, "Core 2", "53000\n"),
            (5, "Core 3", "53000\n"),
        ] {
            write_sensor(
                &fixture,
                "hwmon1",
                number,
                Some(label),
                input,
                Some("105000\n"),
                Some("105000\n"),
            );
        }
        fixture
    }

    fn trashcan_fixture() -> Fixture {
        let fixture = Fixture::new("trashcan");
        fixture.write("hwmon0/name", "coretemp\n");
        for (number, label, input) in [
            (1, "Package id 0", "55000\n"),
            (2, "Core 0", "55000\n"),
            (3, "Core 1", "49000\n"),
            (4, "Core 2", "47000\n"),
            (5, "Core 3", "45000\n"),
        ] {
            write_sensor(
                &fixture,
                "hwmon0",
                number,
                Some(label),
                input,
                Some("91000\n"),
                Some("105000\n"),
            );
        }
        fixture.write("hwmon1/name", "\n");
        fixture.write("hwmon2/name", "amdgpu\n");
        write_sensor(
            &fixture,
            "hwmon2",
            1,
            Some("edge\n"),
            "46000\n",
            None,
            Some("120000\n"),
        );
        fixture.write("hwmon3/name", "amdgpu\n");
        write_sensor(
            &fixture,
            "hwmon3",
            1,
            Some("edge\n"),
            "47000\n",
            None,
            Some("120000\n"),
        );
        fixture
    }

    #[test]
    fn cached_temperature_slot_must_still_belong_to_the_opted_in_chip() {
        let fixture = sheep_fixture();
        let initial = scan(fixture.root(), &[]);
        assert_eq!(initial.sensors.len(), 5);
        fixture.write("hwmon1/name", "drivetemp\n");
        assert!(read_values(fixture.root(), &initial.sensors).is_empty());
    }

    #[test]
    fn sheep_coretemp_yields_package_and_four_cores() {
        let fixture = sheep_fixture();
        let scan = scan(fixture.root(), &[]);
        let readings = read_values(fixture.root(), &scan.sensors);

        assert_eq!(scan.sensors.len(), 5);
        assert_eq!(
            scan.sensors
                .iter()
                .map(|sensor| sensor.stable_id.as_str())
                .collect::<Vec<_>>(),
            [
                "hwmon-coretemp-0-temp1",
                "hwmon-coretemp-0-temp2",
                "hwmon-coretemp-0-temp3",
                "hwmon-coretemp-0-temp4",
                "hwmon-coretemp-0-temp5",
            ]
        );
        assert_eq!(
            readings
                .iter()
                .map(|reading| reading.stable_id.as_str())
                .collect::<Vec<_>>(),
            [
                "hwmon-coretemp-0-temp1",
                "hwmon-coretemp-0-temp2",
                "hwmon-coretemp-0-temp3",
                "hwmon-coretemp-0-temp4",
                "hwmon-coretemp-0-temp5",
            ]
        );
        assert_eq!(
            readings
                .iter()
                .map(|reading| reading.label.as_str())
                .collect::<Vec<_>>(),
            ["Package id 0", "Core 0", "Core 1", "Core 2", "Core 3"]
        );
        assert!(readings.iter().all(|reading| reading.chip == "coretemp"));
        assert!(readings.iter().all(|reading| reading.max == Some(105.0)));
        assert!(readings.iter().all(|reading| reading.crit == Some(105.0)));
    }

    #[test]
    fn trashcan_tree_skips_unnamed_chip_and_both_amdgpu() {
        let fixture = trashcan_fixture();
        let scan = scan(fixture.root(), &[]);
        let readings = read_values(fixture.root(), &scan.sensors);

        assert_eq!(scan.sensors.len(), 5);
        assert_eq!(scan.skipped_unnamed_chips, 1);
        assert_eq!(scan.skipped_chips, 2);
        assert_eq!(
            scan.sensors
                .iter()
                .map(|sensor| sensor.stable_id.as_str())
                .collect::<Vec<_>>(),
            [
                "hwmon-coretemp-0-temp1",
                "hwmon-coretemp-0-temp2",
                "hwmon-coretemp-0-temp3",
                "hwmon-coretemp-0-temp4",
                "hwmon-coretemp-0-temp5",
            ]
        );
        assert!(readings.iter().all(|reading| reading.chip == "coretemp"));
        assert!(readings.iter().all(|reading| reading.max == Some(91.0)));
        assert!(readings.iter().all(|reading| reading.crit == Some(105.0)));
        assert!(!readings.iter().any(|reading| reading.chip == "amdgpu"));
    }

    #[test]
    fn bogus_max_is_absent_not_a_number() {
        let fixture = Fixture::new("bogus-max");
        fixture.write("hwmon0/name", "coretemp\n");
        write_sensor(
            &fixture,
            "hwmon0",
            2,
            Some("Core 0\n"),
            "53850\n",
            Some("65261850\n"),
            Some("105000\n"),
        );
        let scan = scan(fixture.root(), &[]);
        let readings = read_values(fixture.root(), &scan.sensors);
        assert_eq!(readings[0].value, 53.85);
        assert_eq!(readings[0].max, None);
    }

    #[test]
    fn missing_max_and_crit_are_absent() {
        let fixture = Fixture::new("missing-thresholds");
        fixture.write("hwmon0/name", "coretemp\n");
        write_sensor(
            &fixture,
            "hwmon0",
            4,
            Some("Sensor 3\n"),
            "52850\n",
            None,
            None,
        );
        let scan = scan(fixture.root(), &[]);
        let readings = read_values(fixture.root(), &scan.sensors);
        assert_eq!(readings[0].max, None);
        assert_eq!(readings[0].crit, None);
    }

    #[test]
    fn label_falls_back_to_attr_name() {
        let fixture = Fixture::new("fallback-label");
        fixture.write("hwmon0/name", "coretemp\n");
        write_sensor(&fixture, "hwmon0", 7, None, "42000\n", None, None);
        let scan = scan(fixture.root(), &[]);
        assert_eq!(scan.sensors[0].label, "temp7");
    }

    #[test]
    fn unreadable_input_omits_the_sensor() {
        let fixture = Fixture::new("unreadable-input");
        fixture.write("hwmon0/name", "coretemp\n");
        write_sensor(
            &fixture,
            "hwmon0",
            1,
            Some("Package id 0"),
            "nonsense\n",
            None,
            None,
        );
        write_sensor(&fixture, "hwmon0", 2, Some("Core 0"), "43000\n", None, None);
        let scan = scan(fixture.root(), &[]);
        let readings = read_values(fixture.root(), &scan.sensors);
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].label, "Core 0");
    }

    #[test]
    fn no_hwmon_root_yields_no_sensors() {
        let fixture = Fixture::new("missing-root-parent");
        let scan = scan(&fixture.root().join("does-not-exist"), &[]);
        assert!(scan.sensors.is_empty());
        assert_eq!(scan.skipped_unnamed_chips, 0);
        assert_eq!(scan.skipped_chips, 0);
    }

    #[test]
    fn duplicate_chip_names_get_distinct_ids() {
        let fixture = Fixture::new("duplicate-chips");
        fixture.write("hwmon2/name", "coretemp\n");
        fixture.write("hwmon7/name", "coretemp\n");
        write_sensor(
            &fixture,
            "hwmon2",
            1,
            Some("Package id 0"),
            "40000\n",
            None,
            None,
        );
        write_sensor(
            &fixture,
            "hwmon7",
            1,
            Some("Package id 1"),
            "41000\n",
            None,
            None,
        );
        let scan = scan(fixture.root(), &[]);
        assert_eq!(scan.sensors[0].stable_id, "hwmon-coretemp-0-temp1");
        assert_eq!(scan.sensors[1].stable_id, "hwmon-coretemp-1-temp1");
    }

    #[test]
    fn extra_chips_opts_a_chip_in() {
        let fixture = Fixture::new("extra-chip");
        fixture.write("hwmon0/name", "cpu_thermal\n");
        write_sensor(&fixture, "hwmon0", 1, Some("CPU"), "44000\n", None, None);
        assert!(scan(fixture.root(), &[]).sensors.is_empty());
        let scan = scan(fixture.root(), &["cpu_thermal".to_string()]);
        assert_eq!(scan.sensors.len(), 1);
        assert_eq!(scan.sensors[0].chip, "cpu_thermal");
    }

    #[test]
    fn scan_order_is_deterministic() {
        let fixture = sheep_fixture();
        let first = scan(fixture.root(), &[])
            .sensors
            .into_iter()
            .map(|sensor| sensor.stable_id)
            .collect::<Vec<_>>();
        let second = scan(fixture.root(), &[])
            .sensors
            .into_iter()
            .map(|sensor| sensor.stable_id)
            .collect::<Vec<_>>();
        assert_eq!(first, second);
    }
}
