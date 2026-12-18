import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { preview } from "./preview.mjs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
const sizes = [[320,568],[360,740],[390,844]];
const roots = ["flow-test","flow-home","d-start","base-approval","flow-projects"];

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
      for (const [width,height] of sizes) {
        const key = [id,device,theme,width].join("-");
        await page.setViewportSize({width,height});
        await tabs.first().waitFor();
        await frame.locator("body").evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
        const names = await tabs.locator(":scope > button:visible").allInnerTexts();
        assert.deepEqual(names.map(t=>t.trim()),["홈","확인","프로젝트"],key);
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
        const bounds = await tabs.boundingBox();
        assert(bounds.x>=0 && bounds.y+bounds.height<=height && bounds.x+bounds.width<=width,key);
        const reachable = await tabs.locator(":scope > button:visible").evaluateAll(buttons=>buttons.every(button=>{
          const r=button.getBoundingClientRect();
          return button.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2));
        }));
        assert(reachable,key+" tab hit test");
        if (id === "supp-composer") {
          const stop = frame.locator('[data-action="composer-stop"]:visible').first();
          const pos = await stop.boundingBox();
          assert(pos.y>=0 && pos.y+pos.height<=bounds.y,key+" stop");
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
            const mode = await box.locator("#mode").boundingBox();
            assert(mode.width>=72 && mode.height>=44,key+" mode");
          }
        }
        if(process.env.AF_PREVIEW)await page.screenshot({path:process.env.AF_PREVIEW+"/"+key+".png",animations:"disabled"});
        console.log(key,"pass");
      }
      if(device === "Web"){
        const field = frame.locator(".new-work textarea#draft");
        if(id === "flow-test")await field.fill("한글 초안 유지");
        await page.setViewportSize(wide);
        await tabs.first().waitFor({state:"hidden"});
        if(id === "flow-test")assert.equal(await field.inputValue(),"한글 초안 유지");
      }
    }
  } finally { await page.close(); }
}

try {
  for(const theme of ["light","dark"]) {
    for(const device of ["Web","Android","iOS"])await check(device,theme);
  }
  assert.deepEqual(errors,[]);
} finally { await browser.close(); }
