import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { preview } from "./preview.mjs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const failures = [];
const forbiddenDest = /(?:^|\s)(?:\/pm|\/project|@project)(?:\s|$)|reading-club|atlas-web|atlas-api/i;

async function waitFrames(frame) {
  await frame.locator("body").evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
}

async function readFocusState(plusLocator) {
  return plusLocator.evaluate(plusEl => {
    const active = document.activeElement;
    if (!active) return { isPlus: false, hidden: true, tag: "none" };
    const style = getComputedStyle(active);
    const rect = active.getBoundingClientRect();
    const hidden =
      style.display === "none" ||
      style.visibility === "hidden" ||
      Boolean(active.closest(".af-aux-hidden,[hidden],[aria-hidden='true']")) ||
      (rect.width === 0 && rect.height === 0);
    return { isPlus: active === plusEl, hidden, tag: active.tagName };
  });
}

async function assertSingleRowHits(locators, viewportWidth, label) {
  const boxes = [];
  for (const [name, locator] of locators) {
    await locator.waitFor({ state: "visible" });
    const box = await locator.boundingBox();
    assert(box, `${label} ${name} box`);
    assert(
      box.width >= 44 && box.height >= 44,
      `${label} ${name} hit ${box.width.toFixed(1)}x${box.height.toFixed(1)}`
    );
    assert(
      box.x >= 0 && box.x + box.width <= viewportWidth + 1,
      `${label} ${name} viewport bounds`
    );
    boxes.push({ name, ...box });
  }
  const centers = boxes.map(b => b.y + b.height / 2);
  assert(Math.max(...centers) - Math.min(...centers) <= 4, `${label} single row`);
  const ordered = [...boxes].sort((a, b) => a.x - b.x);
  for (let i = 0; i < ordered.length - 1; i++) {
    assert(
      ordered[i].x + ordered[i].width <= ordered[i + 1].x + 1,
      `${label} overlap ${ordered[i].name}/${ordered[i + 1].name}`
    );
  }
}

async function openPreview(page, device, state, viewport = { width: 1280, height: 800 }) {
  await page.setViewportSize(viewport);
  return preview(page, device, "dark", state);
}

function composerLocators(frame) {
  return {
    field: frame.locator(".af-entry textarea:visible").first(),
    plus: frame.locator(".af-entry:visible .af-file:visible").first(),
    mic: frame.locator(".af-entry:visible .af-voice:visible").first(),
    recBar: frame.locator(".af-rec-bar:visible").first(),
    normalBar: frame.locator(".af-entry:visible .af-bar").first(),
    options: frame.locator("[data-af-option]:visible"),
    menu: frame.locator("#af-plus-menu"),
    chips: frame.locator(".af-target-chip:visible"),
  };
}

async function cancelRecording(recBar, normalBar) {
  await recBar.locator(".af-rec-cancel:visible").first().click();
  await recBar.waitFor({ state: "hidden" });
  if (normalBar) await normalBar.waitFor({ state: "visible" });
}

async function assertNoFakeDestinations(page, frame, label) {
  const { field, options, chips } = composerLocators(frame);
  await field.waitFor({ state: "visible" });
  assert.equal(await chips.count(), 0, `${label} initial no target chip`);

  await field.fill("");
  await field.focus();
  await page.keyboard.type("/");
  await options.first().waitFor({ state: "visible" });
  const slashTexts = (await options.allInnerTexts()).map(t => t.trim());
  assert(slashTexts.length > 0, `${label} slash skills reachable`);
  assert(!slashTexts.some(t => forbiddenDest.test(t)), `${label} slash excludes fake destinations`);
  await page.keyboard.press("Escape");
  await options.first().waitFor({ state: "hidden" });

  await field.fill("");
  await field.focus();
  await page.keyboard.type("@");
  await options.first().waitFor({ state: "visible" });
  const atTexts = (await options.allInnerTexts()).map(t => t.trim());
  assert(atTexts.length > 0, `${label} at bot suggestions reachable`);
  assert(!atTexts.some(t => forbiddenDest.test(t)), `${label} at excludes fake destinations`);
  await page.keyboard.press("Escape");
  await options.first().waitFor({ state: "hidden" });

  for (const probe of ["/pm", "/project", "@project"]) {
    await field.fill("");
    await field.focus();
    await page.keyboard.type(probe);
    await waitFrames(frame);
    const probeTexts = (await options.allInnerTexts()).map(t => t.trim());
    assert(!probeTexts.some(t => forbiddenDest.test(t)), `${label} ${probe} excluded`);
    assert.equal(await chips.count(), 0, `${label} ${probe} no target chip`);
  }
}

