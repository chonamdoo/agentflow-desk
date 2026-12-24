import { preview } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const screens = ["d-start", "d-plan", "d-draft", "g-moved", "g-phone", "base-inbox1", "base-prefs", "base-menu", "approve-normal", "d-relink", "base-relink"];
const jobs = ["iOS", "Android"].flatMap(device => screens.flatMap(id => ["light", "dark"].map(mode => [device, id, mode])));
const total = jobs.length;
const wrong = [];

async function rows(page) {
  const frame = page.frameLocator("#viewport iframe").first();
  const box = await frame.locator("#product").boundingBox();
  const points = [box.y - 5, box.y + 2, box.y + box.height - 3, box.y + box.height + 4].map((y, i) => [box.x + (i === 3 ? box.width * 0.2 : 7), y].map(Math.round));
  const shot = (await page.screenshot()).toString("base64");
  return page.evaluate(async ([data, spots]) => {
    const image = new Image();
    image.src = "data:image/png;base64," + data;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const paint = canvas.getContext("2d");
    paint.drawImage(image, 0, 0);
    return spots.map(([x, y]) => [...paint.getImageData(x, y, 1, 1).data].slice(0, 3));
  }, [shot, points]);
}

const same = (a, b) => a.every((value, i) => Math.abs(value - b[i]) < 2);
const joined = ([bar, top, bottom, end]) => same(bar, top) && same(bottom, end);

async function match(page, name) {
  let colors;
  const until = Date.now() + 8000;
  do colors = await rows(page); while (!joined(colors) && Date.now() < until);
  if (!joined(colors)) wrong.push([name, colors.join(" | ")].join(" "));
}

async function popups(page, name) {
  const frame = page.frameLocator("#viewport iframe").first().frameLocator("#product");
  const layer = frame.locator(".overlay");
  for (const [act, role] of [["accept", "alertdialog"], ["reject", "alertdialog"], ["more", "dialog"]]) {
    await frame.locator(`[data-act=${act}]`).click();
    assert.equal(await layer.locator(".sheet").getAttribute("role"), role, `${name} ${act}`);
    await match(page, `${name} ${act}`);
    await layer.click({ position: { x: 6, y: 60 } });
    assert.equal(await layer.isVisible(), role === "alertdialog", `${name} ${act} outside tap`);
    if (role === "alertdialog") await layer.locator(".cancel").click();
    assert.equal(await layer.isVisible(), false, `${name} ${act} closed`);
    await match(page, `${name} ${act} closed`);
  }
}

const notice = {
  iOS: { "d-relink": "연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요.", "base-relink": "연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요." },
  Android: { "d-relink": "연결이 만료됐어요. 쓰던 글은 지워졌어요. 다시 연결한 뒤 써 주세요.", "base-relink": "연결이 만료됐어요. 다시 연결해 주세요." },
};

async function relink(page, device, id, name) {
  const frame = page.frameLocator("#viewport iframe").first().frameLocator("#product");
  const line = frame.locator(".af-relink");
  await line.waitFor();
  assert.equal(await line.count(), 1, `${name} one notice`);
  assert.equal(await line.locator("p").innerText(), notice[device][id], name);
  const box = await line.locator("button").evaluate(el => [el.offsetWidth, el.offsetHeight]);
  assert.ok(Math.min(...box) >= (device === "iOS" ? 44 : 48), `${name} button ${box}`);
  assert.equal(await frame.locator("header button.device").getAttribute("aria-label"), "연결 만료, 다시 연결", name);
  if (device === "Android" && id === "d-relink") {
    assert.equal(await frame.locator(".composer").isVisible(), false, `${name} no input until reconnect`);
    assert.equal(await frame.locator(".afw-say").first().isVisible(), false, `${name} cleared chat`);
    return;
  }
  const blocked = id === "d-relink" ? frame.locator(".composer .send") : frame.locator(".afw-actions .afw-btn").filter({ hasText: /승인|거절/ });
  assert.ok(await blocked.count(), `${name} actions`);
  for (const button of await blocked.all()) assert.equal(await button.isDisabled(), true, `${name} blocked action`);
  if (id !== "d-relink") return;
  const field = frame.locator(".composer textarea");
  await field.fill("복사할 글");
  assert.equal(await field.inputValue(), "복사할 글", name);
  assert.equal(await blocked.isDisabled(), true, `${name} still blocked after typing`);
  for (const key of ["Control+Enter", "Meta+Enter"]) {
    await field.press(key);
    assert.equal(await field.inputValue(), "복사할 글", `${name} ${key} keeps the draft`);
    assert.equal(await frame.locator("#root").getByText("복사할 글", { exact: true }).count(), 0, `${name} ${key} sends nothing`);
  }
}

try {
  await Promise.all([0, 1, 2].map(async () => {
    const page = await browser.newPage({ offline: true, viewport: { width: 1100, height: 1100 }, reducedMotion: "reduce" });
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const [device, id, mode] = job;
      await preview(page, device, mode, id, false);
      await match(page, [device, id, mode].join(" "));
      if (id === "approve-normal") await popups(page, [device, id, mode].join(" "));
      if (id.endsWith("-relink")) await relink(page, device, id, [device, id, mode].join(" "));
    }
    await page.close();
  }));
  assert.deepEqual(wrong, []);
  console.log(total, "phone bars match the page, approval popups close, and an expired link blocks sending in light and dark");
} finally {
  await browser.close();
}
