import { preview } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
let samples = 0;
async function openMobileContext(page,frame,field,label,width) {
  const add = frame.locator(".af-box").getByRole("button", {name:"입력 도구",exact:true});
  const sheet = frame.getByRole("dialog", {name:"입력 도구"});
  assert.equal(await add.innerText(),"",label);
  assert(await add.locator("svg").isVisible(),label);
  assert.equal(await add.getAttribute("aria-haspopup"),"dialog",label);
  await field.fill("입력한 초안");
  await page.keyboard.press("Tab");
  assert(await add.evaluate(el=>el===document.activeElement),label);
  await page.keyboard.press("Enter");
  await sheet.waitFor();
  assert.equal(await add.getAttribute("aria-expanded"),"true",label);
  await sheet.evaluate(el=>Promise.all(el.getAnimations().map(a=>a.finished)));
  const bounds = await sheet.boundingBox();
  assert(bounds.x>=0 && bounds.x+bounds.width<=width && bounds.y>=0 && bounds.y+bounds.height<=page.viewportSize().height,label);
  for (const name of ["파일 추가","봇 · 파일 멘션","스킬 호출","실행 권한","컨텍스트","계정과 사용량"]) {
    assert(await sheet.getByRole("button",{name,exact:true}).isEnabled(),label+" "+name);
  }
  await page.keyboard.press("Escape");
  await sheet.waitFor({state:"detached"});
  assert.equal(await add.getAttribute("aria-expanded"),"false",label);
  assert(await add.evaluate(el=>el===document.activeElement),label);
  assert.equal(await field.inputValue(),"입력한 초안",label);
  await add.click();
  const context = sheet.getByRole("button",{name:"컨텍스트",exact:true});
  assert.match(await context.innerText(),/32%/,label);
  await context.click();
  await sheet.waitFor({state:"detached"});
}

