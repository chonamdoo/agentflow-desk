import { preview, readScreens } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const screens = readScreens();
const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const rgb = hex => "rgb(" + hex.slice(1).match(/../g).map(c => parseInt(c, 16)).join(", ") + ")";
try {
  const sizes = { Android: [360, 740], iOS: [390, 844], Web: [1280, 800], Mac: [1440, 900] };
  const counts = await Promise.all(Object.entries(sizes).map(async ([device, [width, height]]) => {
    const p = await browser.newPage({ offline: true, viewport: {width, height} });
    p.setDefaultTimeout(5000);
    p.on("pageerror", e => errors.push([device, p.url(), e.message]));
    const views = screens.filter(s => s.views[device]);
    assert.equal(new Set(views.map(v => v.id)).size, views.length);
    for (const {id, views: platforms} of views) {
      const kind = platforms[device][0];
      for (const mode of ["light", "dark"]) {
        const frame = await preview(p, device, mode, id);
        const colors = await p.evaluate(([d,t]) => window.afDesignTokens[d][t], [device, mode]);
        assert.equal(await p.locator("#dev").inputValue(), device);
        assert.equal(await p.locator("#themes .on").getAttribute("data-theme"), mode);
        const surface = ["base", "final"].includes(kind) ? "#view" : kind === "mob" ? ".phone" : "body";
        const actual = await frame.locator(surface).first().evaluate(el => {
          const style = getComputedStyle(el);
          return [style.backgroundColor, style.color, style.getPropertyValue("--af-ring").trim(),
            document.documentElement.scrollWidth - innerWidth, Boolean(document.body.innerText.trim())];
        });
        const label = [device, id, mode].join(" ");
        assert.deepEqual(actual, [rgb(colors.bg), rgb(colors.fg), colors.ring, 0, true], label);
        assert.deepEqual(await frame.locator("body").evaluate(() => [innerWidth,innerHeight]), [width,height], label);
      }
    }
    await p.close();
    return views.length * 2;
  }));
  assert.deepEqual(errors, []);
  const count = counts.reduce((a, b) => a + b);
  assert.equal(count, 1678);
  console.log(count, "light and dark gallery routes passed");
} finally {
  await browser.close();
}
