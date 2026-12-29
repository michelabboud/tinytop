import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";
import { createSettingsFetch, SETTINGS_TOKEN_HEADER } from "../agent/assets/dashboard/ladder-rules.js";

const app = readFileSync("agent/assets/dashboard/app.js", "utf8");
const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const code = app.slice(app.indexOf("function packwatchKey("), app.indexOf("elements.packwatchRefreshButton?.addEventListener"));

class Element {
  children: Element[] = [];
  dataset: Record<string, string> = {};
  attributes = new Map<string, string>();
  className = "";
  hidden = false;
  disabled = false;
  ownText = "";
  readonly tagName: string;
  constructor(tagName = "div") { this.tagName = tagName; }
  get textContent(): string { return this.ownText + this.children.map((child) => child.textContent).join(" "); }
  set textContent(value: string) { this.ownText = value; this.children = []; }
  set innerHTML(_value: string) { throw new Error("Health data must use textContent"); }
  append(...children: Element[]) { this.children.push(...children); }
  replaceChildren(...children: Element[]) { this.ownText = ""; this.children = children; }
  setAttribute(name: string, value: string) { this.attributes.set(name, value); }
}

function dashboard(send: (url: string, init: RequestInit) => Promise<Response> = async () => Response.json({})) {
  const elements = Object.fromEntries([
    "packwatchRefreshButton", "packwatchStatus", "packwatchContent", "packwatchSummary", "packwatchPolicy",
    "packwatchChecks", "packwatchChecksNote", "packwatchIncidents", "packwatchIncidentsNote",
    "packwatchTransitions", "packwatchTransitionsNote", "packwatchDelivery",
  ].map((name) => [name, new Element()]));
  const api = runInNewContext(`${code}\n({ renderPackwatch, refreshPackwatch });`, {
    elements,
    document: { createElement: (tag: string) => new Element(tag) },
    setText: (element: Element, text: string) => { element.textContent = text; },
    setHidden: (element: Element, hidden: boolean) => { element.hidden = hidden; },
    settingsFetch: send,
    apiPath: (path: string) => `/agent-prefix${path}`,
  });
  return { ...api, elements };
}

const peerId = "a".repeat(64);
const configured = {
  configuration: { profile: "combined", interval_seconds: 5, timeout_seconds: 2, failures: 3, recoveries: 2, alerts: true, mesh_enabled: true },
  running: true,
  peers: [{ id: peerId }],
  states: [{ key: "local/worker", state: "healthy", reason: "process_present", observed_at: 1_800_000_000, age_seconds: 2, consecutive_failures: 0, consecutive_recoveries: 2 }],
  incidents: [
    { key: "local/worker", state: "recovered", opened_at: 1_800_000_000, opening_reason: "process_missing", recovered_at: 1_800_000_020, recovery_reason: "process_present", transition_sequence: 2 },
    { key: `peer/${peerId}/ready`, state: "open", opened_at: 1_799_999_990, opening_reason: "http_timeout", transition_sequence: 1 },
  ],
  transitions: [{ key: "local/worker", transition: "recovered", reason: "process_present", observed_at: 1_800_000_020, sequence: 2 }, { key: "local/worker", transition: "opened", reason: "process_missing", observed_at: 1_800_000_000, sequence: 1 }],
  notifications: { pending: 1, delivered: 2, failed: 3, suppressed: 4, attempts: 5 },
};

