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
const hours = {
  오전: [12, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
  새벽: [12, 1, 2, 3, 4, 5, 6],
  아침: [null, null, null, null, null, 5, 6, 7, 8, 9, 10, 11],
  낮: [12, 1, 2, 3, 4, 5, null, null, null, null, 10, 11],
  오후: [12, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
  저녁: [null, null, null, null, null, 5, 6, 7, 8, 9, 10, 11],
  밤: [12, 1, 2, 3, 4, null, 6, 7, 8, 9, 10, 11],
};
const at = (part, said) => {
  if (hours[part][said % 12] == null) return null;
  const late = part === "오후" || part === "저녁" || (part === "낮" && (said < 6 || said === 12)) || (part === "밤" && said > 5 && said < 12);
  return String((said % 12) + (late ? 12 : 0)).padStart(2, "0") + ":00";
};
const refused = ["내일 9시에 알려 줘", "매주 9시에 정리", "매월 9시에 정리", "격주 월요일 9시", "2시간마다 확인", "매일 9시와 18시에 확인", "매일 25시에 확인", "0분마다 확인", "60분마다 확인", "90분마다 확인", "120분마다 확인", "매일 105시에 확인", "매일 9시 75분에 확인", "매월 32일 9시에 확인", "2월 30일부터 매일 9시에 확인", "0월 15일부터 매일 9시에 확인", "오후 15시에 확인", "매일 오후 15시에 확인", "9시에 확인", "매일 9시에", "매일 9시에 18시까지 확인", ""];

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

const outside = async (page, frame, name) => {
  const alert = frame.locator("dialog[open][role=alertdialog]");
  await alert.waitFor();
  await page.waitForTimeout(100);
  const box = await alert.boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y - 12);
  await page.waitForTimeout(100);
  assert.equal(await alert.isVisible(), true, `${name} stays open on an outside click`);
  await escape(page, alert, name);
};

const desktop = device => async page => {
  const frame = await screen(page, device, "d-start");
  await frame.locator("button:visible", { hasText: "봄 모집 준비" }).first().hover();
  for (const [title, verb] of [["로그인 문구 수정", "삭제"], ["로그인 문구 수정", "보관"], ["봄 모집 준비", "삭제"]]) {
    await frame.locator("button:visible", { hasText: title }).first().hover();
    await frame.locator(`button[aria-label='${title} 대화 ${verb}']:visible`).click();
    await outside(page, frame, `${device} ${title} ${verb}`);
  }
};

const disconnect = device => async page => {
  const frame = await screen(page, device, "base-connManage");
  await frame.locator("button:visible", { hasText: "연결 해제" }).last().click();
  await outside(page, frame, `${device} disconnect`);
};

const archive = device => async page => {
  const frame = await screen(page, device, "flow-projects");
  const total = async () => Number((await frame.locator("[data-id=history]", { hasText: "개에서 찾기" }).innerText()).match(/\d+/)[0]);
  const before = await total();
  await frame.locator("[data-id=talkmenu-2]:visible").first().click();
  await frame.locator("[data-id=talkkeep-2]").click();
  await frame.getByText("모두 멈추고 보관하기").waitFor();
  assert.equal(await frame.locator("[role=alertdialog]").count(), 0, `${device} three choices are a sheet`);
  await frame.locator("[data-id=talkgo-2]").click();
  assert.equal(await total(), before - 1, `${device} the total drops after archiving`);
  await frame.locator("[data-id=talkback-2]").click();
  assert.equal(await total(), before, `${device} the total returns after undo`);
  checked++;
};

const ownModel = device => async page => {
  const frame = await screen(page, device, "base-pref1");
  await frame.locator("[data-x=ownModel]:visible").first().click();
  await frame.locator("#model").fill("my-local-model");
  await frame.locator("dialog[open] button[type=submit]").click();
  await frame.locator("dialog[open]").waitFor({ state: "hidden" });
  const listed = await frame.locator("body").evaluate(() => window.afGap.pages.caps.body().includes("my-local-model"));
  assert.equal(listed, true, `${device} an added model can be picked as the default`);
  checked++;
};

const stopRunning = device => async page => {
  const frame = await screen(page, device, "flow-projects");
  await frame.locator("[data-id=session-43]:visible").first().click();
  const stop = frame.locator("[data-af-stop]:visible").first();
  await stop.waitFor({ timeout: 4000 }).catch(() => assert.fail(`${device}: a running chat has no stop button`));
  await stop.click();
  await frame.getByText("요청을 멈췄어요").first().waitFor({ timeout: 4000 }).catch(() => assert.fail(`${device}: stopping did not show in the chat`));
  assert.equal(await frame.locator("[data-af-stop]:visible").count(), 0, `${device} the stop button goes away`);
  checked++;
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
  const filled = () => frame.locator("#frequency, #date, #time, #body, #name, #interval, #cron").evaluateAll(all => all.map(field => field.value).join("|"));
  await say("매일 9시에 기준");
  const kept = await filled();
  for (const text of refused) {
    assert.doesNotMatch(await say(text), /채웠어요/, text);
    assert.equal(await filled(), kept, `${text}: a refused sentence leaves the form alone`);
    checked++;
  }
  for (const part of Object.keys(hours)) {
    for (let said = 1; said <= 12; said++) {
      const text = `매일 ${part} ${said}시에 정리`;
      const want = at(part, said);
      if (want) {
        assert.match(await say(text), /채웠어요/, text);
        assert.equal(await frame.locator("#time").inputValue(), want, text);
      } else assert.doesNotMatch(await say(text), /채웠어요/, text);
      checked++;
    }
  }
  const first = await say("매일 9시에 처음").then(() => frame.locator("#date").inputValue());
  await say("매월 15일 아침 9시에 요약");
  await say("매일 저녁 5시에 정리");
  assert.equal(await frame.locator("#date").inputValue(), first, "a second sentence clears the earlier start date");
  await say("30분마다 확인");
  assert.equal(await frame.locator("#time").inputValue(), "09:00", "a second sentence clears the earlier time");
  assert.equal(await frame.locator("dialog[open] form").evaluate(form => form.checkValidity()), true, "a filled form can be saved");
  checked++;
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
  const jobs = [schedule, working, ...devices.flatMap(device => [approvals(device), localModel(device), ownModel(device)]), ...["Mac", "Web"].flatMap(device => [desktop(device), disconnect(device)]), ...phones.flatMap(device => [removal(device), archive(device), stopRunning(device)])];
  await Promise.all([0, 1, 2, 3].map(async () => {
    const page = await browser.newPage({ offline: true, viewport: { width: 1440, height: 1100 }, reducedMotion: "reduce" });
    page.setDefaultTimeout(15000);
    for (let job = jobs.shift(); job; job = jobs.shift()) await job(page);
    await page.close();
  }));
  console.log(checked, "popup, switch and spoken schedule checks passed");
} finally {
  await browser.close();
}
