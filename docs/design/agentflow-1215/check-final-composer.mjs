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

async function checkRecording(frame, field, mic, roles, label) {
  const box = frame.locator(".af-box");
  const cancelBtn = box.getByRole("button", { name: /취소|cancel/i });
  const snap = () => box.evaluate(el => {
    const vis = n => {
      const r = n.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && n.getClientRects().length > 0 && getComputedStyle(n).visibility !== "hidden";
    };
    const rect = r => ({ x: r.x, y: r.y, w: r.width, h: r.height, left: r.left, right: r.right, top: r.top, bottom: r.bottom, cy: (r.top + r.bottom) / 2 });
    const acc = n => (n.getAttribute("aria-label") || (n.getAttribute("aria-labelledby") || "").split(/\s+/).map(id => document.getElementById(id)?.textContent || "").join(" ")).trim();
    const btns = [...el.querySelectorAll("button")].filter(vis);
    return {
      box: rect(el.getBoundingClientRect()),
      field: rect(el.querySelector("textarea").getBoundingClientRect()),
      bars: [...el.querySelectorAll(".af-bar")].filter(vis).length,
      barBtns: [...el.querySelectorAll(".af-bar button")].filter(vis).length,
      btns: btns.map(b => ({ name: (acc(b) || b.innerText).trim(), role: b.getAttribute("role") || "button", rect: rect(b.getBoundingClientRect()) })),
      statuses: [...el.querySelectorAll('[role="status"]')].filter(vis).map(s => ({ label: acc(s), rect: rect(s.getBoundingClientRect()), bars: [...s.children].filter(vis).length })),
      noCheckbox: [...el.querySelectorAll('input[type="checkbox"],[role="checkbox"]')].every(n => !vis(n)),
      noBanner: [...el.querySelectorAll('[role="banner"]')].every(n => !vis(n)),
    };
  });
  const noShift = (a, b) => ["x", "y", "w", "h"].every(k => Math.abs(a.box[k] - b.box[k]) <= 2 && Math.abs(a.field[k] - b.field[k]) <= 2);
  const pre = await snap();
  await mic.click();
  await cancelBtn.waitFor();
  const rec = await snap();
  const wave = rec.statuses.find(s => /음성|녹음|파형|audio|recording|waveform/i.test(s.label));
  assert(rec.bars === 0 && rec.noCheckbox && rec.noBanner && noShift(pre, rec) && wave && wave.bars > 0, label);
  assert.equal(rec.btns.length, 3, label);
  const row = [rec.btns[0].rect, wave.rect, rec.btns[1].rect, rec.btns[2].rect];
  assert(row.every((r, i) => r.top >= rec.box.top && r.bottom <= rec.box.bottom && r.left >= rec.box.left && r.right <= rec.box.right && Math.abs(r.cy - row[0].cy) <= 2 && (!i || row[i - 1].right <= r.left + 0.5)), label);
  [/취소|cancel/i, /중지|정지|stop/i, /보내기|전송|send/i].forEach((re, i) => assert.match(rec.btns[i].name, re, label));
  await cancelBtn.click();
  await mic.waitFor();
  assert.equal(await field.inputValue(), "입력한 초안", label);
  const restored = await snap();
  assert(restored.bars === 1 && restored.barBtns === 4 && restored.btns.length === 4 && noShift(pre, restored), label);
  roles.forEach((re, i) => assert.match(restored.btns[i].name, re, label));
  assert(restored.btns.every((b, i) => b.role === "button" && b.name === pre.btns[i].name && !/취소|중지|정지|cancel|stop/i.test(b.name)), label);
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
          const hit = device === "iOS" ? 44 : device === "Android" ? 48 : 0;
          const bar = box.querySelector(".af-bar");
          const visible = Array.from(bar.querySelectorAll("button")).filter(b=>{
            const r = b.getBoundingClientRect();
            return r.width>0 && r.height>0 && getComputedStyle(b).visibility!=="hidden";
          });
          const controls = visible.map(b=>b.getBoundingClientRect());
          const c = box.getBoundingClientRect(), br = bar.getBoundingClientRect(), bs = getComputedStyle(bar);
          const rightEdge = br.right - parseFloat(bs.paddingRight) - parseFloat(bs.borderRightWidth);
          const cy = r => (r.top + r.bottom) / 2;
          const ok = visible.length === 4
            && controls.every((v,i)=>v.width>=hit&&v.height>=hit&&v.top>=c.top&&v.bottom<=c.bottom&&v.left>=c.left&&v.right<=c.right&&Math.abs(cy(v)-cy(controls[0]))<=2&&(!i||controls[i-1].right<=v.left+0.5))
            && controls[2].left - controls[1].right <= 16
            && controls[3].left - controls[2].right <= 16
            && Math.abs(rightEdge - controls[3].right) <= 2;
          const labels = visible.map(b=>[b.getAttribute("aria-label")||"", b.innerText.trim(), Array.from(b.querySelectorAll("svg")).some(s=>{const r=s.getBoundingClientRect();return r.width>0&&r.height>0;})]);
          return [c.width,c.height,ok,labels];
        },device);
        assert(metrics[0]<=780 && metrics[0]<=width && metrics[1]>=108 && metrics[2],label+" "+JSON.stringify(metrics));
        const bar = frame.locator(".af-bar");
        const model = bar.getByRole("button", {name:/모델/});
        const mic = bar.getByRole("button", {name:/음성|마이크|받아쓰기/});
        const send = bar.getByRole("button", {name:/보내기|전송/});
        for (const btn of [model,mic,send]) assert(await btn.isVisible(), label);
        const roles = [/입력 도구|추가/,/모델/,/음성|마이크|받아쓰기/,/보내기|전송/];
        for (let i=0;i<4;i++) {
          const [aria,text,hasSvg] = metrics[3][i];
          const name = aria || text;
          assert.match(name, roles[i], label);
          assert.match(name, /[가-힣]/, label);
          assert.doesNotMatch(aria+" "+text, /권한|컨텍스트|사용량|%/i, label);
          if (i === 1) assert(text.length > 0, label);
          else assert(text === "" && hasSvg, label);
        }
        if (width>=1280 && id==="d-start") {
          const header = frame.getByRole("button",{name:/^프로젝트 바꾸기/});
          assert.equal(await header.count(),1,label+" one project title");
          assert.equal(await frame.locator(".af-entry").getByText(/받는 곳/).count(),0,label+" no destination in composer");
          assert.equal(await frame.getByRole("button",{name:/^(응답 )?(멈추기|중지)$/}).count(),0,label+" idle chat has no stop button");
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
          await model.focus();
          assert(await model.evaluate(el=>el===document.activeElement), label);
          await page.keyboard.press("Tab");
          assert(await mic.evaluate(el=>el===document.activeElement), label);
          await page.keyboard.press("Tab");
          assert(await send.evaluate(el=>el===document.activeElement), label);
          await add.focus();
          await page.keyboard.press("Enter");
          const menu = frame.locator("#af-plus-menu");
          await menu.waitFor();
          assert(await menu.getByRole("menuitem", {name:/파일/}).isEnabled(), label);
          assert(await menu.getByRole("menuitem", {name:/권한/}).isEnabled(), label);
          const context = menu.getByRole("menuitem", {name:/컨텍스트/});
          assert.match(await context.innerText(), /32%/, label);
          await context.click();
        }
        const panel = frame.locator("#composer-popup");
        await panel.waitFor();
        await panel.locator("summary").click();
        await panel.locator("select").waitFor();
        assert.equal(await panel.getByRole("button",{name:"압축 설정 열기",exact:true}).count(),1,label);
        const r = await panel.boundingBox(), input = await field.boundingBox();
        assert(r.x>=0 && r.x+r.width<=width && r.y>=0 && r.y+r.height<input.y,label);
        if(process.env.AF_PREVIEW && id==="d-start" && theme==="dark") await page.screenshot({path:process.env.AF_PREVIEW + "/" + label + "-context.png"});
        await panel.locator("select").selectOption("provider");
        assert(!(await panel.locator("input").isVisible()),label);
        await page.keyboard.press("Escape");
        await panel.waitFor({state:"hidden"});
        if (!mobile) assert(await frame.locator(".af-file").evaluate(el=>el===document.activeElement), label);
        assert.equal(await field.inputValue(),"입력한 초안");
        await checkRecording(frame,field,mic,roles,label);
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
