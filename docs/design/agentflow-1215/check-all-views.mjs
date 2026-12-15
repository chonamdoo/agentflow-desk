import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const rgb = hex => "rgb(" + hex.slice(1).match(/../g).map(c => parseInt(c, 16)).join(", ") + ")";
try {
  const page = await browser.newPage({ offline: true });
  await page.goto(new URL("../../../design/ui/agentflow/all.html", import.meta.url).href);
  const routes = await page.evaluate(() => [...document.querySelectorAll("figure[data-size]")].map(f => {
    const d = screens.get(f.closest("article").id);
    const width = Number(f.dataset.size);
    const mode = f.closest(".pictures").dataset.theme;
    return {
      width,
      mode,
      key: d.k,
      url: new URL(screenURL(d, width, mode, true), location.href).href,
      height: screenHeight(d, width)
    };
  }));
  await page.close();
  assert.equal(new Set(routes.map(r => r.url)).size, routes.length);
  assert.equal(routes.length, 1172);
  const sizes = { Android: 360, iOS: 390, Web: 1280, Mac: 1440 };
  const counts = await Promise.all(Object.entries(sizes).map(async ([device, width]) => {
    const p = await browser.newPage({ offline: true, viewport: { width: 1440, height: 900 } });
    p.setDefaultTimeout(5000);
    p.on("pageerror", e => errors.push([device, p.url(), e.message]));
    await p.goto(new URL("wireframes.html?device=" + device, import.meta.url).href);
    const { views, palette } = await p.evaluate(d => ({
      views: cases.filter(x => x.views[d]).map(x => [x.id, x.views[d][0]]),
      palette: window.afDesignTokens[d]
    }), device);
    const frame = p.frameLocator("#stage iframe");
    for (const [id, kind] of views) {
      for (const mode of ["light", "dark"]) {
        await p.evaluate(([id, device, mode]) => {
          dev.value = device;
          theme.value = mode;
          item = byId(id);
          draw();
        }, [id, device, mode]);
        const surface = ["base", "final"].includes(kind) ? "#view" : kind === "mob" ? ".phone" : "body";
        const actual = await frame.locator(surface).first().evaluate(el => {
          const style = getComputedStyle(el);
          return [style.backgroundColor, style.color, style.getPropertyValue("--af-ring").trim(),
            document.documentElement.scrollWidth - innerWidth, Boolean(document.body.innerText.trim())];
        });
        const colors = palette[mode];
        assert.deepEqual(actual, [rgb(colors.bg), rgb(colors.fg), colors.ring, 0, true], [device, id, mode].join(" "));
      }
    }
    for (const route of routes.filter(r => r.width === width)) {
      const { mode, height, key, url } = route;
      await p.setViewportSize({ width, height });
      await p.goto(url);
      const current = await p.evaluate(() => [item.id, dev.value, theme.value]);
      assert.deepEqual(current, [key === "home" ? "d-writing" : "base-" + key, device, mode], url);
      const size = await frame.locator("body").evaluate(el => [
        innerWidth, innerHeight, document.documentElement.scrollWidth, Boolean(el.innerText.trim())
      ]);
      assert.deepEqual(size, [width, height, width, true], url);
    }
    await p.close();
    return views.length * 2;
  }));
  assert.deepEqual(errors, []);
  console.log(counts.reduce((a, b) => a + b), "wireframe renders and", routes.length, "gallery routes passed");
} finally {
  await browser.close();
}
