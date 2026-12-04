import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  describeImportPlan,
  describeIoSummary,
  formatRateBytesPerSec,
  isValidImportPlan,
} from "../agent/assets/dashboard/ladder-rules.js";

const INDEX_HTML = readFileSync(
  join(import.meta.dirname, "../agent/assets/dashboard/index.html"),
  "utf8",
);

describe("dashboard Disk I/O and Network I/O helpers (Track 3A)", () => {
  test("formatRateBytesPerSec formats zero, bytes, KiB, MiB, GiB, and invalid inputs", () => {
    expect(formatRateBytesPerSec(0)).toBe("0 B/s");
    expect(formatRateBytesPerSec(512)).toBe("512 B/s");
    expect(formatRateBytesPerSec(2_048)).toBe("2.0 KiB/s");
    expect(formatRateBytesPerSec(15 * 1024 * 1024)).toBe("15 MiB/s");
    expect(formatRateBytesPerSec(2.5 * 1024 * 1024 * 1024)).toBe("2.5 GiB/s");
    expect(formatRateBytesPerSec(-1)).toBe("—");
    expect(formatRateBytesPerSec(Number.NaN)).toBe("—");
  });

  test("describeIoSummary formats populated diskIo and networkIo snapshots", () => {
    const summary = describeIoSummary({
      diskIo: {
        readBytesPerSec: 12 * 1024 * 1024,
        writeBytesPerSec: 4 * 1024 * 1024,
        readIops: 80.2,
        writeIops: 40.3,
      },
      networkIo: {
        rxBytesPerSec: 512 * 1024,
        txBytesPerSec: 256 * 1024,
        rxPacketsPerSec: 400,
        txPacketsPerSec: 200,
      },
    });

    expect(summary.diskValue).toBe("16 MiB/s");
    expect(summary.diskDetail).toBe("R 12 MiB/s · W 4.0 MiB/s · 121 IOPS");
    expect(summary.networkValue).toBe("768 KiB/s");
    expect(summary.networkDetail).toBe("RX 512 KiB/s · TX 256 KiB/s · 600 pkt/s");
  });

  test("describeIoSummary degrades gracefully when diskIo or networkIo are absent", () => {
    const summary = describeIoSummary({});
    expect(summary.diskValue).toBe("—");
    expect(summary.diskDetail).toBe("No disk I/O data");
    expect(summary.networkValue).toBe("—");
    expect(summary.networkDetail).toBe("No network I/O data");
  });

  test("index.html exposes Disk I/O and Network I/O summary tiles", () => {
    expect(INDEX_HTML).toContain('id="disk-io-value"');
    expect(INDEX_HTML).toContain('id="disk-io-detail"');
    expect(INDEX_HTML).toContain('id="network-io-value"');
    expect(INDEX_HTML).toContain('id="network-io-detail"');
  });

  test("import plan validation and description support ioSampleRows and netSampleRows", () => {
    const plan = {
      valid: true,
      changedKeys: ["retentionLadder"],
      warnings: [],
      wouldDelete: {
        l1Rows: 10,
        l2Buckets: 0,
        l3Buckets: 0,
        l4Buckets: 0,
        processFastRows: 0,
        ioSampleRows: 14,
        netSampleRows: 9,
      },
    };
    expect(isValidImportPlan(plan)).toBe(true);
    const lines = describeImportPlan(plan, {}, {});
    expect(lines).toContain("14 disk I/O rows deleted");
    expect(lines).toContain("9 network I/O rows deleted");
  });
});
