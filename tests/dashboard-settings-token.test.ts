import { describe, expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { SETTINGS_TOKEN_HEADER, createSettingsFetch } from "../agent/assets/dashboard/ladder-rules.js";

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
      return init.headers[SETTINGS_TOKEN_HEADER] === VALID ? new Response("{}", { status: 200 }) : refusal();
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
    expect(sent[0].init).toEqual({
      method: "PUT",
      headers: { "content-type": "application/json", [SETTINGS_TOKEN_HEADER]: VALID },
      body: "{}",
    });
  });

  test("a refused request asks until a token works, then saves only that one", async () => {
    const { settingsFetch, sent, asked, store } = setup({ answers: ["wrong", VALID] });
    const response = await settingsFetch("/api/alerts/test", { method: "POST" });
    expect(response.status).toBe(200);
    expect(asked).toEqual([false, true]);
    expect(sent.length).toBe(3);
    expect(store.token).toBe(VALID);
  });

  test("cancelling returns the refusal with its message still readable and saves nothing", async () => {
    const { settingsFetch, store } = setup({ saved: "old", answers: [""] });
    const response = await settingsFetch("/api/settings", { method: "PUT" });
    expect(response.status).toBe(401);
    expect((await response.json()).error).toBe("needs the token");
    expect(store.token).toBe("old");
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
