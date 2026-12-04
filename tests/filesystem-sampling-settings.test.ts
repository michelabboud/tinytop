import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  DEFAULT_DASHBOARD_SETTINGS,
  DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES,
  DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES,
  MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES,
  MAX_FS_SAMPLE_HEARTBEAT_MINUTES,
  normalizeDashboardSettings,
} from "../src/settings";
import { validateFilesystemSettings } from "../agent/assets/dashboard/ladder-rules.js";

const REPO_ROOT = join(import.meta.dir, "..");

describe("filesystem sampling threshold and heartbeat settings", () => {
  test("defaults are 1 GiB change threshold and 15 minute heartbeat", () => {
    expect(DEFAULT_DASHBOARD_SETTINGS.filesystems.sampleChangeThresholdBytes).toBe(
      1_073_741_824,
    );
    expect(DEFAULT_DASHBOARD_SETTINGS.filesystems.sampleHeartbeatMinutes).toBe(15);
    expect(DEFAULT_FS_SAMPLE_CHANGE_THRESHOLD_BYTES).toBe(1_073_741_824);
    expect(DEFAULT_FS_SAMPLE_HEARTBEAT_MINUTES).toBe(15);
  });

  test("round-trips valid values, fills defaults on older v0.16 docs, and rejects invalid inputs", () => {
    const custom = normalizeDashboardSettings({
      ...DEFAULT_DASHBOARD_SETTINGS,
      filesystems: {
        includeContainerMounts: true,
        sampleChangeThresholdBytes: 0,
        sampleHeartbeatMinutes: 60,
      },
    });
    expect(custom.filesystems).toEqual({
      includeContainerMounts: true,
      sampleChangeThresholdBytes: 0,
      sampleHeartbeatMinutes: 60,
    });

    const partial = normalizeDashboardSettings({
      ...DEFAULT_DASHBOARD_SETTINGS,
      filesystems: { includeContainerMounts: true },
    });
    expect(partial.filesystems).toEqual({
      includeContainerMounts: true,
      sampleChangeThresholdBytes: 1_073_741_824,
      sampleHeartbeatMinutes: 15,
    });

    for (const badThreshold of [-1, MAX_FS_SAMPLE_CHANGE_THRESHOLD_BYTES + 1, 1.5, "1024", null]) {
      expect(() =>
        normalizeDashboardSettings({
          ...DEFAULT_DASHBOARD_SETTINGS,
          filesystems: { sampleChangeThresholdBytes: badThreshold },
        }),
      ).toThrow();
    }

    for (const badHeartbeat of [0, -1, MAX_FS_SAMPLE_HEARTBEAT_MINUTES + 1, 1.5, "15", null]) {
      expect(() =>
        normalizeDashboardSettings({
          ...DEFAULT_DASHBOARD_SETTINGS,
          filesystems: { sampleHeartbeatMinutes: badHeartbeat },
        }),
      ).toThrow();
    }
  });

  test("dashboard ladder-rules validates threshold and heartbeat bounds", () => {
    expect(
      validateFilesystemSettings({
        sampleChangeThresholdBytes: 1_073_741_824,
        sampleHeartbeatMinutes: 15,
      }),
    ).toEqual([]);
    expect(
      validateFilesystemSettings({
        sampleChangeThresholdBytes: 0,
        sampleHeartbeatMinutes: 1,
      }),
    ).toEqual([]);
    expect(
      validateFilesystemSettings({
        sampleChangeThresholdBytes: -1,
        sampleHeartbeatMinutes: 15,
      }).length,
    ).toBeGreaterThan(0);
    expect(
      validateFilesystemSettings({
        sampleChangeThresholdBytes: 1_073_741_824,
        sampleHeartbeatMinutes: 0,
      }).length,
    ).toBeGreaterThan(0);
  });

  test("Settings → History → Disk renders both filesystem sampling inputs", () => {
    const html = readFileSync(join(REPO_ROOT, "agent/assets/dashboard/index.html"), "utf8");
    const diskPanel = html.slice(
      html.indexOf('id="settings-subpanel-history-disk"'),
      html.indexOf('id="settings-panel-metrics"'),
    );
    expect(diskPanel).toContain('id="daemon-fs-change-threshold-mib"');
    expect(diskPanel).toContain('id="daemon-fs-heartbeat-minutes"');
  });
});
