const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const token = require("node:fs").readFileSync(0, "utf8").trim();

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME_BIN });
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(9000);
    const base = process.argv[2];
    const errors = [];
    page.on("pageerror", e => errors.push(e.message));
    await page.goto(base + "?example=1");
    assert.equal(page.url(), base + "/?example=1");
    await page.click("#settings-open-button");
    await page.click("#settings-tab-thermals");
    const field = page.locator("#daemon-drive-nvme");
    const before = await field.isChecked();
    await field.click();
    const saved = page.waitForResponse(r => r.url() === base + "/api/settings"
      && r.request().method() === "PUT" && r.status() === 200);
    await page.click("#save-settings-button");
    await page.fill("#settings-token-input", token);
    await page.press("#settings-token-input", "Enter");
    await saved;
    await page.reload();
    await page.click("#settings-open-button");
    await page.click("#settings-tab-thermals");
    assert.equal(await field.isChecked(), !before);
    const sample = page.waitForResponse(r => r.url().startsWith(base + "/api/snapshot") && r.ok());
    await page.goto(base + "/embed");
    await sample;
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error.message); process.exitCode = 1; });
