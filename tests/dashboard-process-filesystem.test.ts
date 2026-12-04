import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");

describe("dashboard process and filesystem controls", () => {
  test("renders process search, density, sortable headers, and details dialog", () => {
    expect(html).toContain('id="process-search"');
    expect(html).toContain('id="process-density"');
    expect(html).toContain('data-process-sort="pid"');
    expect(html).toContain('data-process-sort="cpu"');
    expect(html).toContain('data-process-sort="memory"');
    expect(html).toContain('data-process-sort="rss"');
    expect(html).toContain('data-process-sort="swap"');
    expect(html).toContain('data-process-sort="gpu"');
    expect(html).toContain('id="process-detail-dialog"');
    expect(html).toContain('id="process-detail-title"');
    expect(html).toContain('id="process-detail-command"');
    expect(html).toContain('id="process-detail-redacted-command"');
    expect(html).toContain('id="copy-process-command-button"');
    expect(html).toContain('id="process-detail-trend"');
    expect(html).toContain("Parent PID");
    expect(html).toContain("Started");
  });

  test("renders filesystem system-toggle and root filesystem card", () => {
    expect(html).toContain('id="filesystem-show-system"');
    expect(html).toContain('id="filesystem-captured-at"');
    expect(html).toContain('id="root-filesystem-card"');
    expect(html).toContain('id="root-filesystem-name"');
    expect(html).toContain('id="root-filesystem-usage"');
  });

  test("persists process and filesystem browser preferences locally", () => {
    expect(app).toContain("processSearch: document.querySelector(\"#process-search\")");
    expect(app).toContain("processDensity: document.querySelector(\"#process-density\")");
    expect(app).toContain("processSortButtons: Array.from(document.querySelectorAll(\"[data-process-sort]\"))");
    expect(app).toContain("filesystemShowSystem: document.querySelector(\"#filesystem-show-system\")");
    expect(app).toContain("filesystemCapturedAt: document.querySelector(\"#filesystem-captured-at\")");
    expect(app).toContain("function sortProcesses");
    expect(app).toContain("function processTrendForPid");
    expect(app).toContain("function redactCommandText");
    expect(app).toContain("function copyProcessCommand");
    expect(app).toContain("function filterFilesystems");
    expect(app).toContain("function renderFilesystemFreshness");
    expect(app).toContain("tinytop.processFilter");
    expect(app).toContain("tinytop.processSort");
    expect(app).toContain("tinytop.processView");
    expect(app).toContain("tinytop.filesystemShowSystem");
  });
});
