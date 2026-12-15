import assert from "node:assert/strict";
import { createRequire } from "node:module";
const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
async function openPage(width, height) {
  const page = await browser.newPage({ viewport: { width, height }, offline: true });
  page.setDefaultTimeout(3000);
  page.on("pageerror", error => errors.push(error.message));
  return page;
}
const errors = [];
let samples = 0;
async function checkComposer(screen, selector, mentions, skills, mentionTitle) {
  const input = screen.locator(selector);
  const menu = screen.locator("#af-candidates");
  const options = menu.locator('[role="option"]');
  const selected = menu.locator('[role=option][aria-selected="true"]');
  async function active(label) {
    assert.equal(await selected.getAttribute("aria-label"), label);
    assert.equal(await input.getAttribute("aria-controls"), "af-candidates");
    assert.equal(await input.getAttribute("aria-activedescendant"), await selected.getAttribute("id"));
    assert(await input.evaluate(el => el === document.activeElement));
    assert(await selected.evaluate(el => {
      const row = el.getBoundingClientRect();
      const box = el.parentElement.getBoundingClientRect();
      return row.height > 0 && row.top >= box.top - 1 && row.bottom <= box.bottom + 1 &&
        row.top >= 0 && row.bottom <= innerHeight && row.left >= 0 && row.right <= innerWidth;
    }));
  }
  async function closed(value, focused = true) {
    await menu.waitFor({ state: "hidden" });
    assert.equal(await options.count(), 0);
    assert.equal(await input.getAttribute("aria-controls"), null);
    assert.equal(await input.getAttribute("aria-activedescendant"), null);
    assert.equal(await input.evaluate(el => el === document.activeElement), focused);
    assert.equal(await input.inputValue(), value);
  }
  for (const [prefix, names] of [["@", mentions], ["/", skills]]) {
    await input.fill("검토 " + prefix);
    await menu.waitFor();
    const category = prefix === "@" ? mentionTitle : "명령어 및 스킬";
    assert.equal(await menu.getAttribute("aria-label"), category);
    assert.equal(await menu.evaluate(el => getComputedStyle(el, "::before").content), JSON.stringify(category));
    const labels = await options.evaluateAll(rows => rows.map(row => row.getAttribute("aria-label")));
    assert.deepEqual(labels.toSorted(), names.toSorted());
    await active(labels[0]);
    await input.press("ArrowUp");
    await active(labels.at(-1));
    await input.press("ArrowDown");
    await active(labels[0]);
    await input.press("ArrowDown");
    await active(labels[1]);
    await input.press("Enter");
    await closed("검토 " + labels[1].slice(labels[1].indexOf(prefix)) + " ");
    await input.fill("취소 " + prefix);
    await menu.waitFor();
    await input.press("Escape");
    await closed("취소 " + prefix);
    await input.fill(prefix + "없는후보");
    await closed(prefix + "없는후보");
  }
  const project = mentions.includes("@README.md");
  await input.fill(project ? "다시 @read" : "다시 @딥");
  await options.click();
  await closed(project ? "다시 @README.md " : selector === "#prompt" ? "다시 @딥 드릴 " : "다시 @deep-drill ");
  await input.fill("이동 @");
  await menu.waitFor();
  await input.press("Tab");
  await closed("이동 @", false);
  await input.fill("검토 /");
  await menu.waitFor();
  await input.blur();
  await closed("검토 /", false);
  await input.fill("선택 /");
  await menu.waitFor();
  await input.press("ControlOrMeta+a");
  await closed("선택 /");
  samples++;
}
try {
  for (const device of ["Mac", "Web", "iOS", "Android"]) {
    const page = await openPage(1700, 1070);
    for (const theme of ["dark", "light"]) {
      for (const id of ["d-start", "d-writing"]) {
        await page.goto(new URL("wireframes.html?device=" + device + "#" + id, import.meta.url).href);
        await page.selectOption("#theme", theme);
        assert.equal(await page.locator("#dev").inputValue(), device);
        const screen = page.frameLocator("#stage iframe").first();
        const mentions = id === "d-start" ? ["딥 드릴 @deep-drill", "PR 리뷰 @pr-review", "UI 디자인 @ui-design",
          "글 다듬기 @writing-editor", "일정 도우미 @schedule-helper"] : ["@README.md", "@package.json"];
        await checkComposer(screen, ".composer textarea", mentions, ["/write-for-work", "/code-review"], id === "d-start" ? "봇" : "파일");
      }
    }
    await page.close();
  }
  for (const width of [360, 1280]) {
    const page = await openPage(width, 820);
    await page.goto(new URL("project-flow.html", import.meta.url).href);
    const project = () => checkComposer(page, "#prompt", ["@신청 검토", "@딥 드릴"], ["/리뷰", "/요약"], "멘션");
    await project();
    await page.locator("[data-act=options]").click();
    await page.locator("dialog [data-act=theme]").click();
    await page.locator("html.light").waitFor();
    await project();
    await page.close();
  }
  assert.deepEqual(errors, []);
  console.log(samples, "offline composer candidate scenarios passed");
} finally {
  await browser.close();
}
