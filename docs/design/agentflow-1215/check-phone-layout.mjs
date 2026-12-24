import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { preview } from "./preview.mjs";
import { assertComposerState, cancelRecordingFixture } from "./check-recording-fixture.mjs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const sizes = [[320,568],[360,740],[390,844]];
const roots = ["flow-test","flow-home","d-start","base-approval","flow-projects"];

async function assertTabs(tabs, frame, width, height, key) {
  await tabs.first().waitFor();
  await frame.locator("body").evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
  const names = await tabs.locator(":scope > button:visible").allInnerTexts();
  assert.deepEqual(names.map(t=>t.trim()),["대화","확인","프로젝트"],key);
  const bounds = await tabs.boundingBox();
  assert(bounds.x>=0 && bounds.y+bounds.height<=height && bounds.x+bounds.width<=width,key);
  const reachable = await tabs.locator(":scope > button:visible").evaluateAll(buttons=>buttons.every(button=>{
    const r=button.getBoundingClientRect();
    return button.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
  }));
  assert(reachable,key+" tab hit test");
  return bounds;
}

async function openInputTools(frame) {
  await frame.getByRole("button",{name:"입력 도구",exact:true}).click();
  const dialog = frame.getByRole("dialog",{name:"입력 도구",exact:true});
  await dialog.waitFor({state:"visible"});
  return dialog;
}

async function checkInputToolsRegression(page, device, theme) {
  await page.setViewportSize({width:360,height:740});
  const dStartKey = ["d-start",device,theme,"360-tools"].join("-");
  const dStartFrame = await preview(page,device,theme,"d-start");
  const dStartTools = await openInputTools(dStartFrame);
  assert.equal(await dStartTools.getByRole("button",{name:/프로젝트에서 시작|받는 곳|예시/}).count(),0,dStartKey+" no destination in tools");
  await page.keyboard.press("Escape");
  await dStartTools.waitFor({state:"hidden"});
  await dStartFrame.getByRole("button",{name:/^프로젝트 바꾸기/}).click();
  const picker = dStartFrame.getByRole("dialog",{name:"프로젝트 찾기",exact:true});
  await picker.waitFor({state:"visible"});
  await picker.getByRole("searchbox",{name:"프로젝트 검색",exact:true}).waitFor({state:"visible"});
  await picker.getByRole("button",{name:"atlas-api",exact:true}).waitFor({state:"visible"});
  console.log(dStartKey,"pass");

  const baseHomeKey = ["base-home",device,theme,"360-tools"].join("-");
  const baseHomeFrame = await preview(page,device,theme,"base-home");
  const baseHomeTools = await openInputTools(baseHomeFrame);
  const more = baseHomeTools.locator("summary",{hasText:"추가 작업"}).first();
  await more.waitFor({state:"visible"});
  await more.click();
  const newWork = baseHomeTools.getByRole("button",{name:"새 작업",exact:true});
  await newWork.waitFor({state:"visible"});
  assert(await newWork.isEnabled(),baseHomeKey+" 새 작업 enabled");
  await baseHomeTools.getByRole("button",{name:"내 봇과 그룹",exact:true}).click();
  await page.locator('#links [data-go="flow-bots"].on').waitFor({state:"attached"});
  console.log(baseHomeKey,"pass");

  const groupKey = ["flow-group",device,theme,"360-file"].join("-");
  const groupFrame = await preview(page,device,theme,"flow-group");
  assert.equal(await page.locator("#dev").inputValue(),device,groupKey+" device");
  assert.equal(new URL(page.url()).hash,"#flow-group",groupKey+" hash");
  const groupComposer = groupFrame.locator(".af-entry:visible").first();
  const groupDraft = groupComposer.locator("textarea:visible").first();
  const uniqueDraft = ["draft",device,theme,"file"].join("-");
  await groupDraft.fill(uniqueDraft);
  const sheet = await openInputTools(groupFrame);
  const [fileChooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    sheet.getByRole("button",{name:"파일 추가",exact:true}).click(),
  ]);
  await fileChooser.setFiles({name:"proof-name.txt",mimeType:"text/plain",buffer:Buffer.from("proof")});
  const chip = groupComposer.getByRole("button",{name:"첨부 제거 · proof-name.txt",exact:true});
  await chip.waitFor({state:"visible"});
  await chip.getByText("proof-name.txt",{exact:true}).waitFor({state:"visible"});
  await chip.click();
  await chip.waitFor({state:"detached"});
  assert.equal(await groupDraft.inputValue(),uniqueDraft,groupKey+" draft");
  console.log(groupKey,"pass");
}

