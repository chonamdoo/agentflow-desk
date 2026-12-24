import { preview } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const devices = ["Mac", "Web", "iOS", "Android"];
const errors = [];
let checked = 0;

async function open(page, device, id, theme = "light") {
  await page.setViewportSize({ width: 1100, height: 1000 });
  const outer = await preview(page, device, theme, id, false);
  return ["iOS", "Android"].includes(device) ? outer.frameLocator("#product") : outer;
}

const act = (frame, key) => frame.locator(`[data-gap="${key}"]:visible`).first().click();
const redraw = (frame, change, value) => frame.locator("body").evaluate((_, [source, data]) => {
  new Function("S", "data", source)(window.afGap.state, data);
  const box = document.createElement("template");
  box.innerHTML = window.afGap.html(document.querySelector(".afg[data-page]").dataset.page);
  document.querySelector(".afg[data-page]").replaceWith(box.content);
}, [change, value]);
const same = (value, wanted, text) => { assert.equal(value, wanted, text); checked++; };

const stages = device => async page => {
  const frame = await open(page, device, "g-stages");
  const body = () => frame.locator(".afg[data-page=stages]").innerText();
  await frame.locator(".afg[data-page=stages]").waitFor();
  const choose = (base, step, makers = {}) => redraw(frame, "Object.assign(S.makers, data.makers); S.fm.flow='기능 만들기'; S.fm.base=data.base; S.fm.step['기능 만들기']=['기본 모델', data.step, '기본 모델', '']", { base, step, makers });
  const good = "Claude · Sonnet 5.5";
  for (const maker of ["Claude", "Codex", "Antigravity", "처음 보는 도구"]) {
    for (const name of [`${maker} · 모델`, `직접 추가 · ${maker} · 모델`]) {
      const base = maker === "Claude" ? "Codex · 모델" : good;
      await choose(base, name, { Claude: { login: true, signed: true, files: true }, Codex: { login: true, signed: true, files: true }, [maker]: { login: true, signed: false, files: true } });
      const text = await body();
      assert.match(text, /시작되지 않아요/, `${device} ${name} signed out`);
      same(await frame.locator(`[data-gap="do:fmLogin:${maker}"]`).count(), 1, `${device} ${name} login`);
      await act(frame, `do:fmLogin:${maker}`);
      assert.match(await body(), /이대로 시작할 수 있어요/, `${device} ${name} signed in`);
    }
  }
  await choose(good, "로컬 모델 · 이 컴퓨터의 코딩 모델");
  assert.match(await body(), /이대로 시작할 수 있어요/, `${device} a local model with tools can edit files`);
  await choose(good, "로컬 모델 · 이 컴퓨터의 모델");
  assert.match(await body(), /파일은 바꾸지 못해요/, device);
  await act(frame, "do:fmBase:1");
  assert.match(await body(), /이대로 시작할 수 있어요/, device);
  await choose(good, "직접 추가 · 로컬 모델 · my-local");
  assert.match(await body(), /시작할 때 확인해요[\s\S]*이대로 시작할 수 있어요/, `${device} an unknown ability does not block`);
  await choose("로컬 모델 · 이 컴퓨터의 모델", "기본 모델");
  assert.match(await body(), /위에서 기본 모델을 바꾸세요[\s\S]*시작되지 않아요/, device);
  same(await frame.locator("[data-gap^='do:fmBase:']").count(), 0, `${device} no button that changes nothing`);
  await choose("Codex · 모델", "기본 모델", { Codex: { login: true, signed: false, files: true } });
  same(await frame.locator("[data-gap^='do:fmLogin:']").count(), 1, `${device} one login for the base model`);
  same(await frame.locator("[data-gap^='do:fmBase:']").count(), 0, device);
};

const places = device => async page => {
  const frame = await open(page, device, "g-dockerset");
  await frame.locator(".afg[data-page=dockerset]").waitFor();
  await redraw(frame, "S.makers['처음 보는 도구']={login:false,box:true}", null);
  const text = await frame.locator(".afg[data-page=dockerset]").innerText();
  for (const name of ["Claude", "Codex", "Antigravity", "로컬 모델", "처음 보는 도구"]) assert.ok(text.includes(name), `${device} ${name}`);
  assert.match(text, /처음 보는 도구\s*로그인 없이 써요/, device);
  checked++;
};

const lessons = device => async page => {
  const frame = await open(page, device, "g-lessons");
  await act(frame, "do:lesEdit:1");
  await act(frame, "put:les.cut:0");
  await act(frame, "do:lesCut:0");
  await act(frame, "do:lesSave");
  const items = await frame.locator("body").evaluate(() => window.afGap.state.les.items.map(item => item.text));
  same(items.length, 2, device);
  assert.match(items[0], /300줄/, device);
  assert.match(items[1], /기대 문구/, device);
  await frame.getByRole("switch").first().click();
  await act(frame, "do:lesEdit:0");
  await act(frame, "put:les.view:off");
  same(await frame.locator("[data-gap='do:lesSave']").count(), 0, `${device} no editing while off`);
  same(await frame.getByRole("switch").first().getAttribute("aria-checked"), "false", device);
};

const goal = device => async page => {
  const frame = await open(page, device, "g-dash");
  await act(frame, "put:dsh.view:none");
  await frame.locator("[data-gap-set='dsh.goal']").fill("책 판매 10권");
  await frame.locator("[data-gap-set='dsh.step']").fill("가격표 만들기");
  await act(frame, "do:dashMake");
  await act(frame, "do:dashOk");
  const text = await frame.locator(".afg[data-page=dash]").innerText();
  assert.match(text, /책 판매 10권[\s\S]*가격표 만들기/, device);
  checked++;
};

