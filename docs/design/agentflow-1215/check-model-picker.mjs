import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
let samples = 0;

try {
  for (const device of ["Mac", "Web", "iOS", "Android"]) {
    const mobile = device === "iOS" || device === "Android";
    const base = mobile ? ".mQuick .mod" : ".preview.model";
    const scenes = {
      "base-home": base,
      "base-model": base,
      "supp-composer": '[data-measure="model-picker-btn"]',
      "supp-composer-dialog": '[data-measure="model-picker-btn"]',
      ...(mobile ? { "flow-session": ".mobile-model" } : { "d-start": ".modelToggle" })
    };
    const page = await browser.newPage({ viewport: { width: 1700, height: 1070 }, offline: true });
    page.setDefaultTimeout(5000);
    page.on("pageerror", error => errors.push(error.message));
    for (const theme of ["dark", "light"]) {
      for (const [id, selector] of Object.entries(scenes)) {
        const label = [device, theme, id].join(" ");
        const url = new URL("wireframes.html", import.meta.url);
        url.searchParams.set("device", device);
        url.hash = id;
        await page.goto(url.href);
        await page.selectOption("#theme", theme);
        assert.equal(await page.locator("#dev").inputValue(), device, label);
        assert.equal(new URL(page.url()).hash, url.hash, label);
        const picker = page.frameLocator("#stage iframe").locator(selector + ":visible");
        await picker.waitFor();
        const metrics = await picker.evaluate(button => {
          const arrow = button.querySelector(":scope > svg:last-child");
          if (!arrow) return null;
          const style = getComputedStyle(button);
          const box = button.getBoundingClientRect();
          const icon = arrow.getBoundingClientRect();
          return {
            gap: box.right - icon.right - parseFloat(style.borderRightWidth),
            token: style.getPropertyValue("--af-s3u").trim(),
            visible: icon.width > 0 && icon.height > 0 && getComputedStyle(arrow).visibility === "visible"
          };
        });
        assert(metrics?.visible, label + " missing model picker arrow");
        assert.equal(metrics.token, "12px", label);
        assert(Math.abs(metrics.gap - parseFloat(metrics.token)) < 0.5, label + " right gap " + metrics.gap);
        samples++;
      }
    }
    await page.close();
  }
  assert.deepEqual(errors, []);
  console.log(samples, "model picker arrows passed at 12px inside the border");
} finally {
  await browser.close();
}
