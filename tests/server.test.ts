import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { __testing, createFetchHandler } from "../src/server";
import { DEFAULT_DASHBOARD_SETTINGS, normalizeDashboardSettings } from "../src/settings";
import type { SystemSnapshot } from "../src/collector";
import { createCollectorFetchHandler } from "../legacy/bun-collector";
import { makeSnapshot } from "./fixtures";

const productVersion = readFileSync("VERSION", "utf8").trim();

const snapshot: SystemSnapshot = {
  timestamp: "2026-06-24T12:00:00.000Z",
  identity: {
    hostname: "devbox",
    platform: "linux",
    arch: "x64",
    distro: "Ubuntu 24.04.2 LTS",
    kernel: "5.15.167.4-microsoft-standard-WSL2",
    runtime: {
      kind: "WSL",
      confidence: "high",
      reason: "kernel release/version contains Microsoft WSL markers",
    },
    uptimeSeconds: 123,
  },
  cpu: {
    usagePercent: 42,
    cores: 8,
    times: {
      user: 1,
      nice: 0,
      system: 1,
      idle: 8,
      iowait: 0,
      irq: 0,
      softirq: 0,
      steal: 0,
      guest: 0,
      guestNice: 0,
      total: 10,
      idleTotal: 8,
    },
  },
  memory: {
    totalBytes: 100,
    availableBytes: 40,
    usedBytes: 60,
    usedPercent: 60,
  },
  swap: {
    totalBytes: 100,
    freeBytes: 75,
    usedBytes: 25,
    usedPercent: 25,
  },
  load: {
    one: 1,
    five: 2,
    fifteen: 3,
    runnable: 1,
    totalThreads: 100,
    lastPid: 999,
  },
  pressure: {
    cpu: {},
    memory: {},
    io: {},
  },
  filesystems: [],
  processes: [],
};