async function check(device, theme) {
  const page = await browser.newPage({ offline:true, reducedMotion:"reduce" });
  page.setDefaultTimeout(4000);
  page.on("pageerror", e => errors.push(e.message));
  try {
    for (const id of device === "Web" ? roots : [...roots, "supp-composer"]) {
      const wide = { width:1440, height:900 };
      await page.setViewportSize(device === "Web" ? wide : { width:320, height:568 });
      const frame = await preview(page,device,theme,id);
      const tabs = frame.locator(".appTabs:visible,.surface>nav:visible,.bottom.mh-tabs:visible,.phone-nav.mh-tabs:visible");
      const label = [id,device,theme].join(" ");
      if (device === "Web") assert.equal(await tabs.count(),0,label);
      let suppState;
      if (id === "supp-composer") {
        const recKey = [id,device,theme,"recording-320"].join("-");
        assert.deepEqual(page.viewportSize(),{width:320,height:568},recKey+" viewport");
        await assertTabs(tabs,frame,320,568,recKey);
        suppState = await cancelRecordingFixture(frame,recKey);
        const composer = frame.locator(".af-entry:visible").first();
        assert.equal(await composer.locator(".af-bar .af-comp-model:visible").count(),1,recKey+" model restored");
      }
      for (const [width,height] of sizes) {
        const key = [id,device,theme,width].join("-");
        await page.setViewportSize({width,height});
        const bounds = await assertTabs(tabs,frame,width,height,key);
        if (device === "Web") {
          const equal = await tabs.locator(":scope > button:visible").evaluateAll(buttons => {
            const nav = buttons[0].parentElement;
            const style = getComputedStyle(nav);
            const gap = parseFloat(style.columnGap) || 0;
            const space = nav.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) - gap * 2;
            return buttons.every(button => Math.abs(button.getBoundingClientRect().width - space / 3) < 1);
          });
          assert(equal,key+" equal tabs");
        }
        if (id === "supp-composer") {
          const primary = frame.locator('[data-action="composer-send"]:visible').first();
          const pos = await primary.boundingBox();
          assert(pos.y>=0 && pos.y+pos.height<=bounds.y,key+" send");
          assert.equal(await frame.locator(".att-chip:visible").count(),2,key);
        }
        if (["flow-test","flow-home","d-start","supp-composer"].includes(id)) {
          const box = frame.locator(".af-entry:visible").first();
          const rect = await box.boundingBox();
          assert(rect.height>0 && rect.y+rect.height<=bounds.y && rect.x>=0 && rect.x+rect.width<=width,key);
          if(device === "Web" && id !== "d-start"){
            const controls = box.locator("textarea:visible,button:visible,select:visible");
            const overlaps = await controls.evaluateAll(nodes => {
              const boxes = nodes.map(n=>n.getBoundingClientRect());
              return boxes.some((a,i)=>boxes.slice(i+1).some(b=>a.right>b.left && b.right>a.left && a.bottom>b.top && b.bottom>a.top));
            });
            assert(!overlaps,key+" overlapping controls");
            assert.equal(await frame.locator("#mode:visible").count(),0,key+" mode hidden");
            const draft = box.locator("textarea:visible").first();
            const before = await draft.inputValue();
            const plus = box.getByRole("button",{name:/입력 도구|추가/}).first();
            await plus.click();
            const menu = frame.locator("#af-plus-menu");
            await menu.waitFor();
            const mode = menu.locator("select:visible").first();
            await mode.waitFor();
            const modeBox = await mode.boundingBox();
            assert(modeBox && modeBox.width>=72 && modeBox.height>=44 && modeBox.x>=0 && modeBox.y>=0 && modeBox.x+modeBox.width<=width && modeBox.y+modeBox.height<=height,key+" mode");
            const modeReachable = await mode.evaluate(el=>{
              const r=el.getBoundingClientRect();
              const hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);
              return Boolean(hit && el.contains(hit));
            });
            assert(modeReachable,key+" mode hit test");
            await page.keyboard.press("Escape");
            await menu.waitFor({state:"hidden"});
            assert.equal(await draft.inputValue(),before,key+" draft");
          }
        }
        if(process.env.AF_PREVIEW)await page.screenshot({path:process.env.AF_PREVIEW+"/"+key+".png",animations:"disabled"});
        console.log(key,"pass");
      }
      if (id === "supp-composer") {
        const stopKey = [id,device,theme,"stop"].join("-");
        const composer = frame.locator(".af-entry:visible").first();
        const draft = composer.locator("textarea:visible").first();
        await assertComposerState(frame,composer,suppState,stopKey);
        const stop = composer.locator('[data-af-stop]:visible').first();
        assert.equal(await stop.count(),0,stopKey+" draft shows send");
        await draft.fill("");
        for (const name of suppState.attachments) await frame.getByRole("button",{name:name+" 첨부 삭제",exact:true}).click();
        await stop.waitFor();
        await stop.click();
        await frame.getByText("답변 멈춤").first().waitFor();
        await stop.waitFor({state:"hidden"});
        assert.equal(await composer.getByRole("button",{name:"보내기",exact:true}).count(),1,stopKey+" send restored");
        console.log(stopKey,"pass");
      }
      if(device === "Web"){
        const field = frame.locator(".new-work textarea#draft");
        if(id === "flow-test")await field.fill("한글 초안 유지");
        await page.setViewportSize(wide);
        await tabs.first().waitFor({state:"hidden"});
        if(id === "flow-test")assert.equal(await field.inputValue(),"한글 초안 유지");
      }
    }
    if(device !== "Web")await checkInputToolsRegression(page,device,theme);
  } finally { await page.close(); }
}

try {
  for(const theme of ["light","dark"]) {
    for(const device of ["Web","Android","iOS"])await check(device,theme);
  }
  assert.deepEqual(errors,[]);
} finally { await browser.close(); }
