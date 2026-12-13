import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";

const workflow = readFileSync(".github/workflows/macos-qa.yml", "utf8");

describe("macOS full QA workflow", () => {
  test("runs on Apple Silicon and Intel runners, on demand, weekly and on relevant PRs", () => {
    expect(workflow).toContain("workflow_dispatch:");
    expect(workflow).toContain("schedule:");
    expect(workflow).toContain("pull_request:");
    expect(workflow).toContain("runner: macos-15\n");
    expect(workflow).toContain("runner: macos-15-intel");
    expect(workflow).toContain("release_tag:");
  });

  test("covers the whole Rust workspace, runtime, launchd, export and UI screens", () => {
    for (const needle of [
      "cargo clippy",
      "cargo test --manifest-path agent/Cargo.toml --workspace",
      "scripts/ci-runtime-qa.py",
      "plutil -lint",
      "service install --no-start --headless",
      "scripts/macos-export-qa.py",
      "scripts/macos-ui-qa.mjs",
      "actions/checkout@v7",
      "actions/setup-node@v7",
      'node-version: "lts/*"',
      "npx playwright install chromium",
      "actions/upload-artifact@v7",
      "shasum -a 256 -c",
    ]) {
      expect(workflow, needle).toContain(needle);
    }
    expect(workflow).not.toContain("@v4");
  });

  test("needs no secrets and does not write to the repository", () => {
    expect(workflow).toContain("contents: read");
    expect(workflow).not.toContain("secrets.");
  });

  test("QA scripts exist and exercise S3, Azure, SCP, headless and every settings tab", () => {
    const exportQa = readFileSync("scripts/macos-export-qa.py", "utf8");
    for (const needle of ["AWS4-HMAC-SHA256", "x-ms-blob-type", "BatchMode=yes", "headless", "SIGTERM", "qa-secret-never-stored"]) {
      expect(exportQa, needle).toContain(needle);
    }
    const uiQa = readFileSync("scripts/macos-ui-qa.mjs", "utf8");
    for (const needle of ["data-theme-option", "?view=${layout}", "daemon-export-s3-endpoint", "export-test-button", "daemon-mode", "data-settings-subtab"]) {
      expect(uiQa, needle).toContain(needle);
    }
  });
});
