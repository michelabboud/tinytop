import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  buildFilesystemSparklineSeries,
  describeSamplerHealth,
  isSystemFilesystem,
  partitionFilesystems,
} from "../agent/assets/dashboard/ladder-rules.js";

const repoRoot = new URL("..", import.meta.url).pathname;

const LIVE_WSL_MOUNTS = [
  { mount: "/usr/lib/modules/6.18.58.1-microsoft-standard-WSL2", filesystem: "none", type: "overlay", sizeBytes: 50_623_148_032 },
  { mount: "/usr/src/linux-headers-6.18.58.1-microsoft-standard-WSL2", filesystem: "/dev/sdb", type: "ext4", sizeBytes: 101_527_552 },
  { mount: "/usr/lib/wsl/drivers", filesystem: "drivers", type: "9p", sizeBytes: 1_999_017_865_216 },
  { mount: "/", filesystem: "/dev/sdd", type: "ext4", sizeBytes: 1_081_101_176_832 },
  { mount: "/mnt/wslg/distro", filesystem: "/dev/sdd", type: "ext4", sizeBytes: 1_081_101_176_832 },
  { mount: "/usr/lib/wsl/lib", filesystem: "none", type: "overlay", sizeBytes: 50_623_148_032 },
  { mount: "/mnt/wslg/versions.txt", filesystem: "none", type: "overlay", sizeBytes: 50_623_148_032 },
  { mount: "/mnt/wslg/doc", filesystem: "none", type: "overlay", sizeBytes: 50_623_148_032 },
  { mount: "/mnt/c", filesystem: "C:\\", type: "9p", sizeBytes: 1_999_017_865_216 },
  { mount: "/mnt/d", filesystem: "D:\\", type: "9p", sizeBytes: 4_000_768_323_584 },
  { mount: "/Docker/host", filesystem: "C:\\Program Files\\Docker\\Docker\\resources", type: "9p", sizeBytes: 1_999_017_865_216 },
  { mount: "/mnt/wslg/run/user/1000/doc", filesystem: "portal", type: "fuse.portal", sizeBytes: 0 },
];

describe("Filesystems WSL/system mount collapsing (2A)", () => {
  test("collapses WSL/Docker/system internals by default and keeps user drives", () => {
    const collapsed = partitionFilesystems(LIVE_WSL_MOUNTS, false);
    expect(collapsed.totalCount).toBe(12);
    expect(collapsed.hiddenCount).toBe(9);
    expect(collapsed.visible.map((fs) => fs.mount)).toEqual(["/", "/mnt/c", "/mnt/d"]);

    const expanded = partitionFilesystems(LIVE_WSL_MOUNTS, true);
    expect(expanded.visible).toHaveLength(12);
    expect(expanded.hiddenCount).toBe(9);
  });

  test("never hides root and uses component-bounded mount prefixes", () => {
    expect(isSystemFilesystem({ mount: "/", type: "overlay", sizeBytes: 0 })).toBe(false);
    expect(isSystemFilesystem({ mount: "/DockerData", type: "ext4", sizeBytes: 1_000_000 })).toBe(false);
    expect(isSystemFilesystem({ mount: "/mnt/wsl-projects", type: "ext4", sizeBytes: 1_000_000 })).toBe(false);
    expect(isSystemFilesystem({ mount: "/snap/core22/1", type: "squashfs", sizeBytes: 100_000 })).toBe(true);
    expect(isSystemFilesystem({ mount: "/run/user/1000", type: "tmpfs", sizeBytes: 100_000 })).toBe(true);
  });

  test("dashboard markup includes the Show system mounts label hook", () => {
    const html = readFileSync(join(repoRoot, "agent/assets/dashboard/index.html"), "utf8");
    expect(html).toContain('id="filesystem-show-system"');
    expect(html).toContain('id="filesystem-show-system-label"');
  });
});

describe("Per-volume disk-growth sparkline and Sampler health readout (2B)", () => {
  const GiB = 1024 ** 3;
  const HOUR_MS = 3_600_000;

  test("builds sparkline polyline and signed growth label for growing, shrinking, and steady volumes", () => {
    const rows = [
      { mount: "/", capturedAtMs: 10 * HOUR_MS, usedBytes: 100 * GiB, usedPercent: 50 },
      { mount: "/", capturedAtMs: 16 * HOUR_MS, usedBytes: 102 * GiB, usedPercent: 51 },
      { mount: "/mnt/c", capturedAtMs: 10 * HOUR_MS, usedBytes: 500 * GiB, usedPercent: 80 },
      { mount: "/mnt/c", capturedAtMs: 16 * HOUR_MS, usedBytes: 497 * GiB, usedPercent: 79.5 },
      { mount: "/mnt/d", capturedAtMs: 10 * HOUR_MS, usedBytes: 200 * GiB, usedPercent: 40 },
      { mount: "/mnt/d", capturedAtMs: 16 * HOUR_MS, usedBytes: 200 * GiB + 512 * 1024, usedPercent: 40 },
      { mount: "/single", capturedAtMs: 10 * HOUR_MS, usedBytes: 10 * GiB, usedPercent: 10 },
    ];

    const root = buildFilesystemSparklineSeries(rows, "/");
    expect(root).not.toBeNull();
    expect(root?.direction).toBe("growing");
    expect(root?.label).toBe("+2.0 GiB (6h)");
    expect(root?.points.split(" ")).toHaveLength(2);

    const cDrive = buildFilesystemSparklineSeries(rows, "/mnt/c");
    expect(cDrive?.direction).toBe("shrinking");
    expect(cDrive?.label).toBe("-3.0 GiB (6h)");

    const dDrive = buildFilesystemSparklineSeries(rows, "/mnt/d");
    expect(dDrive?.direction).toBe("steady");
    expect(dDrive?.label).toBe("steady");

    expect(buildFilesystemSparklineSeries(rows, "/single")).toBeNull();
    expect(buildFilesystemSparklineSeries(rows, "/missing")).toBeNull();
  });

  test("formats Sampler health metrics cleanly and handles absent fields", () => {
    expect(
      describeSamplerHealth({
        lastTickDurationMs: 24,
        lastMaintenanceDurationMs: 77,
        lagMs: 0,
        pollIntervalMs: 1_500,
      }),
    ).toEqual({
      available: true,
      tickText: "24 ms",
      maintenanceText: "77 ms",
      lagText: "0 ms",
      pollText: "1.5 s",
    });

    expect(
      describeSamplerHealth({
        lastTickDurationMs: 1_250,
        lastMaintenanceDurationMs: null,
        lagMs: 12_400,
        pollIntervalMs: 500,
      }),
    ).toEqual({
      available: true,
      tickText: "1.3 s",
      maintenanceText: "—",
      lagText: "12 s",
      pollText: "500 ms",
    });

    expect(describeSamplerHealth(null)).toEqual({
      available: false,
      tickText: "—",
      maintenanceText: "—",
      lagText: "—",
      pollText: "—",
    });
  });

  test("Settings -> Info -> Coverage renders read-only Sampler health cells and help text", () => {
    const html = readFileSync(join(repoRoot, "agent/assets/dashboard/index.html"), "utf8");
    expect(html).toContain('id="info-sampler-health-group"');
    expect(html).toContain('id="info-sampler-tick"');
    expect(html).toContain('id="info-sampler-maintenance"');
    expect(html).toContain('id="info-sampler-lag"');
    expect(html).toContain('id="info-sampler-poll"');
    expect(html).toContain('id="help-info-sampler"');
  });
});