try {
  const page = await browser.newPage({ offline: true });
  page.setDefaultTimeout(3500);
  page.on("pageerror", e => errors.push(e.message));
  for (const [device,width] of [["Mac",1440],["Web",1280],["iOS",390],["Android",320],["Android",239],["iOS",239]]) {
    const mobile = device === "iOS" || device === "Android";
    for (const theme of ["dark","light"]) {
      for (const id of ["d-start","d-writing"]) {
        const label = [device,width,theme,id].join(" ");
        await page.setViewportSize({width,height:900});
        const frame = await preview(page, device, theme, id);
        const field = frame.locator(".af-box textarea");
        await field.waitFor();
        if (process.env.AF_PREVIEW && id === "d-start") {
          await page.screenshot({path:process.env.AF_PREVIEW + "/" + label + ".png"});
        }
        const metrics = await frame.locator(".af-box").evaluate((box,device) => {
          const rect = s=>box.querySelector(s).getBoundingClientRect();
          const hit = device === "iOS" ? 44 : device === "Android" ? 48 : 0;
          const usage = rect(".af-usage").width ? ".af-usage" : ".af-fold-tools";
          const controls = (hit ? [".mh-add",".mh-model",".mh-go"] : [".af-file",".modelToggle",usage,".send"]).map(rect);
          const visible = Array.from(box.querySelectorAll(".af-bar button")).filter(b=>b.getBoundingClientRect().width);
          if (hit && visible.length !== 3) throw new Error("Expected add, model and send controls");
          const c = box.getBoundingClientRect();
          return [c.width,c.height,controls.every((v,i)=>v.width>0&&v.width>=hit&&v.height>=hit&&v.top>=c.top&&v.bottom<=c.bottom&&v.left>=c.left&&v.right<=c.right&&(!i||controls[i-1].right<=v.left))];
        },device);
        assert(metrics[0]<=780 && metrics[0]<=width && metrics[1]>=108 && metrics[2],label+" "+metrics);
        if (width>=1280 && id==="d-start") {
          const arrows=await frame.locator(".idea").evaluateAll(rows=>rows.map(row=>{
            const box=row.getBoundingClientRect(),arrow=row.querySelector(":scope > svg:last-child").getBoundingClientRect();
            return [arrow.width,box.right-arrow.right-parseFloat(getComputedStyle(row).borderRightWidth)];
          }));
          assert.deepEqual(arrows,[[20,16],[20,16],[20,16]],label);
        }
        if (mobile) {
          await openMobileContext(page,frame,field,label,width);
        } else {
          const add = frame.locator(".af-file");
          const tip = add.locator('[role="tooltip"]');
          assert.match(await add.getAttribute("aria-label"), /^파일 (및 입력 도구|추가)$/, label);
          assert(await add.locator("svg").isVisible(), label);
          assert.equal(await add.innerText(), "", label);
          for (const method of ["hover","focus"]) {
            if (method === "hover") await add.hover();
            else {
              await page.mouse.move(0,0);
              await field.focus();
              await page.keyboard.press("Tab");
            }
            await tip.waitFor();
            assert.equal(await tip.innerText(), "추가", label);
            const bounds=await tip.boundingBox(), box=await frame.locator(".af-box").boundingBox();
            assert(bounds.x>=box.x && bounds.y>=box.y && bounds.x+bounds.width<=box.x+box.width,label);
            if (process.env.AF_PREVIEW && id==="d-start" && method==="hover") {
              await page.screenshot({path:process.env.AF_PREVIEW + "/" + label + "-add.png",clip:box});
            }
          }
          await field.fill("입력한 초안");
          await tip.waitFor({state:"hidden"});
          await frame.locator(".modelToggle").focus();
          await page.keyboard.press("Tab");
          const usage = frame.locator(".af-usage:visible,.af-fold-tools:visible");
          assert(await usage.evaluate(el=>el===document.activeElement), label);
          await page.keyboard.press("Enter");
        }
        const panel = frame.locator("#composer-popup");
        await panel.waitFor();
        if (!mobile && await frame.locator(".af-fold-tools").isVisible()) {
          assert.equal(await frame.locator(".af-usage").isVisible(), false, label);
          await panel.getByRole("button", {name:"컨텍스트 사용량 · 32%"}).click();
          await panel.locator("select").waitFor();
        }
        const r = await panel.boundingBox(), input = await field.boundingBox();
        assert(r.x>=0 && r.x+r.width<=width && r.y>=0 && r.y+r.height<input.y,label);
        if(process.env.AF_PREVIEW && id==="d-start" && theme==="dark") await page.screenshot({path:process.env.AF_PREVIEW + "/" + label + "-context.png"});
        await panel.locator("select").selectOption("provider");
        assert(!(await panel.locator("input").isVisible()),label);
        await page.keyboard.press("Escape");
        await panel.waitFor({state:"hidden"});
        assert.equal(await field.inputValue(),"입력한 초안");
        if (width>=1280 && id==="d-start") {
          const click = key=>frame.locator('[data-k="'+key+'"]:visible').first().click();
          await frame.locator(".scroll").getByRole("button", {name:"글 다듬기",exact:true}).first().click();
          assert.equal(await field.inputValue(),"",label);
          await field.fill("봇 초안");
          await frame.locator(".scroll").getByRole("button", {name:"릴리즈 점검",exact:true}).first().click();
          await click("replyAuto1");
          assert.equal(await field.inputValue(),"",label);
          await field.fill("그룹 초안");
          await frame.locator(".scroll").getByRole("button", {name:"글 다듬기",exact:true}).first().click();
          assert.equal(await field.inputValue(),"봇 초안",label);
          await frame.locator(".scroll").getByRole("button", {name:"릴리즈 점검",exact:true}).first().click();
          await click("replyAuto1");
          assert.equal(await field.inputValue(),"그룹 초안",label);
        }
        samples++;
      }
    }
  }
  assert.deepEqual(errors,[]);
  console.log(samples,"final composer layouts passed");
} finally {
  await browser.close();
}
