import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";

const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const source = readFileSync(new URL("../../qa/desk-feature-map.md", import.meta.url), "utf8").split("\n");
const [mode, query] = process.argv.slice(2);
const themes = ["dark", "light"];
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
  if (mode === "pair") {
    await index.locator("#tabs").getByText("피처맵", { exact: true }).click();
    await index.locator("#q").fill(query);
    const entries = index.locator("article");
    console.log(JSON.stringify({
      matched: await entries.count(),
      targetVisible: await entries.filter({ hasText: "894행" }).isVisible(),
      errors: errors.length,
    }));
  } else {
    const { rows, screens, coverage, requestsCount } = await index.evaluate(() => ({
      rows: map,
      screens: [...shots, ...steps, ...details].map(r => [r[3], address(r)]),
      requestsCount: requests.length,
      coverage: audit,
    }));
    assert.equal(rows.length, 548);
    assert.equal(requestsCount, 32);
    const tabs = index.locator("#tabs button");
    assert.deepEqual(await tabs.allTextContents(), ["최신 시안", "피처맵", "세부 동작", "지시 목록", "이슈", "동작 대조"]);
    for (const button of await tabs.all()) {
      await button.click();
      assert.ok(await index.locator("article").first().isVisible(), await button.innerText());
    }
    const ids = new Set(screens.map(([id]) => id));
    assert.equal(ids.size, screens.length);
    assert.equal(screens.length, 1630);
    for (const [id, address] of screens) {
      const route = new URL(address, catalog);
      assert.equal(route.pathname, new URL("Nara-설정-비교.html", catalog).pathname, id);
      assert.ok(route.searchParams.get("screen"), id);
    }
    const seen = new Set();
    const jobs = [];
    for (const [label, title, , refs, , state, result, href] of rows) {
      const line = Number(label.match(/(\d+)행$/)?.[1]);
      const section = source.slice(0, line).reverse().find(s => /^#+ [0-9]/.test(s))?.split(" ")[1];
      assert.equal(label.split(" · ")[1], section, label);
      assert.ok(!seen.has(line) && /^\| [^ |:-].*\|$/.test(source[line - 1]), label);
      assert.ok(!/^\|[ :|-]+$/.test(source[line]), label);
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
    assert.equal(jobs.length, 509 * themes.length);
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
          await press("취소");
          await editor.fill("이전 초안");
          await tool("말하기").click();
          await press("허용");
          await flow.getByLabel("받아쓴 내용", { exact: true }).fill("취소할 내용");
          await press("취소");
          assert.equal(await editor.inputValue(), "이전 초안");
          await tool("말하기").click();
          await press("허용");
          const sample = await flow.getByLabel("받아쓴 내용", { exact: true }).inputValue();
          await press("초안에 추가");
          assert.ok(sample.trim());
          assert.equal(await editor.inputValue(), "이전 초안 " + sample);
        }
        await index.reload();
        await flow.waitFor();
        if (purpose === "inbox") await press("기기 연결 승인");
        if (purpose === "listen") await press("허용");
        await flow.evaluate(el => el.ownerDocument.defaultView.dispatchEvent(new Event("nara-drop")));
        await flow.locator("button:disabled").first().waitFor();
        const action = purpose === "attach" ? flow.getByRole("button", { name: /검색 결과.png/ }) :
          tool(purpose === "listen" ? "초안에 추가" : "승인");
        assert.ok(await action.isDisabled(), id);
      }
    }
    for (const [path, expected] of [["dev=iPhone&sheet=model", "action694"], ["dev=Android&at=set", "prefs"], ["dev=iPhone&at=ask", "pairedConfirm"]]) {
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
    assert.equal(coverage.length, 589);
    assert.equal(new Set(coverage.map(row => row[7])).size, coverage.length);
    assert.equal(coverage.filter(row => row[5] === "제외").length, 12);
    assert.equal(coverage.filter(row => row[6].length).length, 478);
    const byId = new Map(screens);
    for (const [, label, , refs, number, state, steps] of coverage) {
      if (state === "제외") {
        assert.deepEqual(refs, []);
        continue;
      }
      assert.equal(refs.length, 1, label);
      assert.ok(byId.has(refs[0]), label);
      const link = new URL(byId.get(refs[0]), catalog);
      if (steps.length) assert.equal(refs[0], "+detail" + number, label);
      pending.push({ label, url: link.href, target: link.searchParams.get("screen"), theme: "dark", steps });
    }
    pending.push(...jobs);
    async function verify() {
      const page = await context.newPage();
      page.setDefaultTimeout(9000);
      while (pending.length) {
        const { label, url, target, theme, steps } = pending.shift();
        await page.goto(url, { waitUntil: "domcontentloaded" });
        assert.equal(await page.locator("#screen").inputValue(), target, label);
        assert.equal(await page.locator("iframe").count(), 1, label);
        const frame = page.frameLocator("iframe");
        if (steps?.length) {
          const area = frame.locator('[data-detail="' + target.slice(6) + '"]');
          const start = await area.innerText();
          let previous = start;
          for (const [operation, name, value] of steps) {
            const control = role => area.getByRole(role, { name, exact: true });
            if (operation === "click") {
              previous = await area.innerText();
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
        }
        const selector = steps?.length ? '[data-detail="' + target.slice(6) + '"]'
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
    assert.deepEqual(errors, []);
    const checks = { rows: seen.size, links: jobs.length, screens: ids.size, requests: requestsCount, coverage: coverage.length };
    console.log(JSON.stringify(mode === "focused" ? { checks, failures: [] } : checks));
  }
} finally {
  await browser.close();
}
