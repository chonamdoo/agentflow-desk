import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const source = readFileSync(new URL("../../qa/desk-feature-map.md", import.meta.url), "utf8").split("\n");
const [mode, query] = process.argv.slice(2);
const themes = ["dark", "light"];
const tokens = name => JSON.parse(readFileSync(new URL(`../../../design/tokens/${name}.json`, import.meta.url)));
const line = tokens("colors").tokens.find(token => token.id === "line");
const parts = tokens("shared-parts").parts.find(part => part.id === "composer");
const guide = readFileSync(new URL("README.md", import.meta.url), "utf8");
for (const { symbol } of Object.values(parts.platforms)) assert.ok(guide.includes("`" + symbol + "`"), symbol);
const browser = await chromium.launch();
try {
  const context = await browser.newContext({ offline: true, viewport: { width: 1400, height: 890 } });
  const errors = [];
  context.on("page", page => page.on("pageerror", error => errors.push(error.message)));
  const index = await context.newPage();
  index.setDefaultTimeout(9000);
  const catalog = new URL("Nara-피처맵.html", import.meta.url);
  await index.goto(new URL("index.html", import.meta.url).href);
  await index.waitForURL(catalog.href);
  let dimensions;
  if (!mode || mode === "approvals") {
    const target = new URL("Nara-설정-비교.html", catalog);
    const draftText = "작성 중인 초안\n둘째 줄 확인";
    const cases = [
      ["mac", null, "b", "760x640", "dark", 1],
      ["mac", null, "b", "760x640", "dark", 4],
      ["mac", null, "b", "760x640", "light", 1],
      ["mac", null, "b", "760x640", "light", 4],
      ["mac", null, "b", "400x380", "dark", 1],
      ["mac", null, "b", "400x380", "dark", 4],
      ["mac", null, "b", "400x380", "light", 1],
      ["mac", null, "b", "400x380", "light", 4],
      ["mac", null, "b", "680x720", "dark", 4],
      ["mac", null, "b", "1440x900", "dark", 1],
      ["mac", null, "b", "1440x900", "dark", 4],
      ["mac", null, "b", "1440x900", "light", 1],
      ["mac", null, "b", "1440x900", "light", 4],
      ["web", null, "b", "760x640", "dark", 4],
      ["web", null, "b", "760x640", "light", 4],
      ["phone", "web", "b", "400x380", "dark", 1],
      ["phone", "web", "b", "400x380", "dark", 4],
      ["phone", "web", "b", "400x380", "light", 1],
      ["phone", "web", "b", "400x380", "light", 4],
      ["phone", "web", "b", "390x844", "dark", 4],
      ["phone", "web", "b", "390x844", "light", 4],
      ["phone", "web", "b", "667x200", "dark", 4],
      ["phone", "web", "b", "667x200", "light", 4],
      ["phone", null, "a", "400x380", "dark", 4],
      ["phone", null, "a", "400x380", "light", 4],
      ["phone", null, "a", "390x844", "dark", 4],
      ["phone", null, "a", "390x844", "light", 4],
      ["phone", null, "a", "667x200", "dark", 4],
      ["phone", null, "a", "667x200", "light", 4],
      ["phone", null, "b", "390x844", "dark", 4],
      ["phone", null, "b", "390x844", "light", 4],
      ["phone", null, "b", "667x200", "dark", 4],
      ["phone", null, "b", "667x200", "light", 4],
    ];
    for (const [platform, device, layout, size, theme, count] of cases) {
      const url = new URL(target);
      url.search = new URLSearchParams({ platform, layout, screen: "threadApprovals", size, theme, approvals: String(count) }).toString();
      if (device) url.searchParams.set("device", device);
      await index.goto(url.href);
      const frame = index.frameLocator("iframe");
      await frame.locator("[data-testid=thread-approvals-dock]").waitFor();
      await frame.locator("[data-part=input] textarea").fill(draftText);
      await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const m = await frame.locator("body").evaluate((_, [edgeColor, expectedCount]) => {
        const dock = document.querySelector("[data-testid=thread-approvals-dock]");
        const composer = document.querySelector("[data-part=input]");
        const msg = composer.querySelector("textarea");
        const phoneMain = document.querySelector(".phoneMain");
        const pane = phoneMain || document.querySelector(".chat");
        const outerH = el => {
          if (!el) return 0;
          const cs = getComputedStyle(el);
          if (cs.display === "none") return 0;
          return el.getBoundingClientRect().height + (parseFloat(cs.marginTop) || 0) + (parseFloat(cs.marginBottom) || 0);
        };
        let paneH = pane.getBoundingClientRect().height;
        let tabsHidden = false;
        let headerHidden = false;
        if (phoneMain) {
          const header = phoneMain.querySelector(":scope > .phoneheader");
          const tabs = phoneMain.querySelector(":scope > .phonetabs");
          const netline = phoneMain.querySelector(":scope > .netline");
          headerHidden = Boolean(header && getComputedStyle(header).display === "none");
          tabsHidden = Boolean(tabs && getComputedStyle(tabs).display === "none");
          paneH -= outerH(header) + outerH(tabs) + outerH(netline);
        }
        const fraction = parseFloat(getComputedStyle(dock).getPropertyValue("--thread-actions-fraction"));
        const expectedMax = paneH * fraction;
        const dockRect = dock.getBoundingClientRect();
        const compRect = composer.getBoundingClientRect();
        const probe = document.createElement("span");
        probe.style.color = edgeColor;
        composer.after(probe);
        const edge = getComputedStyle(probe).color;
        probe.remove();
        let outlinesOk = true;
        for (const focused of [true, false]) {
          if (focused) msg.focus(); else msg.blur();
          const cs = getComputedStyle(composer);
          if (cs.outlineStyle !== "solid" || cs.outlineWidth !== "1px" || cs.outlineOffset !== "-1px"
            || cs.outlineColor !== edge || cs.boxShadow !== "none" || cs.borderStyle !== "none") {
            outlinesOk = false;
          }
        }
        const scrollBox = dock.scrollHeight > dock.clientHeight + 1 ? dock : (dock.querySelector("[data-testid=thread-approvals-scroll]") || dock);
        scrollBox.scrollTop = scrollBox.scrollHeight;
        const cards = [...dock.querySelectorAll(".naraApprovalCard")];
        const lastBtn = cards.at(-1).querySelector("button[data-action=approve]");
        const dRect = dock.getBoundingClientRect();
        const bRect = lastBtn.getBoundingClientRect();
        const hitEl = document.elementFromPoint(bRect.left + bRect.width / 2, bRect.top + bRect.height / 2);
        return {
          inner: `${innerWidth}x${innerHeight}`,
          paneH, expectedMax,
          dockH: dockRect.height,
          dockW: dockRect.width,
          compW: compRect.width,
          scrollH: dock.scrollHeight,
          scrollBoxH: scrollBox.scrollHeight,
          scrollBoxClientH: scrollBox.clientHeight,
          maxScrollY: Math.max(0, scrollBox.scrollHeight - scrollBox.clientHeight),
          horizOverflow: dock.scrollWidth > dock.clientWidth + 1 || document.documentElement.scrollWidth > innerWidth + 1,
          cardCount: cards.length,
          expectedCount,
          outlinesOk,
          composerVisible: compRect.top >= 0 && compRect.bottom <= innerHeight + 1 && compRect.height > 0,
          gapToComposer: compRect.top - dockRect.bottom,
          btnH: bRect.height,
          btnInDock: bRect.top >= dRect.top - 1 && bRect.bottom <= dRect.bottom + 1 && bRect.left >= dRect.left - 1 && bRect.right <= dRect.right + 1,
          btnHit: Boolean(hitEl && lastBtn.contains(hitEl)),
          tabsHidden,
          headerHidden,
          tabsClipped: Boolean(phoneMain && (() => {
            const tabs = phoneMain.querySelector(":scope > .phonetabs");
            if (!tabs || getComputedStyle(tabs).display === "none") return false;
            return tabs.getBoundingClientRect().bottom > innerHeight + 1;
          })()),
        };
      }, [line[theme].web, count]);
      const label = `${platform}${device ? "/" + device : ""} ${layout} ${size} ${theme} n=${count}`;
      assert.equal(m.inner, size, label);
      assert.equal(m.cardCount, count, label);
      assert.ok(Math.abs(m.dockH - Math.min(m.scrollH, m.expectedMax)) <= 1.5 || (m.scrollBoxH > m.scrollBoxClientH + 1 && Math.abs(m.dockH - m.expectedMax) <= 1.5), `${label} dock=${m.dockH} exp=${Math.min(m.scrollH, m.expectedMax)}`);
      assert.ok(Math.abs(m.dockW - m.compW) <= 1, `${label} width dock=${m.dockW} comp=${m.compW}`);
      assert.equal(m.horizOverflow, false, label);
      assert.equal(m.outlinesOk, true, label);
      assert.equal(m.composerVisible, true, label);
      assert.ok(m.gapToComposer >= -1, label);
      assert.equal(m.tabsClipped, false, label);
      assert.equal(m.headerHidden, false, label);
      if (platform === "phone") {
        const minHit = layout === "b" && !device ? 44 : 48;
        assert.ok(m.btnH >= minHit - 0.5, `${label} btnH=${m.btnH} min=${minHit}`);
      }
      if (platform === "phone" && size === "667x200") {
        assert.equal(m.tabsHidden, true, label);
      } else {
        assert.ok(m.dockH < Number(size.split("x")[1]) * 0.45, label);
      }
      assert.equal(m.btnInDock, true, label);
      assert.equal(m.btnHit, true, label);
      await frame.locator("[data-testid=thread-approvals-live]").evaluate(el => { el._liveRef = el; });
      await frame.locator("[data-testid=thread-approvals-dock] .naraApprovalCard").last().locator("button[data-action=approve]").click();
      await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      assert.equal(await frame.locator(".naraApprovalCard").count(), count - 1, label);
      assert.match(await frame.locator("[data-testid=thread-approvals-live]").innerText(), /승인함/, label);
      assert.equal(await frame.locator("[data-testid=thread-approvals-live]").evaluate(el => el._liveRef === el), true, `${label} live node identity`);
      if (count - 1 === 0) {
        assert.equal(await frame.locator("[data-testid=thread-approvals-dock]").count(), 0, `${label} empty dock removed`);
        assert.match(await frame.locator("[data-testid=thread-approvals-live]").innerText(), /모든 요청을 처리했어요/, label);
      } else {
        assert.match(await frame.locator(".naraApprovalsStatus").innerText(), /승인함/, label);
      }
      assert.equal(await frame.locator("[data-part=input] textarea").inputValue(), draftText, label);
      const focusOk = await frame.locator("body").evaluate((_, remaining) => {
        const active = document.activeElement;
        if (remaining > 0) return Boolean(active && active.matches(".naraApprovalCard button[data-action=approve]"));
        return Boolean(active && active.matches("[data-part=input] textarea"));
      }, count - 1);
      assert.equal(focusOk, true, `${label} focus`);
      if (platform === "phone" && size === "400x380" && count === 4 && theme === "dark" && device === "web") {
        await frame.locator(".phonetabs button[aria-label=확인]").click();
        await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        assert.equal(await frame.locator("[data-testid=thread-approvals-dock]").count(), 0, `${label} confirm tab`);
        await frame.locator(".phonetabs button[aria-label=프로젝트]").click();
        await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        assert.equal(await frame.locator("[data-testid=thread-approvals-dock]").count(), 0, `${label} project tab`);
        await frame.locator(".phonetabs button[aria-label=대화]").click();
        await frame.locator("[data-testid=thread-approvals-dock]").waitFor();
        assert.equal(await frame.locator(".naraApprovalCard").count(), 3, `${label} return chat`);
      }
    }
    for (const [label, qs] of [
      ["mobile-switch", { platform: "phone", layout: "a", screen: "threadApprovals", size: "390x844", theme: "dark", approvals: "4" }],
      ["desktop-switch", { platform: "mac", layout: "b", screen: "threadApprovals", size: "1440x900", theme: "dark", approvals: "4" }],
    ]) {
      const url = new URL(target);
      url.search = new URLSearchParams(qs).toString();
      await index.goto(url.href);
      const frame = index.frameLocator("iframe");
      await frame.locator("[data-testid=thread-approvals-dock]").waitFor();
      if (label === "mobile-switch") {
        await frame.locator(".phoneheader button[aria-label=메뉴]").click();
        await frame.getByText("회의록 요약", { exact: true }).click();
        await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        assert.equal(await frame.locator("[data-testid=thread-approvals-dock]").count(), 0, label);
        await frame.locator(".phoneheader button[aria-label=메뉴]").click();
        await frame.getByText("대화 검색 속도 개선", { exact: true }).click();
      } else {
        await frame.locator(".sidebar .conversation").nth(1).click();
        await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        assert.equal(await frame.locator("[data-testid=thread-approvals-dock]").count(), 0, label);
        await frame.locator(".sidebar .conversation").nth(0).click();
      }
      await frame.locator("[data-testid=thread-approvals-dock]").waitFor();
    }
    for (const [label, qs] of [
      ["enter-repeat-mac", { platform: "mac", layout: "a", screen: "threadApprovals", size: "760x640", theme: "dark", approvals: "4" }],
      ["enter-repeat-phone", { platform: "phone", layout: "a", screen: "threadApprovals", size: "667x200", theme: "dark", approvals: "4" }],
    ]) {
      const url = new URL(target);
      url.search = new URLSearchParams(qs).toString();
      await index.goto(url.href);
      const frame = index.frameLocator("iframe");
      await frame.locator("[data-testid=thread-approvals-dock]").waitFor();
      await frame.locator(".naraApprovalCard").first().locator("button[data-action=approve]").focus();
      const res = await frame.locator("body").evaluate(() => {
        const sendEnter = repeat => {
          const el = document.activeElement;
          const ev = new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true, cancelable: true, repeat });
          if (el.dispatchEvent(ev)) el.click();
        };
        sendEnter(false);
        sendEnter(true);
        sendEnter(true);
        const afterHold = document.querySelectorAll(".naraApprovalCard").length;
        window.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter", code: "Enter", bubbles: true }));
        sendEnter(false);
        const afterFresh = document.querySelectorAll(".naraApprovalCard").length;
        window.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter", code: "Enter", bubbles: true }));
        return { afterHold, afterFresh };
      });
      assert.deepEqual(res, { afterHold: 3, afterFresh: 2 }, label);
    }
    const measureMobileText = frame => frame.locator("body").evaluate(() => {
      const pm = document.querySelector(".phoneMain");
      const hdr = pm.querySelector(":scope > .phoneheader");
      const tabs = pm.querySelector(":scope > .phonetabs");
      const comp = document.querySelector("[data-part=input]");
      const dock = document.querySelector("[data-testid=thread-approvals-dock]");
      const toggle = dock?.querySelector("[data-action=toggle]");
      const hl = document.querySelector(".historyLog");
      const lastMine = [...document.querySelectorAll(".historyLog .mine")].at(-1);
      let textVisiblePx = 0;
      if (lastMine && hl) {
        const hlR = hl.getBoundingClientRect();
        const range = document.createRange();
        range.selectNodeContents(lastMine);
        const tR = range.getBoundingClientRect();
        textVisiblePx = Math.max(0, Math.min(tR.bottom, hlR.bottom) - Math.max(tR.top, hlR.top));
      }
      const vis = el => Boolean(el && getComputedStyle(el).display !== "none");
      return {
        innerH: innerHeight,
        textVisiblePx,
        dockPresent: Boolean(dock),
        collapsed: dock?.dataset?.collapsed ?? null,
        toggleH: toggle ? toggle.getBoundingClientRect().height : 0,
        hdrVis: vis(hdr),
        tabsVis: vis(tabs),
        tabsClipped: Boolean(vis(tabs) && tabs.getBoundingClientRect().bottom > innerHeight + 1),
        compBottom: comp.getBoundingClientRect().bottom,
      };
    });
    for (const [platform, device, layout] of [
      ["phone", "web", "b"],
      ["phone", null, "a"],
      ["phone", null, "b"],
    ]) {
      const minHit = layout === "b" && !device ? 44 : 48;
      for (const sz of ["400x380", "320x320", "280x280", "667x200"]) {
        for (const th of themes) {
          const url = new URL(target);
          url.search = new URLSearchParams({ platform, layout, screen: "threadApprovals", size: sz, theme: th, approvals: "4" }).toString();
          if (device) url.searchParams.set("device", device);
          await index.goto(url.href);
          const frame = index.frameLocator("iframe");
          await frame.locator("[data-part=input] textarea").fill("우선순위가 궁금합니다.\n예약도 유지해 주세요.");
          await frame.locator("[data-part=input] button[aria-label=보내기]").click();
          await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(r)))));
          const s1 = await measureMobileText(frame);
          const tag = `small-send ${platform}${device ? "/" + device : ""} ${layout} ${sz} ${th}`;
          assert.equal(s1.collapsed, "true", tag);
          assert.ok(s1.textVisiblePx >= 22, `${tag} s1.text=${s1.textVisiblePx}`);
          assert.ok(s1.toggleH >= minHit - 0.5, `${tag} toggleH=${s1.toggleH}`);
          assert.equal(s1.hdrVis, true, tag);
          assert.equal(s1.tabsClipped, false, tag);
          assert.ok(s1.compBottom <= s1.innerH + 1, `${tag} compBottom=${s1.compBottom}`);
          assert.equal(s1.tabsVis, sz !== "667x200", tag);
          await frame.locator("[data-action=toggle]").click();
          await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
          for (let i = 0; i < 4; i++) {
            await frame.locator("[data-testid=thread-approvals-dock]").evaluate(d => {
              const sb = d.scrollHeight > d.clientHeight + 1 ? d : d.querySelector("[data-testid=thread-approvals-scroll]");
              sb.scrollTop = sb.scrollHeight;
            });
            await frame.locator(".naraApprovalCard").last().locator("button[data-action=approve]").click();
            await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
          }
          const s3 = await measureMobileText(frame);
          assert.equal(s3.dockPresent, false, `${tag} s3 dock removed`);
          assert.ok(s3.textVisiblePx >= 22, `${tag} s3.text=${s3.textVisiblePx}`);
          assert.equal(s3.hdrVis, true, `${tag} s3 hdr`);
          assert.equal(s3.tabsVis, true, `${tag} s3 tabs`);
          assert.equal(s3.tabsClipped, false, `${tag} s3 tabs clipped`);
          assert.ok(s3.compBottom <= s3.innerH + 1, `${tag} s3 compBottom=${s3.compBottom}`);
        }
      }
    }
    {
      const url = new URL(target);
      url.search = new URLSearchParams({ platform: "phone", device: "web", layout: "b", screen: "threadApprovals", size: "667x200", theme: "dark", approvals: "4" }).toString();
      await index.goto(url.href);
      const frame = index.frameLocator("iframe");
      await frame.locator("[data-part=input] button[aria-label=첨부]").click();
      await frame.getByText("검색 결과.png").click();
      await frame.locator(".inputChip").waitFor();
      await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const chipCheck = await frame.locator("body").evaluate(() => {
        const chip = document.querySelector(".inputChip");
        const comp = document.querySelector(".phoneMain > .phonewrite");
        const dock = document.querySelector(".phoneMain > .naraApprovalsDock");
        return {
          compBottom: comp.getBoundingClientRect().bottom,
          innerH: innerHeight,
          adjacent: chip.nextElementSibling === comp && dock.nextElementSibling === chip,
        };
      });
      assert.equal(chipCheck.adjacent, true, "chip-adjacent");
      assert.ok(chipCheck.compBottom <= chipCheck.innerH + 1, `chip-667x200 bottom=${chipCheck.compBottom}`);
      for (let i = 0; i < 4; i++) {
        await frame.locator("[data-testid=thread-approvals-dock]").evaluate(d => {
          const sb = d.scrollHeight > d.clientHeight + 1 ? d : d.querySelector("[data-testid=thread-approvals-scroll]");
          sb.scrollTop = sb.scrollHeight;
        });
        await frame.locator(".naraApprovalCard").last().locator("button[data-action=approve]").click();
        await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      }
      const tabsRestored = await frame.locator(".phonetabs").evaluate(el => getComputedStyle(el).display !== "none" && el.getBoundingClientRect().bottom <= innerHeight + 1);
      assert.equal(tabsRestored, true, "zero-restores-tabs");
    }
    assert.deepEqual(errors, []);
    if (mode === "approvals") console.log(JSON.stringify({ approvalsCases: cases.length, smallSendCases: 24, failures: [] }));
    else await index.goto(catalog.href);
  }
  if (mode === "approvals") {
  } else if (!mode || mode === "sizes") {
    const instructions = readFileSync(new URL("REQUESTS.md", import.meta.url), "utf8")
      .split("\n").filter(line => line.startsWith("| ")).slice(2).map(line => {
        const [title, state, description, links] = line.slice(2, -2).split(" | ");
        return [state, title, description, [...links.matchAll(/\[#(\d+)\]/g)].map(match => match[1])];
      });
    const byTitle = (a, b) => a[1].localeCompare(b[1], "ko");
    assert.deepEqual((await index.evaluate(() => requests)).sort(byTitle), instructions.sort(byTitle));
    const sizes = await index.locator("#size option").evaluateAll(options => options.slice(1).map(o => o.value));
    assert.equal(sizes.length, 31);
    assert.equal(new Set(sizes).size, sizes.length);
    const routes = await index.evaluate(() => [
      ...[...shots, ...steps, ...details].map(row => row[4]),
      ...map.map(row => row[7]).filter(Boolean),
    ]);
    assert.equal(routes.length, 1712 + 513);
    const target = new URL("Nara-설정-비교.html", catalog);
    const previews = new Map();
    for (const href of routes) {
      const url = new URL(href, catalog);
      assert.equal(url.pathname, target.pathname);
      const variant = ["platform", "device", "layout"].map(key => url.searchParams.get(key)).join("/");
      if (!previews.has(variant)) previews.set(variant, new Set());
      previews.get(variant).add(url.searchParams.get("screen"));
    }
    assert.deepEqual([...previews.keys()].sort(), [
      "mac//a", "mac//b", "phone//a", "phone//b", "phone/web/b", "web//a", "web//b",
    ]);
    const checked = await index.evaluate(({ routes, sizes, themes }) => {
      const issues = new Set(work.map(row => row[0]));
      if (issues.size !== work.length) throw Error("중복 이슈");
      for (const id of [...requests.flatMap(row => row[3]), ...map.map(row => row[4]).filter(Boolean)]) {
        if (!issues.has(String(id))) throw Error("이슈 누락 #" + id);
      }
      const reachable = new Set([...shots, ...steps, ...audit.map(row => labels.get(row[3][0])).filter(Boolean)].map(row => row[3]));
      for (const id of labels.keys()) {
        if (!reachable.has(id)) throw Error("시안 진입점 누락 " + id);
      }
      let count = 0;
      for (const color of themes) {
        theme.value = color;
        theme.dispatchEvent(new Event("change"));
        for (const preset of sizes) {
          size.value = preset;
          size.dispatchEvent(new Event("change"));
          for (const raw of routes) {
            const wanted = new URL(raw, location.href);
            wanted.searchParams.set("theme", color);
            wanted.searchParams.set("size", preset);
            if (previewLink(raw) !== wanted.href) throw Error(raw + " " + preset + " " + color);
            count++;
          }
          const links = document.querySelectorAll("#grid a, #compare");
          if (links.length < 2) throw Error("시안 링크 누락");
          for (const link of links) {
            const url = new URL(link.href);
            if (url.searchParams.get("size") !== preset || url.searchParams.get("theme") !== color) throw Error(url.href);
          }
        }
      }
      return count;
    }, { routes, sizes, themes });
    let measured = 0;
    for (const [variant, screens] of previews) {
      const [platform, device, layout] = variant.split("/");
      for (const theme of themes) {
        const url = new URL(target);
        const screen = platform !== "phone" && layout === "a" ? "accounts" : "answerLong";
        const initialSize = platform === "phone" ? "280x280" : "1440x900";
        url.search = new URLSearchParams({ platform, layout, theme, screen, size: initialSize });
        if (device) url.searchParams.set("device", device);
        await index.goto(url.href);
        const body = index.frameLocator("iframe").locator("body");
        await body.locator(screen === "accounts" ? ".stage" : ".replyWrite textarea").first().waitFor();
        const params = new URLSearchParams(await body.evaluate(el => el.ownerDocument.defaultView.naraParams));
        assert.equal(params.get("screen"), screen, variant);
        assert.equal(params.get("theme"), theme, variant);
        assert.equal(params.get("mode"), layout === "a" ? "full" : "overlay", variant);
        assert.equal(params.has("web"), platform === "web", variant);
        assert.equal(params.get("phone"), platform === "phone" ? device || (layout === "a" ? "android" : "ios") : null, variant);
        assert.equal(await index.locator("#size").inputValue(), initialSize);
        const supported = new Set(await index.locator("#screen option").evaluateAll(options => options.map(o => o.value)));
        assert.deepEqual([...screens].filter(id => !supported.has(id)), [], variant);
        if (screen === "answerLong") {
          const thread = body.locator(".threadDock").first();
          const restoreThread = platform === "mac" && await thread.isVisible();
          await index.locator("#size").selectOption("667x200");
          if (restoreThread) {
            await thread.waitFor({ state: "hidden" });
            await index.locator("#size").selectOption("1440x900");
            await thread.waitFor({ state: "visible" });
            await index.locator("#size").selectOption("667x200");
          }
          await body.getByRole("radio").first().click();
          await body.locator(".replyCard > [role=status]").waitFor();
          await body.locator(".replyCard").evaluate(card => {
            const answer = card.querySelector("textarea").getBoundingClientRect();
            const actions = card.querySelector(".replyActions").getBoundingClientRect();
            if (answer.bottom > actions.top + 1) throw Error("답변과 다음 버튼 겹침 " + location.href);
          });
          await body.locator(".replyContinue").click();
          await body.getByRole("checkbox").first().click();
          await body.locator(".replyWrite textarea").fill("직접 쓴 답\n두 번째 줄");
          await body.getByLabel("메시지", { exact: true }).fill("우선순위가 궁금합니다.");
          await body.getByLabel("메시지", { exact: true }).evaluate((message, color) => {
            const expected = document.createElement("span");
            expected.style.color = color;
            message.after(expected);
            const edge = getComputedStyle(expected).color;
            expected.remove();
            const composer = message.closest(".compose>div,.phonewrite");
            for (const focused of [true, false]) {
              if (focused) message.focus();
              else message.blur();
              const style = getComputedStyle(composer);
              if (composer.dataset.part !== "input" || style.boxShadow !== "none" || style.borderStyle !== "none"
                || style.outlineStyle !== "solid" || style.outlineWidth !== "1px" || style.outlineOffset !== "-1px"
                || style.outlineColor !== edge
                || getComputedStyle(message).outlineStyle !== "none") {
                throw Error("공통 입력창의 1px 선을 확인하세요");
              }
            }
          }, line[theme].web);
        }
        const frames = await index.evaluate(async question => {
          const frame = document.querySelector("iframe");
          const results = [];
          const doc = frame.contentDocument;
          const reachable = node => {
            node.scrollIntoView({ block: "nearest", behavior: "instant" });
            const r = node.getBoundingClientRect();
            if (!node.contains(doc.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))) {
              throw Error(location.href + " " + node.outerHTML.slice(0, 120));
            }
          };
          const resize = async value => {
            size.value = value;
            size.dispatchEvent(new Event("change"));
            await new Promise(requestAnimationFrame);
            await new Promise(requestAnimationFrame);
          };
          const actions = card => {
            const bounds = card.getBoundingClientRect();
            for (const button of card.querySelectorAll(".replyActions button")) {
              const r = button.getBoundingClientRect();
              if (r.bottom > bounds.bottom + 1 || r.top < bounds.top - 1 || r.left < bounds.left - 1 || r.right > bounds.right + 1 ||
                !button.contains(doc.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2))) {
                throw Error(location.href + " " + button.innerText);
              }
            }
          };
          for (const option of [...size.options].slice(1)) {
            await resize(option.value);
            const view = frame.contentWindow;
            if (frame.getBoundingClientRect().width <= 0 || !view.document.body.innerText.trim()) throw Error(location.href);
            if (question) {
              const card = doc.querySelector(".replyCard");
              const composer = doc.querySelector(".compose>div,.phonewrite");
              const attach = composer.querySelector("button[aria-label=첨부]");
              const message = composer.querySelector("textarea");
              const answer = card.querySelector(".replyWrite textarea");
              const choices = card.querySelectorAll("[role=checkbox]");
              const bounds = card.getBoundingClientRect();
              const entry = composer.getBoundingClientRect();
              if (entry.top - bounds.bottom < 4 || attach.getBoundingClientRect().left > entry.left + 26
                || message.value !== "우선순위가 궁금합니다." || answer.value !== "직접 쓴 답\n두 번째 줄") throw Error(location.href);
              if (choices[0].getAttribute("aria-checked") !== "true") throw Error(location.href);
              actions(card);
              [attach, message, card.querySelector(".replyHead button"), choices[0], choices[choices.length - 1],
                answer, card.querySelector(".replyContinue")].forEach(reachable);
            }
            results.push([new URL(location.href).searchParams.get("size"), view.innerWidth + "x" + view.innerHeight]);
          }
          if (question) {
            await resize("1440x900");
            await resize("667x200");
            doc.querySelector(".replyContinue").click();
            await new Promise(requestAnimationFrame);
            if (doc.querySelector(".replyContinue").innerText !== "답변 보내기") throw Error(location.href);
            actions(doc.querySelector(".replyCard"));
            await resize("280x280");
            actions(doc.querySelector(".replyCard"));
            doc.querySelector(".replyActions button").click();
            await resize("667x200");
            if (doc.querySelector(".replyWrite textarea").value !== "직접 쓴 답\n두 번째 줄") throw Error(location.href);
            frame.contentWindow.dispatchEvent(new Event("nara-drop"));
            await new Promise(requestAnimationFrame);
            await new Promise(requestAnimationFrame);
            if (!doc.querySelector(".netline")) throw Error(location.href);
            actions(doc.querySelector(".replyCard"));
          }
          return results;
        }, screen === "answerLong");
        assert.deepEqual(frames, sizes.map(value => [value, value]), variant + theme);
        measured += frames.length;
        if (screen !== "answerLong") continue;
        url.searchParams.set("screen", "listen");
        url.searchParams.set("recording", "1");
        await index.goto(url.href);
        const voice = body.locator(".voiceComposer");
        await voice.waitFor();
        for (const size of ["280x280", "320x568", "667x200"]) {
          await index.selectOption("#size", size);
          await voice.evaluate(async (el, [preset, color]) => {
            await new Promise(requestAnimationFrame);
            await new Promise(requestAnimationFrame);
            const wave = el.querySelector("nara-waveform");
            const view = el.closest(".otherbody,.phonebody").getBoundingClientRect();
            const rect = el.getBoundingClientRect();
            const style = getComputedStyle(el);
            const expected = document.createElement("span");
            expected.style.color = color;
            el.after(expected);
            const edge = getComputedStyle(expected).color;
            expected.remove();
            const controls = [wave, ...el.querySelectorAll("button")].map(node => node.getBoundingClientRect());
            if (innerWidth + "x" + innerHeight !== preset || wave.scrollWidth > wave.clientWidth || !wave.clientWidth
              || rect.bottom > view.bottom + 1 || rect.top < view.top - 1
              || style.outlineStyle !== "solid" || style.outlineWidth !== "1px" || style.outlineColor !== edge
              || el.scrollWidth > el.clientWidth || controls.length !== 3
              || controls.some((a, i) => !a.width || !a.height || a.left < rect.left - 1 || a.right > rect.right + 1
                || a.top < rect.top - 1 || a.bottom > rect.bottom + 1 || controls.slice(i + 1).some(b =>
                  a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top))) {
              throw Error("녹음 파형과 버튼 영역 확인 " + preset);
            }
          }, [size, line[theme].web]);
        }
        await index.selectOption("#theme", theme === "dark" ? "light" : "dark");
        assert.equal(new URL(index.url()).searchParams.get("recording"), "1");
        await voice.waitFor();
        await voice.getByText("취소", { exact: true }).click();
        await body.getByRole("button", { name: "말하기", exact: true }).first().click();
        await body.getByText("마이크 사용 권한", { exact: true }).waitFor();
        assert.equal(await voice.count(), 0);
        await index.click("#reset");
        assert.equal(new URL(index.url()).searchParams.has("recording"), false);
        await index.selectOption("#screen", "listen");
        await index.frameLocator("iframe").first().getByText("마이크 사용 권한", { exact: true }).waitFor();
        assert.equal(await index.locator("iframe").first().contentFrame().locator(".voiceComposer").count(), 0);
      }
    }
    await index.goto(new URL("index.html?at=ask_q&dev=Android&size=344x882&theme=light", catalog).href);
    await index.waitForURL(url => url.searchParams.get("screen") === "answerTask");
    assert.equal(await index.locator("#size").inputValue(), "344x882");
    for (const [key, value] of [["platform", "mobileWeb"], ["theme", "dark"], ["screen", "answerLong"], ["size", "500x400"]]) {
      await index.locator("#" + key).selectOption(value);
    }
    await index.reload();
    assert.deepEqual(await index.evaluate(() => [platform.value, theme.value, screenPick.value, size.value]),
      ["mobileWeb", "dark", "answerLong", "500x400"]);
    assert.deepEqual(errors, []);
    dimensions = { routes: routes.length, sizes: sizes.length, themes: themes.length, checked, measured };
    if (mode === "sizes") console.log(JSON.stringify(dimensions));
    else await index.goto(catalog.href);
  }
  if (mode === "pair") {
    await index.locator("#tabs").getByText("피처맵", { exact: true }).click();
    await index.locator("#q").fill(query);
    const entries = index.locator("article");
    console.log(JSON.stringify({
      matched: await entries.count(),
      targetVisible: await entries.filter({ hasText: "894행" }).isVisible(),
      errors: errors.length,
    }));
  } else if (mode !== "sizes" && mode !== "approvals") {
    const { rows, screens, coverage, requestsCount } = await index.evaluate(() => ({
      rows: map,
      screens: [...shots, ...steps, ...details].map(r => [r[3], address(r)]),
      requestsCount: requests.length,
      coverage: audit,
    }));
    assert.equal(rows.length, 552);
    assert.equal(requestsCount, 39);
    const tabs = index.locator("#tabs button");
    assert.deepEqual(await tabs.allTextContents(), ["최신 시안", "피처맵", "세부 동작", "지시 목록", "이슈", "동작 대조"]);
    for (const button of await tabs.all()) {
      await button.click();
      assert.ok(await index.locator("article").first().isVisible(), await button.innerText());
    }
    const ids = new Set(screens.map(([id]) => id));
    assert.equal(ids.size, screens.length);
    assert.equal(screens.length, 1712);
    for (const [id, address] of screens) {
      const route = new URL(address, catalog);
      assert.equal(route.pathname, new URL("Nara-설정-비교.html", catalog).pathname, id);
      assert.ok(route.searchParams.get("screen"), id);
    }
    const seen = new Set();
    const expected = new Set();
    let section;
    for (const [i, text] of source.entries()) {
      const heading = text.match(/^#+ (\d+)/);
      if (heading) section = heading[1];
      if (section !== "9" && /^\| [^ |:-].*\|$/.test(text) && !/^\|[ :|-]+$/.test(source[i + 1])) expected.add(i + 1);
    }
    const jobs = [];
    for (const [label, title, criteria, refs, , state, result, href] of rows) {
      const line = Number(label.match(/(\d+)행$/)?.[1]);
      const section = source.slice(0, line).reverse().find(s => /^#+ [0-9]/.test(s))?.split(" ")[1];
      assert.equal(label.split(" · ")[1], section, label);
      assert.ok(!seen.has(line) && /^\| [^ |:-].*\|$/.test(source[line - 1]), label);
      assert.ok(!/^\|[ :|-]+$/.test(source[line]), label);
      if ([56, 58, 59, 65, 67, 221, 229, 580, 583, 645, 691, 704, 832, 893, 894, 916, 942, 949, 950].includes(line)) {
        const cell = source[line - 1].split("|").at(-2).trim().replace(/\[([^\]]+)\]\([^)]+\)/g, "$1");
        assert.equal(criteria, cell, label);
      }
      seen.add(line);
      assert.ok(title && result, label);
      assert.ok(refs.every(id => ids.has(id)), label);
      if (!href) {
        assert.ok(["서버", "정책", "노출 제한", "제외"].includes(state), label);
        assert.equal(refs.length, 0, label);
        continue;
      }
      assert.ok(refs.length > 0 && ["시안 동작 확인", "일부 확인"].includes(state), label);
      for (const theme of themes) {
        const url = new URL(href.replace("THEME", theme), catalog);
        assert.equal(url.pathname, new URL("Nara-설정-비교.html", catalog).pathname, label);
        jobs.push({ label, url: url.href, target: url.searchParams.get("screen"), theme });
      }
    }
    assert.deepEqual(seen, expected, "정본에서 구버전 홈을 제외한 모든 행을 피처맵과 대조합니다.");
    assert.equal(jobs.length, 513 * themes.length);
    for (const prefix of ["", "browser-", "ios-", "android-", "web-"]) {
      for (const purpose of ["attach", "listen", "inbox"]) {
        const id = "+" + prefix + purpose;
        const [, address] = screens.find(([key]) => key === id);
        assert.ok(rows.some(row => row[3].includes(id)), id);
        await index.goto(new URL(address, catalog).href);
        const frame = index.frameLocator("iframe");
        const flow = frame.locator('[data-purpose="' + purpose + '"]');
        const press = name => flow.getByText(name, { exact: true }).click();
        await flow.waitFor();
        const editor = frame.getByLabel("메시지", { exact: true });
        const tool = name => frame.getByRole("button", { name, exact: true }).first();
        if (purpose === "inbox") {
          for (const [title, decision] of [
            ["기기 연결 승인", "거절"],
            ["변경 파일 검토", "승인"],
            ["외부 발송 확인", "거절"],
          ]) {
            await press(title);
            await press(decision);
          }
          await flow.getByText("모두 확인했어요").waitFor();
        } else if (purpose === "attach") {
          await press("설치 파일.exe");
          await flow.getByRole("alert").waitFor();
          await press("변경 기록.txt");
          await frame.getByRole("button", { name: "첨부 제거" }).click();
          assert.equal(await frame.locator(".inputChip").count(), 0);
        } else {
          await press("거부");
          await press("다시 시도");
          await press("허용");
          const meter = flow.locator('[data-part="input"] nara-waveform');
          await meter.waitFor();
          assert.ok(await meter.evaluate(wave => wave.offsetWidth > 0 && new Set([...wave.children].map(bar => bar.offsetHeight)).size > 1));
          assert.match(await flow.getByRole("timer").innerText(), /^\d+:\d{2}$/);
          await press("취소");
          await editor.fill("이전 초안");
          await tool("말하기").click();
          await press("허용");
          await press("녹음 완료");
          await flow.getByLabel("받아쓴 내용", { exact: true }).fill("취소할 내용");
          await press("취소");
          assert.equal(await editor.inputValue(), "이전 초안");
          await tool("말하기").click();
          await press("허용");
          await press("녹음 완료");
          const sample = await flow.getByLabel("받아쓴 내용", { exact: true }).inputValue();
          await press("초안에 추가");
          assert.ok(sample.trim());
          assert.equal(await editor.inputValue(), "이전 초안 " + sample);
        }
        await index.reload();
        await flow.waitFor();
        if (purpose === "inbox") await press("기기 연결 승인");
        if (purpose === "listen") {
          await press("허용");
          await press("녹음 완료");
        }
        await flow.evaluate(el => el.ownerDocument.defaultView.dispatchEvent(new Event("nara-drop")));
        await flow.locator("button:disabled").first().waitFor();
        const action = purpose === "attach" ? flow.getByRole("button", { name: /검색 결과.png/ }) :
          tool(purpose === "listen" ? "초안에 추가" : "승인");
        assert.ok(await action.isDisabled(), id);
      }
    }
    for (const [path, expected] of [["dev=iPhone&at=chat&sheet=model", "action694"], ["dev=iPhone&at=chat", "paired"], ["dev=Android&at=set", "prefs"], ["dev=iPhone&at=ask", "pairedConfirm"]]) {
      await index.goto(new URL("index.html?" + path, catalog).href);
      await index.waitForURL(url => url.searchParams.get("screen") === expected);
      assert.equal(await index.locator("#screen").inputValue(), expected);
      const frame = index.frameLocator("iframe");
      await frame.locator(expected === "action694" ? '.flowPhone [data-flow="694"]' : ".phone").waitFor();
      if (expected === "action694") {
        assert.match(await frame.locator(".flowPhone").innerText(), /실행 권한/);
        assert.equal(await frame.locator(".phonetabs:visible").count(), 0);
      }
    }
    await index.goto(new URL("index.html?platform=mac&layout=b&screen=mirrorThread", catalog).href);
    await index.waitForURL(url => !url.pathname.endsWith("/index.html"));
    const desk = index.frameLocator("iframe");
    const rail = desk.locator(".threadDock");
    const mirror = desk.getByTestId("live-surface-canvas");
    const toggle = desk.getByRole("button", { name: "스레드", exact: true });
    await rail.waitFor();
    await mirror.waitFor();
    await rail.getByText("할 일", { exact: true }).click();
    await toggle.click();
    await rail.waitFor({ state: "hidden" });
    assert.ok(await mirror.isVisible());
    await toggle.click();
    await desk.getByTestId("live-surface-close").click();
    await rail.getByText("할 일 추가", { exact: true }).waitFor();
    assert.equal(await mirror.count(), 0);
    const pending = [];
    const legacy = (id, dev) => {
      const url = new URL("index.html", catalog);
      url.searchParams.set(id.startsWith("=") ? "example" : "at", id.replace(/^=/, ""));
      if (dev) url.searchParams.set("dev", dev);
      return url.href;
    };
    for (const id of ["term", "tools"]) {
      await index.goto(legacy(id, "iPhone"));
      await index.waitForURL(url => url.pathname === catalog.pathname && decodeURIComponent(url.hash) === "#동작 대조");
    }
    for (const alias of ["set", "review", "chat", "model"]) {
      await index.goto(legacy(alias, "웹"));
      await index.waitForURL(url => url.searchParams.get("platform") === "web");
      assert.equal(await index.locator("#platform").inputValue(), "web", alias);
    }
    for (const [alias, screen] of [["ask_q", "answerTask"], ["=252", "answerChoices"]]) {
      for (const [dev, platform] of [["Mac", "mac"], ["웹", "web"], ["Android", "phone"]]) {
        await index.goto(legacy(alias, dev));
        await index.waitForURL(url => url.searchParams.get("platform") === platform && url.searchParams.get("screen") === screen);
        assert.equal(await index.locator("#platform").inputValue(), platform, alias);
        await index.frameLocator("iframe").locator(".replyDock").waitFor();
      }
    }
    for (const size of ["320x480", "320x568", "344x882", "512x768", "568x320", "667x375", "720x840", "844x390", "884x852"]) {
      for (const theme of themes) {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerTask", platform: "phone", device: "web", layout: "b", size, theme }).toString();
        await index.goto(url.href);
        const dock = index.frameLocator("iframe").locator(".replyDock");
        await dock.getByRole("button", { name: "작업 보기" }).click();
        await dock.getByText(/호환 범위 확인 중/).waitFor();
        const options = dock.getByRole("radio");
        await options.first().press("ArrowUp");
        assert.ok(await options.last().evaluate(el => el.ownerDocument.activeElement === el), size);
        await options.last().press("ArrowDown");
        assert.ok(await options.first().evaluate(el => el.ownerDocument.activeElement === el), size);
        url.searchParams.set("screen", "answerLong");
        await index.goto(url.href);
        assert.equal(await index.locator("#size").inputValue(), size);
        const frame = index.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        const layout = await frame.locator("body").evaluate(async body => {
          await body.ownerDocument.fonts.ready;
          const rect = selector => body.querySelector(selector).getBoundingClientRect();
          const card = rect(".replyCard");
          const head = rect(".replyHead");
          const options = rect(".replyScroll");
          const answer = rect(".replyWrite textarea");
          const next = rect(".replyActions .replyContinue");
          const chat = rect(".phonewrite textarea");
          const { innerWidth, innerHeight } = body.ownerDocument.defaultView;
          return {
            fits: [options, answer, next, chat].every(r => r.left >= 0 && r.right <= innerWidth + 1
              && r.height > 0 && r.top >= 0 && r.bottom <= innerHeight + 1),
            distinct: head.bottom <= options.top + 1 && options.height > 40
              && options.bottom <= card.bottom + 1
              && (options.right <= answer.left + 1 || options.bottom <= answer.top + 1)
              && answer.bottom <= next.top + 1
              && next.bottom <= card.bottom + 1 && card.bottom <= chat.top + 1,
            split: options.right <= answer.left + 1,
          };
        });
        assert.deepEqual(layout, {
          fits: true, distinct: true, split: ["568x320", "667x375", "844x390"].includes(size),
        }, [size, theme].join(" "));
        if (size === "344x882") {
          const answer = frame.locator(".replyWrite textarea");
          const message = frame.locator(".phonewrite textarea");
          await frame.locator(".replyContinue").click();
          const choice = frame.getByRole("checkbox").first();
          if (await choice.getAttribute("aria-checked") !== "true") await choice.click();
          await answer.fill("여러 줄로\n직접 답합니다.");
          await message.fill("이 작업이 얼마나 걸릴까요?");
          for (const nextSize of ["884x852", "568x320", "344x882"]) {
            await index.locator("#size").selectOption(nextSize);
            assert.equal(await frame.locator("body").evaluate(el => el.ownerDocument.defaultView.innerWidth), Number(nextSize.split("x")[0]));
            assert.match(await frame.locator(".replyHead").innerText(), /질문 2/);
            assert.equal(await choice.getAttribute("aria-checked"), "true");
            assert.equal(await answer.inputValue(), "여러 줄로\n직접 답합니다.");
            assert.equal(await message.inputValue(), "이 작업이 얼마나 걸릴까요?");
          }
        }
      }
    }
    for (const platform of ["mac", "web"]) {
      const url = new URL("Nara-설정-비교.html", catalog);
      url.search = new URLSearchParams({ screen: "answerLong", platform, layout: "b", size: "auto" });
      await index.goto(url.href);
      const frame = index.frameLocator("iframe");
      await frame.getByRole("radio").first().click();
      await frame.locator(".replyCard > [role=status]").waitFor();
      for (const [width, height] of [[680, 313], [920, 450], [901, 313]]) {
        if (width === 901) {
          await frame.locator("body").evaluate(el => el.ownerDocument.defaultView.dispatchEvent(new Event("nara-drop")));
          await frame.locator(".netline").waitFor();
        }
        await index.locator("iframe").evaluate((el, [w, h]) => {
          el.style.width = w + "px";
          el.style.height = h + "px";
        }, [width, height]);
        assert.ok(await frame.locator(".replyCard").evaluate(el => {
          const rect = sel => el.querySelector(sel).getBoundingClientRect();
          const input = rect(".replyWrite textarea");
          return rect("[role=status]").bottom <= input.top + 1
            && input.bottom <= rect(".replyActions").top + 1
            && rect(".replyContinue").bottom <= el.getBoundingClientRect().bottom + 1;
        }), platform + width);
      }
      await frame.locator(".replyContinue").click();
      await frame.locator(".replyWrite textarea").fill("추가 조건");
      await frame.locator(".replyContinue").click();
      await frame.locator(".replyWrite textarea").fill("마지막 답");
      await frame.getByRole("radio").first().click();
      await frame.getByRole("button", { name: "답변 보내기" }).waitFor();
      assert.ok(await frame.locator(".replyActions").evaluate(el => {
        const [previous, next] = Array.from(el.querySelectorAll("button"), button => button.getBoundingClientRect());
        const box = el.getBoundingClientRect();
        const card = el.closest(".replyCard");
        const compose = card.closest(".chat").querySelector(".compose");
        return previous.left >= box.left - 1 && previous.right <= next.left && next.right <= box.right + 1
          && next.bottom <= card.getBoundingClientRect().bottom + 1
          && card.getBoundingClientRect().bottom <= compose.getBoundingClientRect().top + 1;
      }), platform);
    }
    await index.goto(legacy("st_pair", "Mac"));
    await index.waitForURL(url => url.searchParams.get("platform") === "phone");
    await index.frameLocator("iframe").locator(".phone").waitFor();
    assert.equal(coverage.length, 589);
    assert.equal(new Set(coverage.map(row => row[7])).size, coverage.length);
    assert.equal(coverage.filter(row => row[5] === "제외").length, 12);
    assert.equal(coverage.filter(row => row[6].length).length, 478);
    const byId = new Map(screens);
    for (const [, label, , refs, number, state, steps, alias] of coverage) {
      if (state === "제외") {
        assert.deepEqual(refs, []);
        await index.goto(legacy(alias));
        await index.waitForURL(url => url.pathname === catalog.pathname && decodeURIComponent(url.hash) === "#동작 대조");
        continue;
      }
      assert.equal(refs.length, 1, label);
      assert.ok(byId.has(refs[0]), label);
      const link = new URL(byId.get(refs[0]), catalog);
      if (steps.length) assert.equal(refs[0], ({165: "+browser-answerTask", 552: "+browser-answerChoices"})[number] ?? "+detail" + number, label);
      const platform = link.searchParams.get("platform");
      if ([126, 277, 278, 507, 508, 509, 514, 515, 516, 541, 543].includes(number)) assert.equal(platform, "phone", label);
      for (const theme of themes) {
        link.searchParams.set("theme", theme);
        const url = theme === "dark" ? legacy(alias) : link.href;
        pending.push({ label, url, platform, target: link.searchParams.get("screen"), theme, steps });
      }
    }
    const scenes = ["answerOne", "answerMany", "answerWrite", "answerLong", "answerSolo", "answerTask", "answerFold", "answerChoices", "answerDone", "answerClosed", "jump", "reading", "rendered", "packing", "packingError", "packed",
      "schedule", "schedulePaused", "scheduleNew", "scheduleDetail",
      "updateEntry", "updates", "updateTools", "updateApp", "updateUnknown", "updateQuiet", "updateConfirm"];
    const features = [];
    for (const prefix of ["", "browser-", "ios-", "android-", "web-"]) {
      for (const target of scenes) {
        const phone = ["ios-", "android-", "web-"].includes(prefix);
        if (phone && target === "updateConfirm") continue;
        const label = "+" + prefix + target;
        const link = new URL(byId.get(label), catalog);
        assert.equal(link.searchParams.get("screen"), target, label);
        if (target.startsWith("update")) {
          for (const line of [221, 229, 704]) assert.ok(rows.find(row => row[0].endsWith(" " + line + "행"))[3].includes(label), label);
        }
        for (const theme of themes) {
          link.searchParams.set("theme", theme);
          features.push({ label, url: link.href, target, theme, phone });
        }
      }
    }
    assert.equal(features.length, 264);
    pending.unshift(...features);
    pending.push(...jobs);
    const actionChecks = { action783: 0, action949: 0, action950: 0, action580: 0, action581: 0, action582: 0, action583: 0 };
    async function verify() {
      const page = await context.newPage();
      page.setDefaultTimeout(9000);
      while (pending.length) {
        const { label, url, target, theme, steps, platform, phone } = pending.shift();
        await page.goto(url, { waitUntil: "domcontentloaded" });
        if (platform) {
          await page.waitForURL(link => link.searchParams.get("platform") === platform);
          assert.equal(await page.locator("#platform").inputValue(), platform, label);
        }
        assert.equal(await page.locator("#screen").inputValue(), target, label);
        assert.equal(await page.locator("iframe").count(), 1, label);
        const frame = page.frameLocator("iframe");
        const press = name => frame.getByRole("button", { name, exact: typeof name === "string" }).first().click();
        const drop = () => frame.locator("body").evaluate(el => el.ownerDocument.defaultView.dispatchEvent(new Event("nara-drop")));
        if (target === "sideChat") await frame.getByPlaceholder("질문 입력", { exact: true }).waitFor();
        if (phone !== undefined) {
          if (target === "updateEntry") {
            const dot = frame.locator(".releaseDot:visible");
            await dot.first().waitFor();
            assert.equal(await dot.count(), 1, label);
            await dot.click();
            await dot.click();
          }
          if (target.startsWith("update")) {
            await frame.locator(".releaseCenter").waitFor();
            assert.equal(await frame.locator(".releaseDot:visible").count(), 0, label);
            const expected = { updateQuiet: 0, updateUnknown: 0, updateTools: 1, updateApp: 1 }[target] ?? 2;
            assert.equal(await frame.locator(".releaseNew").count(), expected, label);
            if (target === "updateUnknown") assert.equal(await frame.getByText("최신", { exact: true }).count(), 0, label);
            if (target === "updateConfirm") {
              await press("취소");
              await press("지금 업데이트");
              await frame.locator(".releaseAsk").waitFor();
              if (label === "+browser-updateConfirm") {
                await page.locator("#size").selectOption("390x844");
                await frame.locator(".releaseAsk").waitFor({ state: "detached" });
                assert.equal(await frame.getByRole("button", { name: "지금 업데이트" }).count(), 0);
                await page.locator("#size").selectOption("auto");
                await press("지금 업데이트");
              }
              await drop();
              await frame.locator(".releaseAsk").waitFor({ state: "detached" });
              assert.ok(await frame.getByRole("button", { name: "지금 업데이트" }).isDisabled());
              await press("다시 연결");
              await frame.locator(".netline").waitFor({ state: "detached" });
              assert.equal(await frame.locator(".releaseAsk").count(), 0);
              assert.ok(await frame.getByRole("button", { name: "지금 업데이트" }).isEnabled());
            }
            if (target === "updates") {
              await press(/^Codex/);
              assert.equal(await frame.getByRole("button", { name: "지금 업데이트" }).count(), phone ? 0 : 1, label);
              await press("나중에");
              await press("알림 다시 표시");
              await drop();
              if (!phone) assert.ok(await frame.getByRole("button", { name: "지금 업데이트" }).isDisabled(), label);
            }
          } else if (target === "answerDone" || target === "answerClosed") {
            await frame.locator(target === "answerDone" ? ".replySent" : ".replyClosed").waitFor();
            assert.equal(await frame.locator(".replyDock").count(), 0, label);
            assert.equal(await frame.getByLabel("메시지", { exact: true }).inputValue(), "검색 결과를 표로 정리해 줘.", label);
          } else if (target === "answerTask" || target === "answerSolo" || target === "answerChoices") {
            const card = frame.locator(".replyDock");
            await card.waitFor();
            assert.equal(await card.getByRole("button", { name: /이전|다음/ }).count(), 0, label);
            const send = card.getByRole("button", { name: "보내기" });
            assert.ok(await send.isDisabled(), label);
            if (target === "answerChoices") assert.ok(await card.locator("kbd").count() <= 9);
            if (target === "answerTask") {
              await card.getByRole("button", { name: "작업 보기" }).click();
              await card.getByText(/호환 범위 확인 중/).waitFor();
            }
            await card.getByRole("radio").last().click();
            await send.click();
            await frame.locator(".replySent").waitFor();
            assert.equal(await card.count(), 0, label);
          } else if (target.startsWith("answer")) {
            const card = frame.getByRole("region", { name: "질문에 답하기" });
            const action = name => card.getByRole("button", { name, exact: true });
            if (target === "answerFold") await action("질문 펼치기").click();
            const input = card.getByRole("textbox", { name: "기타 답변", exact: true });
            await card.waitFor();
            const message = frame.getByLabel("메시지", { exact: true });
            await message.waitFor();
            const draft = await message.inputValue();
            const cardBox = await card.boundingBox();
            const messageBox = await message.boundingBox();
            assert.ok(cardBox.y + cardBox.height <= messageBox.y, label);
            assert.equal(await input.getAttribute("placeholder"), "기타 답변", label);
            assert.equal(await card.getByText("기타 답변", { exact: true }).count(), 0, label);
            const original = await input.inputValue();
            if (target === "answerLong") {
              assert.ok(original.split("\n").length >= 5, label);
              if (phone) {
                const sizes = await frame.locator(".phone").evaluate(el => {
                  const control = button => {
                    const style = el.ownerDocument.defaultView.getComputedStyle(button);
                    return [button.offsetHeight, button.clientHeight, button.querySelector("svg").clientWidth, style.backgroundClip];
                  };
                  return [
                    control(el.querySelector(".replyContinue")),
                    control(el.querySelector(".phonewrite .icon:not(.inputTool)")),
                    ...Array.from(el.querySelectorAll(".phonetabs button"), control),
                  ];
                });
                assert.deepEqual(sizes, [
                  [label.startsWith("+android-") ? 48 : 44, 40, 14, "padding-box"],
                  [48, 44, 16, "padding-box"],
                  ...Array(3).fill([53, 49, 20, "padding-box"]),
                ], label);
              }
              await input.fill(original + "\n" + "긴답변".repeat(80));
              assert.ok(await input.evaluate(el => el.scrollHeight > el.clientHeight && el.scrollWidth <= el.clientWidth), label);
              await input.fill(original);
              await action("다음").click();
              await action("이전").click();
              assert.equal(await input.inputValue(), original, label);
            } else if (target === "answerMany") {
              await action("이전").click();
            } else if (target === "answerOne" || target === "answerFold") {
              assert.equal(await action("이전").count(), 0, label);
              assert.ok(await action("다음").isDisabled(), label);
              await card.getByRole("radio").first().click();
              await input.fill("다른 기기");
              assert.equal(await card.getByRole("radio", { checked: true }).count(), 0, label);
              await input.fill("");
              assert.equal(await card.getByRole("radio", { checked: true }).count(), 1, label);
            } else {
              assert.equal(await input.inputValue(), "태블릿", label);
            }
            await action("다음").click();
            if (target !== "answerMany") {
              await card.getByRole("checkbox").nth(0).click();
              await card.getByRole("checkbox").nth(1).click();
            }
            assert.equal(await input.inputValue(), "", label);
            await input.fill("알림 내역");
            assert.equal(await card.getByText("기타 답변", { exact: true }).count(), 0, label);
            const followup = "두 선택지는 어떻게 달라요?";
            await message.fill(followup);
            await frame.getByRole("button", { name: "메시지 보내기", exact: true }).click();
            const question = frame.locator(".historyLog .mine").filter({ hasText: followup });
            await question.waitFor();
            assert.equal(await question.count(), 1, label);
            assert.equal(await message.inputValue(), "", label);
            assert.equal(await frame.locator(".replySent").count(), 0, label);
            assert.equal(await input.inputValue(), "알림 내역", label);
            assert.equal(await card.getByRole("checkbox", { checked: true }).count(), 2, label);
            await message.fill(draft || "설명을 더 듣고 싶어요.");
            await action("질문 접기").click();
            assert.ok(await message.isVisible(), label);
            await press("대화 바로가기");
            await frame.locator(".jumpIndex").getByRole("button", { name: /답변 대기/ }).click();
            assert.equal(await input.inputValue(), "알림 내역", label);
            assert.equal(await card.getByRole("checkbox", { checked: true }).count(), 2, label);
            await action("다음").click();
            assert.equal(await action("다음").count(), 0, label);
            await card.getByRole("radio").last().click();
            const submit = action("답변 보내기");
            if (phone) {
              assert.ok(await submit.evaluate(el => {
                const range = el.ownerDocument.createRange();
                range.selectNodeContents(el);
                return el.offsetWidth >= Math.round(range.getBoundingClientRect().width + 34);
              }), label);
            }
            await submit.click();
            const sent = frame.locator(".replySent");
            await sent.waitFor();
            assert.match(await sent.innerText(), /대화, 확인, 알림 내역/);
            assert.ok((await sent.innerText()).includes(target === "answerLong" ? original : target === "answerWrite" ? "태블릿" : "웹"), label);
            assert.equal(await sent.count(), 1, label);
            assert.equal(await card.count(), 0, label);
            assert.equal(await message.inputValue(), draft || "설명을 더 듣고 싶어요.", label);
            assert.equal(await question.count(), 1, label);
            const entries = await frame.locator(".historyLog .mine").allInnerTexts();
            assert.equal(entries.at(-2), followup, label);
            assert.equal(entries.at(-1), await sent.innerText(), label);
          } else if (target === "rendered") {
            await press("원문");
            await frame.locator(".htmlResult pre").waitFor();
            await press("HTML 확대");
            await frame.locator(".previewLarge").waitFor();
            await page.keyboard.press("Escape");
            await frame.locator(".previewLarge").waitFor({ state: "hidden" });
          } else if (target === "reading") {
            if (phone) {
              const dock = frame.locator(".activityRow");
              const latest = dock.getByRole("button", { name: /맨 아래로/ });
              const group = dock.locator(".mirDock");
              await latest.waitFor();
              assert.ok(await group.isVisible(), label);
              const middle = await group.evaluate(el => el.getBoundingClientRect().left);
              await latest.click();
              await latest.waitFor({ state: "hidden" });
              await group.evaluate(el => Promise.all(el.parentElement.getAnimations({ subtree: true }).map(a => a.finished)));
              assert.ok(await group.evaluate(el => el.getBoundingClientRect().left) > middle, label);
              await frame.locator(".historyLog").evaluate(el => { el.scrollTop = 0; });
              await dock.getByRole("button", { name: "맨 아래로 이동", exact: true }).waitFor();
              assert.equal(await frame.locator(".toLatest").count(), 0, label);
            } else {
              await press(/맨 아래로/);
              await frame.locator(".toLatest").waitFor({ state: "hidden" });
            }
          } else if (target.startsWith("pack")) {
            await frame.locator(".packing [role=status]").waitFor();
            if (target === "packingError") {
              if (theme === "dark") {
                await drop();
                await frame.locator(".packing button:disabled").waitFor();
              } else {
                await press("다시 시도");
                await frame.getByText("대화 압축 중", { exact: true }).waitFor();
              }
            } else await press("압축 설명");
          } else if (target === "jump") {
            if (!phone) await press("대화 바로가기");
            await frame.locator(".indexedQuestion").nth(4).locator("button").first().click();
            await press("원래 위치");
          } else if (target === "schedule" || target === "scheduleNew") {
            if (target === "schedule") await press("새 일정");
            await frame.getByLabel("일정 이름").fill("새 이슈 정리");
            await frame.getByLabel("실행할 작업").fill("이슈를 날짜순으로 정리해 줘.");
            await press("일정 만들기");
            await frame.getByText("일시정지됨", { exact: true }).waitFor();
          } else {
            await press(target === "schedulePaused" ? "다시 켜기" : "일시정지");
            await frame.getByText(target === "schedulePaused" ? "예약 실행 켜짐" : "일시정지됨", { exact: true }).waitFor();
          }
        }
        if (steps?.length && target.startsWith("answer")) {
          const card = frame.locator(".replyDock");
          for (const [operation, name, value] of steps) {
            if (operation === "fill") await card.getByPlaceholder(name, { exact: true }).fill(value);
            else if (operation === "see") await frame.locator(".replySent").filter({ hasText: name }).waitFor();
            else await card.getByText(name, { exact: false }).first().click();
          }
          assert.equal(await card.count(), 0, label);
        } else if (steps?.length) {
          const area = frame.locator('[data-detail="' + target.slice(6) + '"]');
          const start = await area.innerText();
          let previous = start;
          for (const [operation, name, value] of steps) {
            const control = role => area.getByRole(role, { name, exact: true });
            if (operation !== "see") previous = await area.innerText();
            if (operation === "click") {
              await control("button").click();
            } else if (operation === "select") {
              await control("combobox").selectOption({ label: value });
            } else if (operation === "fill") {
              await control("textbox").fill(value);
            } else {
              assert.equal(operation, "see");
              await area.filter({ hasText: name }).waitFor();
            }
          }
          assert.notEqual(await area.innerText(), start, label);
          assert.ok(!previous.includes(steps.at(-1)[1]), label);
          if (["detail17", "detail102", "detail448", "detail515", "detail516", "detail523"].includes(target)) {
            assert.equal(await area.getByRole("button", { name: /^(모델마다 비교하기|놓친 것 모음|평가 문제 고치기|승인하기|말 보내기|Pixel 10 켜기|직접 조작|화면 누르기|글 입력)$/ }).count(), 0);
          }
          await drop();
          await frame.locator(".flowScroll[inert]").waitFor();
          assert.equal(await frame.locator(".netline:visible").count(), 1, label);
        }
        if (target === "action783") {
          actionChecks.action783++;
          const ask = frame.locator('[data-part="ask"]');
          const checkBtn = ask.getByTestId("nara-ask-check-first");
          const note = ask.getByTestId("ask-draft-note");
          const outcome = frame.getByLabel("조회 결과", { exact: true });
          await ask.waitFor();
          assert.equal(await ask.getAttribute("data-unknown"), "true", label);
          await note.fill("보존할 발송 메모");
          await outcome.selectOption("error");
          await checkBtn.click();
          await ask.locator('[role="alert"]').waitFor();
          assert.equal(await ask.getAttribute("data-state"), "failed", label);
          assert.equal(await ask.getAttribute("data-unknown"), "true", label);
          assert.equal(await note.inputValue(), "보존할 발송 메모", label);
          assert.match(await ask.innerText(), /자동 재전송\s*0회/, label);
          assert.match(await ask.innerText(), /전송 시도 횟수\s*1회/, label);
          await outcome.selectOption("open");
          await checkBtn.click();
          await ask.getByRole("button", { name: "확인", exact: true }).waitFor();
          assert.equal(await note.inputValue(), "보존할 발송 메모", label);
          assert.match(await ask.innerText(), /자동 재전송\s*0회/, label);
          assert.match(await ask.innerText(), /전송 시도 횟수\s*1회/, label);
          await ask.getByRole("button", { name: "닫기", exact: true }).click();
          assert.equal(await ask.getAttribute("data-state"), "done", label);
          assert.match(await ask.innerText(), /전송 시도 횟수\s*1회/, label);
          await ask.getByRole("button", { name: "다시 열기", exact: true }).click();
          await outcome.selectOption("open");
          await checkBtn.click();
          await ask.getByRole("button", { name: "확인", exact: true }).click();
          assert.equal(await ask.getAttribute("data-state"), "done", label);
          assert.match(await ask.innerText(), /전송 시도 횟수\s*2회/, label);
          assert.match(await ask.innerText(), /자동 재전송\s*0회/, label);
          await ask.getByRole("button", { name: "다시 열기", exact: true }).click();
          await outcome.selectOption("applied");
          await checkBtn.click();
          await ask.locator('strong', { hasText: "이미 반영된 답변" }).waitFor();
          assert.equal(await ask.getAttribute("data-state"), "done", label);
          assert.match(await ask.innerText(), /전송 시도 횟수\s*2회/, label);
          assert.match(await ask.innerText(), /자동 재전송\s*0회/, label);
          await ask.getByRole("button", { name: "다시 열기", exact: true }).click();
          await drop();
          await frame.locator(".flowScroll[inert]").waitFor();
          assert.ok(await checkBtn.isDisabled(), label);
        } else if (target === "action949") {
          actionChecks.action949++;
          const log = frame.locator(".historyLog");
          const compose = frame.getByLabel("메시지", { exact: true });
          const threadDock = frame.locator(".threadDock");
          const trigger = frame.getByTestId("turn-rail-mobile-trigger");
          await frame.getByTestId("turn-rail-slider").waitFor();
          await frame.getByTestId("turn-rail-preview-card").waitFor();
          await log.waitFor();
          await compose.fill("보존할 초안");
          await frame.getByTestId("turn-rail-preview-card").getByTestId("turn-rail-bookmark-btn").click();
          await frame.getByTestId("live-surface-chip").click();
          await frame.getByTestId("live-surface-canvas").waitFor();
          assert.ok(await threadDock.isVisible(), label);
          const startTop = await log.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(el.scrollTop)))));
          await trigger.click();
          await frame.locator(".jumpIndex").waitFor();
          await frame.locator(".jumpIndex").evaluate(el => new Promise(r => requestAnimationFrame(r)));
          await page.keyboard.press("Escape");
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          await trigger.click();
          await frame.getByTestId("turn-rail-filter-bookmarked").click();
          await frame.locator(".indexedQuestion button").first().click();
          const jumpedTop = await log.evaluate(el => el.scrollTop);
          assert.notEqual(jumpedTop, startTop, label);
          assert.equal(await compose.inputValue(), "보존할 초안", label);
          assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
          assert.ok(await threadDock.isVisible(), label);
          await frame.getByTestId("turn-rail-back-btn").click();
          const restoredTop = await log.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(el.scrollTop)))));
          assert.ok(Math.abs(restoredTop - startTop) <= 2, label);
          assert.equal(await compose.inputValue(), "보존할 초안", label);
          assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
          assert.ok(await threadDock.isVisible(), label);
          await trigger.click();
          await frame.locator(".jumpIndex").waitFor();
          await frame.getByTestId("live-surface-more").click();
          await frame.locator(".mirMenu").waitFor();
          await page.keyboard.press("Escape");
          await frame.locator(".mirMenu").waitFor({ state: "hidden" });
          assert.ok(await frame.locator(".jumpIndex").isVisible(), label);
          assert.ok(await frame.getByTestId("live-surface-more").evaluate(el => el.ownerDocument.activeElement === el), label);
          await page.keyboard.press("Escape");
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          await page.keyboard.press("Escape");
          await frame.locator(".mirPanel").waitFor({ state: "hidden" });
          await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
          assert.ok(await frame.getByTestId("live-surface-chip").evaluate(el => el.ownerDocument.activeElement === el), label);
          const teamBtn = frame.getByRole("button", { name: "에이전트 진행 상황", exact: true });
          await trigger.click();
          await frame.locator(".jumpIndex").waitFor();
          await teamBtn.click();
          await frame.locator(".mirTeam").waitFor();
          await page.keyboard.press("Escape");
          await frame.locator(".mirTeam").waitFor({ state: "hidden" });
          assert.ok(await frame.locator(".jumpIndex").isVisible(), label);
          assert.ok(await teamBtn.evaluate(el => el.ownerDocument.activeElement === el), label);
          await page.keyboard.press("Escape");
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          const chip949 = frame.getByTestId("live-surface-chip");
          await chip949.click();
          await frame.locator(".mirPanel").waitFor();
          await frame.getByTestId("live-surface-more").click();
          await frame.locator(".mirMenu").waitFor();
          await trigger.click();
          await frame.locator(".jumpIndex").waitFor();
          await page.keyboard.press("Escape");
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await frame.locator(".mirMenu").isVisible(), label);
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          await page.keyboard.press("Escape");
          await frame.locator(".mirMenu").waitFor({ state: "hidden" });
          assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
          assert.ok(await frame.getByTestId("live-surface-more").evaluate(el => el.ownerDocument.activeElement === el), label);
          await page.keyboard.press("Escape");
          await frame.locator(".mirPanel").waitFor({ state: "hidden" });
          await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
          assert.ok(await chip949.evaluate(el => el.ownerDocument.activeElement === el), label);
        } else if (target === "action950") {
          actionChecks.action950++;
          const log = frame.locator(".historyLog");
          const compose = frame.getByLabel("메시지", { exact: true });
          const trigger = frame.getByTestId("turn-rail-mobile-trigger");
          const backdrop = frame.getByTestId("turn-rail-mobile-backdrop");
          await backdrop.waitFor();
          await frame.getByTestId("turn-rail-mobile-close").waitFor();
          await frame.getByTestId("turn-rail-filter-bookmarked").waitFor();
          const box = await backdrop.boundingBox();
          await backdrop.click({ position: { x: Math.max(8, box.width - 8), y: Math.max(8, Math.min(24, box.height / 2)) } });
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          await log.waitFor();
          const triggerBox = await trigger.boundingBox();
          const logBox = await log.boundingBox();
          assert.ok(triggerBox.y + triggerBox.height <= logBox.y + 1, label);
          await compose.fill("좁은 창 초안");
          await frame.getByTestId("live-surface-chip").click();
          await frame.getByTestId("live-surface-canvas").waitFor();
          const startTop = await log.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(el.scrollTop)))));
          await trigger.click();
          await frame.locator(".jumpIndex").waitFor();
          await frame.locator(".jumpIndex").evaluate(el => new Promise(r => requestAnimationFrame(r)));
          await page.keyboard.press("Escape");
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          const afterEscTop = await log.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(el.scrollTop)))));
          assert.ok(Math.abs(afterEscTop - startTop) <= 2, label);
          await trigger.click();
          await frame.getByTestId("turn-rail-mobile-close").click();
          await frame.locator(".jumpIndex").waitFor({ state: "hidden" });
          assert.ok(await trigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          await trigger.click();
          await frame.getByTestId("turn-rail-filter-bookmarked").click();
          await frame.locator(".indexedQuestion button").first().click();
          assert.notEqual(await log.evaluate(el => el.scrollTop), startTop, label);
          assert.equal(await compose.inputValue(), "좁은 창 초안", label);
          assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
          await frame.getByTestId("turn-rail-back-btn").click();
          const restoredTop = await log.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(el.scrollTop)))));
          assert.ok(Math.abs(restoredTop - startTop) <= 2, label);
          assert.equal(await compose.inputValue(), "좁은 창 초안", label);
          assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
          const fullUrl = new URL(url);
          fullUrl.searchParams.set("screen", "action949");
          fullUrl.searchParams.set("platform", "mac");
          fullUrl.searchParams.set("size", "500x400");
          fullUrl.searchParams.set("layout", "b");
          const fullPage = await context.newPage();
          fullPage.setDefaultTimeout(9000);
          try {
            await fullPage.goto(fullUrl.href, { waitUntil: "domcontentloaded" });
            const ff = fullPage.frameLocator("iframe");
            const fTrigger = ff.getByTestId("turn-rail-mobile-trigger");
            const fChip = ff.getByTestId("live-surface-chip");
            await fTrigger.click();
            await ff.locator(".jumpIndex").waitFor();
            await fChip.click();
            await ff.locator(".mirPanel.mirFull").waitFor();
            await fullPage.keyboard.press("Escape");
            await ff.locator(".mirPanel").waitFor({ state: "hidden" });
            assert.ok(await ff.locator(".jumpIndex").isVisible(), label);
            await ff.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
            assert.ok(await fChip.evaluate(el => el.ownerDocument.activeElement === el), label);
            await fullPage.keyboard.press("Escape");
            await ff.locator(".jumpIndex").waitFor({ state: "hidden" });
            assert.ok(await fTrigger.evaluate(el => el.ownerDocument.activeElement === el), label);
          } finally {
            await fullPage.close();
          }
          const compactUrl = new URL(url);
          compactUrl.searchParams.set("platform", "web");
          compactUrl.searchParams.set("size", "260x300");
          compactUrl.searchParams.set("layout", "b");
          const compactPage = await context.newPage();
          compactPage.setDefaultTimeout(9000);
          try {
            await compactPage.goto(compactUrl.href, { waitUntil: "domcontentloaded" });
            const cf = compactPage.frameLocator("iframe");
            await cf.getByTestId("turn-rail-mobile-close").click();
            await cf.locator(".jumpIndex").waitFor({ state: "hidden" });
            const cCompose = cf.getByLabel("메시지", { exact: true });
            const draft2 = "우선순위가 궁금합니다.\n두 번째 줄도 유지해 주세요.";
            await cCompose.fill(draft2);
            const cLog = cf.locator(".historyLog");
            await cLog.evaluate(el => { el.scrollTop = el.scrollHeight; });
            await cf.getByTestId("turn-rail-mobile-trigger").click();
            await cf.locator(".jumpIndex").waitFor();
            await cf.locator(".jumpIndex").evaluate(() => new Promise(r => requestAnimationFrame(r)));
            await compactPage.keyboard.press("Escape");
            await cf.locator(".jumpIndex").waitFor({ state: "hidden" });
            const metrics = await cLog.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r({
              ch: el.clientHeight,
              sh: el.scrollHeight,
              st: el.scrollTop,
              overflowX: document.documentElement.scrollWidth > innerWidth + 1,
              tabsOk: [...document.querySelectorAll(".phonetabs button")].length === 3 && [...document.querySelectorAll(".phonetabs button")].every(b => b.getBoundingClientRect().height >= 48),
              mirOk: [...document.querySelectorAll(".activityRow .mirDock button")].every(b => b.getBoundingClientRect().height >= 44),
              sendOk: !!document.querySelector('.phonewrite button[aria-label="보내기"]')?.getBoundingClientRect().height,
            })))));
            assert.ok(metrics.ch >= 50, `${label} 260x300 ch=${metrics.ch}`);
            assert.ok(Math.abs(metrics.st + metrics.ch - metrics.sh) <= 2, label);
            assert.equal(metrics.overflowX, false, label);
            assert.ok(metrics.tabsOk && metrics.mirOk && metrics.sendOk, label);
            assert.equal(await cCompose.inputValue(), draft2, label);
          } finally {
            await compactPage.close();
          }
        } else if (target === "action580") {
          actionChecks.action580++;
          await frame.getByTestId("inspector-disclosure-routines").click();
          await frame.getByTestId("routine-create-btn").click();
          await frame.getByTestId("routine-bot-select").selectOption("보리");
          await frame.getByTestId("routine-title-input").fill("월간 정산");
          await frame.getByTestId("routine-mode-select").selectOption("monthly");
          await frame.getByTestId("routine-day-of-month-input").fill("15");
          await frame.getByTestId("routine-time-input").fill("09:30");
          await frame.getByTestId("routine-prompt-input").fill("월간 정산 결과를 정리해 주세요.");
          const preview = await frame.getByTestId("routine-next-runs-preview").innerText();
          assert.ok((preview.match(/15\./g) || []).length >= 3, label);
          await frame.getByTestId("routine-save-btn").click();
          await frame.getByText("월간 정산", { exact: true }).waitFor();
          await frame.getByTestId("routine-refresh-btn").click();
          const row = frame.locator('[data-flow="580"] button[data-testid^="routine-detail-btn-"]').last();
          await row.click();
          const detail = frame.getByTestId("routine-detail-panel");
          await detail.waitFor();
          assert.match(await detail.innerText(), /보리/, label);
          assert.match(await detail.innerText(), /매월 15일 09:30/, label);
          await detail.getByRole("button", { name: "다시 켜기", exact: true }).click();
          await detail.getByText("활성", { exact: true }).waitFor();
          await detail.getByRole("button", { name: "목록으로", exact: true }).click();
          assert.equal(await frame.locator('[data-flow="580"]').getByText("활성", { exact: true }).count(), 1, label);
          assert.equal(await frame.locator('[data-flow="580"]').getByText("멈춤", { exact: true }).count(), 1, label);
        } else if (target === "action581") {
          actionChecks.action581++;
          await frame.getByTestId("routine-say-input").fill("매월 15일 오전 9시 30분 정산");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-mode-select").inputValue(), "monthly", label);
          assert.equal(await frame.getByTestId("routine-day-of-month-input").inputValue(), "15", label);
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "09:30", label);
          await frame.getByTestId("routine-say-input").fill("매월 15일 21:00 정산");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-mode-select").inputValue(), "monthly", label);
          assert.equal(await frame.getByTestId("routine-day-of-month-input").inputValue(), "15", label);
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "21:00", label);
          await frame.getByTestId("routine-say-input").fill("매일 오후 3:30 정산");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-mode-select").inputValue(), "daily", label);
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "15:30", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "정산", label);
          await frame.getByTestId("routine-say-input").fill("매일 3:30 오후 정산");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "15:30", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "정산", label);
          await frame.getByTestId("routine-say-input").fill("매일 9시 오후반 점검");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "09:00", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "오후반 점검", label);
          await frame.getByTestId("routine-say-input").fill("매일 오전 9시 오후 회의 준비");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "09:00", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "오후 회의 준비", label);
          await frame.getByTestId("routine-say-input").fill("매일 정오 보고");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "12:00", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "보고", label);
          await frame.getByTestId("routine-say-input").fill("매일 자정 백업");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "00:00", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "백업", label);
          await frame.getByTestId("routine-say-input").fill("평일 오전 9시 에러 로그 점검");
          await frame.getByTestId("routine-say-fill").click();
          await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
          assert.equal(await frame.getByTestId("routine-mode-select").inputValue(), "weekday", label);
          assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "09:00", label);
          assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "에러 로그 점검", label);
          for (const bad of ["매일 오후 13:30 정산", "매일 13:30 오후 정산"]) {
            await frame.getByTestId("routine-say-input").fill(bad);
            await frame.getByTestId("routine-say-fill").click();
            await frame.getByText(/문장에서 반복 주기를 읽지 못했어요/).waitFor();
            assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "09:00", label);
            assert.equal(await frame.getByTestId("routine-title-input").inputValue(), "에러 로그 점검", label);
          }
          assert.equal(await frame.locator('[data-flow="581"] button[data-testid^="routine-detail-btn-"]').count(), 1, label);
        } else if (target === "action582") {
          actionChecks.action582++;
          await frame.getByTestId("routine-mode-select").selectOption("interval");
          const interval = frame.getByTestId("routine-interval-value");
          await interval.fill("0");
          assert.equal(await interval.inputValue(), "1", label);
          await interval.fill("");
          assert.equal(await interval.inputValue(), "1", label);
          await frame.getByTestId("routine-interval-unit").waitFor();
          await frame.getByTestId("routine-title-input").fill("월간 검증");
          await frame.getByTestId("routine-mode-select").selectOption("monthly");
          const dom = frame.getByTestId("routine-day-of-month-input");
          await dom.waitFor();
          await frame.getByTestId("routine-time-input").waitFor();
          await dom.fill("");
          assert.equal(await dom.inputValue(), "", label);
          await frame.getByTestId("routine-next-runs-preview").getByText("표현식을 확인해 주세요", { exact: true }).waitFor();
          await frame.getByTestId("routine-save-btn").click();
          await frame.getByText("매월 일자는 1~31 사이로 입력해 주세요.", { exact: true }).waitFor();
          await dom.fill("32");
          await frame.getByTestId("routine-next-runs-preview").getByText("표현식을 확인해 주세요", { exact: true }).waitFor();
          await frame.getByTestId("routine-save-btn").click();
          await frame.getByText("매월 일자는 1~31 사이로 입력해 주세요.", { exact: true }).waitFor();
          await dom.fill("31");
          const skipFeb = await frame.getByTestId("routine-next-runs-preview").innerText();
          assert.ok(skipFeb.includes("12. 31.") && skipFeb.includes("1. 31.") && skipFeb.includes("3. 31."), label);
          await frame.getByTestId("routine-timezone-select").selectOption("America/New_York");
          await dom.fill("14");
          await frame.getByTestId("routine-time-input").fill("02:30");
          const skipDst = await frame.getByTestId("routine-next-runs-preview").innerText();
          assert.ok(skipDst.includes("1. 14.") && skipDst.includes("2. 14.") && skipDst.includes("4. 14.") && !skipDst.includes("3. 14."), `${label} DST: ${skipDst}`);
          await frame.getByTestId("routine-mode-select").selectOption("cron");
          await frame.getByTestId("routine-custom-cron-input").fill("invalid");
          await frame.getByTestId("routine-next-runs-preview").getByText("표현식을 확인해 주세요", { exact: true }).waitFor();
        } else if (target === "action583") {
          actionChecks.action583++;
          await frame.getByTestId("routine-save-btn").click();
          await frame.getByText("스케줄 이름을 입력해 주세요.", { exact: true }).waitFor();
        }
        const selector = steps?.length && !target.startsWith("answer") ? '[data-detail="' + target.slice(6) + '"]'
          : target.startsWith("action") ? '[data-flow="' + target.slice(6) + '"]' : ".stage,.phone";
        const content = frame.locator(selector).first();
        await content.waitFor().catch(error => {
          throw new Error([label, target, theme, error.message].join(" · "), { cause: error });
        });
        assert.equal(await content.evaluate(() => document.documentElement.classList.contains("light")), theme === "light", label);
        assert.ok((await content.innerText()).trim(), label);
        assert.ok(await content.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), label);
        assert.ok(await frame.locator(".netline:visible").count() <= 1, label);
      }
    }
    await Promise.all(Array.from({ length: 4 }, verify));
    for (const [key, count] of Object.entries(actionChecks)) {
      assert.ok(count >= 2, `${key} 검증이 두 테마에서 실행되지 않았습니다: ${count}`);
    }
    assert.deepEqual(errors, []);
    const checks = { rows: seen.size, links: jobs.length, screens: ids.size, requests: requestsCount, coverage: coverage.length, features: features.length, actionChecks };
    console.log(JSON.stringify(mode === "focused" ? { checks, failures: [] } : { ...checks, dimensions }));
  }
} finally {
  await browser.close();
}
