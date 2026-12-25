import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
import { mobileNavigation } from "./mobile-navigation.mjs";
import { preview } from "./preview.mjs";

const policy = JSON.parse(readFileSync(new URL("../../../design/tokens/mobile-navigation.json", import.meta.url), "utf8"));
assert.throws(() => mobileNavigation({...policy,root:["always"]},"window.afMobileNavigation = {};"),/Invalid mobile navigation policy/);

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const cases = [
  ["d-start","root"],
  ["base-approval","root"],
  ["flow-projects","root"],
  ["flow-bots","botDirectory"],
  ["flow-project","projectDetail"],
  ["base-calweek","task"],
  ["base-nav4","task"],
  ["base-macsettings","task"]
];

async function verify(device, theme) {
  const page = await browser.newPage({ viewport:{width:420,height:860}, reducedMotion:"reduce" });
  page.setDefaultTimeout(4000);
  page.on("pageerror", error => errors.push([device,theme,error.message]));
  await page.route(/^https?:/, route => route.abort());
  const frame = page.frameLocator("#viewport iframe").first();
  const tabs = frame.locator(".mh-tabs:visible");
  const back = frame.getByRole("button",{name:"뒤로",exact:true});
  const waitDepth = depth => frame.locator("html[data-af-depth="+depth+"]").waitFor({state:"attached"});
  for (const [id,depth] of cases) {
    const label = [device,theme,id].join(" ");
    await preview(page,device,theme,id);
    await waitDepth(depth);
    assert.equal(await tabs.count(),depth==="root"?1:0,label);
    if (depth==="root") {
      assert.deepEqual((await tabs.locator("button").allInnerTexts()).map(t=>t.trim()),["대화","확인","프로젝트"],label);
      assert.equal(await back.count(),0,label);
    } else if (id==="base-macsettings") {
      assert.equal(await frame.getByRole("button",{name:"프로젝트로 돌아가기"}).count(),1,label);
    } else {
      assert.equal(await back.count(),1,label);
    }
  }
  await preview(page,device,theme,"flow-projects");
  const search = frame.locator("[data-find]:visible");
  await search.fill("reading");
  await frame.locator("[data-id=pick-0]:visible").click();
  await waitDepth("projectDetail");
  assert.equal(await tabs.count(),0);
  await back.click();
  await waitDepth("root");
  assert.equal(await back.count(),0);
  assert.equal(await search.inputValue(),"reading");
  assert.equal(await tabs.count(),1);
  await preview(page,device,theme,"d-start");
  const field = frame.locator(".af-entry textarea:visible,.af-entry input#draft:visible").first();
  await field.fill("돌아올 때 보존할 초안");
  await frame.getByRole("button",{name:"메뉴 열기",exact:true}).click();
  await frame.getByRole("button",{name:"일정",exact:true}).click();
  await waitDepth("task");
  assert.equal(await tabs.count(),0);
  await back.click();
  await waitDepth("root");
  assert.equal(await tabs.count(),1);
  assert.equal(await back.count(),0);
  assert.equal(await field.inputValue(),"돌아올 때 보존할 초안");
  await frame.getByRole("button",{name:"메뉴 열기",exact:true}).click();
  await frame.getByRole("button",{name:"설정",exact:true}).click();
  await waitDepth("task");
  assert.equal(await tabs.count(),0);
  await frame.getByRole("button",{name:"프로젝트로 돌아가기"}).click();
  await waitDepth("root");
  assert.equal(await tabs.count(),1);
  assert.equal(await back.count(),0);
  assert.equal(await field.inputValue(),"돌아올 때 보존할 초안");
  await page.close();
  console.log(device,theme,cases.length,"screens and draft return passed");
}

try {
  for (const theme of ["light","dark"]) {
    await Promise.all(["iOS","Android"].map(device => verify(device,theme)));
  }
  assert.deepEqual(errors,[]);
} finally {
  await browser.close();
}
