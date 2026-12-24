import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import {
  exportCapabilityFrom,
  modeCapabilityFrom,
  settingsPutPayload,
  validateExportSettings,
  validateRuntimeMode,
} from "../agent/assets/dashboard/ladder-rules.js";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");

function validExport(overrides: Record<string, unknown> = {}) {
  return {
    enabled: false,
    intervalSec: 300,
    windowSec: 300,
    format: "jsonl",
    compression: "gzip",
    destination: "local",
    localDir: "",
    prefix: "tinytop",
    s3Endpoint: "",
    s3Region: "us-east-1",
    s3Bucket: "",
    s3AccessKeyEnv: "TINYTOP_S3_ACCESS_KEY_ID",
    s3SigningKeyEnv: "TINYTOP_S3_SECRET_ACCESS_KEY",
    s3PathStyle: true,
    azureAccount: "",
    azureContainer: "",
    azureSasEnv: "TINYTOP_AZURE_BLOB_SAS",
    scpTarget: "",
    scpPort: 22,
    scpIdentityFile: "",
    ...overrides,
  };
}

describe("GUI File & Remote Auto-Export + Runtime Mode settings", () => {
  test("validates default disabled export block and runtime modes", () => {
    expect(validateExportSettings(validExport())).toEqual([]);
    for (const mode of ["full", "dashboard-only", "api-only", "headless"]) {
      expect(validateRuntimeMode(mode)).toEqual([]);
    }
    expect(validateRuntimeMode("bogus").length).toBe(1);
  });

  test("validates S3, Azure, Local, and SCP requirements and rejects credentials in URLs", () => {
    expect(
      validateExportSettings(validExport({ enabled: true, destination: "s3" })).length,
    ).toBeGreaterThan(0);

    expect(
      validateExportSettings(
        validExport({
          enabled: true,
          destination: "s3",
          s3Endpoint: "https://user:pass@s3.example.com",
          s3Bucket: "metrics",
          s3Region: "us-east-1",
        }),
      ),
    ).toContain("export.s3Endpoint must be an http:// or https:// URL with a host and without credentials");

    expect(
      validateExportSettings(
        validExport({
          enabled: true,
          destination: "s3",
          s3Endpoint: "https://s3.us-east-1.amazonaws.com",
          s3Bucket: "my-bucket",
          s3Region: "us-east-1",
        }),
      ),
    ).toEqual([]);

    expect(
      validateExportSettings(
        validExport({
          enabled: true,
          destination: "azure",
          azureAccount: "myaccount",
          azureContainer: "tinytop",
        }),
      ),
    ).toEqual([]);

    expect(
      validateExportSettings(
        validExport({
          enabled: true,
          destination: "scp",
          scpTarget: "-oProxyCommand=bad:path",
        }),
      ).length,
    ).toBeGreaterThan(0);
  });

  test("credential variables must carry the TINYTOP_ prefix", () => {
    for (const key of ["s3AccessKeyEnv", "s3SigningKeyEnv", "azureSasEnv"]) {
      expect(validateExportSettings(validExport({ [key]: "OTHER_APP_TOKEN" }))).toEqual([
        `export.${key} must match ^TINYTOP_[A-Z0-9_]+$`,
      ]);
      expect(validateExportSettings(validExport({ [key]: "TINYTOP_BACKUP_KEY" }))).toEqual([]);
    }
  });

  test("capabilities and PUT payload gate mode and export cleanly", () => {
    expect(exportCapabilityFrom({ export: {} })).toBe(true);
    expect(exportCapabilityFrom({})).toBe(false);
    expect(modeCapabilityFrom({ mode: "full" })).toBe(true);
    expect(modeCapabilityFrom({})).toBe(false);

    const omitted = settingsPutPayload(
      { mode: "full", export: validExport() },
      false,
      false,
      false,
      false,
      false,
      false,
      false,
    );
    expect(omitted.export).toBeUndefined();
    expect(omitted.mode).toBeUndefined();

    const included = settingsPutPayload(
      { mode: "headless", export: validExport() },
      false,
      false,
      false,
      false,
      false,
      true,
      true,
    );
    expect(included.mode).toBe("headless");
    expect(included.export).toBeDefined();
  });

  test("GUI markup and app.js wire every CLI/SQLite mode and S3/Azure/SCP/Local export setting", () => {
    for (const id of [
      "daemon-mode",
      "export-settings-group",
      "daemon-export-enabled",
      "daemon-export-destination",
      "daemon-export-format",
      "daemon-export-compression",
      "daemon-export-interval-sec",
      "daemon-export-window-sec",
      "daemon-export-prefix",
      "daemon-export-local-dir",
      "daemon-export-s3-endpoint",
      "daemon-export-s3-region",
      "daemon-export-s3-bucket",
      "daemon-export-s3-access-key-env",
      "daemon-export-s3-signing-key-env",
      "daemon-export-s3-path-style",
      "daemon-export-azure-account",
      "daemon-export-azure-container",
      "daemon-export-azure-sas-env",
      "daemon-export-scp-target",
      "daemon-export-scp-port",
      "daemon-export-scp-identity-file",
      "export-test-button",
      "export-test-status",
    ]) {
      expect(html, `missing #${id} in index.html`).toContain(`id="${id}"`);
    }
    expect(app).toContain('apiPath("/api/export/test")');
    expect(app).toContain("syncExportDestinationVisibility()");
  });
});
