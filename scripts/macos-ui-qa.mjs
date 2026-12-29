#!/usr/bin/env node
// Full dashboard screen-functionality QA driven by Playwright (Chromium).
//
// Usage: node scripts/macos-ui-qa.mjs <path-to-tinytop-binary> [screenshot-dir]
//
// Starts a real `tinytop serve` on a free loopback port with a throwaway HOME +
// SQLite file, walks every dashboard screen (Standard, 3 Cockpit layouts, 6
// themes, history windows, graph modes, process views, every Settings tab and
// sub-tab, the S3/Azure/SCP/Local export forms, mode selector, Export now
// (test), and a save round-trip), captures a screenshot per screen, and fails on
// any page error, console error, failed API call, or Cockpit scroll overflow.
//
// Works on any OS; it is run on macOS runners by .github/workflows/macos-qa.yml.

import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, existsSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium } from "playwright";

const binary = resolve(process.argv[2] ?? "agent/target/release/tinytop");
const shotDir = resolve(process.argv[3] ?? "qa-screenshots");
mkdirSync(shotDir, { recursive: true });

const failures = [];
const passes = [];
let settingsToken = "";
const redactToken = (value) => settingsToken ? String(value).replaceAll(settingsToken, "[redacted]") : String(value);
const check = (name, ok, detail = "") => {
  detail = redactToken(detail);
  (ok ? passes : failures).push(ok ? name : `${name}${detail ? ` — ${detail}` : ""}`);
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${!ok && detail ? ` — ${detail}` : ""}`);
};

function freePort() {
  return new Promise((res, rej) => {
    const srv = createServer();
    srv.listen(0, "127.0.0.1", () => {
      const { port } = srv.address();
      srv.close(() => res(port));
    });
    srv.on("error", rej);
  });
}

async function waitFor(url, ms = 30000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    try {
      const r = await fetch(url);
      if (r.ok) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`daemon did not become healthy at ${url}`);
}

// A focused control can still be clipped by the scrollable body or covered
// by the footer. Check both the scroll boundaries and actual pointer targets.
async function checkSettingsFocus(page, selector, name) {
  const result = await page.locator(selector).evaluate(async (control) => {
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    const body = document.querySelector(".settings-dialog-body").getBoundingClientRect();
    const box = control.getBoundingClientRect();
    const exposed = [box.top + 2, box.y + box.height / 2, box.bottom - 2].every((y) =>
      control.contains(document.elementFromPoint(box.x + box.width / 2, y)));
    return {
      focused: document.activeElement === control,
      exposed,
      inside: box.top >= Math.max(0, body.top) && box.bottom <= Math.min(innerHeight, body.bottom)
        && box.left >= Math.max(0, body.left) && box.right <= Math.min(innerWidth, body.right),
      top: box.top, bottom: box.bottom, bodyTop: body.top, bodyBottom: body.bottom,
    };
  });
  check(name, result.focused && result.exposed && result.inside, JSON.stringify(result));
}

async function checkMobileSettings(browser, base) {
  // A separate context leaves the main walkthrough's preferences and auth untouched.
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  const writes = [];
  page.on("pageerror", (error) => check("mobile settings: page error", false, error.message));
  page.on("request", (request) => {
    if (request.url().startsWith(`${base}/api/settings`) && request.method() !== "GET") writes.push(request.method());
  });
  try {
    await page.goto(`${base}/`, { waitUntil: "networkidle" });
    await page.click("#settings-open-button");
    const shortcut = page.locator("#packwatch-shortcut");
    const more = page.locator("#settings-more-button");
    const guide = ".packwatch-guide > summary";
    await shortcut.click();
    await more.click();
    check("mobile settings: More opens", await page.isVisible("#settings-secondary-actions"));
    await page.keyboard.press("Shift+Tab");
    check("mobile settings: leaving More collapses actions",
      await more.getAttribute("aria-expanded") === "false" && await page.isHidden("#settings-secondary-actions"));
    await checkSettingsFocus(page, guide, "mobile settings: Shift+Tab exposes setup guide");

    await more.click();
    for (const action of await page.locator("#settings-secondary-actions button:visible").all()) {
      await page.keyboard.press("Tab");
      check("mobile settings: Tab reaches " + await action.innerText(),
        await action.evaluate((button) => document.activeElement === button));
    }
    await page.keyboard.press("Tab");
    check("mobile settings: Tab exits More to Cancel",
      await page.locator("#cancel-settings-button").evaluate((button) => document.activeElement === button)
      && await page.isHidden("#settings-secondary-actions"));

    await page.click("#settings-subtab-general-daemon");
    const interval = page.locator("#daemon-poll-interval");
    const original = await interval.inputValue();
    await interval.fill("2000");
    await page.waitForSelector("#settings-dirty-indicator", { state: "visible" });
    for (const width of [568, 390]) {
      await page.setViewportSize({ width, height: 320 });
      await shortcut.press("Enter");
      await checkSettingsFocus(page, "#packwatch-refresh-button", `short settings ${width}: shortcut exposes refresh`);
      await page.keyboard.press("Tab");
      await checkSettingsFocus(page, guide, `short settings ${width}: Tab exposes setup guide`);
    }
    check("landscape settings: shortcut preserves draft", await interval.inputValue() === "2000");

    await page.setViewportSize({ width: 390, height: 844 });
    await page.click("#settings-subtab-general-daemon");
    await interval.fill("100");
    await page.click("#save-settings-button");
    await checkSettingsFocus(page, "#daemon-poll-interval", "mobile settings: Save focuses invalid refresh interval");
    const range = page.locator("#daemon-poll-error");
    const described = (await interval.getAttribute("aria-describedby") || "").split(/\s+/);
    check("mobile settings: invalid interval describes the allowed range",
      await interval.getAttribute("aria-invalid") === "true" && described.includes("daemon-poll-error")
      && await range.isVisible() && /250\b.*60,?000\b/s.test(await range.innerText())
      && await range.evaluate((node) => {
        const box = node.getBoundingClientRect();
        const body = node.closest(".settings-dialog-body").getBoundingClientRect();
        return box.top >= body.top && box.bottom <= body.bottom;
      }));
    await interval.fill(original);
    check("mobile settings: correction clears error", await interval.getAttribute("aria-invalid") !== "true"
      && await range.isHidden() && await page.isHidden("#settings-validation-summary"));
    check("mobile settings: no settings submitted", !writes.length && await page.isHidden("#settings-token-dialog"), writes.join(","));
  } finally {
    await page.close();
  }
}

const home = mkdtempSync(join(tmpdir(), "tinytop-ui-qa-"));
const exportDir = join(home, "ui-exports");
const port = await freePort();
const base = `http://127.0.0.1:${port}`;
const daemon = spawn(
  binary,
  ["serve", "--host", "127.0.0.1", "--port", String(port), "--sqlite", join(home, "history.sqlite"), "--poll-ms", "1000"],
  { env: { ...process.env, HOME: home, USERPROFILE: home }, stdio: ["ignore", "pipe", "pipe"] },
);
let daemonLog = "";
daemon.stdout.on("data", (d) => (daemonLog += d));
daemon.stderr.on("data", (d) => (daemonLog += d));

let browser;
let exitCode = 0;
try {
  await waitFor(`${base}/health`);
  // Let a few samples accumulate so charts, tables and history have data.
  await new Promise((r) => setTimeout(r, 6000));

  browser = await chromium.launch();
  const context = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: 1 });
  // Authenticate through the real prompt: the dashboard keeps this credential
  // only in page memory, so seeding browser storage cannot authorize a save.
  settingsToken = readFileSync(join(home, "history.sqlite.token"), "utf8").trim();
  if (!settingsToken) throw new Error("The fixture daemon did not create a settings token");
  const page = await context.newPage();
  const pageErrors = [];
  const consoleErrors = [];
  const badResponses = [];
  let expectedTokenChallenge;
  page.on("pageerror", (e) => pageErrors.push(e.message));
  page.on("console", (m) => m.type() === "error" && consoleErrors.push({ text: m.text(), url: m.location().url }));
  page.on("response", (r) => {
    const status = r.status();
    const url = r.url();
    if (status >= 400 && url.startsWith(`${base}/`)) badResponses.push(r);
  });
  const shot = async (name) => {
    if (await page.isVisible("#settings-token-dialog")) throw new Error("Refusing to capture the settings-token prompt");
    return page.screenshot({ path: join(shotDir, `${name}.png`), fullPage: false });
  };
  const visibleBtn = (selector) => page.locator(`${selector} >> visible=true`).first();
  const isSettingsSave = (response) => response.url() === `${base}/api/settings` && response.request().method() === "PUT";
  const isTokenChallenge = (response) => response.status() === 401 && (
    (response.url() === `${base}/api/settings/import?dryRun=true` && response.request().method() === "POST") || isSettingsSave(response)
  );
  const saveSettings = async ({ authenticate = false } = {}) => {
    const [saved] = await Promise.all([
      page.waitForResponse((r) => isSettingsSave(r) && r.ok(), { timeout: 15000 }),
      (async () => {
        const challenge = authenticate ? page.waitForResponse(isTokenChallenge, { timeout: 15000 }) : null;
        await page.click("#save-settings-button");
        if (!challenge) return;
        const response = await challenge;
        const body = await response.json();
        if (body.code !== "settings_token_required") throw new Error("Settings save received an unexpected authentication refusal");
        expectedTokenChallenge = response;
        await page.waitForSelector("#settings-token-dialog[open]", { state: "visible" });
        // No screenshots or credential-bearing diagnostics while this is open.
        await page.fill("#settings-token-input", settingsToken);
        await page.click("#settings-token-submit");
        await page.waitForSelector("#settings-token-dialog", { state: "hidden" });
      })(),
    ]);
    return saved;
  };

  // ---- 1. Standard dashboard -------------------------------------------------
  await page.goto(`${base}/`, { waitUntil: "networkidle" });
  await page.waitForSelector("#operator-status", { state: "visible" });
  check("standard: title", (await page.title()).includes("TinyTop"));
  for (const sel of ["#overview", "#history", "#processes", "#operator-status"]) {
    check(`standard: ${sel} visible`, await page.isVisible(sel));
  }
  await shot("01-standard");
  const version = await (await fetch(`${base}/api/version`)).json();
  check("standard: /api/version reports tinytop", version.app === "tinytop");

  // ---- 2. Themes -------------------------------------------------------------
  for (const theme of ["midnight", "matrix", "aurora", "solar", "ember", "thermal"]) {
    await visibleBtn(`[data-theme-option="${theme}"]`).click();
    await page.waitForTimeout(250);
    check(`theme: ${theme} applied`, (await page.getAttribute("body", "data-theme")) === theme);
    await shot(`02-theme-${theme}`);
  }
  await visibleBtn('[data-theme-option="midnight"]').click();

  // ---- 3. Graph modes + history windows -------------------------------------
  for (const mode of ["line", "area", "bar", "heatmap", "treemap"]) {
    await visibleBtn(`[data-graph-mode="${mode}"]`).click();
    await page.waitForTimeout(300);
    check(`graph: ${mode} pressed`, (await visibleBtn(`[data-graph-mode="${mode}"]`).getAttribute("aria-pressed")) === "true");
  }
  await shot("03-graph-treemap");
  await visibleBtn('[data-graph-mode="line"]').click();
  for (const win of ["15m", "1h", "6h", "24h", "7d", "live"]) {
    await visibleBtn(`[data-history-window="${win}"]`).click();
    await page.waitForTimeout(400);
    check(`history window: ${win} pressed`, (await visibleBtn(`[data-history-window="${win}"]`).getAttribute("aria-pressed")) === "true");
  }
  await shot("03-history-live");

  // ---- 4. Process views ------------------------------------------------------
  for (const view of ["cpu", "memory"]) {
    const btn = page.locator(`#process-view [data-process-view="${view}"]`);
    if (await btn.count()) {
      await btn.click();
      await page.waitForTimeout(250);
      check(`processes: ${view} view`, (await btn.getAttribute("aria-pressed")) === "true");
    }
  }
  await page.locator("#processes").scrollIntoViewIfNeeded();
  await shot("04-processes");

  // ---- 5. Cockpit layouts (zero-scroll) -------------------------------------
  for (const layout of ["bento", "mission", "wallboard"]) {
    await page.goto(`${base}/?view=${layout}`, { waitUntil: "networkidle" });
    await page.waitForSelector("#cockpit-root", { state: "visible" });
    await page.waitForTimeout(1500);
    const overflow = await page.evaluate(() => ({
      docH: document.documentElement.scrollHeight,
      winH: window.innerHeight,
      docW: document.documentElement.scrollWidth,
      winW: window.innerWidth,
    }));
    check(`cockpit ${layout}: visible`, await page.isVisible("#cockpit-root"));
    check(`cockpit ${layout}: zero vertical scroll`, overflow.docH <= overflow.winH + 2, JSON.stringify(overflow));
    check(`cockpit ${layout}: zero horizontal scroll`, overflow.docW <= overflow.winW + 2, JSON.stringify(overflow));
    await shot(`05-cockpit-${layout}`);
  }
  // Cockpit at a smaller laptop viewport still must not scroll vertically.
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.goto(`${base}/?view=bento`, { waitUntil: "networkidle" });
  await page.waitForTimeout(1200);
  const small = await page.evaluate(() => document.documentElement.scrollHeight - window.innerHeight);
  check("cockpit bento @1280x720: zero vertical scroll", small <= 2, `overflow ${small}px`);
  await shot("05-cockpit-bento-1280x720");
  await page.setViewportSize({ width: 1600, height: 1000 });

  // ---- 6. Settings dialog: every tab + sub-tab ------------------------------
  await checkMobileSettings(browser, base);
  await page.goto(`${base}/`, { waitUntil: "networkidle" });
  await page.click("#settings-open-button");
  await page.waitForSelector("#settings-dialog[open]");
  check("settings: dialog opens", true);
  const tabs = await page.$$eval("[data-settings-tab]", (els) => els.filter((e) => e.offsetParent !== null).map((e) => e.dataset.settingsTab));
  check("settings: has General/History/Advanced/Info tabs", ["general", "history", "advanced", "info"].every((t) => tabs.includes(t)), tabs.join(","));
  for (const tab of tabs) {
    await page.click(`#settings-tab-${tab}`);
    await page.waitForTimeout(200);
    const subtabs = await page.$$eval(`[data-subtab-parent="${tab}"][data-settings-subtab]`, (els) =>
      els.filter((e) => e.offsetParent !== null).map((e) => e.dataset.settingsSubtab),
    );
    if (subtabs.length === 0) await shot(`06-settings-${tab}`);
    for (const sub of subtabs) {
      await page.click(`[data-subtab-parent="${tab}"][data-settings-subtab="${sub}"]`);
      await page.waitForTimeout(150);
      check(`settings: ${tab}/${sub} panel shown`, await page.isVisible(`[data-subtab-parent="${tab}"][data-settings-subpanel="${sub}"]`));
      await shot(`06-settings-${tab}-${sub}`);
    }
  }

  // ---- 7. Runtime mode selector ---------------------------------------------
  await page.click("#settings-tab-general");
  await page.click('[data-subtab-parent="general"][data-settings-subtab="daemon"]');
  check("settings: runtime mode selector visible", await page.isVisible("#daemon-mode"));
  const modes = await page.$$eval("#daemon-mode option", (o) => o.map((x) => x.value));
  check("settings: runtime mode has 4 modes", ["full", "dashboard-only", "api-only", "headless"].every((m) => modes.includes(m)), modes.join(","));

  // ---- 8. Export settings: Local / S3 / Azure / SCP -------------------------
  await page.click("#settings-tab-advanced");
  await page.click('[data-subtab-parent="advanced"][data-settings-subtab="otel"]');
  check("export: group visible", await page.isVisible("#export-settings-group"));
  const destFields = {
    local: ["#daemon-export-local-dir"],
    s3: ["#daemon-export-s3-endpoint", "#daemon-export-s3-region", "#daemon-export-s3-bucket", "#daemon-export-s3-access-key-env", "#daemon-export-s3-signing-key-env", "#daemon-export-s3-path-style"],
    azure: ["#daemon-export-azure-account", "#daemon-export-azure-container", "#daemon-export-azure-sas-env"],
    scp: ["#daemon-export-scp-target", "#daemon-export-scp-port", "#daemon-export-scp-identity-file"],
  };
  for (const [dest, fields] of Object.entries(destFields)) {
    await page.selectOption("#daemon-export-destination", dest);
    await page.waitForTimeout(150);
    for (const f of fields) check(`export ${dest}: ${f} visible`, await page.isVisible(f));
    for (const [other, otherFields] of Object.entries(destFields)) {
      if (other === dest) continue;
      for (const f of otherFields) check(`export ${dest}: ${f} hidden`, !(await page.isVisible(f)));
    }
    await shot(`07-export-${dest}`);
  }

  // Client-side validation: S3 enabled without endpoint/bucket must refuse.
  await page.selectOption("#daemon-export-destination", "s3");
  await page.check("#daemon-export-enabled");
  await page.fill("#daemon-export-s3-endpoint", "");
  await page.waitForTimeout(200);
  const validation = (await page.textContent("#settings-validation-summary")) ?? "";
  check("export s3: missing endpoint/bucket is rejected in the form", /s3Endpoint|s3Bucket/.test(validation), validation.slice(0, 160));
  await page.fill("#daemon-export-s3-endpoint", "https://user:pass@s3.example.com");
  await page.waitForTimeout(150);
  check("export s3: credentials-in-URL rejected", /without credentials/.test((await page.textContent("#settings-validation-summary")) ?? ""));
  await shot("07-export-s3-validation");
  // Clear the intentionally invalid S3 URL before switching back to local
  // (s3Endpoint is validated whenever non-empty, regardless of active destination).
  await page.fill("#daemon-export-s3-endpoint", "");

  // ---- 9. Save round-trip + Export now (test) to a local directory ----------
  await page.selectOption("#daemon-export-destination", "local");
  await page.selectOption("#daemon-export-format", "toml");
  await page.selectOption("#daemon-export-compression", "gzip");
  await page.fill("#daemon-export-local-dir", exportDir);
  await page.uncheck("#daemon-export-enabled");
  await page.waitForTimeout(200);
  const saveExportResp = await saveSettings({ authenticate: true });
  check("settings: save round-trip succeeds", saveExportResp.ok(), `HTTP ${saveExportResp.status()}`);
  const saved = await (await fetch(`${base}/api/settings`)).json();
  check("settings: export block persisted in SQLite", saved.export?.destination === "local" && saved.export?.format === "toml" && saved.export?.localDir === exportDir);

  await page.click("#export-test-button");
  await page.waitForFunction(() => /Exported|failed/i.test(document.querySelector("#export-test-status")?.textContent ?? ""), null, { timeout: 30000 });
  const status = (await page.textContent("#export-test-status")) ?? "";
  check("export now (test): succeeds in the GUI", /Exported \d+ sample/.test(status), status);
  const written = existsSync(exportDir) ? JSON.stringify(readdirSync(exportDir, { recursive: true })) : "";
  check("export now (test): file written to local directory", /\.toml\.gz/.test(written), written);
  await shot("08-export-test-result");

  // ---- 10. Runtime mode change persists --------------------------------------
  await page.click("#settings-tab-general");
  await page.click('[data-subtab-parent="general"][data-settings-subtab="daemon"]');
  await page.selectOption("#daemon-mode", "dashboard-only");
  const saveDashOnlyResp = await saveSettings();
  check("mode: dashboard-only save succeeds", saveDashOnlyResp.ok(), `HTTP ${saveDashOnlyResp.status()}`);
  // In dashboard-only mode, direct external API calls (without the browser's UI token) return HTTP 403!
  const blockedResp = await fetch(`${base}/api/settings`);
  check("mode: dashboard-only blocks external /api/settings with 403", blockedResp.status === 403, `HTTP ${blockedResp.status}`);
  await page.selectOption("#daemon-mode", "full");
  const saveFullResp = await saveSettings();
  check("mode: restore full save succeeds", saveFullResp.ok(), `HTTP ${saveFullResp.status()}`);
  const restored = await (await fetch(`${base}/api/settings`)).json();
  check("mode: restored to full via GUI", restored.mode === "full" && restored.interfaces?.externalApiEnabled === true);
  await shot("09-mode-roundtrip");

  // ---- 11. Settings export / import controls present -------------------------
  check("settings: Export JSON button present", await page.locator("#export-settings-button").count() === 1);
  check("settings: Import JSON button present", await page.locator("#import-settings-button").count() === 1);

  // ---- 12. Keyboard shortcut: close settings dialog --------------------------
  await page.click("#close-settings-button");
  await page.waitForTimeout(200);
  check("settings: dialog closes", !(await page.isVisible("#settings-dialog[open]")));

  check("no uncaught page errors", pageErrors.length === 0, pageErrors.slice(0, 3).join(" | "));
  // Exempt only the exact, structured first-save challenge and at most its one
  // Chromium resource diagnostic. A second 401 or any other failed call fails.
  let allowedChallengeConsole = false;
  const unexpectedConsoleErrors = consoleErrors.filter(({ text, url }) => {
    if (!allowedChallengeConsole && expectedTokenChallenge && url === expectedTokenChallenge.url()
      && text === "Failed to load resource: the server responded with a status of 401 (Unauthorized)") {
      allowedChallengeConsole = true;
      return false;
    }
    return true;
  });
  const unexpectedResponses = badResponses.filter((response) => response !== expectedTokenChallenge);
  check("no console errors", unexpectedConsoleErrors.length === 0, unexpectedConsoleErrors.slice(0, 3).map((m) => m.text).join(" | "));
  check("no failed API/asset responses", unexpectedResponses.length === 0,
    unexpectedResponses.slice(0, 5).map((r) => `${r.status()} ${r.request().method()} ${r.url()}`).join(" | "));
} catch (error) {
  check("QA script completed without exception", false, error instanceof Error ? error.stack ?? error.message : String(error));
} finally {
  if (browser) await browser.close().catch(() => {});
  daemon.kill("SIGTERM");
  await new Promise((r) => setTimeout(r, 800));
  if (failures.length > 0) {
    console.log(`\n--- daemon log ---\n${redactToken(daemonLog.slice(-3000))}`);
  }
  rmSync(home, { recursive: true, force: true });
  console.log(`\n${passes.length} passed, ${failures.length} failed. Screenshots: ${shotDir}`);
  if (failures.length > 0) {
    console.log(failures.map((f) => ` - ${f}`).join("\n"));
    exitCode = 1;
  }
}
process.exit(exitCode);
