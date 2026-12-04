import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isSystemFilesystem, partitionFilesystems } from "../agent/assets/dashboard/ladder-rules.js";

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
