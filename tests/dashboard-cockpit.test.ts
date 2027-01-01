import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import {
  ALERT_COLUMN_OPTIONS,
  ALERT_SPEED_OPTIONS,
  LAYOUT_MODES,
  ROLLING_INTERVAL_OPTIONS,
  alertDwellMs,
  deriveStatusAlerts,
  effectiveAlertColumns,
  isCockpitLayout,
  paginateStatusAlerts,
} from "../agent/assets/dashboard/ladder-rules.js";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");
const styles = readFileSync("agent/assets/dashboard/styles.css", "utf8");

describe("cockpit layout & multi-column alert rules", () => {
  test("alerts on the hottest channel per drive, ignoring RPM, PWM and unknown kinds", () => {
    const sensors = [
      { chip: "nvme", kind: "temp", stableId: "drive-nvme-a-temp1", value: 92 },
      { chip: "nvme", kind: "temp", stableId: "drive-nvme-a-temp2", value: 96 },
      { chip: "nvme", kind: "temp", stableId: "drive-nvme-b-temp1", value: 94 },
      { chip: "board", kind: "fan", value: 1600 },
      { chip: "board", kind: "pwm", value: 255 },
      { chip: "board", kind: "power", value: 500 },
    ];
    const alerts = deriveStatusAlerts({ sensors }).filter((a) => a.targetSection === "thermals");
    expect(alerts.map((a) => a.id)).toEqual(["thermal-drive-nvme-a", "thermal-drive-nvme-b"]);
    expect(alerts[0].metric).toBe("96.0°C");
  });

  test("a drive channel over its own critical limit takes precedence over a hotter safe channel", () => {
    const sensors = [
      { chip: "nvme", kind: "temp", stableId: "drive-nvme-a-temp1", value: 85, crit: 100 },
      { chip: "nvme", kind: "temp", stableId: "drive-nvme-a-temp2", value: 80, crit: 75 },
    ];
    const alerts = deriveStatusAlerts({ sensors }).filter((a) => a.targetSection === "thermals");
    expect(alerts.length).toBe(1);
    expect(alerts[0].metric).toBe("80.0°C");
    expect(alerts[0].sev).toBe("crit");
  });

  test("recognizes all four layout modes and identifies cockpit presets", () => {
    expect(LAYOUT_MODES).toEqual(["standard", "bento", "mission", "wallboard"]);
    expect(isCockpitLayout("standard")).toBe(false);
    expect(isCockpitLayout("bento")).toBe(true);
    expect(isCockpitLayout("mission")).toBe(true);
    expect(isCockpitLayout("wallboard")).toBe(true);
    expect(ALERT_COLUMN_OPTIONS).toEqual(["1", "2", "3"]);
    expect(ALERT_SPEED_OPTIONS).toEqual(["priority", "fast", "manual"]);
    expect(ROLLING_INTERVAL_OPTIONS).toEqual(["0", "6", "10", "15", "30"]);
  });

  test("scales effective alert columns automatically when the window narrows", () => {
    expect(effectiveAlertColumns(3, 1920)).toBe(3);
    expect(effectiveAlertColumns(3, 1280)).toBe(3);
    expect(effectiveAlertColumns(2, 1440)).toBe(2);
    expect(effectiveAlertColumns(1, 1440)).toBe(1);
    // Medium windows (761..1120) cap at 2 columns
    expect(effectiveAlertColumns(3, 1120)).toBe(2);
    expect(effectiveAlertColumns(3, 900)).toBe(2);
    expect(effectiveAlertColumns(1, 900)).toBe(1);
    // Small windows (<= 760) cap at 1 column
    expect(effectiveAlertColumns(3, 760)).toBe(1);
    expect(effectiveAlertColumns(2, 640)).toBe(1);
  });

  test("returns zero alerts for a calm healthy snapshot", () => {
    const healthy = {
      cpu: { usagePercent: 22.4, cores: 16 },
      memory: { usedPercent: 48.0, usedBytes: 32e9, totalBytes: 64e9 },
      swap: { usedPercent: 5.0, usedBytes: 0.4e9, totalBytes: 8e9 },
      load: { one: 2.1, five: 1.9, fifteen: 1.8 },
      filesystems: [{ mount: "/", device: "/dev/disk3s1s1", usedPercent: 44 }],
      sensors: [{ id: "pmu-1", label: "PMU tdie1", chip: "smc", kind: "temp", value: 58.2 }],
      gpus: [{ id: "gpu0", name: "Apple M3 Max", busyPercent: 12, temperatureC: 54 }],
      pressure: { cpu: { someAvg10: 0.2 }, memory: { someAvg10: 0 }, io: { someAvg10: 0.4 } },
    };
    expect(deriveStatusAlerts(healthy)).toEqual([]);
  });

  test("derives priority-ordered critical, warning, and watch alerts from live telemetry", () => {
    const stressed = {
      cpu: { usagePercent: 96.2, cores: 8 },
      memory: { usedPercent: 87.5, usedBytes: 56e9, totalBytes: 64e9 },
      swap: { usedPercent: 42.0, usedBytes: 3.3e9, totalBytes: 8e9 },
      load: { one: 6.8, five: 5.2, fifteen: 4.1 },
      filesystems: [
        { mount: "/", device: "/dev/nvme0n1p2", usedPercent: 96.5 },
        { mount: "/data", device: "/dev/nvme1n1", usedPercent: 78.0 },
      ],
      sensors: [
        { id: "pmu-3", label: "PMU tdie3", chip: "smc", kind: "temp", value: 97.4 },
        { id: "gpu-0", label: "GPU MTR 0", chip: "smc", kind: "temp", value: 84.0 },
      ],
      gpus: [{ id: "gpu0", name: "RTX 4090", busyPercent: 94, temperatureC: 88 }],
      pressure: { cpu: { someAvg10: 14.2 }, memory: { someAvg10: 0.5 }, io: { someAvg10: 28.0 } },
    };

    const alerts = deriveStatusAlerts(stressed, {
      cpuWarn: 80,
      cpuCritical: 95,
      memoryWarn: 85,
      memoryCritical: 95,
      diskWarn: 85,
      diskCritical: 95,
      loadWarn: 80,
      loadCritical: 100,
      pressureWarn: 10,
      pressureCritical: 25,
    });

    expect(alerts.length).toBeGreaterThan(5);
    // Strict priority ordering: all crit before warn before watch
    const ranks = alerts.map((a) => (a.sev === "crit" ? 3 : a.sev === "warn" ? 2 : 1));
    for (let i = 1; i < ranks.length; i += 1) {
      expect(ranks[i]).toBeLessThanOrEqual(ranks[i - 1]);
    }
    expect(alerts.some((a) => a.id === "cpu-usage" && a.sev === "crit")).toBe(true);
    expect(alerts.some((a) => a.id === "fs-/" && a.sev === "crit")).toBe(true);
    expect(alerts.some((a) => a.id === "psi-io" && a.sev === "crit")).toBe(true);
    expect(alerts.some((a) => a.id === "ram-usage" && a.sev === "warn")).toBe(true);
    expect(alerts.some((a) => a.id === "swap-usage" && a.sev === "watch")).toBe(true);
  });

  test("paginates alerts across 1, 2, or 3 columns with priority-weighted dwell times", () => {
    const sampleAlerts = [
      { id: "a1", sev: "crit", label: "Crit 1" },
      { id: "a2", sev: "warn", label: "Warn 1" },
      { id: "a3", sev: "warn", label: "Warn 2" },
      { id: "a4", sev: "watch", label: "Watch 1" },
      { id: "a5", sev: "watch", label: "Watch 2" },
    ];

    const pages3 = paginateStatusAlerts(sampleAlerts, 3, "priority");
    expect(pages3).toHaveLength(2);
    expect(pages3[0].items).toHaveLength(3);
    expect(pages3[0].severity).toBe("crit");
    expect(pages3[0].dwellMs).toBe(10_000);
    expect(pages3[1].items).toHaveLength(2);
    expect(pages3[1].severity).toBe("watch");
    expect(pages3[1].dwellMs).toBe(4_000);

    const pages2 = paginateStatusAlerts(sampleAlerts, 2, "fast");
    expect(pages2).toHaveLength(3);
    expect(pages2[0].dwellMs).toBe(5_000);
    expect(pages2[1].severity).toBe("warn");
    expect(pages2[1].dwellMs).toBe(3_000);
    expect(pages2[2].severity).toBe("watch");
    expect(pages2[2].dwellMs).toBe(2_000);

    expect(alertDwellMs("crit", "manual")).toBeNull();
  });
});