const decline = device => async page => {
  const frame = await open(page, device, "g-publish");
  for (const state of ["ask", "moved"]) {
    await act(frame, `put:pub.state:${state}`);
    await act(frame, "do:pubNo");
    const card = frame.locator(".afg[data-page=incident]");
    await card.getByText("GitHub에 올리지 않았어요").waitFor();
    same(await card.getByText("밖으로 알리기 전에 확인하세요").count(), 0, `${device} ${state}`);
    await act(frame, "do:pubAgain");
    await frame.locator(".afg[data-page=publish]").waitFor();
  }
};

const verdict = device => async page => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto(new URL("../../../design/ui/agentflow/index.html?device=" + device, import.meta.url).href);
  await page.locator('#tabs button[data-tab="4"]').click();
  await page.locator('[data-stage="rv-detail"]').first().click();
  const save = page.locator("[data-rv=judged]"), picks = page.locator("[name=rv-judge]");
  await save.click();
  await page.getByText("판정을 먼저 고르세요.").waitFor();
  same(await picks.first().evaluate(el => el === document.activeElement), true, "focus moves to the choices");
  await picks.nth(0).check();
  await save.click();
  await page.getByText("저장함", { exact: true }).waitFor();
  await picks.nth(1).check();
  same(await page.getByText("저장함", { exact: true }).count(), 0, "an unsaved change is not shown as saved");
  same(await picks.nth(1).isChecked(), true, "the new choice stays");
};

const providers = device => async page => {
  const frame = await open(page, device, "base-pref1");
  const view = frame.locator("#acView"), dialog = frame.locator("#acDialog"), mobile = ["iOS", "Android"].includes(device);
  const group = name => view.locator(".ac-list .ac-group").filter({ hasText: name });
  await view.waitFor();
  assert.match(await group("로컬 모델").innerText(), /로그인 없이 써요/, device);
  same(await group("로컬 모델").getByRole("button").count(), 0, `${device} a tool without a login asks for nothing`);
  const reasons = await view.evaluate(() => {
    const { state, reason } = window.afQuota;
    state.abilities["새 도구 & 하나"] = { login: false };
    state.abilities["새 로컬 도구"] = { login: false, free: true };
    return ["새 도구 & 하나", "새 로컬 도구"].map(provider => reason({ provider, status: "ok", billing: "subscription" }));
  });
  assert.deepEqual(reasons, ["계정 확인 필요", ""], device);
  await view.locator('[data-ac="tab:account"]').click();
  assert.match(await group("새 로컬 도구").innerText(), /로그인 없이 써요/, device);
  const unknown = group("새 도구 & 하나");
  assert.match(await unknown.innerText(), /로그인 확인 필요/, device);
  await unknown.getByRole("button", { name: `새 도구 & 하나 ${mobile ? "연결 안내" : "연결 확인"}` }).click();
  const text = await dialog.innerText();
  assert.match(text, /공식 새 도구 & 하나 CLI/, device);
  same(text.includes("Antigravity"), false, `${device} the guide names the chosen tool`);
  await dialog.locator('[data-ac="close"]').first().click();
  await frame.locator("body").evaluate(() => window.afAccountDesk.add());
  same(await dialog.locator('[data-ac="add:새 도구 & 하나"]').count(), 1, `${device} the add dialog lists an unknown tool`);
  same(await dialog.locator('[data-ac="add:로컬 모델"], [data-ac="add:새 로컬 도구"]').count(), 0, `${device} the add dialog skips tools without a login`);
  await dialog.locator('[data-ac="close"]').first().click();
  await view.locator('[data-ac="tab:updates"]').click();
  same(await view.getByText("로컬 모델").count(), 0, `${device} a tool without a CLI has no update row`);
};

const names = device => async page => {
  let frame = await open(page, device, "g-stages");
  await frame.locator(".afg[data-page=stages]").waitFor();
  await redraw(frame, "S.makers['A & B']={login:true,signed:false,files:true}; S.fm.flow='기능 만들기'; S.fm.base='A & B · 모델'", null);
  await frame.getByRole("button", { name: "A & B 로그인" }).first().click();
  same(await frame.getByRole("button", { name: "A & B 로그인" }).count(), 0, `${device} login works for any name`);
  frame = await open(page, device, "g-dash");
  await redraw(frame, "S.dsh.set=['책 & 차','표 & 글']", null);
  assert.match(await frame.locator(".afg[data-page=dash]").innerText(), /책 & 차[\s\S]*표 & 글/, device);
  frame = await open(page, device, "g-flow");
  await redraw(frame, "S.flow2.kind='mine'; S.flow2.pick='후기 & 사진'", null);
  same((await frame.locator(".afg[data-page=flow]").innerText()).includes("&amp;"), false, `${device} names are shown as written`);
};

const jobs = [...devices.flatMap(device => [verdict, stages, places, lessons, goal, providers, names].map(run => run(device))), ...["Mac", "Web"].map(decline)];
try {
  await Promise.all([0, 1, 2, 3].map(async () => {
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const page = await browser.newPage({ offline: true, reducedMotion: "reduce" });
      page.setDefaultTimeout(8000);
      page.on("pageerror", error => errors.push(error.message));
      await job(page);
      await page.close();
    }
  }));
  assert.deepEqual(errors, []);
  console.log(checked, "screen states follow the chosen model, saved values and refusals on every device");
} finally {
  await browser.close();
}
