import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { buildSnapshotFromSources, type SnapshotSources } from "../src/collector";
import { CONTAINER_RUNTIME_MOUNT_PREFIXES, isContainerRuntimeMount } from "../src/container-mounts";
import { createFetchHandler } from "../src/server";
import { DEFAULT_DASHBOARD_SETTINGS, normalizeDashboardSettings } from "../src/settings";

const rustSource = readFileSync("agent/crates/tinytop-collectors/src/container_mounts.rs", "utf8");
const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");

function extractRustPrefixes(source: string): string[] {
  const block = /pub const CONTAINER_RUNTIME_MOUNT_PREFIXES:\s*\[&str;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/u.exec(source);
  if (!block) throw new Error("CONTAINER_RUNTIME_MOUNT_PREFIXES not found in Rust source");
  return Array.from(block[1].matchAll(/"([^"]+)"/gu), (match) => match[1]);
}

function makeSourcesWithDockerDesktopAliases(aliasCount = 3_000): SnapshotSources {
  const rows = [
    "Filesystem Type 1B-blocks Used Available Use% Mounted on",
    "/dev/sdd ext4 1081101176832 1044523937792 36577239040 97% /",
    "C:\\ 9p 1999017865216 1815911534592 183106330624 91% /mnt/c",
    "/dev/sdd ext4 1081101176832 1044523937792 36577239040 97% /mnt/wsl",
    "/dev/sdd ext4 1081101176832 1044523937792 36577239040 97% /var/lib/docker",
    "/dev/sdd ext4 1081101176832 1044523937792 36577239040 97% /var/lib/dockerfoo",
  ];
  for (let i = 0; i < aliasCount; i += 1) {
    const hex = i.toString(16).padStart(64, "0");
    rows.push(
      `/dev/sdd ext4 1081101176832 1044523937792 36577239040 97% /mnt/wsl/docker-desktop-bind-mounts/Ubuntu/${hex}`,
    );
  }
  return {
    timestamp: "2026-12-04T00:00:00.000Z",
    hostname: "devbox",
    platform: "linux",
    arch: "x64",
    cpuCount: 8,
    osRelease: "5.15.167.4-microsoft-standard-WSL2",
    procVersion: "Linux version 5.15.167.4-microsoft-standard-WSL2",
    kernelRelease: "5.15.167.4-microsoft-standard-WSL2",
    distroName: "Ubuntu 24.04",
    wslDistroName: "Ubuntu-24.04",
    wslInterop: "/run/WSL/1_interop",
    uptimeSeconds: 1000,
    meminfoText: "MemTotal: 16384000 kB\nMemAvailable: 8192000 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n",
    loadavgText: "0.50 0.40 0.30 1/200 1234\n",
    previousProcStatText: "cpu  100 0 100 800 0 0 0 0 0 0\n",
    currentProcStatText: "cpu  110 0 110 880 0 0 0 0 0 0\n",
    cpuPressureText: "",
    memoryPressureText: "",
    ioPressureText: "",
    dfBlocksText: rows.join("\n"),
    dfInodesText: "",
    processes: [],
  };
}

describe("container-runtime mount filter", () => {
  test("Bun prefix list matches the Rust constant exactly", () => {
    expect([...CONTAINER_RUNTIME_MOUNT_PREFIXES]).toEqual(extractRustPrefixes(rustSource));
  });

  test("matches mounts beneath every listed runtime root", () => {
    for (const root of CONTAINER_RUNTIME_MOUNT_PREFIXES) {
      expect(isContainerRuntimeMount(`${root}/abc123/merged`)).toBe(true);
      expect(isContainerRuntimeMount(`${root}/abc123/`)).toBe(true);
    }
    expect(isContainerRuntimeMount("/mnt/wsl/docker-desktop-bind-mounts/Ubuntu/5b8f0a6c2d1e")).toBe(true);
  });

  test("does not match the root itself, sibling prefixes, or ordinary host mounts", () => {
    for (const root of CONTAINER_RUNTIME_MOUNT_PREFIXES) {
      expect(isContainerRuntimeMount(root)).toBe(false);
      expect(isContainerRuntimeMount(`${root}/`)).toBe(false);
      expect(isContainerRuntimeMount(`${root}//`)).toBe(false);
    }
    for (const mount of [
      "/",
      "/home",
      "/mnt/c",
      "/mnt/wsl",
      "/var/lib/dockerfoo",
      "/var/lib/dockerfoo/data",
      "/var/lib/containerd-backup",
      "/run/dockerd",
      "/mnt/wsl/docker-desktop-data-old/x",
      "",
      "var/lib/docker/overlay2/x",
    ]) {
      expect(isContainerRuntimeMount(mount)).toBe(false);
    }
  });

  test("Bun collector drops 3,000 Docker Desktop bind mounts by default and keeps them when opted in", () => {
    const sources = makeSourcesWithDockerDesktopAliases(3_000);

    const defaultSnapshot = buildSnapshotFromSources(sources);
    expect(defaultSnapshot.filesystems.map((fs) => fs.mount)).toEqual([
      "/",
      "/mnt/c",
      "/mnt/wsl",
      "/var/lib/docker",
      "/var/lib/dockerfoo",
    ]);

    const optedInSnapshot = buildSnapshotFromSources(sources, { includeContainerMounts: true });
    expect(optedInSnapshot.filesystems).toHaveLength(3_005);

    const defaultBytes = JSON.stringify(defaultSnapshot.filesystems).length;
    const optedInBytes = JSON.stringify(optedInSnapshot.filesystems).length;
    expect(defaultBytes).toBeLessThan(2_048);
    expect(optedInBytes).toBeGreaterThan(500 * defaultBytes);
  });
});

describe("filesystems.includeContainerMounts setting", () => {
  test("defaults to false, round-trips through Bun settings, and rejects non-booleans", () => {
    expect(DEFAULT_DASHBOARD_SETTINGS.filesystems.includeContainerMounts).toBe(false);
    expect(
      normalizeDashboardSettings({
        ...DEFAULT_DASHBOARD_SETTINGS,
        filesystems: { includeContainerMounts: true },
      }).filesystems.includeContainerMounts,
    ).toBe(true);

    for (const bad of ["true", "yes", 1, null, []]) {
      expect(() =>
        normalizeDashboardSettings({
          ...DEFAULT_DASHBOARD_SETTINGS,
          filesystems: { includeContainerMounts: bad },
        }),
      ).toThrow("filesystems.includeContainerMounts must be a boolean");
    }

    for (const badBlock of [true, "off", null, []]) {
      expect(() =>
        normalizeDashboardSettings({
          ...DEFAULT_DASHBOARD_SETTINGS,
          filesystems: badBlock,
        }),
      ).toThrow("filesystems must be an object");
    }
  });

  test("Bun server /api/snapshot honors PUT /api/settings filesystems.includeContainerMounts", async () => {
    const sources = makeSourcesWithDockerDesktopAliases(3_000);
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async (_prev, options) => ({
        snapshot: buildSnapshotFromSources(sources, options),
        currentProcStatText: sources.currentProcStatText,
      }),
    });

    const defaultRes = await handler(new Request("http://127.0.0.1:4274/api/snapshot"));
    const defaultText = await defaultRes.text();
    const defaultBody = JSON.parse(defaultText);
    expect(defaultBody.filesystems).toHaveLength(5);

    const putRes = await handler(
      new Request("http://127.0.0.1:4274/api/settings", {
        method: "PUT",
        body: JSON.stringify({
          ...DEFAULT_DASHBOARD_SETTINGS,
          filesystems: { includeContainerMounts: true },
        }),
      }),
    );
    expect(putRes.status).toBe(200);
    expect((await putRes.json()).filesystems.includeContainerMounts).toBe(true);

    const optedInRes = await handler(new Request("http://127.0.0.1:4274/api/snapshot"));
    const optedInText = await optedInRes.text();
    const optedInBody = JSON.parse(optedInText);
    expect(optedInBody.filesystems).toHaveLength(3_005);
    expect(optedInText.length).toBeGreaterThan(defaultText.length * 20);
  });

  test("dashboard Settings dialog renders the Include container mounts switch", () => {
    expect(html).toContain('id="daemon-include-container-mounts" type="checkbox" role="switch"');
    expect(html).toContain("Include container mounts");
    expect(app).toContain('daemonIncludeContainerMounts: document.querySelector("#daemon-include-container-mounts")');
    expect(app).toContain("includeContainerMounts");
  });
});
