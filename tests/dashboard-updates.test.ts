import { expect, test } from "./harness.ts";
import { readFileSync } from "node:fs";
import { runInNewContext } from "node:vm";

const app = readFileSync("agent/assets/dashboard/app.js", "utf8");
const html = readFileSync("agent/assets/dashboard/index.html", "utf8");
const script = app.slice(app.indexOf("const releaseCheck ="), app.indexOf("async function startDashboard()"));

function setup(embed = false) {
  const nodes = new Map<string, any>();
  const calls: string[] = [];
  const document = {
    querySelector(id: string) {
      expect(html).toContain('id="' + id.slice(1) + '"');
      const node = {
        hidden: true,
        addEventListener(_event: string, callback: () => void) { this.click = callback; },
        setAttribute(key: string, value: string) { this[key] = value; },
        getAttribute(key: string) { return this[key]; },
        removeAttribute(key: string) { delete this[key]; },
      } as any;
      nodes.set(id, node);
      return node;
    },
  };
  const cached = { status: "available", latest: "1.2.3", installed: "1.0.0", daily: false, releaseUrl: "https://example.invalid/" };
  const ctx: any = { document, IS_EMBED_VIEW: embed, apiPath: (url: string) => url,
    setText: (node: any, value: string) => node.textContent = value,
    setHidden: (node: any, hidden: boolean) => node.hidden = hidden,
    fetch: async (url: string) => { calls.push("read " + url); return Response.json(cached); },
    settingsFetch: async (url: string, init: RequestInit) => {
      calls.push(init.method + " " + url);
      if (init.body) cached.daily = JSON.parse(String(init.body)).daily;
      return Response.json(cached);
    },
  };
  runInNewContext(script, ctx);
  return { ctx, calls, nodes, cached };
}

test("release status reads the local cache, and changing consent or checking uses the protected helper", async () => {
  const { ctx, calls, nodes, cached } = setup();
  await ctx.refreshReleaseCheck();
  expect(calls).toEqual(["read /api/updates"]);
  expect(nodes.get("#update-release").href).toBe("https://github.com/michelabboud/tinytop/releases/tag/v1.2.3");
  expect(nodes.get("#release-notice").hidden).toBe(false);
  await nodes.get("#update-daily").click();
  expect(cached.daily).toBe(true);
  expect(nodes.get("#update-daily")["aria-checked"]).toBe("true");
  await nodes.get("#update-check").click();
  expect(calls).toEqual(["read /api/updates", "PUT /api/updates", "POST /api/updates/check"]);
  ctx.renderReleaseCheck({ ...cached, status: "ahead", latest: "1.0.0" });
  expect(nodes.get("#release-notice").hidden).toBe(true);
  ctx.renderReleaseCheck({ ...cached, failed: true, lastSuccessMs: 12345 });
  expect(nodes.get("#update-result").textContent).toContain("Last success");
  expect(nodes.get("#release-notice").hidden).toBe(true);
});

test("an embed cannot start a check or change the schedule", async () => {
  const { ctx, calls, nodes } = setup(true);
  await ctx.refreshReleaseCheck();
  await nodes.get("#update-daily").click();
  await nodes.get("#update-check").click();
  expect(calls).toEqual([]);
});

test("a denied check restores controls and never advertises a stale result", async () => {
  const { ctx, nodes } = setup();
  await ctx.refreshReleaseCheck();
  ctx.settingsFetch = async () => Response.json({ error: "Denied" }, { status: 403 });
  await nodes.get("#update-check").click();
  expect(nodes.get("#update-message").textContent).toBe("Denied");
  expect(nodes.get("#update-check").disabled).toBe(false);
  expect(nodes.get("#release-notice").hidden).toBe(true);
});
