import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { preview } from "./preview.mjs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
try {
  for (const [device, width] of [["Web", 1250], ["Mac", 1040], ["iOS", 390], ["Android", 320]]) {
    for (const theme of ["light", "dark"]) {
      const page = await browser.newPage({ offline: true, viewport: { width, height: 820 }, reducedMotion: "reduce" });
      page.on("pageerror", e => errors.push(e.message));
      page.setDefaultTimeout(3500);
      const frame = await preview(page, device, theme, "base-pref2");
      const panel = frame.locator("#evaluation");
      const action = key => frame.locator('[data-ac="eval:' + key + '"]');
      const toggle = action("toggle");
      const project = panel.locator("select");
      const measure = async state => {
        const metrics = await panel.evaluate(el => ({
          width: el.clientWidth,
          alignedUnits: [...el.querySelectorAll(".ev-quantity")].filter(n => n.clientHeight === n.querySelector("input").offsetHeight).length,
          overflow: [el, ...el.querySelectorAll("button,label,.ac-line")].filter(n => n.scrollWidth > n.clientWidth + 1).map(n => n.outerHTML.slice(0, 100)),
          asymmetric: [...el.querySelectorAll("button")].filter(n => {
            const style = getComputedStyle(n);
            return Math.abs(parseFloat(style.paddingTop) - parseFloat(style.paddingBottom)) > 1.5;
          }).length,
        }));
        console.log(device, theme, state, metrics.width);
        assert(metrics.width > 0);
        assert.equal(metrics.alignedUnits, state === "off" ? 0 : 2);
        assert.deepEqual(metrics.overflow, []);
        assert.equal(metrics.asymmetric, 0);
        if (process.env.AF_PREVIEW_OUTPUT) {
          const path = process.env.AF_PREVIEW_OUTPUT + "/" + device + "-" + theme + "-" + state;
          await panel.evaluate(el => el.parentElement.previousElementSibling.scrollIntoView({block: "start"}));
          await page.screenshot({path: path + ".png"});
          if (state === "on") {
            await panel.evaluate(el => el.scrollIntoView({block: "end"}));
            await page.screenshot({path: path + "-end.png"});
          }
        }
      };
      await panel.waitFor();
      assert.equal(await toggle.getAttribute("aria-checked"), "false");
      assert.equal(await panel.locator("input").count(), 0);
      await measure("off");
      await toggle.click();
      assert.equal(await panel.locator('[aria-pressed]').count(), 7);
      assert.equal(await panel.locator("#evLimit").inputValue(), "12");
      await action("Claude").click();
      await action("Antigravity").click();
      assert(await action("Codex").isDisabled());
      await action("Antigravity").click();
      await action("스킬 변경").click();
      await panel.locator("#evLimit").fill("2");
      await panel.locator("#evIdle").fill("0");
      assert(await action("save").isDisabled());
      assert(await panel.locator("[role=alert]").isVisible());
      assert(await panel.locator("#evIdle").evaluate(el => !el.checkValidity()));
      await panel.locator("#evIdle").fill("12");
      await action("save").click();
      await measure("on");
      await action("plan").click();
      const dialog = frame.locator("#acDialog");
      assert.match(await dialog.innerText(), /8회/);
      await page.keyboard.press("Escape");
      assert.equal(await dialog.count(), 0);
      assert.equal(await action("export").count(), 0);
      await action("plan").click();
      await action("confirm").click();
      assert.match(await panel.innerText(), /예시/);
      await action("export").click();
      assert.match(await dialog.innerText(), /파일을 저장하지/);
      await page.keyboard.press("Escape");
      await action("import").click();
      await action("replay").click();
      assert(await action("replay").isDisabled());
      assert(await action("plan").isDisabled());
      assert.match(await panel.innerText(), /토큰/);
      await action("history").click();
      assert.match(await dialog.innerText(), /보류/);
      await page.keyboard.press("Escape");
      await project.selectOption({index: 1});
      assert.equal(await toggle.getAttribute("aria-checked"), "false");
      await project.selectOption({index: 0});
      assert.equal(await panel.locator("#evIdle").inputValue(), "12");
      await action("restore").click();
      assert.equal(await toggle.getAttribute("aria-checked"), "false");
      await page.close();
    }
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
