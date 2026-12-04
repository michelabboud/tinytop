import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");
const styles = readFileSync("agent/assets/dashboard/styles.css", "utf8");

describe("dashboard operator alert strip", () => {
  test("renders a status strip for current operator state", () => {
    expect(html).toContain('id="operator-status"');
    expect(html).toContain('id="operator-detail-button"');
    expect(html).toContain('id="operator-state"');
    expect(html).toContain('id="operator-summary"');
    expect(html).toContain('id="operator-age"');
    expect(html).toContain('id="operator-offender"');
    expect(html).toContain('aria-live="polite"');
    expect(html).toContain('id="operator-detail-dialog"');
    expect(html).toContain('id="operator-detail-body"');
  });

  test("computes status from daemon thresholds and applies status attributes", () => {
    expect(app).toContain("operatorStatus: document.querySelector(\"#operator-status\")");
    expect(app).toContain("operatorDetailButton: document.querySelector(\"#operator-detail-button\")");
    expect(app).toContain("operatorDetailDialog: document.querySelector(\"#operator-detail-dialog\")");
    expect(app).toContain("operatorState: document.querySelector(\"#operator-state\")");
    expect(app).toContain("operatorAge: document.querySelector(\"#operator-age\")");
    expect(app).toContain("function computeSnapshotStatus(snapshot");
    expect(app).toContain("function renderOperatorStatus(snapshot");
    expect(app).toContain("function renderOperatorDetail");
    expect(app).toContain("function openOperatorDetailDrawer");
    expect(app).toContain("recentTrend");
    expect(app).toContain("changed recently");
    expect(app).toContain("data-status");
    expect(app).toContain("loadCritical");
    expect(app).toContain("pressureCritical");
  });

  test("makes warning, critical, and stale operator states visually obvious", () => {
    expect(styles).toContain('.operator-status[data-status="healthy"]');
    expect(styles).toContain('.operator-status[data-status="warning"]');
    expect(styles).toContain('.operator-status[data-status="critical"]');
    expect(styles).toContain('.operator-status[data-status="stale"]');
    expect(styles).toContain('.operator-status[data-status="critical"] > div');
    expect(styles).toContain('.operator-status[data-status="critical"] #operator-state');
    expect(styles).toContain("box-shadow");
  });
});