describe("createFetchHandler", () => {
  test("accepts 90d and rejects unsupported default history windows", () => {
    expect(
      normalizeDashboardSettings({
        ...DEFAULT_DASHBOARD_SETTINGS,
        defaultHistoryWindow: "90d",
      }).defaultHistoryWindow,
    ).toBe("90d");
    expect(() =>
      normalizeDashboardSettings({
        ...DEFAULT_DASHBOARD_SETTINGS,
        defaultHistoryWindow: "2d",
      }),
    ).toThrow("defaultHistoryWindow is invalid");
  });

  test("responds to health checks", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const response = await handler(new Request("http://127.0.0.1:4274/health"));
    const body = await response.json();

    expect(response.status).toBe(200);
    expect(body.status).toBe("ok");
    expect(body.daemon.os).toBe(process.platform);
    expect(body.daemon.install.workingDirectory).toBe(process.cwd());
  });

  test("serves legacy dashboard version metadata", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      writerFetch: async (pathnameWithSearch) => {
        if (pathnameWithSearch === "/version") {
          return Response.json({
            version: productVersion,
            runtime: "legacy-bun",
            component: "collector",
            dashboard: "none",
          });
        }
        return new Response("not found", { status: 404 });
      },
    });

    const response = await handler(new Request("http://127.0.0.1:4274/api/version"));
    const body = await response.json();

    expect(response.status).toBe(200);
    expect(body.version).toBe(productVersion);
    expect(body.runtime).toBe("legacy-bun");
    expect(body.component).toBe("dashboard");
    expect(body.dashboard).toBe("legacy");
    expect(body.capabilities).toEqual(["snapshot", "history", "embed"]);
    expect(body.collector.component).toBe("collector");
    expect(body.daemon.os).toBe(process.platform);
    expect(body.daemon.storage.sqlitePath).toContain("history.sqlite");
  });

  test("serves embeddable dashboard with configurable frame ancestors", async () => {
    const previous = process.env.TINYTOP_EMBED_FRAME_ANCESTORS;
    // A bell (0x07) control char: illegal in an HTTP header value, so both runtimes
    // must fail closed to 'self' rather than emit or drop the CSP header (D2).
    process.env.TINYTOP_EMBED_FRAME_ANCESTORS = `'self'${String.fromCharCode(7)}evil.example.com`;

    try {
      const handler = createFetchHandler({
        publicDir: "agent/assets/dashboard",
        collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
      });

      const response = await handler(new Request("http://127.0.0.1:4274/embed"));

      expect(response.status).toBe(200);
      expect(response.headers.get("content-security-policy")).toBe("frame-ancestors 'self'");
    } finally {
      if (previous === undefined) {
        delete process.env.TINYTOP_EMBED_FRAME_ANCESTORS;
      } else {
        process.env.TINYTOP_EMBED_FRAME_ANCESTORS = previous;
      }
    }
  });

  test("serves legacy dashboard settings metadata", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const defaultResponse = await handler(new Request("http://127.0.0.1:4274/api/settings"));
    const defaults = await defaultResponse.json();

    expect(defaultResponse.status).toBe(200);
    expect(defaults.defaultTheme).toBe("midnight");
    expect(defaults.pollIntervalMs).toBe(1500);
    expect(defaults.thresholds.cpuCritical).toBe(95);
    expect(defaults.thresholds.loadWarn).toBe(80);
    expect(defaults.thresholds.pressureCritical).toBe(25);

    const updateResponse = await handler(
      new Request("http://127.0.0.1:4274/api/settings", {
        method: "PUT",
        body: JSON.stringify({
          ...defaults,
          defaultTheme: "aurora",
          defaultGraphMode: "heatmap",
          pollIntervalMs: 3000,
          thresholds: {
            ...defaults.thresholds,
            cpuWarn: 70,
            cpuCritical: 90,
            loadWarn: 75,
            loadCritical: 95,
          },
        }),
      }),
    );
    const updated = await updateResponse.json();

    expect(updateResponse.status).toBe(200);
    expect(updated.defaultTheme).toBe("aurora");
    expect(updated.defaultGraphMode).toBe("heatmap");
    expect(updated.pollIntervalMs).toBe(3000);
    expect(updated.thresholds.cpuWarn).toBe(70);
    expect(updated.thresholds.cpuCritical).toBe(90);
    expect(updated.thresholds.loadWarn).toBe(75);
    expect(updated.thresholds.loadCritical).toBe(95);
  });

  test("serves the live snapshot JSON API", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const response = await handler(new Request("http://127.0.0.1:4274/api/snapshot"));
    const body = await response.json();

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toContain("application/json");
    expect(body.identity.runtime.kind).toBe("WSL");
    expect(body.cpu.usagePercent).toBe(42);
  });

  test("serves persisted history samples for dashboard hydration", async () => {
    const persisted = makeSnapshot({ timestamp: "2026-06-24T12:00:01.500Z" });
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
      readHistory: async () => [{ capturedAtMs: Date.parse(persisted.timestamp), snapshot: persisted }],
    });

    const response = await handler(new Request("http://127.0.0.1:4274/api/history?limit=20&window_seconds=300"));
    const body = await response.json();

    expect(response.status).toBe(200);
    expect(body.samples).toHaveLength(1);
    expect(body.samples[0].capturedAtMs).toBe(Date.parse(persisted.timestamp));
    expect(body.samples[0].snapshot.timestamp).toBe(persisted.timestamp);
  });

  test("serves the local ECharts browser bundle", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const response = await handler(new Request("http://127.0.0.1:4274/vendor/echarts.min.js"));
    const body = await response.text();

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toContain("text/javascript");
    expect(body).toContain("echarts");
  });

  test("returns 404 for unknown API routes", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const response = await handler(new Request("http://127.0.0.1:4274/api/nope"));

    expect(response.status).toBe(404);
    expect(await response.json()).toEqual({ error: "API route not found" });
  });

  test("serves /favicon.svg as image/svg+xml (B10)", async () => {
    const publicDir = new URL("../agent/assets/dashboard", import.meta.url).pathname;
    const handler = createFetchHandler({
      publicDir,
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const response = await handler(new Request("http://127.0.0.1:4274/favicon.svg"));
    const body = await response.text();

    expect(response.status).toBe(200);
    expect(response.headers.get("content-type")).toContain("image/svg+xml");
    expect(body).toContain("<svg");
  });

  test("returns JSON 404 for unknown static paths, JSON 405 for unsupported methods, and JSON 413 for oversized settings bodies", async () => {
    const handler = createFetchHandler({
      publicDir: "/missing",
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const notFound = await handler(new Request("http://127.0.0.1:4274/does-not-exist"));
    expect(notFound.status).toBe(404);
    expect(await notFound.json()).toEqual({ error: "Not found" });

    const wrongMethod = await handler(new Request("http://127.0.0.1:4274/api/settings", { method: "DELETE" }));
    expect(wrongMethod.status).toBe(405);
    expect(await wrongMethod.json()).toHaveProperty("error");

    const oversized = JSON.stringify({ pad: "x".repeat(300 * 1024) });
    const tooLarge = await handler(
      new Request("http://127.0.0.1:4274/api/settings", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: oversized,
      }),
    );
    expect(tooLarge.status).toBe(413);
    expect(await tooLarge.json()).toHaveProperty("error");
  });
});

describe("fetchWriterWithRetry", () => {
  test("times out a stalled writer attempt instead of hanging", async () => {
    // A server that accepts the connection but never responds — the exact stall
    // an AbortSignal.timeout must break (M3).
    const server = Bun.serve({ port: 0, fetch: () => new Promise<Response>(() => {}) });

    try {
      const baseUrl = `http://127.0.0.1:${server.port}`;
      const started = Date.now();
      let threw = false;
      try {
        await __testing.fetchWriterWithRetry(baseUrl, "/version", {
          attempts: 2,
          retryDelayMs: 5,
          timeoutMs: 40,
        });
      } catch {
        threw = true;
      }
      const elapsed = Date.now() - started;

      expect(threw).toBe(true);
      // Each attempt waited for its ~40ms timeout rather than returning instantly.
      expect(elapsed).toBeGreaterThanOrEqual(40);
      expect(elapsed).toBeLessThan(5000);
    } finally {
      server.stop(true);
    }
  });
});

describe("createCollectorFetchHandler", () => {
  test("serves legacy collector version metadata", async () => {
    const handler = createCollectorFetchHandler({
      store: {
        insertSnapshot: (nextSnapshot) => ({ capturedAtMs: Date.parse(nextSnapshot.timestamp), snapshot: nextSnapshot }),
        latestSnapshot: () => null,
        readHistory: () => [],
        close: () => {},
      },
      collect: async () => ({ snapshot, currentProcStatText: "cpu 1 0 1 8" }),
    });

    const response = await handler(new Request("http://127.0.0.1:4276/version"));
    const body = await response.json();

    expect(response.status).toBe(200);
    expect(body.version).toBe(productVersion);
    expect(body.runtime).toBe("legacy-bun");
    expect(body.component).toBe("collector");
    expect(body.dashboard).toBe("none");
  });
});
