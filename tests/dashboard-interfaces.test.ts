import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import {
  interfacesCapabilityFrom,
  settingsPutPayload,
} from "../agent/assets/dashboard/ladder-rules.js";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");

describe("interface & API settings (MCP + dashboard-only External API)", () => {
  test("capability follows presence of an interfaces object", () => {
    expect(interfacesCapabilityFrom(null)).toBe(false);
    expect(interfacesCapabilityFrom({})).toBe(false);
    expect(interfacesCapabilityFrom({ interfaces: [] })).toBe(false);
    expect(interfacesCapabilityFrom({ interfaces: { mcpEnabled: true, externalApiEnabled: true } })).toBe(true);
  });

  test("PUT payload includes interfaces only when capability is present", () => {
    const base = {
      interfaces: { mcpEnabled: false, externalApiEnabled: false },
    };
    expect(settingsPutPayload(base, false, false, false, false, false)).toEqual({});
    expect(settingsPutPayload(base, false, false, false, false, true)).toEqual({
      interfaces: { mcpEnabled: false, externalApiEnabled: false },
    });
  });

  test("General -> Daemon panel exposes MCP and External API switches with help text", () => {
    expect(html).toContain('id="interfaces-settings-group"');
    expect(html).toContain('id="daemon-interfaces-mcp-enabled"');
    expect(html).toContain('id="daemon-interfaces-external-api-enabled"');
    expect(html).toContain('id="help-general-interfaces"');
    expect(html).toContain('id="interfaces-status-line"');
  });

  test("dashboard attaches X-TinyTop-UI token header on local API requests", () => {
    expect(app).toContain('meta[name="tinytop-ui-token"]');
    expect(app).toContain('"X-TinyTop-UI"');
    expect(app).toContain("renderInterfacesCliNote");
  });

  test("settings toggle switches never match an unqualified input:read-only not-allowed cursor", () => {
    const styles = readFileSync("agent/assets/dashboard/styles.css", "utf8");
    expect(styles).not.toMatch(/\.settings-group\s+input:read-only\b/u);
    expect(styles).toMatch(/\.settings-group\s+input\[type="number"\]:read-only/u);
    expect(styles).toMatch(/\.settings-group\s+\.toggle-row\s*\{[^}]*cursor:\s*pointer/u);
  });
});
