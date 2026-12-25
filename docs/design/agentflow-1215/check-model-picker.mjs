import { preview } from "./preview.mjs";
import { cancelRecordingFixture } from "./check-recording-fixture.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const desktopScenes = ["base-home", "base-model", "supp-composer", "supp-composer-dialog", "d-start"];
const mobileScenes = ["base-home", "base-model", "supp-composer", "supp-composer-dialog", "flow-session", "d-start", "d-writing"];
let samples = 0;

try {
  for (const [device, width] of [["Mac", 1700], ["Web", 1700], ["iOS", 390], ["Android", 390], ["iOS", 239], ["Android", 239]]) {
    const mobile = device === "iOS" || device === "Android";
    const scenes = mobile ? mobileScenes : desktopScenes;
    const page = await browser.newPage({ viewport: { width, height: mobile ? 844 : 1070 }, offline: true });
    page.setDefaultTimeout(5000);
    page.on("pageerror", error => errors.push(error.message));
    for (const theme of ["dark", "light"]) {
      for (const id of scenes) {
        const label = [device, width, theme, id].join(" ");
        const frame = await preview(page, device, theme, id);
        assert.equal(await page.locator("#dev").inputValue(), device, label);
        assert.equal(new URL(page.url()).hash, "#" + id, label);
        if (id === "supp-composer" || id === "supp-composer-dialog") {
          if (id === "supp-composer-dialog") {
            const dialog = frame.getByRole(mobile ? "dialog" : "alertdialog");
            await dialog.waitFor();
            await dialog.getByRole("button", { name: "취소 · 초안 유지", exact: true }).click();
            await dialog.waitFor({ state: "hidden" });
          }
          await cancelRecordingFixture(frame, label);
        }
        const picker = frame.locator(".af-bar .af-comp-model:visible");
        await picker.waitFor();
        assert.equal(await picker.count(), 1, label);
        assert(await picker.isVisible(), label);
        const metrics = await picker.evaluate((button, mobile) => {
          const svgs = button.querySelectorAll("svg");
          const arrow = button.querySelector(".af-model-chevron svg") || svgs[svgs.length - 1];
          if (!arrow) return null;
          const style = getComputedStyle(button);
          const box = button.getBoundingClientRect();
          const icon = arrow.getBoundingClientRect();
          return {
            gap: box.right - icon.right - parseFloat(style.borderRightWidth),
            token: style.getPropertyValue(mobile ? "--af-s1_5u" : "--af-s3u").trim(),
            size: [icon.width, icon.height],
            hit: [box.width, box.height],
            inside: box.left >= 0 && box.right <= innerWidth && icon.left >= box.left && icon.right <= box.right,
            visible: icon.width > 0 && icon.height > 0 && getComputedStyle(arrow).visibility === "visible"
          };
        }, mobile);
        assert(metrics?.visible, label + " missing model picker arrow");
        assert.equal(metrics.token, mobile ? "6px" : "12px", label);
        if (mobile) {
          const hit = device === "iOS" ? 44 : 48;
          assert(metrics.inside && metrics.hit.every(v => v >= hit), label + " touch target " + metrics.hit);
          assert.deepEqual(metrics.size, [16, 16], label);
        }
        assert(Math.abs(metrics.gap - parseFloat(metrics.token)) < 0.5, label + " right gap " + metrics.gap);
        samples++;
      }
    }
    await page.close();
  }
  assert.deepEqual(errors, []);
  console.log(samples, "model picker arrows passed at 12px desktop and 6px mobile");
} finally {
  await browser.close();
}
