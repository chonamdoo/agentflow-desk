import { preview } from "./preview.mjs";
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
async function checkComposer(screen, selector, mentions, skills) {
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
    const category = prefix === "@" ? "봇과 파일 멘션" : "스킬과 명령";
    assert.equal(await menu.getAttribute("aria-label"), category);
    const headings = await menu.locator(".af-cap").allTextContents();
    assert.deepEqual(headings.map(s => s.split("·")[0].trim()).filter(s => s !== "고정 스킬"), prefix === "@" ? ["봇","파일"] : ["스킬","명령"]);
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
    assert.equal(await options.count(), 0);
    await menu.locator('[role="status"]').waitFor();
    await input.press("Escape");
    await closed(prefix + "없는후보");
  }
  const project = selector === "#prompt";
  await input.fill(project ? "다시 @read" : "다시 @딥");
  await options.click();
  await closed(project ? "다시 @README.md " : selector === "#prompt" ? "다시 @딥 드릴 " : "다시 @deep-drill ");
  await input.fill("이동 @");
  await menu.waitFor();
  const first = await selected.getAttribute("aria-label");
  await input.press("Tab");
  await closed("이동 " + first.slice(first.lastIndexOf("@")) + " ");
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
const mentions = ["딥 드릴 @deep-drill", "PR 리뷰 @pr-review", "UI 디자인 @ui-design", "글 다듬기 @writing-editor", "일정 도우미 @schedule-helper", "@README.md", "@package.json", "@AGENTS.md", "@bot.json"];
const skills = ["/skill:multi-platform-ui-design", "/skill:code-review", "/skill:bug-investigation", "/skill:schedule-helper", "/skill:write-for-work", "/skill:summary", "/side", "/btw", "/fork", "/mcp", "/model", "/effort", "/swarm"];
try {
  for (const device of ["Mac", "Web", "iOS", "Android"]) {
    const page = await openPage(1700, 1070);
    for (const theme of ["dark", "light"]) {
      for (const id of ["d-start", "d-writing"]) {
        const frame = await preview(page, device, theme, id);
        assert.equal(await page.locator("#dev").inputValue(), device);
        const screen = frame;
        await checkComposer(screen, ".composer textarea", mentions, skills);
      }
    }
    await page.close();
  }
  for (const width of [360, 1280]) {
    const page = await openPage(width, 820);
    const frame = await preview(page, width < 600 ? "Android" : "Web", "dark", "project-flow");
    const project = () => checkComposer(frame, "#prompt", [...mentions, "검토 안 된 에이전트 작업 @pending-review", "버그 조사 @bug-investigation", "워크스페이스 정리 @workspace-cleanup", "이메일 요약 @email-summary"], skills);
    await project();
    await frame.locator("[data-act=options]").click();
    await frame.locator("dialog [data-act=theme]").click();
    await frame.locator("html.light").waitFor();
    await project();
    await page.close();
  }
  assert.deepEqual(errors, []);
  console.log(samples, "offline composer candidate scenarios passed");
} finally {
  await browser.close();
}
