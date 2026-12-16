import {preview, readScreens} from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const screens = readScreens();
const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const gallery = new URL("../../../design/ui/agentflow/index.html", import.meta.url);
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
    const device = width === 360 ? "iOS" : "Web";
    await page.goto(new URL("?device=" + device + "#d-start", gallery).href);
    for (const path of ["1", "2", "3", "0"]) {
      const tab = page.locator('#tabs button[data-tab="' + path + '"]');
      await tab.click();
      assert.equal(await tab.getAttribute("aria-current"), "page");
      assert.equal(await page.locator("#dev").inputValue(), device);
      const ok = await page.evaluate(() => {
        const root = getComputedStyle(document.documentElement);
        return [root.getPropertyValue("--af-ring").trim(), document.documentElement.scrollWidth - innerWidth];
      });
      assert.equal(ok[0], await page.evaluate(() => window.afDesignTokens.Web.light.ring));
      assert.equal(ok[1], 0, path + " " + width);
    }
    const logo = page.locator(".logo .app-icon").first();
    assert.match(await logo.evaluate(el => el.src), /data:image\/svg\+xml/);
    assert((await logo.boundingBox()).width > 0);
    const active = page.locator("#links .on");
    assert.equal(await page.locator("#links [data-go]").count(), screens.length + 15);
    const toRgb = hex => "rgb(" + hex.slice(1).match(/../g).map(c => parseInt(c, 16)).join(", ") + ")";
    const palette = await page.evaluate(() => window.afDesignTokens.Web.light);
    assert.equal(await active.evaluate(b => getComputedStyle(b).color), toRgb(palette.tile_fg));
    await page.locator("#tabs button.on").hover();
    assert.equal(await page.locator("#tabs button.on").evaluate(b => getComputedStyle(b, "::after").backgroundColor), toRgb(palette.ring));
    const first = page.locator("#viewport iframe").first();
    const surface = platform => ["Android", "iOS"].includes(platform)
      ? first.contentFrame().frameLocator("iframe").first() : first.contentFrame();
    await surface(device).locator("#root button").first().waitFor({state:"attached"});
    assert.equal(await active.getAttribute("data-go"), "d-start");
    assert((await first.getAttribute("title")).endsWith(" · " + device));
    const open = page.locator("#viewport");
    const href = new URL("?embed&device=" + device + "#d-start", gallery).href;
    await open.waitFor();
    await page.goto(href);
    await page.waitForURL(href);
    const live = page.frameLocator("#viewport iframe");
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
    const navigate = async (direction, id) => {
      const button = page.locator('.screenwork:not([hidden]) .toolbar [data-act="' + direction + '"]');
      if (await button.isVisible()) await button.click();
      else {
        await page.locator("#hamb").click();
        const target = page.locator('#links [data-go="' + id + '"]');
        await target.evaluate(b => b.closest("details").open = true);
        await target.click();
      }
      assert.equal(await active.getAttribute("data-go"), id);
    };
    const next = screens[screens.findIndex(s => s.id === "d-start") + 1];
    await navigate("next", next.id);
    await surface(device).locator("body").waitFor({state:"attached"});
    await navigate("prev", "d-start");
    await page.locator("#viewport").scrollIntoViewIfNeeded();
    const thumb = page.locator("#viewport .mount iframe").first();
    await thumb.waitFor({ state: "attached" });
    await page.setViewportSize({ width: width + 90, height: 900 });
    await page.waitForFunction(() => {
      const live = document.querySelector("#viewport .mount");
      return live?.clientWidth && Math.abs(live.querySelector("iframe").getBoundingClientRect().width - live.clientWidth) < 1;
    });
    await page.setViewportSize({ width, height: 900 });
    assert.equal(await active.getAttribute("data-go"), "d-start");
    await surface(device).locator(".af-box textarea").waitFor();
    for (const platform of ["Android", "iOS", "Web", "Mac"]) {
      await page.selectOption("#dev", platform);
      for (const theme of ["dark", "light"]) {
        await page.locator('#themes [data-theme="' + theme + '"]').click();
        const frame = surface(platform);
        await frame.locator("#root button").first().waitFor({state:"attached"});
        assert.equal(await active.getAttribute("data-go"), "d-start");
        assert((await first.getAttribute("title")).endsWith(" · " + platform));
        assert.equal(await page.locator("#themes .on").getAttribute("data-theme"), theme);
        const expected = await page.evaluate(([d,t]) => window.afDesignTokens[d][t].ring, [platform, theme]);
        await frame.locator("body").evaluate(async (body,value) => {
          for (let i=0; i<30 && getComputedStyle(body).getPropertyValue("--af-ring").trim() !== value; i++)
            await new Promise(requestAnimationFrame);
          await Promise.all(document.getAnimations().filter(a=>a instanceof CSSTransition).map(a=>a.finished.catch(()=>{})));
        },expected);
        const result = await frame.locator("body").evaluate(body => {
          const computed = getComputedStyle(body);
          return [computed.backgroundColor, computed.getPropertyValue("--af-ring").trim(), document.documentElement.scrollWidth - innerWidth];
        });
        const colors = await page.evaluate(([d,t]) => window.afDesignTokens[d][t], [platform,theme]);
        assert.deepEqual(result, [toRgb(colors.bg), colors.ring, 0]);
      }
    }
  }
  for (const theme of ["light", "dark"]) {
    await preview(page, "Web", theme, "d-start", false);
    assert.equal(await page.locator("#themes .on").getAttribute("data-theme"), theme);
    const target = new URL(page.url());
    assert.equal(target.hash, "#d-start");
    assert.equal(target.searchParams.get("theme"), theme);
    await page.locator('.screenwork:not([hidden]) .quick [data-go="review-home"]').click();
    await page.locator(".rv-title h1").waitFor();
    assert.equal(await page.locator("#tabs .on").getAttribute("data-tab"), "3");
    const mobile = await preview(page, "iOS", theme, "flow-bot");
    await mobile.locator('[data-id="palette"]:visible').first().click();
    const swatches = mobile.locator(".swatches button");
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
