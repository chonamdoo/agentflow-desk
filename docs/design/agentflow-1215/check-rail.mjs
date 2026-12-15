import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const name = "여름도서관-2026-자료정리-긴프로젝트이름";
const errors = [];
let samples = 0;
try {
  for (const device of ["Mac", "Web"]) {
    for (const theme of ["dark", "light"]) {
      const page = await browser.newPage({ viewport: { width: 1700, height: 1070 }, offline: true });
      page.setDefaultTimeout(5000);
      page.on("pageerror", error => errors.push(error.message));
      for (const id of ["d-start", "base-home"]) {
        const url = new URL("wireframes.html", import.meta.url);
        url.searchParams.set("device", device);
        url.hash = id;
        await page.goto(url.href);
        await page.selectOption("#theme", theme);
        const screen = page.frameLocator("#stage iframe").first();
        const add = screen.locator("[data-project-heading] button").first();
        await add.click();
        const input = screen.locator("#projectName,#pname").first();
        await input.fill(name);
        await input.press("Enter");
        const row = screen.locator("[data-project-row]").filter({ hasText: name }).first();
        await row.scrollIntoViewIfNeeded();
        assert.equal(await row.locator("[data-project-name]").getAttribute("title"), name);
        const expected = await page.evaluate(([platform, mode]) => window.afDesignTokens[platform][mode], [device, theme]);
        const valid = await row.evaluate((el, expected) => {
          const label = el.querySelector("[data-project-name]");
          const add = el.ownerDocument.querySelector("[data-project-heading] button");
          const bounds = add.parentElement.getBoundingClientRect();
          const rect = add.getBoundingClientRect();
          const buttons = [...el.children];
          const tokens = getComputedStyle(el);
          const probe = el.ownerDocument.createElement("span");
          probe.style.color = expected.s3;
          el.append(probe);
          const background = getComputedStyle(probe).color;
          probe.remove();
          return Object.entries(expected).every(([key, value]) => tokens.getPropertyValue("--af-" + key).trim() === value) &&
            tokens.backgroundColor === background &&
            Math.abs(bounds.right - rect.right) < 1 &&
            Math.abs(bounds.top + bounds.bottom - rect.top - rect.bottom) < 1 &&
            el.scrollWidth <= el.clientWidth &&
            buttons.every((button, index) => button.clientWidth > 0 &&
              getComputedStyle(button).opacity !== "0" &&
              (!index || buttons[index - 1].getBoundingClientRect().right <= button.getBoundingClientRect().left + 0.5)) &&
            [el, label].every(target => {
              const style = getComputedStyle(target);
              return style.boxShadow === "none" && style.outlineStyle === "none" &&
                (style.borderWidth === "0px" || style.borderColor === "rgba(0, 0, 0, 0)");
            });
        }, expected);
        assert(valid, [device, theme, id].join(" "));
        samples++;
      }
      await page.close();
    }
  }
  const project = await browser.newPage({ viewport: { width: 1440, height: 900 }, offline: true });
  project.setDefaultTimeout(5000);
  await project.goto(new URL("project-flow.html", import.meta.url).href);
  await project.locator("[data-project-heading] button").click();
  await project.frameLocator("#stage iframe").first().locator("#pname").waitFor();
  assert.deepEqual(errors, []);
  console.log(samples, "project additions and standalone navigation passed");
} finally {
  await browser.close();
}
