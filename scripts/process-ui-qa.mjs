// Run from the repository root with Playwright available to Node.
// A local fixture exercises the shipped table without a daemon or physical GPU.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
const { chromium } = createRequire(import.meta.url)("playwright");

const headed = process.env.PROCESS_QA_HEADED === "1";
const browser = await chromium.launch({
  executablePath: process.env.CHROME_BIN,
  headless: !headed,
  args: ["--force-renderer-accessibility=complete"],
});
try {
  const page = await browser.newPage({ viewport: { width: 720, height: 900 } });
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  page.setDefaultTimeout(5000);
  await page.route("**/*", async route => {
    const url = new URL(route.request().url());
    const file = url.pathname.slice(1) || "index.html";
    if (url.hostname !== "fixture.invalid" || !/^[a-z0-9.-]+\.(js|css|html|svg)$/.test(file)) return route.abort();
    const path = "agent/assets/dashboard/" + file;
    if (file !== "app.js") return route.fulfill({ path });
    const body = readFileSync(path, "utf8").replace(/startDashboard\(\);\s*$/, `
      window.fixture = { state, renderProcesses, syncProcessControls, naturalProcessSort };
    `);
    await route.fulfill({ body, contentType: "text/javascript" });
  });
  await page.goto("http://fixture.invalid/");
  assert.deepEqual(errors, []);
  if (headed) {
    await page.bringToFront();
    await page.locator('button[data-process-view="cpu"]').focus();
    await page.waitForTimeout(1200);
  }
  await page.evaluate(() => {
    const { state, renderProcesses, syncProcessControls, naturalProcessSort } = window.fixture;
    state.processDensity = "compact";
    state.processView = "memory";
    state.processSort = naturalProcessSort("memory");
    state.processCpuUnreliable = true;
    syncProcessControls();
    renderProcesses([{
      pid: 1234567, command: "example".repeat(50), cpuPercent: 1234.5,
      memoryPercent: 99.9, rssBytes: 9876543210, swapBytes: 2345678901,
      gpuPercent: 100, cpuRank: 0,
    }]);
  });
  const panel = page.locator("#processes");
  assert.equal(await panel.getAttribute("data-density"), "compact");
  const header = panel.locator("th[aria-sort]");
  assert.equal(await header.getAttribute("aria-sort"), "descending");
  assert.equal(await header.innerText().then(text => text.toUpperCase()), "CPU");
  for (const density of ["comfortable", "compact"]) {
    await panel.locator("#process-density").selectOption(density);
    assert.equal(await panel.getAttribute("data-density"), density);
    assert.equal(await header.getAttribute("aria-sort"), "descending");
    assert.equal((await header.innerText()).toUpperCase(), "CPU");
  }
  assert.equal(await panel.locator("td.gpu-cell").isVisible(), true);
  const layout = await panel.locator(".table-wrap").evaluate(node => ({
    visible: node.clientWidth,
    content: node.scrollWidth,
    command: node.querySelector(".command-cell").clientWidth,
  }));
  console.log("720 px compact GPU table", layout);
  assert.ok(layout.content <= layout.visible && layout.command > 40);
  const tree = await panel.ariaSnapshot();
  console.log(tree.slice(0, 850));
  assert.match(tree, /By memory.*disabled/);
  assert.match(tree, /Open details for PID 1234567/);
  assert.match(tree, /unreliable/);
  if (headed) await page.waitForTimeout(1500);
  const changes = await page.evaluate(async (headed) => {
    let count = 0;
    const observer = new MutationObserver(records => { count += records.length; });
    for (const node of document.querySelectorAll("#processes [role=status]")) {
      observer.observe(node, { attributes: true, childList: true, subtree: true });
    }
    const { state, renderProcesses } = window.fixture;
    for (let i = 0; i < 5; i++) {
      renderProcesses(state.renderedProcesses);
      if (headed) await new Promise(resolve => setTimeout(resolve, 500));
    }
    await Promise.resolve();
    observer.disconnect();
    return count;
  }, headed);
  assert.equal(changes, 0);
  await panel.getByRole("button", { name: "By CPU" }).click();
  assert.equal(await panel.locator("#process-view-notice").isVisible(), false);
  await panel.getByRole("button", { name: "By memory" }).focus();
  assert.equal(await page.evaluate(() => document.activeElement.dataset.processView), "memory");
  if (headed) await page.waitForTimeout(1200);
  await page.evaluate(() => {
    const { state, renderProcesses } = window.fixture;
    state.processCpuUnreliable = false;
    renderProcesses(state.renderedProcesses);
  });
  assert.equal(await panel.locator("#process-cpu-warning").isVisible(), false);
  assert.deepEqual(errors, []);
  console.log("No duplicate status mutations across five polls. Keyboard and accessibility tree checked.");
} finally {
  await browser.close();
}
