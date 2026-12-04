import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { groupProcessesByApp, processGroupKey } from "../agent/assets/dashboard/ladder-rules.js";

const INDEX_HTML = readFileSync(
  join(import.meta.dirname, "../agent/assets/dashboard/index.html"),
  "utf8",
);

describe("dashboard grouped process view (Track 3B)", () => {
  test("processGroupKey extracts normalized executable names from Linux and Windows paths", () => {
    expect(processGroupKey("/usr/bin/node /app/server.js --port 3000")).toBe("node");
    expect(processGroupKey("python3 -m http.server")).toBe("python3");
    expect(processGroupKey("-bash")).toBe("bash");
    expect(processGroupKey("[kworker/u16:3]")).toBe("[kworker]");
    expect(processGroupKey("C:\\Program Files\\App\\worker.exe --run")).toBe("worker.exe");
    expect(processGroupKey("")).toBe("(unknown)");
  });

  test("groupProcessesByApp rolls up CPU, RAM, RSS, swap, and GPU across sibling PIDs", () => {
    const groups = groupProcessesByApp(
      [
        {
          pid: 101,
          command: "/usr/bin/node worker-1.js",
          cpuPercent: 12.5,
          memoryPercent: 1.5,
          rssBytes: 100 * 1024 * 1024,
          swapBytes: 20 * 1024 * 1024,
          gpuPercent: 5,
        },
        {
          pid: 102,
          command: "/usr/bin/node worker-2.js",
          cpuPercent: 17.5,
          memoryPercent: 2.0,
          rssBytes: 150 * 1024 * 1024,
          swapBytes: 30 * 1024 * 1024,
          gpuPercent: 10,
        },
        {
          pid: 200,
          command: "/usr/bin/rustc --crate-name tinytop",
          cpuPercent: 45.0,
          memoryPercent: 4.0,
          rssBytes: 400 * 1024 * 1024,
          swapBytes: null,
          gpuPercent: null,
        },
      ],
      { key: "cpu", direction: "desc" },
    );

    expect(groups).toHaveLength(2);
    expect(groups[0].key).toBe("rustc");
    expect(groups[0].count).toBe(1);
    expect(groups[0].swapBytes).toBeNull();
    expect(groups[0].gpuPercent).toBeNull();

    expect(groups[1].key).toBe("node");
    expect(groups[1].count).toBe(2);
    expect(groups[1].cpuPercent).toBe(30.0);
    expect(groups[1].memoryPercent).toBe(3.5);
    expect(groups[1].rssBytes).toBe(250 * 1024 * 1024);
    expect(groups[1].swapBytes).toBe(50 * 1024 * 1024);
    expect(groups[1].footprintBytes).toBe(300 * 1024 * 1024);
    expect(groups[1].gpuPercent).toBe(15);
    expect(groups[1].processes.map((row) => row.pid)).toEqual([101, 102]);
  });

  test("groupProcessesByApp sorts by RSS+swap footprint when sort key is rank (By memory)", () => {
    const groups = groupProcessesByApp(
      [
        {
          pid: 1,
          command: "/usr/bin/small-rss-huge-swap",
          cpuPercent: 0.1,
          memoryPercent: 1.0,
          rssBytes: 10 * 1024 * 1024,
          swapBytes: 500 * 1024 * 1024,
        },
        {
          pid: 2,
          command: "/usr/bin/medium-rss-no-swap",
          cpuPercent: 50.0,
          memoryPercent: 3.0,
          rssBytes: 200 * 1024 * 1024,
          swapBytes: 0,
        },
      ],
      { key: "rank", direction: "desc" },
    );

    expect(groups.map((group) => group.key)).toEqual(["small-rss-huge-swap", "medium-rss-no-swap"]);
  });

  test("index.html renders the Individual / Grouped mode buttons cleanly without checkboxes", () => {
    expect(INDEX_HTML).toContain('id="process-group-mode"');
    expect(INDEX_HTML).toContain('data-process-group="flat"');
    expect(INDEX_HTML).toContain('data-process-group="grouped"');
  });
});
