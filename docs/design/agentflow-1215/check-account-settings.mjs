import { preview } from "./preview.mjs";
import assert from "node:assert/strict";
import { createRequire } from "node:module";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const browser = await chromium.launch({ headless: true });
const errors = [];
try {
  for (const [device, width] of [["Web", 1250], ["Mac", 1040], ["iOS", 390], ["Android", 320]]) {
    for (const theme of ["light", "dark"]) {
      const mobile = width < 600;
      const page = await browser.newPage({ offline: true, viewport: { width, height: 820 }, reducedMotion: "reduce" });
      page.setDefaultTimeout(4000);
      page.on("pageerror", e => errors.push(e.message));
      const frame = await preview(page, device, theme, "base-pref1");
      const view = frame.locator("#acView");
      const dialog = frame.locator("#acDialog");
      const action = key => frame.locator('[data-ac="' + key + '"]').first();
      const click = key => action(key).click();
      const platform = async name => {
        await page.locator("#dev").selectOption(name, {force:true});
        await view.waitFor();
      };
      const state = () => view.evaluate(() => window.afQuota.state);
      await view.waitFor();
      assert.equal(await view.locator(".ac-row").count(), 6);
      assert.equal(await view.evaluate(e => e.scrollWidth <= e.clientWidth), true);
      for (const p of ["cx", "cl", "ag"]) {
        for (const n of [1, 2]) {
          assert.match(await action("info:" + p + n).innerText(), new RegExp("계정 " + n));
        }
      }
      await click("info:ag1");
      assert.equal(await action("start:ag1").count(), 0);
      assert.equal(await action("rename:ag1").count(), mobile ? 0 : 1);
      await click("close");
      if (mobile) {
        assert.equal(await view.locator('#acProject').count(), 0);
        await click("add:Antigravity");
        assert.match(await dialog.innerText(), /공식 Antigravity CLI/);
        await click("close");
        await click("add:Claude");
        assert.match(await dialog.innerText(), /Studio Mac/);
        assert.equal(await action("login").count(), 0);
        await click("close");
        await click("info:cx1");
        assert.equal(await action("logout:cx1").count(), 0);
        assert.equal(await action("start:cx1").count(), 0);
        assert.equal(await action("mobileSwitch").count(), 0);
        assert.equal(await action("choose").count(), 0);
        await click("close");
        await page.evaluate(() => {
          window.addEventListener("message", event => {
            if (event.source !== document.querySelector("#viewport iframe").contentWindow) return;
            const allowed = event.data?.usageSelection?.allowConversationAccountSwitch;
            if (typeof allowed === "boolean") document.body.dataset.switchAllowed = String(allowed);
          });
        });
        await platform("Web");
        assert.equal(await action("mobileSwitch").getAttribute("aria-checked"), "false");
        await click("mobileSwitch");
        await click("close");
        assert.equal(await action("mobileSwitch").getAttribute("aria-checked"), "false");
        await click("mobileSwitch");
        await click("mobileEnable");
        await page.waitForFunction(() => document.body.dataset.switchAllowed === "true");
        await platform(device);
        await click("choose");
        assert.equal(await action("start:cl1").count(), 0);
        await click("start:cx1");
        await click("new:cx1");
        assert.equal(await dialog.locator("textarea").count(), 1);
        await click("close");
        await platform("Mac");
        assert.equal(await action("mobileSwitch").getAttribute("aria-checked"), "true");
        await click("mobileSwitch");
        await page.waitForFunction(() => document.body.dataset.switchAllowed === "false");
        await platform(device);
        await action("info:cx1").waitFor();
        assert.equal(await action("choose").count(), 0);
      } else {
        await click("mobileSwitch");
        await click("mobileEnable");
        assert.equal(await action("mobileSwitch").getAttribute("aria-checked"), "true");
        await click("mobileSwitch");
        assert.equal(await action("mobileSwitch").getAttribute("aria-checked"), "false");
        await click("devices");
        await click("deviceConfirm");
        await click("deviceOut");
        assert.match(await dialog.innerText(), /연결 해제됨/);
        await click("close");
        if (device === "Web") {
          await click("help");
          await click("browser");
          await click("browserOwner");
          assert.match(await dialog.innerText(), /자동으로 전송하지 않습니다/);
          await click("close");
        }
        const input = dialog.locator("#acAlias");
        const before = await state();
        await click("info:cx2");
        await click("rename:cx2");
        await input.fill("계정 1");
        await click("renameSave:cx2");
        assert.match(await dialog.locator("#acError").innerText(), /겹치지/);
        await input.fill("계정  1");
        await click("renameSave:cx2");
        assert.match(await dialog.locator("#acError").innerText(), /겹치지/);
        await input.fill("노을");
        await click("renameSave:cx2");
        assert.match(await view.locator(".ac-context").innerText(), /Codex · 노을/);
        const expected = structuredClone(before);
        expected.accounts.find(a => a.id === "cx2").alias = "노을";
        assert.deepEqual(await state(), expected);
        await click("usage");
        await frame.locator("[data-aq-manage]").first().click();
        await frame.locator('[data-aq-detail="cx2"]').first().click();
        await frame.locator('[data-aq-action="accounts"]').first().click();
        await view.waitFor();
        assert.match(await action("info:cx2").innerText(), /노을/);
        await click("info:cx2");
        await click("rename:cx2");
        await input.fill("");
        await click("renameSave:cx2");
        assert.deepEqual((await state()).accounts, before.accounts);
        assert.match(await view.locator(".ac-context").innerText(), /Codex · 계정 2/);
        await click("add:Codex");
        await click("login");
        await click("verified");
        assert.equal(await view.locator(".ac-row").count(), 7);
        assert.match(await view.innerText(), /계정 3/);
        await click("info:cx1");
        await click("default:cx1");
        await click("info:ag2");
        assert.equal(await action("logout:ag2").count(), 0);
        await click("disconnect:ag2");
        assert.match(await dialog.innerText(), /CLI 로그인은 유지/);
        await click("detach:ag2");
        assert.equal(await action("info:ag2").count(), 0);
        assert.equal(await view.locator(".ac-row").count(), 6);
        await click("info:cx1");
        await click("logout:cx1");
        assert.match(await dialog.innerText(), /영향받는 프로젝트/);
        assert.match(await dialog.innerText(), /예약과 자동화/);
        assert.match(await dialog.innerText(), /승인 대기/);
        const clearedProject = await view.locator("#acProject option:checked").innerText();
        assert.ok((await dialog.innerText()).includes(clearedProject));
        await click("out:cx1");
        await click("info:cx2");
        await click("disconnect:cx2");
        assert.equal((await dialog.innerText()).includes(clearedProject), false);
        await click("close");
        assert.match(await action("info:cx1").innerText(), /로그아웃됨/);
        assert.match(await view.locator(".ac-context").innerText(), /계정 선택 필요/);
        assert.equal(await view.evaluate(() => {
          const q = window.afQuota;
          const id = q.preferred(document.querySelector("#acProject").selectedOptions[0].text, null, "Codex");
          return q.beforeSend(id);
        }), null);
        assert.match(await action("info:cx2").innerText(), /남음/);
        await click("info:cx1");
        assert.match(await dialog.innerText(), /다시 선택하세요/);
        await click("close");
        await click("usage");
        await frame.locator("[data-aq-manage]").first().click();
        await frame.locator('[data-aq-detail="cx2"]').first().click();
        await frame.locator("#aq-status").selectOption("expired");
        await frame.locator('[data-aq-action="save"]').click();
        await frame.locator('[data-aq-action="accounts"]').first().click();
        await view.waitFor();
        assert.match(await action("info:cx2").innerText(), /다시 로그인/);
      }
      await click("help");
      await click("helpstep:unknown");
      await click("retry");
      assert.match(await dialog.innerText(), /직접 전송/);
      await click("close");
      await click("help");
      await view.evaluate(() => { window.afQuota.get("cx2").status = "exhausted"; });
      const exhausted = await state();
      await click("helpstep:expired");
      assert.equal(await action("demoLogin").count(), mobile ? 0 : 1);
      if (!mobile) await click("demoLogin");
      await click("close");
      assert.deepEqual(await state(), exhausted);
      await click("tab:updates");
      assert.equal(await frame.locator("#acView ~ :visible").count(), 0);
      if (mobile) {
        assert.equal(await view.locator('[role="switch"]').count(), 0);
      } else {
        assert.equal(await action("auto:Codex").getAttribute("aria-checked"), "false");
        await click("auto:Codex");
        await click("enable:Codex");
        await click("busy");
        await click("tab:account");
        await click("info:cx2");
        await click("disconnect:cx2");
        assert.equal(await action("detach:cx2").count(), 0);
        assert.match(await dialog.innerText(), /승인 대기 1건/);
        await click("close");
        await click("tab:updates");
        await click("update:Codex");
        assert.equal(await action("done:Codex").count(), 0);
        await click("close");
        await click("busy");
        await click("update:Codex");
        await click("done:Codex");
        await click("partial:Codex");
        await click("recheck");
        await click("close");
        assert.equal(await action("auto:Codex").getAttribute("aria-checked"), "false");
      }
      const devices = await preview(page, device, theme, "base-pref4");
      await devices.getByText("도구별 버전 보기", {exact:true}).first().click();
      assert.equal(await action("tab:updates").getAttribute("aria-pressed"), "true");
      assert.equal(await action("update:Codex").count(), mobile ? 0 : 1);
      await page.close();
      console.log(device, theme, "passed");
    }
  }
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