describe("cockpit DOM & settings contracts", () => {
  test("wires cockpit shell, layout switcher, settings controls, and CSS tokens", () => {
    for (const id of [
      "cockpit-root",
      "cockpit-workspace",
      "fullscreen-button",
      "browser-layout-setting",
      "browser-alert-columns-setting",
      "browser-alert-speed-setting",
      "browser-thermal-roll-setting",
      "browser-secondary-roll-setting",
      "daemon-default-layout",
      "daemon-section-status",
      "daemon-section-gpu",
      "daemon-section-thermals",
    ]) {
      expect(html).toContain(`id="${id}"`);
    }
    for (const mode of ["standard", "bento", "mission", "wallboard"]) {
      expect(html).toContain(`data-layout-option="${mode}"`);
    }
    expect(app).toContain("function renderCockpit");
    expect(app).toContain("function buildCockpitStatusCard");
    expect(app).toContain("function applyLayout");
    expect(app).toContain("tinytop.layout");
    expect(app).toContain("tinytop.alertColumns");
    expect(styles).toContain('body[data-layout="bento"]');
    expect(styles).toContain('.cockpit-alert-grid[data-cols="3"]');
    expect(styles).toContain('.cockpit-alert-grid[data-cols="2"]');
    expect(styles).toContain('.cockpit-alert-grid[data-cols="1"]');
  });
});
