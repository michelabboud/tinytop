import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import {
  MIN_STALE_SAMPLE_AGE_MS,
  STALE_SAMPLE_POLL_MULTIPLIER,
  evaluateSampleStaleness,
} from "../agent/assets/dashboard/ladder-rules.js";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");
const styles = readFileSync("agent/assets/dashboard/styles.css", "utf8");

describe("sampler staleness detection and banner", () => {
  test("a fresh sample produces no staleness banner", () => {
    const now = 1_700_000_000_000;
    const verdict = evaluateSampleStaleness(
      {
        timestamp: new Date(now - 1_200).toISOString(),
        sampler: {
          lastSampleAtMs: now - 1_200,
          pollIntervalMs: 1_500,
          lastTickDurationMs: 18,
          lastMaintenanceDurationMs: 42,
          lagMs: 0,
        },
      },
      1_500,
      now,
    );
    expect(verdict.stale).toBe(false);
    expect(verdict.message).toBe("");
    expect(verdict.thresholdMs).toBe(Math.max(MIN_STALE_SAMPLE_AGE_MS, 1_500 * STALE_SAMPLE_POLL_MULTIPLIER));
  });

  test("a sample older than a few poll intervals surfaces age, tick duration, and maintenance duration", () => {
    const now = 1_700_000_000_000;
    const verdict = evaluateSampleStaleness(
      {
        timestamp: new Date(now - 480_000).toISOString(),
        sampler: {
          lastSampleAtMs: now - 480_000,
          pollIntervalMs: 1_500,
          lastTickDurationMs: 320,
          lastMaintenanceDurationMs: 1_950,
          lagMs: 478_500,
        },
      },
      1_500,
      now,
    );
    expect(verdict.stale).toBe(true);
    expect(verdict.ageMs).toBe(480_000);
    expect(verdict.lagMs).toBe(478_500);
    expect(verdict.message).toContain("480s old");
    expect(verdict.message).toContain("1.5s");
    expect(verdict.message).toContain("Last tick: 320 ms.");
    expect(verdict.message).toContain("Last maintenance: 1950 ms.");
  });

  test("falls back to snapshot.timestamp when sampler metadata is absent (legacy Bun or older daemon)", () => {
    const now = 1_700_000_000_000;
    const verdict = evaluateSampleStaleness(
      { timestamp: new Date(now - 30_000).toISOString() },
      1_500,
      now,
    );
    expect(verdict.stale).toBe(true);
    expect(verdict.message).toContain("30s old");
    expect(verdict.message).not.toContain("Last tick:");
  });

  test("scales threshold with longer poll intervals", () => {
    const now = 1_700_000_000_000;
    const withinThreshold = evaluateSampleStaleness(
      { timestamp: new Date(now - 25_000).toISOString(), sampler: { lastSampleAtMs: now - 25_000, pollIntervalMs: 10_000 } },
      10_000,
      now,
    );
    expect(withinThreshold.stale).toBe(false);

    const pastThreshold = evaluateSampleStaleness(
      { timestamp: new Date(now - 35_000).toISOString(), sampler: { lastSampleAtMs: now - 35_000, pollIntervalMs: 10_000 } },
      10_000,
      now,
    );
    expect(pastThreshold.stale).toBe(true);
  });

  test("dashboard markup, CSS [hidden] rule, and app.js wire the staleness banner", () => {
    expect(html).toContain('<div class="staleness-banner" id="staleness-banner" role="alert" hidden></div>');
    expect(styles).toContain(".staleness-banner[hidden]");
    expect(app).toContain('stalenessBanner: document.querySelector("#staleness-banner")');
    expect(app).toContain("function renderStalenessBanner");
    expect(app).toContain("evaluateSampleStaleness");
  });
});
