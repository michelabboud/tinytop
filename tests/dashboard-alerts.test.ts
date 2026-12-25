import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import {
  alertsCapabilityFrom,
  describeAlertStatus,
  describeOtelCoverage,
  settingsPutPayload,
  validateAlertSettings,
} from "../agent/assets/dashboard/ladder-rules.js";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");

const valid = {
  enabled: true,
  webhookUrl: "http://127.0.0.1:8080/tinytop",
  headersEnvVar: "TINYTOP_ALERT_WEBHOOK_HEADERS",
  consecutiveTicks: 3,
  cooldownSec: 300,
  notifyRecovery: true,
};

describe("webhook alert settings (Track 3C, ADR 0041)", () => {
  test("defaults with alerts off validate without a URL", () => {
    expect(validateAlertSettings({ ...valid, enabled: false, webhookUrl: "" })).toEqual([]);
  });

  test("an enabled block needs a valid http(s) URL without credentials", () => {
    expect(validateAlertSettings(valid)).toEqual([]);
    for (const bad of ["", "ftp://x/y", "http://u:p@host/h", "http:///nohost", "http://h/a b"]) {
      expect(validateAlertSettings({ ...valid, webhookUrl: bad })[0]).toContain("alerts.webhookUrl");
    }
  });

  test("a URL typed while disabled is still validated", () => {
    expect(validateAlertSettings({ ...valid, enabled: false, webhookUrl: "nope" })[0]).toContain(
      "alerts.webhookUrl",
    );
  });

  test("env var name, tick and cooldown bounds mirror the daemon", () => {
    for (const headersEnvVar of ["lower", "OTHER_APP_TOKEN", "TINYTOP_"]) {
      expect(validateAlertSettings({ ...valid, headersEnvVar })).toEqual([
        "alerts.headersEnvVar must match ^TINYTOP_[A-Z0-9_]+$",
      ]);
    }
    expect(validateAlertSettings({ ...valid, consecutiveTicks: 0 })[0]).toContain("between 1 and 60");
    expect(validateAlertSettings({ ...valid, consecutiveTicks: 61 })[0]).toContain("between 1 and 60");
    expect(validateAlertSettings({ ...valid, cooldownSec: 29 })[0]).toContain("between 30 and 86400");
    expect(validateAlertSettings({ ...valid, cooldownSec: 86_401 })[0]).toContain("between 30 and 86400");
  });

  test("the disk and temperature switches must be on or off", () => {
    expect(validateAlertSettings({ ...valid, disks: false, temperature: true })).toEqual([]);
    // A document saved by an earlier version has neither; the daemon fills them in.
    expect(validateAlertSettings(valid)).toEqual([]);
    expect(validateAlertSettings({ ...valid, disks: "yes" })).toEqual(["alerts.disks must be true or false"]);
    expect(validateAlertSettings({ ...valid, temperature: 1 })).toEqual(["alerts.temperature must be true or false"]);
  });

  test("the dialog starts from the daemon's defaults for both switches", () => {
    const defaults = /\n  alerts: \{([^}]*)\}/u.exec(app)?.[1] ?? "";
    expect(defaults).toContain("disks: true");
    expect(defaults).toContain("temperature: false");
  });

  test("capability follows the presence of an alerts object", () => {
    expect(alertsCapabilityFrom({ alerts: valid })).toBe(true);
    expect(alertsCapabilityFrom({})).toBe(false);
    expect(alertsCapabilityFrom({ alerts: [] })).toBe(false);
    expect(alertsCapabilityFrom(null)).toBe(false);
  });

  test("the PUT payload omits alerts on a runtime that does not support them", () => {
    expect(settingsPutPayload({ alerts: valid }, true, true, true, false)).not.toHaveProperty("alerts");
    expect(settingsPutPayload({ alerts: valid }, true, true, true, true).alerts).toEqual(valid);
    expect(settingsPutPayload({ alerts: valid }, true, true, true)).not.toHaveProperty("alerts");
  });

  test("status text shows the redacted target and surfaces a recent failure", () => {
    expect(describeAlertStatus(undefined)).toBe("");
    expect(describeAlertStatus({ enabled: false })).toBe("Alerts — off");
    const text = describeAlertStatus({
      enabled: true,
      webhookTarget: "http://127.0.0.1:8080",
      consecutiveTicks: 3,
      cooldownSec: 300,
      sentCount: 2,
      failureCount: 1,
      lastSentMs: 1_000,
      lastFailureMs: 2_000,
      lastError: "webhook returned HTTP 500",
    });
    expect(text).toContain("http://127.0.0.1:8080");
    expect(text).toContain("sent 2");
    expect(text).toContain("failures 1");
    expect(text).toContain("last error: webhook returned HTTP 500");
    expect(text).not.toContain("/tinytop");
    expect(
      describeAlertStatus({ enabled: true, headersNote: "TINYTOP_ALERT_WEBHOOK_HEADERS is not set" }),
    ).toContain("TINYTOP_ALERT_WEBHOOK_HEADERS is not set");
    expect(
      describeOtelCoverage({ enabled: true, headersNote: "TINYTOP_OTEL_HEADERS is not set" }),
    ).toContain("TINYTOP_OTEL_HEADERS is not set");
  });

  test("the Thresholds panel carries every alert control, help text and a test button", () => {
    for (const id of [
      "alerts-settings-group",
      "daemon-alerts-enabled",
      "daemon-alerts-webhook-url",
      "daemon-alerts-headers-env-var",
      "daemon-alerts-consecutive-ticks",
      "daemon-alerts-cooldown-sec",
      "daemon-alerts-notify-recovery",
      "daemon-alerts-disks",
      "daemon-alerts-temperature",
      "alerts-test-button",
      "alerts-test-status",
      "help-general-alerts",
    ]) {
      expect(html).toContain(`id="${id}"`);
    }
    expect(html).toMatch(/id="alerts-settings-group" hidden/u);
    // The secret never has a field: only the NAME of the variable that holds it.
    expect(html).not.toMatch(/daemon-alerts-[a-z-]*(secret|token|password)/u);
  });

  test("the test button posts to the daemon and never sends form values", () => {
    expect(app).toContain('settingsFetch(apiPath("/api/alerts/test"), { method: "POST"');
    expect(app).toContain("describeAlertStatus(alerts)");
  });
});
