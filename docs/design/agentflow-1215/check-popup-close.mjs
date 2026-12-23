import { preview } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const devices = ["Mac", "Web", "iOS", "Android"];
const phones = ["iOS", "Android"];
let checked = 0;

async function screen(page, device, id) {
  const frame = await preview(page, device, "light", id, false);
  return phones.includes(device) ? frame.frameLocator("#product") : frame;
}

const spoken = [
  ["평일 아침 9시에 검토할 PR 알려 줘", "매주(평일)", "09:00", "검토할 PR 알려 줘"],
  ["매일 밤 12시에 백업", "매일", "00:00", "백업"],
  ["매일 밤 1시 정리", "매일", "01:00", "정리"],
  ["매일 정오에 점심 메뉴", "매일", "12:00", "점심 메뉴"],
  ["매월 15일 아침 9시에 요약", "매월", "09:00", "요약", "date", "2026-12-15"],
  ["내일부터 매일 9시에 확인", "매일", "09:00", "확인", "date", "2026-12-13"],
  ["매주 월, 수, 금 오후 3시 정리", "직접 입력(Cron)", "15:00", "정리", "cron", "0 15 * * 1,3,5"],
  ["30분마다 확인", "매 N분", "", "확인", "interval", "30"],
];
const refused = ["내일 9시에 알려 줘", "매주 9시에 정리", "매월 9시에 정리", "격주 월요일 9시", "2시간마다 확인", "매일 9시와 18시에 확인", "매일 25시"];

async function escape(page, popup, name) {
  await page.keyboard.press("Escape");
  await popup.waitFor({ state: "hidden", timeout: 4000 }).catch(() => assert.fail(`${name}: Escape did not close the popup`));
  checked++;
}

const approvals = device => async page => {
  const frame = await screen(page, device, "approve-normal");
  for (const act of ["accept", "reject", "more"]) {
    await frame.locator(`[data-act=${act}]:visible`).first().click();
    await frame.locator(".overlay .sheet").waitFor();
    await escape(page, frame.locator(".overlay"), `${device} approval ${act}`);
  }
};

const removal = device => async page => {
  const frame = await screen(page, device, "flow-project");
  await frame.locator("[data-id^=talkmenu-]:visible").last().click();
  await frame.locator("[data-id^=talkdrop-]").click();
  const alert = frame.locator("[role=alertdialog]");
  await alert.waitFor();
  await frame.locator(".shade").click({ position: { x: 8, y: 60 } });
  assert.equal(await alert.isVisible(), true, `${device} delete alert stays open on an outside tap`);
  await escape(page, alert, `${device} delete alert`);
};

const localModel = device => async page => {
  const frame = await screen(page, device, "base-pref1");
  const toggle = frame.getByRole("switch", { name: "로컬 모델 사용" });
  const before = await toggle.getAttribute("aria-checked");
  await toggle.click();
  assert.notEqual(await toggle.getAttribute("aria-checked"), before, `${device} local model switch moves on the first tap`);
  checked++;
};

const schedule = async page => {
  const frame = await screen(page, "Mac", "base-calcreate");
  const say = async text => {
    await frame.locator("#say").fill(text);
    await frame.locator("[data-x=sayFill]").click();
    return frame.locator("#sayNote").innerText();
  };
  for (const [text, frequency, time, body, field, value] of spoken) {
    assert.match(await say(text), /채웠어요/, text);
    assert.equal(await frame.locator("#frequency").inputValue(), frequency, text);
    if (time) assert.equal(await frame.locator("#time").inputValue(), time, text);
    assert.equal(await frame.locator("#body").inputValue(), body, text);
    if (field) assert.equal(await frame.locator("#" + field).inputValue(), value, text);
    checked++;
  }
  for (const text of refused) {
    assert.doesNotMatch(await say(text), /채웠어요/, text);
    checked++;
  }
};

const working = async page => {
  const frame = await screen(page, "Mac", "d-start");
  await frame.locator("button:visible", { hasText: "로그인 문구 수정" }).first().click();
  const row = frame.locator("button:visible", { hasText: "봄 모집 준비" }).first();
  await row.hover();
  await frame.locator("button[aria-label='봄 모집 준비 대화 삭제']:visible").click();
  await frame.getByText("아직 삭제할 수 없어요").waitFor({ timeout: 4000 });
  checked++;
};

try {
  const jobs = [schedule, working, ...devices.flatMap(device => [approvals(device), localModel(device)]), ...phones.map(removal)];
  await Promise.all([0, 1, 2].map(async () => {
    const page = await browser.newPage({ offline: true, viewport: { width: 1440, height: 1100 }, reducedMotion: "reduce" });
    page.setDefaultTimeout(15000);
    for (let job = jobs.shift(); job; job = jobs.shift()) await job(page);
    await page.close();
  }));
  console.log(checked, "popup, switch and spoken schedule checks passed");
} finally {
  await browser.close();
}
