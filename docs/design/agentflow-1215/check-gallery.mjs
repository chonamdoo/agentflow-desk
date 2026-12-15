import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const gallery = new URL("../../../design/ui/agentflow/", import.meta.url);
const browser = await chromium.launch({ headless: true });
const errors = [];
try {
  const page = await browser.newPage({ offline: true });
  page.setDefaultTimeout(4000);
  page.on("pageerror", e => errors.push(e.message));
  page.on("requestfailed", r => {
    if (r.failure()?.errorText !== "net::ERR_ABORTED") errors.push(r.url());
  });
  for (const width of [360, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    for (const path of ["all.html", "checks.html", "compare.html", "index.html"]) {
      await page.goto(new URL(path, gallery).href);
      const ok = await page.evaluate(() => {
        const root = getComputedStyle(document.documentElement);
        return [root.getPropertyValue("--af-ring").trim(), document.documentElement.scrollWidth - innerWidth];
      });
      assert.equal(ok[0], await page.evaluate(() => window.afDesignTokens.Web.light.ring));
      assert.equal(ok[1], 0, path + " " + width);
    }
    const active = page.locator("#nav [aria-pressed=true]");
    const toRgb = hex => "rgb(" + hex.slice(1).match(/../g).map(c => parseInt(c, 16)).join(", ") + ")";
    const palette = await page.evaluate(() => window.afDesignTokens.Web.light);
    assert.equal(await active.evaluate(b => getComputedStyle(b).color), toRgb(palette.tile_fg));
    await page.locator("#go").hover();
    assert.equal(await page.locator("#go").evaluate(b => getComputedStyle(b).backgroundColor), toRgb(palette.ring));
    const first = page.locator("#stage iframe").first();
    await first.contentFrame().frameLocator("#stage iframe").locator("#root button").first().waitFor({state:"attached"});
    assert.match(await first.getAttribute("src"), /wireframes\.html\?embed.*#d-writing/);
    const composer = first.contentFrame().frameLocator("#stage iframe").locator("textarea:visible").first();
    for (const prefix of ["@", "/"]) {
      await composer.fill(prefix);
      const options = first.contentFrame().frameLocator("#stage iframe").locator("#af-candidates [role=option]");
      await options.first().waitFor({ state: "visible" });
      await composer.press("Enter");
      assert((await composer.inputValue()).length > 1);
      await composer.fill("");
    }
    await page.locator("#next").click();
    await first.contentFrame().frameLocator("#stage iframe").locator("#view").waitFor({state:"attached"});
    await page.locator("#prev").click();
    await page.locator('a[href="supplements/project-home/index.html"]').first().click();
    for (const platform of ["Android", "iOS", "Web", "Mac"]) {
      await page.locator("#device button").getByText(platform, { exact: true }).click();
      for (const theme of ["dark", "light"]) {
        await page.locator("#theme").selectOption(theme);
        const frame = page.locator("iframe").last();
        await frame.contentFrame().frameLocator("#stage iframe").locator("#root button").first().waitFor({state:"attached"});
        assert.match(await frame.getAttribute("src"), new RegExp("wireframes.html\\?embed&device=" + platform + "&theme=" + theme + "#d-writing"));
        const result = await frame.contentFrame().frameLocator("#stage iframe").locator("body").evaluate(body => {
          const computed = getComputedStyle(body);
          return [computed.backgroundColor, computed.getPropertyValue("--af-ring").trim(), document.documentElement.scrollWidth - innerWidth];
        });
        const colors = await page.evaluate(([d,t]) => window.afDesignTokens[d][t], [platform,theme]);
        assert.deepEqual(result, [toRgb(colors.bg), colors.ring, 0]);
      }
    }
  }
  assert.deepEqual(errors, []);
  console.log("8 gallery pages and 16 home previews passed");
} finally {
  await browser.close();
}
