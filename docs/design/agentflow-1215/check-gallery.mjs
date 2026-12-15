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
    const logo = page.locator(".brand .af-mark").first();
    assert.match(await logo.evaluate(el => getComputedStyle(el).backgroundImage), /data:image\/svg\+xml/);
    assert((await logo.boundingBox()).width > 0);
    const active = page.locator("#nav [aria-pressed=true]");
    const toRgb = hex => "rgb(" + hex.slice(1).match(/../g).map(c => parseInt(c, 16)).join(", ") + ")";
    const palette = await page.evaluate(() => window.afDesignTokens.Web.light);
    assert.equal(await active.evaluate(b => getComputedStyle(b).color), toRgb(palette.tile_fg));
    await page.locator("#go").hover();
    assert.equal(await page.locator("#go").evaluate(b => getComputedStyle(b).backgroundColor), toRgb(palette.ring));
    const first = page.locator("#stage iframe").first();
    await first.contentFrame().frameLocator("#stage iframe").locator("#root button").first().waitFor({state:"attached"});
    assert.match(await first.getAttribute("src"), /wireframes\.html\?embed.*#d-writing/);
    const preview = page.locator("#stage a.live").first();
    const href = await preview.evaluate(a => a.href);
    await preview.click();
    await page.waitForURL(href);
    const live = page.frameLocator("#stage iframe");
    const composer = live.locator("textarea:visible").first();
    for (const prefix of ["@", "/"]) {
      await composer.fill(prefix);
      const options = live.locator("#af-candidates [role=option]");
      await options.first().waitFor({ state: "visible" });
      await composer.press("Enter");
      assert((await composer.inputValue()).length > 1);
      await composer.fill("");
    }
    await page.goBack();
    await page.locator("#next").click();
    await first.contentFrame().frameLocator("#stage iframe").locator("#view").waitFor({state:"attached"});
    await page.locator("#prev").click();
    await page.locator("#grid").scrollIntoViewIfNeeded();
    const thumb = page.locator("#grid .live iframe").first();
    await thumb.waitFor({ state: "attached" });
    await page.setViewportSize({ width: width + 90, height: 900 });
    await page.waitForFunction(() => {
      const live = document.querySelector("#grid .live");
      return live?.clientWidth && Math.abs(live.querySelector("iframe").getBoundingClientRect().width - live.clientWidth) < 1;
    });
    await page.setViewportSize({ width, height: 900 });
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
  for (const theme of ["light", "dark"]) {
    await page.goto(new URL("journeys.html", gallery).href);
    await page.locator("#theme").selectOption(theme);
    const target = new URL(await page.locator("#currentPreview").evaluate(a => a.href));
    assert.equal(target.hash, "#d-start");
    assert.equal(target.searchParams.get("theme"), theme);
    await page.goto(new URL("Mobile.html?theme=" + theme, gallery).href);
    await page.locator('[data-id="palette"]').first().click();
    const swatches = page.locator(".swatches button");
    assert.equal(await swatches.count(), 5);
    const contrast = await swatches.evaluateAll(buttons => {
      const canvas = document.createElement("canvas").getContext("2d");
      function luminance(color) {
        canvas.fillStyle = color;
        canvas.fillRect(0, 0, 1, 1);
        const [r,g,b] = Array.from(canvas.getImageData(0, 0, 1, 1).data, n => {
          const c = n / 255;
          return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
        });
        return r * 0.2126 + g * 0.7152 + b * 0.0722;
      }
      return buttons.map(button => {
        const style = getComputedStyle(button);
        const a = luminance(style.color), b = luminance(style.backgroundColor);
        return (Math.max(a,b) + 0.05) / (Math.min(a,b) + 0.05);
      });
    });
    assert(Math.min(...contrast) >= 3, theme + " " + contrast.join(", "));
  }
  assert.deepEqual(errors, []);
  console.log("8 gallery pages and 16 home previews passed");
} finally {
  await browser.close();
}
