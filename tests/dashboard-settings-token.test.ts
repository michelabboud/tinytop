import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { SETTINGS_TOKEN_CANCELLED, SETTINGS_TOKEN_HEADER, createSettingsFetch } from "../agent/assets/dashboard/ladder-rules.js";

const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const app = readFileSync("agent/assets/dashboard/app.js", "utf8");

const VALID = "valid-token";

function refusal() {
  return new Response(JSON.stringify({ error: "needs the token", code: "settings_token_required" }), { status: 401 });
}

function setup({ saved = "", answers = [] as string[] } = {}) {
  const sent: Array<{ url: string; init: any }> = [];
  const asked: boolean[] = [];
  const store = { token: saved };
  const settingsFetch = createSettingsFetch({
    send: async (url: string, init: any) => {
      sent.push({ url, init });
      return new Headers(init.headers).get(SETTINGS_TOKEN_HEADER) === VALID ? new Response("{}", { status: 200 }) : refusal();
    },
    readToken: () => store.token,
    saveToken: (token: string) => {
      store.token = token;
    },
    askToken: async ({ rejected }: { rejected: boolean }) => {
      asked.push(rejected);
      return answers.shift() ?? "";
    },
  });
  return { settingsFetch, sent, asked, store };
}

describe("settings token in the dashboard", () => {
  test("a saved token is sent without asking and the request keeps its own headers", async () => {
    const { settingsFetch, sent, asked } = setup({ saved: VALID });
    const response = await settingsFetch("/api/settings", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: "{}",
    });
    expect(response.status).toBe(200);
    expect(asked).toEqual([]);
    expect(sent.length).toBe(1);
    expect(sent[0].init.method).toBe("PUT");
    expect(sent[0].init.body).toBe("{}");
    expect(Object.fromEntries(new Headers(sent[0].init.headers))).toEqual({
      "content-type": "application/json",
      [SETTINGS_TOKEN_HEADER.toLowerCase()]: VALID,
    });
  });

  test("a caller may pass a Headers instance, which is not changed", async () => {
    const { settingsFetch, sent } = setup({ saved: VALID });
    const headers = new Headers({ "content-type": "application/json" });
    await settingsFetch("/api/settings", { method: "PUT", headers });
    expect(new Headers(sent[0].init.headers).get("content-type")).toBe("application/json");
    expect(headers.has(SETTINGS_TOKEN_HEADER)).toBe(false);
  });

  test("a daemon without a usable token says why instead of asking for one", async () => {
    let asked = 0;
    let saved = 0;
    const settingsFetch = createSettingsFetch({
      send: async () =>
        new Response(JSON.stringify({ error: "no token: cannot create the file", code: "settings_token_unavailable" }), {
          status: 503,
        }),
      readToken: () => "",
      saveToken: () => {
        saved += 1;
      },
      askToken: async () => {
        asked += 1;
        return "x";
      },
    });
    const response = await settingsFetch("/api/settings", { method: "PUT" });
    expect(asked).toBe(0);
    expect(saved).toBe(0);
    // What save, import and both test buttons put on screen.
    expect((await response.json()).error).toBe("no token: cannot create the file");
  });

  test("a refused request asks until a token works, then saves only that one", async () => {
    const { settingsFetch, sent, asked, store } = setup({ answers: ["wrong", VALID] });
    const response = await settingsFetch("/api/alerts/test", { method: "POST" });
    expect(response.status).toBe(200);
    expect(asked).toEqual([false, true]);
    expect(sent.length).toBe(3);
    expect(store.token).toBe(VALID);
  });

  test("cancelling answers for a person at the dashboard, not for an API client, and saves nothing", async () => {
    const { settingsFetch, store } = setup({ saved: "old", answers: [""] });
    const response = await settingsFetch("/api/settings", { method: "PUT" });
    expect(response.status).toBe(401);
    expect(await response.json()).toEqual({ error: SETTINGS_TOKEN_CANCELLED, code: "settings_token_required" });
    expect(SETTINGS_TOKEN_CANCELLED).not.toContain(SETTINGS_TOKEN_HEADER);
    expect(store.token).toBe("old");
  });

  test("a save that stops at the preview does not blame history retention", () => {
    const save = app.slice(app.indexOf("async function saveDaemonSettings()"), app.indexOf("async function exportSettings()"));
    expect(save).toContain("Nothing was saved: ${reason}");
    expect(save).not.toContain("Could not preview the retention change");
  });

  test("a 401 from a proxy does not ask for the settings token", async () => {
    let asked = 0;
    const settingsFetch = createSettingsFetch({
      send: async () => new Response("<h1>Unauthorized</h1>", { status: 401 }),
      readToken: () => "",
      saveToken: () => {},
      askToken: async () => {
        asked += 1;
        return "x";
      },
    });
    expect((await settingsFetch("/api/settings")).status).toBe(401);
    expect(asked).toBe(0);
  });

  test("every request that needs the token goes through settingsFetch", () => {
    for (const path of ["/api/settings/import", "/api/settings/import?dryRun=true", "/api/alerts/test", "/api/export/test"]) {
      const calls = app.split(`etch(apiPath("${path}")`).length - 1;
      const guarded = app.split(`settingsFetch(apiPath("${path}")`).length - 1;
      expect(calls > 0).toBe(true);
      expect(guarded).toBe(calls);
    }
    expect(app).toMatch(/settingsFetch\(apiPath\("\/api\/settings"\), \{\s*method: "PUT"/u);
    expect(app).not.toMatch(/[^s]fetch\(apiPath\("\/api\/settings"\), \{\s*method: "PUT"/u);
  });

  test("the token dialog is labelled and never shows the token", () => {
    expect(html).toContain('id="settings-token-dialog"');
    expect(html).toContain('aria-labelledby="settings-token-title"');
    expect(html).toMatch(/id="settings-token-input" type="password"/u);
    expect(html).toContain("<code>tinytop token</code>");
  });
});