describe("PackWatch private read-only health panel", () => {
  test("renders observer, freshness, incident priority, recovery and delivery counters", () => {
    const page = dashboard();
    page.renderPackwatch(configured);
    const nodes = page.elements;
    expect(nodes.packwatchSummary.textContent).toContain("Combined · Running · 1 paired peers");
    expect(nodes.packwatchPolicy.textContent).toContain("Open after 3 failures");
    expect(nodes.packwatchChecks.textContent).toContain("This agent / worker");
    expect(nodes.packwatchChecks.textContent).toContain("2s old at refresh");
    expect(nodes.packwatchIncidents.children[0].textContent).toContain(`Peer ${peerId} / ready`);
    expect(nodes.packwatchIncidents.children[0].textContent).toContain("open");
    expect(nodes.packwatchIncidents.children[1].textContent).toContain("Recovered");
    expect(nodes.packwatchDelivery.textContent).toBe("Pending 1 Delivered 2 Failed 3 Suppressed 4 Attempts 5");
    expect(nodes.packwatchTransitions.textContent).toContain("Sequence 2");
    expect(nodes.packwatchTransitions.textContent).toContain("opened");
    expect(nodes.packwatchContent.hidden).toBe(false);
  });

  test("explains correlated observers and per-incident delivery", () => {
    const page = dashboard();
    page.renderPackwatch({ ...configured, configuration: { ...configured.configuration, failure_zone: "host-a", platform: "linux" },
      peers: [{ id: peerId, failure_zone: "host-a" }],
      incidents: [{ ...configured.incidents[0], notifications: [{ sequence: 1, status: "delivered", attempts: 2 }] }] });
    expect(page.elements.packwatchPolicy.textContent).toContain("same physical host");
    expect(page.elements.packwatchIncidents.textContent).toContain("Delivery 1 delivered (2 attempts)");
  });

  test("unconfigured agents show an honest empty state without needing optional arrays", () => {
    const page = dashboard();
    page.renderPackwatch({ configuration: { profile: "monitor", checks: [], interval_seconds: 5, timeout_seconds: 2, failures: 3, recoveries: 2, alerts: false, mesh_enabled: false }, running: false, peers: [] });
    expect(page.elements.packwatchSummary.textContent).toContain("Monitor · Stopped");
    expect(page.elements.packwatchPolicy.textContent).toContain("No PackWatch policy is configured");
    expect(page.elements.packwatchChecksNote.textContent).toContain("No observations yet");
    expect(page.elements.packwatchIncidentsNote.textContent).toBe("No retained incidents.");
    expect(page.elements.packwatchChecks.children).toHaveLength(0);
  });

  test("a stopped agent never displays cached success as current health", () => {
    const page = dashboard();
    page.renderPackwatch({ ...configured, running: false });
    expect(page.elements.packwatchChecks.textContent).toContain("stale");
    expect(page.elements.packwatchChecks.textContent).not.toContain("healthy");
  });

  test("untrusted IDs, targets and diagnostics are never reflected into the panel", () => {
    const page = dashboard();
    page.renderPackwatch({
      ...configured,
      configuration: { ...configured.configuration, url: "https://private/secret", token: "private-token" },
      states: [{ key: "https://private/secret", state: "<script>private-token</script>", reason: "http://private/secret private-token", age_seconds: "private-token" }],
      incidents: [{ key: "<img src=secret>", state: "private-token", opening_reason: "private-token" }],
      transitions: [{ key: `heartbeat/${peerId}`, transition: "<script>private-token</script>", reason: "private-token" }],
    });
    const text = Object.values(page.elements).map((element) => element.textContent).join(" ");
    expect(text).not.toContain("private-token");
    expect(text).not.toContain("https://private");
    expect(text).not.toContain("<script>");
    expect(text).not.toContain("<img");
    expect(text).toContain("Unknown check");
    expect(text).toContain("Reason unavailable");
    expect(text).toContain("reachability");
  });

  test("retained history and observations have bounded rendering with omitted counts", () => {
    const page = dashboard();
    page.renderPackwatch({
      ...configured,
      states: Array.from({ length: 200 }, (_, n) => ({ ...configured.states[0], key: `local/check-${n}` })),
      incidents: Array.from({ length: 80 }, (_, n) => ({ ...configured.incidents[0], opened_at: 1_800_000_000 + n })),
      transitions: Array.from({ length: 90 }, (_, n) => ({ ...configured.transitions[0], sequence: n })),
    });
    expect(page.elements.packwatchChecks.children).toHaveLength(128);
    expect(page.elements.packwatchChecksNote.textContent).toContain("128 of 200");
    expect(page.elements.packwatchIncidents.children).toHaveLength(40);
    expect(page.elements.packwatchIncidentsNote.textContent).toContain("40 of 80");
    expect(page.elements.packwatchTransitions.children).toHaveLength(40);
    expect(page.elements.packwatchTransitionsNote.textContent).toContain("40 of 90");
  });

  test("refresh uses the existing settings token challenge and a GET with no cached response", async () => {
    const requests: { url: string; init: RequestInit; token: string | null }[] = [];
    let remembered = "";
    let asked = 0;
    const authenticated = createSettingsFetch({
      send: async (url: string, init: RequestInit) => {
        const token = new Headers(init.headers).get(SETTINGS_TOKEN_HEADER);
        requests.push({ url, init, token });
        return token === "fixture-token"
          ? Response.json(configured)
          : Response.json({ code: "settings_token_required" }, { status: 401 });
      },
      readToken: () => remembered,
      saveToken: (token: string) => { remembered = token; },
      askToken: async () => { asked += 1; return "fixture-token"; },
    });
    const page = dashboard(authenticated);
    expect(requests).toHaveLength(0);
    await page.refreshPackwatch();
    expect(requests).toHaveLength(2);
    expect(asked).toBe(1);
    expect(requests.map((request) => request.token)).toEqual([null, "fixture-token"]);
    for (const request of requests) {
      expect(request.url).toBe("/agent-prefix/api/packwatch");
      expect(request.init.method).toBe("GET");
      expect(request.init.cache).toBe("no-store");
      expect(request.init.body).toBeUndefined();
    }
    expect(page.elements.packwatchStatus.textContent).toContain("Snapshot refreshed");
    expect(page.elements.packwatchRefreshButton.disabled).toBe(false);
  });

  test("cancelled token, unsupported daemon, invalid document and connection failures erase old private data", async () => {
    for (const send of [
      async () => Response.json({ error: "private-token" }, { status: 401 }),
      async () => Response.json({ error: "private-token" }, { status: 404 }),
      async () => Response.json({ error: "private-token" }, { status: 500 }),
      async () => Response.json({ configuration: [] }),
      async () => new Response("private-token", { status: 200 }),
      async () => { throw new Error("private-token"); },
    ]) {
      const page = dashboard(send);
      page.renderPackwatch(configured);
      await page.refreshPackwatch();
      expect(page.elements.packwatchContent.hidden).toBe(true);
      expect(page.elements.packwatchChecks.children).toHaveLength(0);
      expect(page.elements.packwatchIncidents.children).toHaveLength(0);
      expect(page.elements.packwatchDelivery.children).toHaveLength(0);
      expect(page.elements.packwatchStatus.textContent).not.toContain("private-token");
      expect(page.elements.packwatchRefreshButton.disabled).toBe(false);
      expect(page.elements.packwatchContent.attributes.get("aria-busy")).toBe("false");
    }
  });

  test("concurrent refresh clicks produce one request", async () => {
    let calls = 0;
    let finish!: (response: Response) => void;
    const page = dashboard(async () => { calls += 1; return new Promise((resolve) => { finish = resolve; }); });
    const pending = page.refreshPackwatch();
    await page.refreshPackwatch();
    expect(calls).toBe(1);
    finish(Response.json(configured));
    await pending;
    expect(page.elements.packwatchRefreshButton.disabled).toBe(false);
  });

  test("the refresh is an explicit accessible action in the existing alerts settings", () => {
    const alerts = html.indexOf('id="alerts-settings-group"');
    const panel = html.indexOf('id="packwatch-settings-group"');
    const nextTab = html.indexOf('id="settings-subpanel-general-display"');
    expect(panel > alerts && panel < nextTab).toBe(true);
    expect(html).toContain('id="packwatch-refresh-button" type="button"');
    expect(html).toContain('id="packwatch-status" role="status" aria-live="polite"');
    expect(html).toContain('aria-labelledby="packwatch-checks-heading"');
  });
});