async function run(name, fn) {
  const page = await browser.newPage({ offline: true, reducedMotion: "reduce" });
  const pageErrors = [];
  page.setDefaultTimeout(3000);
  page.on("pageerror", err => pageErrors.push(err.message));
  try {
    await fn(page);
    assert.deepEqual(pageErrors, [], `${name} pageerror`);
    console.log("PASS", name);
  } catch (err) {
    failures.push(`${name}: ${err?.message || err}`);
    console.error("FAIL", name, err?.message || err);
  } finally {
    await page.close();
  }
}

try {
  await run("recording-cancel-button-preserves-later-edits", async page => {
    const label = "Web-1280-dark-base-home-cancel-button";
    const frame = await openPreview(page, "Web", "base-home");
    const { field, mic, recBar, normalBar } = composerLocators(frame);
    const initial = "녹음 전 초안";
    const edited = "녹음 중 직접 수정한 최종 문장";

    await field.fill(initial);
    assert.equal(await field.inputValue(), initial, `${label} initial draft`);
    await mic.click();
    await recBar.waitFor({ state: "visible" });
    await field.fill(edited);
    assert.equal(await field.inputValue(), edited, `${label} edited during recording`);
    await cancelRecording(recBar, normalBar);
    assert.equal(await field.inputValue(), edited, `${label} retained after cancel`);
  });

  await run("recording-escape-respects-at-menu-and-preserves-edits", async page => {
    const label = "Web-1280-dark-base-home-escape";
    const frame = await openPreview(page, "Web", "base-home");
    const { field, mic, recBar, normalBar, options } = composerLocators(frame);

    await field.fill("초기 초안");
    await mic.click();
    await recBar.waitFor({ state: "visible" });

    await field.fill("초기 초안 ");
    await field.focus();
    await page.keyboard.type("@");
    await options.first().waitFor({ state: "visible" });
    const withAt = await field.inputValue();

    await page.keyboard.press("Escape");
    await options.first().waitFor({ state: "hidden" });
    assert.equal(await recBar.isVisible(), true, `${label} escape closes suggestions only`);
    assert.equal(await field.inputValue(), withAt, `${label} text preserved after menu escape`);

    const edited = "초기 초안 Escape 취소 후 유지할 내용";
    await field.fill(edited);
    await field.focus();
    await page.keyboard.press("Escape");
    await recBar.waitFor({ state: "hidden" });
    await normalBar.waitFor({ state: "visible" });
    assert.equal(await field.inputValue(), edited, `${label} retained after field escape`);
  });

  await run("mac-supp-composer-dialog-escape-keeps-recording", async page => {
    const label = "Mac-supp-composer-dialog-escape";
    const frame = await openPreview(page, "Mac", "supp-composer-dialog");
    const dialog = frame.getByRole("alertdialog");
    const { recBar } = composerLocators(frame);

    await dialog.waitFor({ state: "visible" });
    await recBar.waitFor({ state: "visible" });
    await dialog.locator(":focus, button:visible, [tabindex]:visible").first().focus();
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "hidden" });
    assert.equal(await recBar.isVisible(), true, `${label} recording active after alert escape`);
  });

  for (const device of ["Web", "Mac"]) {
    await run(`compact-360-hit-targets-${device.toLowerCase()}`, async page => {
      const label = `${device}-360-base-home`;
      const frame = await openPreview(page, device, "base-home", { width: 360, height: 740 });
      const bar = frame.locator(".af-entry:visible .af-bar:visible").first();
      const plus = bar.locator(".af-file:visible").first();
      const mic = bar.locator(".af-voice:visible").first();
      const send = bar.getByRole("button", { name: /보내기|전송|send/i }).first();

      await assertSingleRowHits(
        [
          ["plus", plus],
          ["mic", mic],
          ["send", send],
        ],
        360,
        `${label} normal`
      );

      await mic.click();
      const { recBar } = composerLocators(frame);
      await recBar.waitFor({ state: "visible" });
      const recButtons = recBar.locator("button:visible");
      assert.equal(await recButtons.count(), 3, `${label} recording 3 controls`);
      assert.equal(await recBar.locator(".af-rec-cancel:visible").count(), 1, `${label} recording cancel`);
      await assertSingleRowHits(
        [
          ["rec-0", recButtons.nth(0)],
          ["rec-1", recButtons.nth(1)],
          ["rec-2", recButtons.nth(2)],
        ],
        360,
        `${label} recording`
      );
    });
  }

  await run("web-base-home-real-destination-reroute-and-clear", async page => {
    const label = "Web-1280-dark-base-home-reroute";
    const frame = await openPreview(page, "Web", "base-home");
    const { plus, menu, chips } = composerLocators(frame);
    const field = frame.getByRole("textbox", { name: "요청 내용" });
    const webRegion = frame.getByRole("region", { name: "받는 곳 atlas-web" });
    const apiRegion = frame.getByRole("region", { name: "받는 곳 atlas-api" });
    const draft = "전달 전 초안";

    await field.fill(`${draft} /project atlas-web`);
    await frame.getByRole("option", { name: "atlas-web" }).click();
    await webRegion.waitFor({ state: "visible" });
    assert.equal((await field.inputValue()).trimEnd(), draft, `${label} draft after initial route`);

    await plus.click();
    await menu.waitFor({ state: "visible" });
    await menu.getByRole("menuitem", { name: /받는 곳.*atlas-web/ }).click();
    await frame
      .getByRole("button", { name: "atlas-api", exact: true })
      .and(frame.locator(":not(aside *)"))
      .click();
    await apiRegion.waitFor({ state: "visible" });
    assert.equal(await webRegion.count(), 0, `${label} stale atlas-web region replaced`);
    assert.equal((await field.inputValue()).trimEnd(), draft, `${label} draft retained after reroute`);

    await plus.click();
    await menu.waitFor({ state: "visible" });
    await menu.getByRole("menuitem", { name: /받는 곳.*atlas-api/ }).waitFor({ state: "visible" });

    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "hidden" });
    await frame.getByRole("button", { name: "받는 곳 해제" }).click();
    await apiRegion.waitFor({ state: "hidden" });
    assert.equal(await frame.getByRole("region", { name: /받는 곳/ }).count(), 0, `${label} no destination region after clear`);
    assert.equal(await chips.count(), 0, `${label} no target chip after clear`);
    assert.equal((await field.inputValue()).trimEnd(), draft, `${label} draft retained after clear`);
  });

  await run("web-d-start-plus-menu-keyboard-focus-return", async page => {
    const label = "Web-1280-d-start-plus-access-escape";
    const frame = await openPreview(page, "Web", "d-start");
    const { plus, menu } = composerLocators(frame);
    const accessDialog = frame.getByRole("dialog", { name: "실행 권한" });

    await plus.waitFor({ state: "visible" });
    await plus.focus();
    await page.keyboard.press("Enter");
    await menu.waitFor({ state: "visible" });

    const accessItem = menu.getByRole("menuitem", { name: /실행 권한/ }).first();
    await accessItem.waitFor({ state: "visible" });
    await accessItem.focus();
    await page.keyboard.press("Enter");
    await menu.waitFor({ state: "hidden" });
    await accessDialog.waitFor({ state: "visible" });
    await waitFrames(frame);

    const openFocus = await readFocusState(plus);
    assert.equal(openFocus.hidden, false, `${label} no hidden focus on open (${openFocus.tag})`);

    await page.keyboard.press("Escape");
    await accessDialog.waitFor({ state: "hidden" });
    await waitFrames(frame);

    const escFocus = await readFocusState(plus);
    assert.equal(escFocus.hidden, false, `${label} no hidden focus after escape (${escFocus.tag})`);
    assert.equal(escFocus.isPlus, true, `${label} focus returned to plus (${escFocus.tag})`);
  });

  await run("web-base-chat-and-supp-no-fake-destinations", async page => {
    const chatFrame = await openPreview(page, "Web", "base-chat");
    await assertNoFakeDestinations(page, chatFrame, "Web-base-chat");

    const suppFrame = await openPreview(page, "Web", "supp-composer");
    const { recBar } = composerLocators(suppFrame);
    await recBar.waitFor({ state: "visible" });
    await cancelRecording(recBar);
    await assertNoFakeDestinations(page, suppFrame, "Web-supp-composer-after-cancel");
  });
} finally {
  await browser.close();
}

if (failures.length > 0) {
  console.error(`${failures.length} check(s) failed`);
  process.exitCode = 1;
}
