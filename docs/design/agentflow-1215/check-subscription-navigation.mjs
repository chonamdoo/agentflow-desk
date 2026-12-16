import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { preview } from "./preview.mjs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
let validated = 0;
try {
  for (const [device, width] of [["Mac", 1280], ["Web", 1440], ["Android", 360], ["iOS", 390]]) {
    const page = await browser.newPage({ offline: true, viewport: { width, height: 840 } });
    page.setDefaultTimeout(4000);
    page.on("pageerror", error => errors.push(error.message));
    for (const theme of ["light", "dark"]) {
      const frame = await preview(page, device, theme, "d-start");
      const label = [device, theme].join(" ");
      if (width > 640) {
        const strip = frame.locator(".aq-strip");
        const services = strip.locator(".aq-service:visible");
        await services.first().waitFor();
        assert.equal(await services.count(), 3, label);
        const popup = frame.locator("#aq-floating[open]");
        for (const button of await services.all()) {
          await button.click();
          await popup.waitFor();
          assert.equal(await popup.locator(".aq-sub").count(), 2, label);
          assert.equal(await popup.locator(".aq-links button").count(), 2, label);
          const box = await popup.boundingBox();
          assert(box.x >= 0 && box.y >= 0 && box.x + box.width <= width && box.y + box.height <= 840, label);
          await page.keyboard.press("Escape");
          await popup.waitFor({ state: "hidden" });
        }
        await strip.evaluate(el => { const host = el.getRootNode().host;
          for (const property of ["width", "min-width", "max-width"]) {
            host.style.setProperty(property, "112px", "important");
          } });
        const overflow = strip.locator(".aq-overflow");
        await overflow.waitFor();
        assert.equal(await overflow.innerText(), "+2", label);
        await overflow.click();
        await popup.waitFor();
        assert.equal(await popup.locator(".aq-sub").count(), 4, label);
        await popup.locator('[data-quota="all"]').click();
        await frame.locator("[data-aq-manage]").first().waitFor();
      } else {
        const field = frame.locator(".af-entry textarea").first();
        await field.fill("작성 중인 메시지");
        await frame.getByRole("button", {name: "메뉴 열기"}).click();
        const drawer = frame.locator(".mh-drawer[open]");
        await drawer.getByRole("button", {name: "내 사용량"}).waitFor();
        await drawer.getByRole("button", {name: "메뉴 닫기"}).click();
        await drawer.waitFor({state: "hidden"});
        assert.equal(await field.inputValue(), "작성 중인 메시지", label);
        const sent = await preview(page, device, theme, "flow-sent");
        assert.match(await sent.locator("body").innerText(), /재연결 테스트를 확인해 줘/, label);
      }
      validated++;
    }
    await page.close();
  }
  assert.deepEqual(errors, []);
  console.log(validated, "subscription and navigation journeys passed");
} finally {
  await browser.close();
}
