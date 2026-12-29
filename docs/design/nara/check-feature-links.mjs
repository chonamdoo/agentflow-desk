import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const source = readFileSync(new URL("../../qa/desk-feature-map.md", import.meta.url), "utf8").split("\n");
const browser = await chromium.launch();
try {
  const context = await browser.newContext({ offline: true, viewport: { width: 1400, height: 890 } });
  const errors = [];
  context.on("page", page => page.on("pageerror", error => errors.push(error.message)));
  const index = await context.newPage();
  const catalog = new URL("Nara-피처맵.html", import.meta.url);
  await index.goto(new URL("index.html", import.meta.url).href);
  await index.waitForURL(catalog.href);
  const { rows, screens, requestsCount } = await index.evaluate(() => ({
    rows: map,
    screens: [...shots, ...steps].map(r => [r[3], address(r)]),
    requestsCount: requests.length,
  }));
  assert.equal(rows.length, 548);
  assert.equal(requestsCount, 24);
  const ids = new Set(screens.map(([id]) => id));
  assert.equal(ids.size, screens.length);
  const seen = new Set();
  const jobs = [];
  for (const [label, title, , refs, , state, result, href] of rows) {
    const line = Number(label.match(/(\d+)행$/)?.[1]);
    assert.ok(!seen.has(line) && source[line - 1]?.trim().startsWith("|"), label);
    seen.add(line);
    assert.ok(title && result, label);
    assert.ok(refs.every(id => ids.has(id)), label);
    if (!href) {
      assert.ok(["서버", "정책", "노출 제한", "제외"].includes(state), label);
      assert.equal(refs.length, 0, label);
      continue;
    }
    assert.ok(refs.length > 0 && ["시안 동작 확인", "일부 확인"].includes(state), label);
    const url = new URL(href.replace("THEME", "dark"), catalog);
    assert.equal(url.pathname, new URL("Nara-설정-비교.html", catalog).pathname, label);
    jobs.push({ label, url: url.href, target: url.searchParams.get("screen") });
  }
  assert.equal(jobs.length, 509);
  const pending = jobs.slice();
  async function verify() {
    const page = await context.newPage();
    page.setDefaultTimeout(9000);
    while (pending.length) {
      const { label, url, target } = pending.shift();
      await page.goto(url, { waitUntil: "domcontentloaded" });
      assert.equal(await page.locator("#screen").inputValue(), target, label);
      assert.equal(await page.locator("iframe").count(), 1, label);
      const frame = page.frameLocator("iframe");
      const selector = target.startsWith("action") ? '[data-flow="' + target.slice(6) + '"]' : ".stage,.phone";
      const content = frame.locator(selector).first();
      await content.waitFor();
      assert.ok((await content.innerText()).trim(), label);
      assert.ok(await content.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), label);
      assert.ok(await frame.locator(".netline:visible").count() <= 1, label);
    }
  }
  await Promise.all(Array.from({ length: 4 }, verify));
  assert.deepEqual(errors, []);
  console.log("Nara", seen.size, "rows,", jobs.length, "UI links,", ids.size, "screens,", requestsCount, "requests");
} finally {
  await browser.close();
}
