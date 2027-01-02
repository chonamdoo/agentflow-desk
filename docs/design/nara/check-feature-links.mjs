import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { readdirSync, readFileSync } from "node:fs";
import { availableParallelism } from "node:os";

const startedAt = performance.now();
const args = process.argv.slice(2);
const [mode, query] = args;
const themes = ["dark", "light"];
const settingsRoots = new Map([
  ["permissionScope", '.naraLimitAccessRoot[data-review="permissionScope"]'],
  ["limitPolicy", '.naraLimitAccessRoot[data-review="limitPolicy"]'],
  ["suggestFollowup", '.nsa-root[data-review="suggestFollowup"]'],
  ["readReply", '.nsa-root[data-review="readReply"]'],
  ["forkConfirm", ".naraForkRoot"],
  ["aboutVersions", '.naraAboutPanel [data-testid="about-versions-section"]'],
  ["aboutHelp", '.naraAboutPanel [data-testid="about-notices-section"]'],
  ["usageTime", ".nut-shell"],
]);
const composerPrefixes = ["", "browser-", "ios-", "android-", "web-"];
const composerPurposes = ["attach", "listen", "inbox"];
const phonePrefixes = ["ios-", "android-", "web-"];
const scenes = ["answerOne", "answerMany", "answerWrite", "answerLong", "answerSolo", "answerTask", "answerFold", "answerChoices", "answerDone", "answerClosed", "answerSettled", "jump", "reading", "rendered", "packing", "packingError", "packed",
  "schedule", "schedulePaused", "scheduleNew", "scheduleDetail",
  "updateEntry", "updates", "updateTools", "updateApp", "updateUnknown", "updateQuiet", "updateConfirm"];
const galleryScreens = [
  ["gallerySwarm", "병렬 작업 묶음 (component.swarm-batches)", 1041, "swarm-batches-panel"],
  ["galleryDraft", "초안 충돌 보호 (modal.project-home-draft)", 1042, "starter-overwrite-dialog"],
  ["galleryFirstRun", "작업 도구 설정 안내 (component.first-run-af)", 1043, "first-run-af-banner"],
  ["galleryDecision", "보관 방식 선택 (decision.room-card)", 1044, "decision-room-panel"],
];
const specialActions = ["action783", "action949", "action950", "action580", "action581", "action582", "action583"];
const summarizeError = error => {
  if (error?.name === "AssertionError" && "actual" in error && "expected" in error) {
    const label = error.message ? String(error.message).split("\n")[0] : "";
    const detail = `${JSON.stringify(error.actual)} !== ${JSON.stringify(error.expected)}`;
    const text = label ? `${label} (${detail})` : detail;
    return text.length > 240 ? text.slice(0, 240) + "..." : text;
  }
  const raw = error instanceof Error ? error.message : String(error);
  const firstLine = raw.split("\n").find(line => line.trim()) || "검사에 실패했습니다.";
  return firstLine.length > 240 ? firstLine.slice(0, 240) + "..." : firstLine;
};
const phoneKeyboardSizes = new Set(["390x480", "360x360", "667x200"]);
const sizeRules = {
  mac: "w >= 400 && h >= 380",
  web: "w >= 500 && h >= 288",
  phone: "(w >= 320 && h >= 480) || (w >= 568 && h >= 320) || 390x480,360x360,667x200",
};
const isSizeSupported = (platform, preset) => {
  const [w, h] = preset.split("x").map(Number);
  if (platform === "mac") return w >= 400 && h >= 380;
  if (platform === "web") return w >= 500 && h >= 288;
  if (platform === "phone") return (w >= 320 && h >= 480) || (w >= 568 && h >= 320) || phoneKeyboardSizes.has(preset);
  return true;
};
const needsName = mode === "focused" || mode === "pair";
if (needsName ? args.length !== 2 || !query.trim() || query !== query.trim()
  : args.length !== 1 || !["all", "sizes", "approvals", "onboarding"].includes(mode)) {
  console.error(JSON.stringify({
    scope: "invalid-args",
    fullCheckPassed: false,
    error: "화면명을 지정하세요. 예: focused updates. 전체 이슈 완료 후에만 all을 사용하세요.",
  }));
  process.exit(1);
}
const require = createRequire(new URL("../../../app/apps/web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const source = readFileSync(new URL("../../qa/desk-feature-map.md", import.meta.url), "utf8").split("\n");
const tokens = name => JSON.parse(readFileSync(new URL(`../../../design/tokens/${name}.json`, import.meta.url)));
const line = tokens("colors").tokens.find(token => token.id === "line");
const parts = tokens("shared-parts").parts.find(part => part.id === "composer");
const guide = readFileSync(new URL("README.md", import.meta.url), "utf8");
for (const { symbol } of Object.values(parts.platforms)) assert.ok(guide.includes("`" + symbol + "`"), symbol);
const browser = await chromium.launch();
try {
  const currentPreview = page => {
    const frames = page.mainFrame().childFrames();
    return frames.length === 1 && frames[0].url() === "about:srcdoc" ? frames[0] : page.frameLocator("iframe");
  };
  const context = await browser.newContext({ offline: true, viewport: { width: 1400, height: 890 } });
  const errors = [];
  context.on("page", page => page.on("pageerror", error => errors.push(error.message)));
  const index = await context.newPage();
  index.setDefaultTimeout(9000);
  const catalog = new URL("Nara-피처맵.html", import.meta.url);
  const verifyParts = async () => {
    const page = await context.newPage();
    page.setDefaultTimeout(4000);
    const errors = [];
    page.on("pageerror", e => errors.push(e.message));
    page.on("requestfailed", r => errors.push(r.url()));
    const show = async (part, platform) => {
      const url = new URL("design-system.html", catalog);
      url.search = new URLSearchParams({ part, platform });
      await page.goto(url.href);
      const frame = page.frameLocator("#catalog");
      await frame.locator(".dsGrid > *").first().waitFor();
      assert.deepEqual(errors, [], url.href);
      const section = await frame.locator(".dsNav nav a[aria-current]").getAttribute("href");
      assert.equal(new URL(section, catalog).searchParams.get("part"), part, url.href);
      assert.equal(await frame.locator(".dsCatalog").evaluate(node => getComputedStyle(node).display), "grid", url.href);
      return frame;
    };
    try {
      const identity = await show("identity", "android");
      const brand = await identity.locator('[data-example="brand"]').evaluate(async node => {
        const logos = [NaraBrand.appLogo, ...NaraBrand.providerLogos, ...Object.values(NaraBrand.serviceLogos)];
        await Promise.all(logos.map(src => {
          const image = new Image();
          image.src = src;
          return image.decode();
        }));
        return [node.querySelectorAll("img").length, new Set(logos).size];
      });
      assert.equal(brand[1], 6);
      assert.ok(brand[0] > 0);
      const sizes = await show("sizes", "android");
      assert.ok(await sizes.locator('[data-example="bounds-switch"]').isVisible());
      if (mode === "all") {
        const parts = await sizes.locator(".dsNav nav a").evaluateAll(links =>
          links.map(a => new URL(a.href).searchParams.get("part")));
        assert.ok(parts.includes("composer") && parts.includes("shell"));
        for (const platform of ["android","mobileWeb","ios","mac","web"]) {
          for (const part of parts) {
            const view = await show(part, platform);
            if (part !== "composer" && part !== "shell") continue;
            const handheld = ["android","mobileWeb","ios"].includes(platform);
            const ids = await view.locator(part === "shell" ? ".dsOptions a" : ".dsLabel a").evaluateAll(links =>
              links.map(a => new URL(a.href).searchParams.get("screen")));
            const expected = part === "composer" ? (handheld ? "paired" : "chat") : (handheld ? "drawerTop" : "pinned");
            assert.ok(ids.includes(expected), platform + "/" + part + " " + ids);
          }
        }
      }
      assert.deepEqual(errors, []);
    } finally {
      await page.close();
    }
  };
  if (mode !== "pair") await verifyParts();
  const legacy = (id, dev) => {
    const url = new URL("index.html", catalog);
    url.searchParams.set(id.startsWith("=") ? "example" : "at", id.replace(/^=/, ""));
    if (dev) url.searchParams.set("dev", dev);
    return url.href;
  };
  const composerTool = async (frame, name) => {
    const entry = frame.locator('[data-part="input"] button[data-more="composer"]').first();
    if (await entry.isVisible()) {
      await entry.click();
      await frame.locator('[data-part="composer-tools"]').getByRole("button", { name, exact:true }).click();
    } else await frame.locator('[data-part="input"]').getByRole("button", { name, exact:true }).first().click();
  };
  const verifyComposerFlow = async ({ id, address, purpose, theme }) => {
    await index.goto(new URL(address, catalog).href);
    const frame = index.frameLocator("iframe");
    const flow = frame.locator('[data-purpose="' + purpose + '"]');
    const press = name => flow.getByText(name, { exact: true }).click();
    await flow.waitFor();
    if (theme) {
      assert.equal(await flow.evaluate(() => document.documentElement.classList.contains("light")), theme === "light", id);
      assert.ok((await flow.innerText()).trim(), id);
      assert.ok(await flow.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), id);
      assert.ok(await frame.locator(".netline:visible").count() <= 1, id);
    }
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
      const native = /^\+(ios|android)-listen$/.test(id);
      const firstUse = async () => {
        await flow.getByRole("dialog", { name: "음성 입력", exact: true }).waitFor();
        assert.match(await flow.innerText(), /처리 위치/);
        assert.equal(await flow.getByRole("timer").count(), 0);
      };
      if (native) {
        await firstUse();
        await press("취소");
        await flow.waitFor({ state: "hidden" });
        await composerTool(frame, "말하기");
        await firstUse();
        await press("시작");
      }
      await press("거부");
      await press("다시 시도");
      await press("허용");
      const meter = flow.locator('[data-part="input"] nara-waveform');
      await meter.waitFor();
      assert.ok(await meter.evaluate(wave => wave.offsetWidth > 0 && new Set([...wave.children].map(bar => bar.offsetHeight)).size > 1));
      assert.match(await flow.getByRole("timer").innerText(), /^\d+:\d{2}$/);
      await press("취소");
      await editor.fill("이전 초안");
      await composerTool(frame, "말하기");
      if (!native) await press("허용");
      await press("녹음 완료");
      await flow.getByLabel("받아쓴 내용", { exact: true }).fill("취소할 내용");
      await press("취소");
      assert.equal(await editor.inputValue(), "이전 초안");
      await composerTool(frame, "말하기");
      if (!native) await press("허용");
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
      if (/^\+(ios|android)-listen$/.test(id)) await press("시작");
      await press("허용");
      await press("녹음 완료");
    }
    await flow.evaluate(el => el.ownerDocument.defaultView.dispatchEvent(new Event("nara-drop")));
    await flow.locator("button:disabled").first().waitFor();
    const action = purpose === "attach" ? flow.getByRole("button", { name: /검색 결과.png/ }) :
      tool(purpose === "listen" ? "초안에 추가" : "승인");
    assert.ok(await action.isDisabled(), id);
  };
  const verifyMirrorThread = async (url, theme) => {
    await index.goto(url);
    await index.waitForURL(link => !link.pathname.endsWith("/index.html"));
    const desk = currentPreview(index);
    const rail = desk.locator(".threadDock");
    const mirror = desk.getByTestId("live-surface-canvas");
    const toggle = desk.getByRole("button", { name: "스레드", exact: true });
    await rail.waitFor();
    await mirror.waitFor();
    if (theme) {
      assert.equal(await rail.evaluate(() => document.documentElement.classList.contains("light")), theme === "light", url);
      assert.ok(await rail.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), url);
    }
    await rail.getByText("할 일", { exact: true }).click();
    await toggle.click();
    await rail.waitFor({ state: "hidden" });
    assert.ok(await mirror.isVisible());
    await toggle.click();
    await desk.getByTestId("live-surface-close").click();
    await rail.getByText("할 일 추가", { exact: true }).waitFor();
    assert.equal(await mirror.count(), 0);
  };
  const verifyPendingItem = async (page, actionChecks, { label, url, target, theme, steps, platform, phone }) => {
    await page.goto(url);
    if (platform) {
      await page.waitForURL(link => link.searchParams.get("platform") === platform);
      const selectedPlatform = platform === "phone" && new URL(url, catalog).searchParams.get("device") === "web" ? "mobileWeb" : platform;
      assert.equal(await page.locator("#platform").inputValue(), selectedPlatform, label);
    }
    assert.equal(await page.locator("#screen").inputValue(), target, label);
    assert.equal(await page.locator("iframe").count(), 1, label);
    const frame = target === "updateConfirm" || target === "action949" ? page.frameLocator("iframe") : currentPreview(page);
    const press = name => frame.getByRole("button", { name, exact: typeof name === "string" }).first().click();
    const drop = () => frame.locator("body").evaluate(el => el.ownerDocument.defaultView.dispatchEvent(new Event("nara-drop")));
    if (target === "sideChat") await frame.getByPlaceholder("질문 입력", { exact: true }).waitFor();
    if (phone !== undefined) {
      if (target === "updateEntry") {
        const dot = frame.locator(".releaseDot:visible");
        await dot.first().waitFor();
        assert.equal(await dot.count(), 1, label);
        await dot.click();
        if (label === "+ios-updateEntry" || label === "+android-updateEntry") {
          const category = label === "+ios-updateEntry" ? "기기와 업데이트" : "기기";
          const device = frame.locator('[data-part="settings-hub"] button').filter({ has: frame.locator(".releaseDot") });
          assert.equal(await device.count(), 1, label);
          assert.ok((await device.innerText()).includes(category), label);
          await device.click();
          const update = frame.getByRole("button", { name: /^업데이트/ }).filter({ has: frame.locator(".releaseDot") });
          assert.equal(await update.count(), 1, label);
        }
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
          if (!phone) await frame.getByRole("button", { name: "지금 업데이트", disabled: true }).waitFor();
        }
      } else if (["answerDone", "answerClosed", "answerSettled"].includes(target)) {
        await frame.locator(target === "answerDone" ? ".replySent" : ".replyClosed").waitFor();
        if (target === "answerSettled") assert.equal(await frame.locator(".replyClosed").innerText(), "다른 창에서 이미 답했어요.", label);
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
              [label.startsWith("+ios-") ? 44 : 48, 40, 14, "padding-box"],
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
        const railVisibleAns = !phone && (await frame.locator(".historyWrap").evaluate(el => el.dataset.naraRailHidden === "false"));
        if (railVisibleAns) {
          await press("대화 바로가기");
          await frame.locator(".jumpIndex").getByRole("button", { name: /답변 대기/ }).click();
        } else {
          await action("질문 펼치기").click();
        }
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
          const position = () => group.evaluate(async el => {
            await Promise.all(el.parentElement.getAnimations({ subtree: true }).map(a => a.finished));
            return el.getBoundingClientRect().left;
          });
          const middle = await position();
          await latest.click();
          await latest.waitFor({ state: "hidden" });
          assert.ok(await position() > middle, label);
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
        const rail = frame.locator(`.historyWrap[data-nara-rail-hidden="${phone}"]`);
        await rail.waitFor();
        if (phone) {
          const hiddenState = await frame.locator("body").evaluate(() => {
            const hidden = el => !el || getComputedStyle(el).display === "none" || el.getBoundingClientRect().height === 0;
            const d = document;
            return {
              wrapHidden: d.querySelector(".historyWrap")?.dataset.naraRailHidden,
              headHidden: hidden(d.querySelector(".historyHead")),
              trigHidden: hidden(d.querySelector("[data-testid=\"turn-rail-mobile-trigger\"]")),
              wpHidden: hidden(d.querySelector(".waypoints")),
              indexHidden: hidden(d.querySelector(".jumpIndex")),
              shadeHidden: hidden(d.querySelector(".jumpShade")),
            };
          });
          assert.deepEqual(hiddenState, { wrapHidden: "true", headHidden: true, trigHidden: true, wpHidden: true, indexHidden: true, shadeHidden: true }, label);
          await frame.getByTestId("live-surface-chip").waitFor();
          assert.equal(await frame.locator(".jumpIndex").count(), 0, label);
          const copyBtn = frame.getByTestId("sent-msg-copy-btn").last();
          await copyBtn.waitFor();
          const copyStyle = await copyBtn.evaluate(el => {
            const cs = getComputedStyle(el);
            const isAndroid = Boolean(document.querySelector(".phone.android, .phone.and"));
            return { isAndroid, w: el.getBoundingClientRect().width, h: el.getBoundingClientRect().height, bg: cs.backgroundColor, shadow: cs.boxShadow, borderW: cs.borderTopWidth, svgW: el.querySelector("svg")?.getAttribute("width") };
          });
          const minHit = copyStyle.isAndroid ? 48 : 44;
          assert.ok(copyStyle.w >= minHit && copyStyle.h >= minHit, label);
          assert.equal(copyStyle.svgW, "14", label);
          assert.equal(copyStyle.bg, "rgba(0, 0, 0, 0)", label);
          assert.equal(copyStyle.shadow, "none", label);
          assert.equal(copyStyle.borderW, "0px", label);
        } else {
          const space = await rail.locator(".historyLog").evaluate(log => [log.clientWidth, log.clientHeight]);
          assert.ok(space[0] >= 792 && space[1] >= 122, `${label} ${space.join("×")}`);
          await press("대화 바로가기");
          await frame.locator(".indexedQuestion").nth(4).locator("button").first().click();
          await press("원래 위치");
        }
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
      if (target === "detail146" || target === "detail148") {
        await area.evaluate(() => Object.defineProperty(navigator,"clipboard",{
          configurable:true, value:{writeText:async text=>{window.copiedAnswer=text}},
        }));
      }
      let previous = start;
      for (const [operation, name, value] of steps) {
        const control = role => area.getByRole(role, { name, exact: true });
        if (operation !== "see") previous = await area.innerText();
        if (operation === "click") {
          await control("button").click();
        } else if (operation === "disclose") {
          const summary = area.getByText(name, { exact: true }).and(area.locator("summary"));
          await summary.click();
          assert.ok(await summary.evaluate(element => element.closest("details").open), label);
        } else if (operation === "switch") {
          const toggle = control("switch");
          const before = await toggle.getAttribute("aria-checked");
          assert.ok(["true", "false"].includes(before), label);
          await toggle.click();
          assert.equal(await toggle.getAttribute("aria-checked"), String(before === "false"), label);
        } else if (operation === "select") {
          await control("combobox").selectOption({ label: value });
        } else if (operation === "fill") {
          await control("textbox").fill(value);
        } else {
          assert.equal(operation, "see");
          await area.filter({ hasText: name }).waitFor();
        }
      }
      if (target === "detail338") {
        assert.equal(await area.getByRole("button", { name: /승인하고|다시 실행/ }).count(), 0, label);
      }
      assert.notEqual(await area.innerText(), start, label);
      assert.ok(!previous.includes(steps.at(-1)[1]), label);
      if (target === "detail146" || target === "detail148") {
        const text = await area.evaluate(()=>window.copiedAnswer);
        if (target==="detail146") {
          const record=JSON.parse(text);
          assert.equal(record.title,"운동 저장할 때 앱이 죽음");
          assert.deepEqual(record.messages.map(row=>row.role),["user","assistant","user"]);
        } else {
          assert.match(text,/저장할 때 앱이 죽는대[\s\S]*여는 순서[\s\S]*오류가 나는 부분만/);
        }
      }
      if (target === "detail143" || target === "detail325") {
        await page.keyboard.press("Escape");
        await area.locator("dialog[open]").waitFor({state:"detached"});
      }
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
    } else if (target === "action949" && new URL(page.url()).searchParams.get("size") === "1280x820") {
      actionChecks.action949++;
      await frame.locator('.historyWrap[data-nara-rail-hidden="true"]').waitFor();
      const width = await frame.locator(".historyLog").evaluate(el => el.clientWidth);
      assert.ok(width > 0 && width < 792, label);
      assert.equal(await frame.locator(".waypoints:visible,.historyHead:visible,.jumpIndex").count(), 0, label);
      assert.equal(await frame.locator("body").evaluate(() => innerWidth), 1280, label);
    } else if (target === "action949" && new URL(page.url()).searchParams.get("quotePopover") === "1") {
      actionChecks.action949++;
      await frame.getByTestId("nara-selection-popover").waitFor();
      await frame.locator(".questionPeek").waitFor({ state: "detached" });
      await frame.getByTestId("nara-sel-side-chat").click();
      const sideInput = frame.getByTestId("nara-side-chat-input");
      await sideInput.fill("다음 질문");
      await page.keyboard.press("Escape");
      await frame.getByTestId("nara-side-chat-panel").waitFor({ state: "hidden" });
      assert.equal(await frame.getByLabel("메시지", { exact: true }).inputValue(), "작성 중인 초안 유지 확인", label);
      assert.ok(await frame.getByTestId("nara-composer-demo-atts").isVisible(), label);
    } else if (target === "action949") {
      actionChecks.action949++;
      const log = frame.locator(".historyLog");
      const compose = frame.getByLabel("메시지", { exact: true });
      const threadDock = frame.locator(".threadDock");
      const trigger = frame.getByTestId("turn-rail-mobile-trigger");
      await frame.getByTestId("turn-rail-slider").waitFor();
      await frame.getByTestId("turn-rail-preview-card").waitFor();
      await compose.fill("보존할 초안");
      await frame.getByTestId("turn-rail-preview-card").getByTestId("turn-rail-bookmark-btn").click();
      await frame.getByTestId("live-surface-chip").click();
      await frame.getByTestId("live-surface-canvas").waitFor();
      await frame.locator('.historyWrap[data-nara-rail-hidden="true"]').waitFor();
      assert.ok(await log.evaluate(el => el.clientWidth < 792), label);
      assert.equal(await trigger.isVisible(), false, label);
      await page.locator("#size").selectOption("1920x1080");
      await frame.locator('.historyWrap[data-nara-rail-hidden="false"]').waitFor();
      assert.ok(await log.evaluate(el => el.clientWidth >= 792), label);
      assert.equal(await compose.inputValue(), "보존할 초안", label);
      assert.ok(await threadDock.isVisible(), label);
      const mirrorAnswer = frame.locator(".response").last();
      await mirrorAnswer.press("Shift+F10");
      await frame.getByTestId("answer-context-menu").waitFor();
      await page.keyboard.press("Escape");
      await frame.getByTestId("answer-context-menu").waitFor({ state: "hidden" });
      assert.ok(await frame.getByTestId("live-surface-canvas").isVisible(), label);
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
      await compose.fill("인용 후 유지할 초안");
      const dragged = await frame.locator(".response .prose p").last().evaluate(p => {
        const textNode = [...p.childNodes].find(n => n.nodeType === 3 && (n.textContent || "").trim().length >= 8);
        if (!textNode) return "";
        const txt = textNode.textContent || "";
        const phrase = txt.slice(0, Math.min(txt.length, 16)).trim();
        const start = txt.indexOf(phrase);
        const range = p.ownerDocument.createRange();
        range.setStart(textNode, start);
        range.setEnd(textNode, start + phrase.length);
        const sel = p.ownerDocument.getSelection();
        sel.removeAllRanges();
        sel.addRange(range);
        p.dispatchEvent(new PointerEvent("pointerup", { bubbles: true }));
        return phrase;
      });
      assert.ok(dragged.length >= 4, label);
      await frame.getByTestId("nara-selection-popover").waitFor();
      assert.equal(await frame.locator(".questionPeek").count(), 0, `${label} popover closes questionPeek`);
      await frame.getByTestId("nara-sel-quote").click();
      await frame.getByTestId("nara-composer-quote").waitFor();
      assert.ok((await frame.getByTestId("nara-composer-quote").innerText()).includes(dragged), label);
      assert.equal(await compose.inputValue(), "인용 후 유지할 초안", label);
      const lastResp = frame.locator(".response").last();
      await lastResp.focus();
      await page.keyboard.press("Shift+F10");
      await frame.getByTestId("answer-context-menu").waitFor();
      const menuLabels = await frame.getByTestId("answer-context-menu").locator("[role=\"menuitem\"]").allTextContents();
      assert.ok(menuLabels.includes("답변 복사") && !menuLabels.includes("이 답변") && !menuLabels.includes("메시지 복사"), label);
      assert.ok(!menuLabels.includes("봇 설정 열기") && !menuLabels.includes("봇 ID 복사"), label);
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press("Escape");
      await frame.getByTestId("answer-context-menu").waitFor({ state: "hidden" });
      assert.ok(await lastResp.evaluate(el => el.ownerDocument.activeElement === el), `${label} answer menu Esc focus restore`);
      await lastResp.focus();
      await page.keyboard.press("Shift+F10");
      await frame.getByTestId("answer-context-menu").getByRole("menuitem", { name: "사이드 채팅에서 질문" }).click();
      await frame.getByTestId("nara-side-chat-panel").waitFor();
      assert.equal(await frame.locator(".questionPeek").count(), 0, `${label} side chat closes questionPeek`);
      assert.ok(await frame.getByTestId("nara-side-chat-panel").locator("[data-part=\"input\"]").isVisible(), label);
      assert.equal(await compose.inputValue(), "인용 후 유지할 초안", label);
      await page.keyboard.press("Escape");
      await frame.getByTestId("nara-side-chat-panel").waitFor({ state: "hidden" });
      assert.ok(await lastResp.evaluate(el => el.ownerDocument.activeElement === el), `${label} side chat Esc focus restore`);
      await compose.press("Enter");
      await frame.getByTestId("nara-composer-quote").waitFor({ state: "detached" });
      const sent = await frame.locator(".historyLog .mine").last().innerText();
      assert.ok(sent.includes(dragged) && sent.includes("인용 후 유지할 초안"), label);
    } else if (target === "action950") {
      actionChecks.action950++;
      const assertRailCompletelyHidden = async (scopeFrame, ctxLabel) => {
        const res = await scopeFrame.locator("body").evaluate(() => {
          const d = document;
          const hidden = el => !el || getComputedStyle(el).display === "none" || el.getBoundingClientRect().height === 0;
          const trig = d.querySelector("[data-testid=\"turn-rail-mobile-trigger\"]");
          return {
            wrapHidden: d.querySelector(".historyWrap")?.dataset.naraRailHidden,
            headHidden: hidden(d.querySelector(".historyHead")),
            wpHidden: hidden(d.querySelector(".waypoints")),
            trigHidden: hidden(trig),
            indexHidden: hidden(d.querySelector(".jumpIndex")),
            shadeHidden: hidden(d.querySelector(".jumpShade")),
            trigFocusable: Boolean(trig && trig.getClientRects().length > 0),
          };
        });
        assert.deepEqual(res, { wrapHidden: "true", headHidden: true, wpHidden: true, trigHidden: true, indexHidden: true, shadeHidden: true, trigFocusable: false }, ctxLabel);
      };
      await assertRailCompletelyHidden(frame, `${label} mobile hides all rail elements`);
      await frame.locator(".activityRow .mirDock").waitFor();
      await frame.locator(".historyLog").evaluate(el => { el.scrollTop = 0; });
      await frame.locator(".latestAction:enabled").click();
      await frame.locator(".latestAction:disabled").waitFor({ state: "attached" });
      const compose = frame.getByLabel("메시지", { exact: true });
      await compose.fill("좁은 창 초안");
      const lastResp950 = frame.locator(".response").last();
      await lastResp950.focus();
      await page.keyboard.press("Shift+F10");
      await frame.getByTestId("answer-context-menu").waitFor();
      await page.keyboard.press("Escape");
      await frame.getByTestId("answer-context-menu").waitFor({ state: "hidden" });
      assert.ok(await lastResp950.evaluate(el => el.ownerDocument.activeElement === el), `${label} mobile answer menu Esc restore`);
      assert.equal(await compose.inputValue(), "좁은 창 초안", label);
      const copyCtx = await browser.newContext({ viewport: { width: 460, height: 980 }, offline: true });
      const copyPage = await copyCtx.newPage();
      copyPage.setDefaultTimeout(9000);
      try {
        await copyPage.addInitScript(() => {
          Object.defineProperty(navigator, "clipboard", {
            value: { writeText: () => Promise.reject(new Error("NotAllowedError")) },
            configurable: true,
          });
        });
        const copyUrl = new URL(url);
        copyUrl.searchParams.set("screen", "jump");
        copyUrl.searchParams.set("platform", "phone");
        copyUrl.searchParams.set("layout", "a");
        copyUrl.searchParams.set("size", "390x844");
        copyUrl.searchParams.set("botContext", "1");
        await copyPage.goto(copyUrl.href, { waitUntil: "domcontentloaded" });
        const cpf = currentPreview(copyPage);
        const cbtn = cpf.getByTestId("sent-msg-copy-btn").last();
        await cbtn.waitFor();
        await cpf.locator(".response").last().press("Shift+F10");
        await cpf.getByRole("menuitem", { name: "봇 설정 열기" }).waitFor();
        await cpf.getByRole("menuitem", { name: "봇 ID 복사" }).waitFor();
        await copyPage.keyboard.press("Escape");
        await cbtn.click();
        await cpf.getByTestId("nara-toast").waitFor();
        const rej = await cpf.locator("body").evaluate(() => ({
          copied: [...document.querySelectorAll("[data-testid=\"sent-msg-copy-btn\"]")].at(-1)?.dataset.copied,
          tone: document.querySelector("[data-testid=\"nara-toast\"]")?.dataset.tone,
          globalLeak: "__naraLastCopied" in window,
        }));
        assert.deepEqual(rej, { copied: "false", tone: "error", globalLeak: false }, `${label} reject must not fake success`);
      } finally {
        await copyCtx.close();
      }
      const fullUrl = new URL(url);
      fullUrl.searchParams.set("screen", "action949");
      fullUrl.searchParams.set("platform", "mac");
      fullUrl.searchParams.set("size", "500x400");
      fullUrl.searchParams.set("layout", "b");
      const fullPage = await context.newPage();
      fullPage.setDefaultTimeout(9000);
      try {
        await fullPage.goto(fullUrl.href, { waitUntil: "domcontentloaded" });
        const ff = currentPreview(fullPage);
        await ff.locator(".historyWrap").waitFor();
        await assertRailCompletelyHidden(ff, `${label} mac 500x400 hides all rail elements`);
        const input = ff.getByLabel("메시지", { exact: true });
        const width = await input.evaluate(el => el.getBoundingClientRect().width);
        await ff.locator(".response").last().press("Shift+F10");
        await ff.getByRole("menuitem", { name: "이 답변으로 이어 묻기" }).click();
        await ff.getByTestId("nara-composer-quote").waitFor();
        assert.ok(await input.evaluate((el, w) => el.getBoundingClientRect().width >= w - 1, width), label);
        await ff.getByTestId("nara-composer-quote").getByRole("button").click();
        const fChip = ff.getByTestId("live-surface-chip");
        await fChip.click();
        await ff.locator(".mirPanel.mirFull").waitFor();
        await fullPage.keyboard.press("Escape");
        await ff.locator(".mirPanel").waitFor({ state: "hidden" });
        await ff.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
        assert.ok(await fChip.evaluate(el => el.ownerDocument.activeElement === el), `${label} mac 500x400 mirFull Esc restores chip focus`);
      } finally {
        await fullPage.close();
      }
      const roomPage = await context.newPage();
      roomPage.setDefaultTimeout(9000);
      try {
        const roomUrl = new URL(url);
        roomUrl.searchParams.set("screen", "action949");
        roomUrl.searchParams.set("platform", "mac");
        roomUrl.searchParams.set("size", "1440x900");
        roomUrl.searchParams.set("layout", "b");
        roomUrl.searchParams.set("room", "1");
        await roomPage.goto(roomUrl.href, { waitUntil: "domcontentloaded" });
        const rf = roomPage.frameLocator("iframe");
        await rf.getByTestId("turn-rail-slider").waitFor();
        const rTxt = await rf.locator(".historyWrap").innerText();
        assert.ok(rTxt.includes("보리") && rTxt.includes("하루") && rTxt.includes("한결"), `${label} room multi-bot`);
        for (const turns of ["0", "1"]) {
          roomUrl.searchParams.set("turns", turns);
          await roomPage.goto(roomUrl.href, { waitUntil: "domcontentloaded" });
          await rf.locator(".historyWrap").waitFor();
          await assertRailCompletelyHidden(rf, `${label} turns=${turns} hides all rail elements`);
        }
      } finally {
        await roomPage.close();
      }
      const touchCtx = await browser.newContext({ hasTouch: true, viewport: { width: 1440, height: 900 } });
      const touchPage = await touchCtx.newPage();
      touchPage.setDefaultTimeout(9000);
      try {
        await touchPage.addInitScript(() => {
          const orig = window.matchMedia.bind(window);
          window.matchMedia = q => q.includes("pointer: coarse") ? { matches: true, media: q, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} } : orig(q);
        });
        const touchUrl = new URL(url);
        touchUrl.searchParams.set("screen", "action949");
        touchUrl.searchParams.set("platform", "mac");
        touchUrl.searchParams.set("size", "1440x900");
        touchUrl.searchParams.set("layout", "b");
        touchUrl.searchParams.set("room", "1");
        await touchPage.goto(touchUrl.href, { waitUntil: "domcontentloaded" });
        const tf = currentPreview(touchPage);
        await tf.locator(".historyWrap").waitFor();
        await assertRailCompletelyHidden(tf, `${label} touch hides all rail elements`);
      } finally {
        await touchCtx.close();
      }
      const compactUrl = new URL(url);
      compactUrl.searchParams.set("platform", "web");
      compactUrl.searchParams.set("size", "500x288");
      compactUrl.searchParams.set("layout", "b");
      const compactPage = await context.newPage();
      compactPage.setDefaultTimeout(9000);
      try {
        await compactPage.goto(compactUrl.href, { waitUntil: "domcontentloaded" });
        const cf = currentPreview(compactPage);
        await cf.locator(".historyWrap").waitFor();
        await assertRailCompletelyHidden(cf, `${label} web 500x288 hides all rail elements`);
        const cCompose = cf.getByLabel("메시지", { exact: true });
        const draft2 = "우선순위가 궁금합니다.\n두 번째 줄도 유지해 주세요.";
        await cCompose.fill(draft2);
        const cLog = cf.locator(".historyLog");
        await cLog.evaluate(el => { el.scrollTop = el.scrollHeight; });
        const metrics = await cLog.evaluate(el => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r({
          ch: el.clientHeight,
          sh: el.scrollHeight,
          st: el.scrollTop,
          overflowX: document.documentElement.scrollWidth > innerWidth + 1,
          tabsOk: [...document.querySelectorAll(".phonetabs button")].length === 3 && [...document.querySelectorAll(".phonetabs button")].every(b => b.getBoundingClientRect().height >= 48),
          writing: document.activeElement === document.querySelector(".phonewrite textarea") && !document.querySelector(".activityRow")?.getClientRects().length,
          sendOk: !!document.querySelector('.phonewrite button[aria-label="보내기"]')?.getBoundingClientRect().height,
        })))));
        assert.ok(metrics.ch >= 50, `${label} 500x288 ch=${metrics.ch}`);
        assert.ok(Math.abs(metrics.st + metrics.ch - metrics.sh) <= 2, label);
        assert.equal(metrics.overflowX, false, label);
        assert.ok(metrics.tabsOk && metrics.writing && metrics.sendOk, label);
        await cCompose.blur();
        await cf.locator(".activityRow .mirDock").waitFor();
        const targets = await cf.locator(".activityRow .mirDock button").evaluateAll(buttons => buttons.map(b => b.getBoundingClientRect().height));
        assert.ok(targets.length >= 2 && targets.every(h => h >= 44), label);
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
      for (const [sentence, expectedTime, expectedTitle] of [
        ["매일 저녁 7시 정산", "19:00", "정산"],
        ["매일 밤 11시 정산", "23:00", "정산"],
        ["매일 오후 3시 반 정산", "15:30", "정산"],
      ]) {
        await frame.getByTestId("routine-say-input").fill(sentence);
        await frame.getByTestId("routine-say-fill").click();
        await frame.getByText("아래 칸을 채웠어요. 확인한 뒤 추가하세요.", { exact: true }).waitFor();
        assert.equal(await frame.getByTestId("routine-time-input").inputValue(), expectedTime, `${label} ${sentence}`);
        assert.equal(await frame.getByTestId("routine-title-input").inputValue(), expectedTitle, `${label} ${sentence}`);
      }
      for (const ambig of ["매일 밤 12시 정산", "매일 새벽 12시 정산"]) {
        await frame.getByTestId("routine-say-input").fill(ambig);
        await frame.getByTestId("routine-say-fill").click();
        await frame.getByText(/시각 표현이 모호해요/).waitFor();
        assert.equal(await frame.getByTestId("routine-time-input").inputValue(), "", `${label} ${ambig}`);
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
      await frame.getByTestId("routine-timezone-select").selectOption("Asia/Seoul");
      assert.equal(await frame.getByTestId("routine-dst-note").count(), 0, `${label} Seoul DST hidden`);
      await frame.getByTestId("routine-timezone-select").selectOption("Asia/Kolkata");
      assert.equal(await frame.getByTestId("routine-dst-note").count(), 0, `${label} Kolkata DST hidden`);
      await frame.getByTestId("routine-time-input").fill("09:00");
      const kolkataPreview = await frame.getByTestId("routine-next-runs-preview").innerText();
      assert.ok(kolkataPreview.includes("03:30 UTC"), `${label} Kolkata UTC: ${kolkataPreview}`);
      await frame.getByTestId("routine-timezone-select").selectOption("America/New_York");
      const dstNote = await frame.getByTestId("routine-dst-note").innerText();
      assert.ok(dstNote.includes("2026-03-08 02:30 → 03:00") && dstNote.includes("2026-11-01 01:30 EDT · 05:30 UTC"), `${label} DST note: ${dstNote}`);
      await dom.fill("14");
      await frame.getByTestId("routine-time-input").fill("02:30");
      const movedDst = await frame.getByTestId("routine-next-runs-preview").innerText();
      assert.ok(movedDst.includes("1. 14.") && movedDst.includes("2. 14.") && movedDst.includes("3. 14.") && movedDst.includes("03:00") && movedDst.includes("전환 직후 조정"), `${label} DST: ${movedDst}`);
      const calcChecks = await frame.locator("body").evaluate(() => ({
        gap: naraNextRunsV2({ mode: "daily", time: "02:30", timezone: "America/New_York", timezoneRule: "local" }, Date.parse("2026-03-08T00:00:00Z")),
        overlap: naraNextRunsV2({ mode: "daily", time: "01:30", timezone: "America/New_York", timezoneRule: "local" }, Date.parse("2026-11-01T00:00:00Z")),
        cronGap: naraNextRunsV2({ mode: "cron", cron: "30 2 8 3 *", timezone: "America/New_York", timezoneRule: "local" }, Date.parse("2026-03-07T00:00:00Z")),
        cronOverlap: naraNextRunsV2({ mode: "cron", cron: "30 1 1 11 *", timezone: "America/New_York", timezoneRule: "local" }, Date.parse("2026-10-31T00:00:00Z")),
        kolkata: naraNextRunsV2({ mode: "daily", time: "09:00", timezone: "Asia/Kolkata", timezoneRule: "local" }, Date.parse("2026-07-15T00:00:00Z")),
        unknown: naraNextRunsV2({ mode: "daily", time: "09:00", timezone: "Mars/Olympus", timezoneRule: "local" }, Date.parse("2026-07-15T00:00:00Z")),
      }));
      assert.ok(calcChecks.gap.runs[0].includes("03:00") && calcChecks.gap.runs[0].includes("07:00 UTC") && calcChecks.gap.runs[0].includes("전환 직후 조정"), `${label} gap`);
      assert.ok(calcChecks.overlap.runs[0].includes("01:30") && calcChecks.overlap.runs[0].includes("EDT") && calcChecks.overlap.runs[0].includes("05:30 UTC") && calcChecks.overlap.runs[0].includes("반복 시각 첫 1회"), `${label} overlap`);
      assert.equal(calcChecks.overlap.runs.filter(r => r.includes("11. 1.")).length, 1, `${label} overlap single run`);
      assert.ok(calcChecks.cronGap.runs[0].includes("03:00") && calcChecks.cronGap.runs[0].includes("07:00 UTC") && calcChecks.cronGap.runs[0].includes("전환 직후 조정"), `${label} cronGap`);
      assert.ok(calcChecks.cronOverlap.runs[0].includes("01:30") && calcChecks.cronOverlap.runs[0].includes("EDT") && calcChecks.cronOverlap.runs[0].includes("05:30 UTC") && calcChecks.cronOverlap.runs[0].includes("반복 시각 첫 1회"), `${label} cronOverlap`);
      assert.equal(calcChecks.cronOverlap.runs.filter(r => r.includes("11. 1. (일)")).length, 1, `${label} cronOverlap single run`);
      assert.ok(calcChecks.kolkata.runs[0].includes("09:00") && calcChecks.kolkata.runs[0].includes("03:30 UTC"), `${label} kolkata`);
      assert.equal(calcChecks.unknown.error, "알 수 없는 시간대입니다. 목록에서 지역을 선택해 주세요.", `${label} unknown tz`);
      await frame.getByTestId("routine-mode-select").selectOption("cron");
      await frame.getByTestId("routine-custom-cron-input").fill("invalid");
      await frame.getByTestId("routine-next-runs-preview").getByText("표현식을 확인해 주세요", { exact: true }).waitFor();
    } else if (target === "action583") {
      actionChecks.action583++;
      await frame.getByTestId("routine-save-btn").click();
      await frame.getByText("스케줄 이름을 입력해 주세요.", { exact: true }).waitFor();
      await frame.getByRole("button", { name: "취소", exact: true }).click();
      await frame.getByTestId("routine-detail-btn-rt-1").click();
      assert.equal(await frame.getByTestId("routine-detail-timezone-rule").innerText(), "기존 규칙", `${label} rt-1 legacy preserved`);
      await frame.getByTestId("routine-detail-panel").getByRole("button", { name: "편집", exact: true }).click();
      await frame.getByTestId("routine-timezone-select").selectOption("America/New_York");
      assert.equal(await frame.getByTestId("routine-dst-note").count(), 0, `${label} legacy hides DST note`);
      await frame.getByRole("button", { name: "취소", exact: true }).click();
      await frame.getByTestId("routine-detail-btn-rt-1").click();
      await frame.getByTestId("routine-detail-panel").getByRole("button", { name: "편집", exact: true }).click();
      await frame.getByTestId("routine-timezone-rule-select").selectOption("local");
      await frame.getByTestId("routine-save-btn").click();
      await frame.getByTestId("routine-save-btn").waitFor({ state: "detached" });
      await frame.getByTestId("routine-detail-btn-rt-1").click();
      assert.equal(await frame.getByTestId("routine-detail-timezone-rule").innerText(), "지역 시간대", `${label} rt-1 explicit switch`);
      await frame.getByTestId("routine-detail-panel").getByRole("button", { name: "편집", exact: true }).click();
      await frame.getByTestId("routine-timezone-rule-select").selectOption("legacy");
      await frame.getByTestId("routine-save-btn").click();
      await frame.getByTestId("routine-save-btn").waitFor({ state: "detached" });
      await frame.getByTestId("routine-detail-btn-rt-1").click();
      assert.equal(await frame.getByTestId("routine-detail-timezone-rule").innerText(), "기존 규칙", `${label} rt-1 explicit revert`);
    }
    const selector = steps?.length && !target.startsWith("answer") ? '[data-detail="' + target.slice(6) + '"]'
      : target === "action855" ? '[data-part="check-result"][data-case="passed"]'
      : target.startsWith("action") ? '[data-flow="' + target.slice(6) + '"]' : target.startsWith("onboard") ? ".npg" : ".stage,.phone";
    const gallery = galleryScreens.find(([key]) => key === target);
    const content = gallery ? frame.getByTestId(gallery[3]) : frame.locator(settingsRoots.get(target) ?? selector).first();
    await content.waitFor().catch(error => {
      throw new Error([label, target, theme, error.message].join(" · "), { cause: error });
    });
    const rendered = await content.evaluate(el => ({
      light: document.documentElement.classList.contains("light"),
      text: Boolean(el.innerText.trim()),
      fits: document.documentElement.scrollWidth <= innerWidth + 1,
    }));
    assert.equal(rendered.light, theme === "light", label);
    assert.ok(rendered.text, label);
    assert.ok(rendered.fits, label);
    if (target === "action855") {
      assert.equal(await frame.locator('[data-part="check-result"]').count(), 1, label);
      assert.equal(await content.locator("[data-result]").innerText(), "검사 명령 통과", label);
      assert.equal(await content.locator('[data-part="behavior-check"]').innerText(), "동작 확인 안 됨", label);
    }
    if (target === "action68" || target === "action481") {
      const shortcuts = target === "action68";
      const dialog = frame.getByRole("dialog", { name: shortcuts ? "키보드 단축키" : "대화 보관", exact: true });
      const dismiss = shortcuts ? dialog.getByTestId("shortcuts-dialog-close-btn") : dialog.getByRole("button", { name: "취소" });
      const surface = await dialog.evaluate(node => {
        const style = getComputedStyle(node);
        const outer = node.closest("dialog");
        return {
          border: style.borderTopWidth,
          ring: outer && getComputedStyle(outer).boxShadow.includes("0px 0px 0px 1px"),
          divider: outer && getComputedStyle(outer.querySelector(".modalhead")).borderBottomWidth,
        };
      });
      assert.deepEqual(surface, { border: "0px", ring: false, divider: "0px" }, label);
      const style = await dismiss.evaluate(node => {
        const css = getComputedStyle(node);
        return { border: css.borderTopWidth, background: css.backgroundColor, size: Math.min(node.offsetWidth, node.offsetHeight) };
      });
      if (shortcuts) {
        assert.equal(style.background, "rgba(0, 0, 0, 0)", label);
        assert.equal(style.border, "0px", label);
        assert.ok(style.size >= 44, label);
      } else {
        assert.ok(parseFloat(style.border) > 0, label);
        const confirm = dialog.locator("button.primary");
        await dismiss.focus();
        await dismiss.press("Tab");
        assert.ok(await confirm.evaluate(node => node === document.activeElement), label);
        await confirm.press("Shift+Tab");
        assert.ok(await dismiss.evaluate(node => node === document.activeElement), label);
      }
      await dismiss.focus();
      assert.ok(await dismiss.evaluate(node => node.matches(":focus-visible")), label);
      await dismiss.press("Enter");
      await dialog.waitFor({ state: "hidden" });
    }
    assert.ok(await frame.locator(".netline:visible").count() <= 1, label);
  };
  const runPendingQueue = async (pending, actionChecks, onItemDone) => {
    const workers = Math.min(Math.max(1, availableParallelism() - 2), 6, pending.length);
    let failure;
    const worker = async () => {
      const page = await context.newPage();
      page.setDefaultTimeout(9000);
      try {
        while (pending.length && !failure) {
          const item = pending.shift();
          if (item.target === "action582") {
            const calendar = await browser.newPage({ offline: true, viewport: page.viewportSize() });
            try {
              calendar.setDefaultTimeout(9000);
              calendar.on("pageerror", error => errors.push(error.message));
              await calendar.clock.setFixedTime(new Date("2026-12-29T06:00:00Z"));
              await verifyPendingItem(calendar, actionChecks, item);
            } finally {
              await calendar.close();
            }
          } else {
            await verifyPendingItem(page, actionChecks, item);
          }
          if (onItemDone) onItemDone(item);
        }
      } catch (error) {
        if (!failure) failure = error;
      } finally {
        await page.close();
      }
    };
    await Promise.all(Array.from({ length: workers }, worker));
    if (failure) throw failure;
  };
  const verifyFeatureMapLinks = async (entries, checkFilter = false) => {
    const target = new URL("Nara-설정-비교.html", catalog);
    const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
    page.on("pageerror", error => errors.push(error.message));
    try {
      for (const [screen, platform, key, expectedTitle, returnScreen] of entries) {
        const expectedRow = documentLines[key];
        const url = new URL(target);
        url.search = new URLSearchParams({ screen, platform, layout: "b", theme: "dark" }).toString();
        await page.goto(url.href);
        const link = page.locator("#featureMap");
        await link.waitFor();
        const href = new URL(await link.getAttribute("href"), url);
        assert.equal(href.searchParams.get("row"), String(expectedRow), `${screen}@${platform} #featureMap row`);
        await link.click();
        await page.waitForURL(u => u.pathname === catalog.pathname && u.searchParams.get("row") === String(expectedRow));
        const articles = page.locator("article");
        assert.equal(await articles.count(), 1, `${screen}@${platform} ?row=${expectedRow} must show exactly 1 card`);
        const text = await articles.first().innerText();
        assert.ok(text.includes(`${expectedRow}행`) && text.includes(expectedTitle), `${screen}@${platform} row=${expectedRow} title mismatch: ${text.slice(0, 80)}`);
        const back = articles.first().getByRole("link", { name: "동작 열기 ↗" });
        await back.click();
        await page.waitForURL(u => u.pathname === target.pathname && u.searchParams.get("screen") === returnScreen);
        assert.equal(await page.locator("#screen").inputValue(), returnScreen, `${screen}@${platform} return screen`);
      }
      if (checkFilter) {
        await page.goto(catalog.href);
        await page.locator("#tabs").getByText("피처맵", { exact: true }).click();
        const desc = await page.locator("#desc").innerText();
        const rows = await page.evaluate(() => map.map(row => [row[0], row[5], row[7]]));
        const linked = rows.filter(([, , href]) => href).length;
        const numbers = rows.map(([title]) => Number(title.match(/ · (\d+)행$/)?.[1]));
        assert.equal(new Set(numbers).size, rows.length, "피처맵 행 중복");
        for (const number of numbers) assert.ok(source[number-1]?.startsWith("|"), "문서에서 찾을 수 없는 행 " + number);
        const rendered = await page.evaluate(() => {
          const result = [];
          const next = () => document.querySelector("#pager button:last-child");
          do {
            for (const article of document.querySelectorAll("#grid article")) {
              const action = [...article.querySelectorAll("a")].find(a => a.textContent === "동작 열기 ↗");
              result.push([article.querySelector("h2")?.innerText, Boolean(action)]);
            }
            if (!next() || next().disabled) break;
            next().click();
          } while (result.length <= map.length);
          return result;
        });
        assert.equal(rendered.length, rows.length, "피처맵 목록과 원본");
        assert.equal(rendered.filter(row => row[1]).length, linked, "동작 링크 개수");
        assert.ok(desc.startsWith(`${rows.length}행 중 ${linked}행에 시안을 연결했습니다.`), "피처맵 설명과 동작 링크 개수");
        for (const state of new Set(rows.map(row => row[1]))) {
          const count = rows.filter(row => row[1] === state).length;
          assert.ok(desc.includes(state + " " + count + "행"), "피처맵 분류와 설명 " + state);
        }
        await page.locator("#q").fill("봇 메뉴");
        assert.ok(await page.locator("article").count() >= 1, "normal text filter works");
        assert.ok((await page.locator("article").first().innerText()).includes("봇 메뉴"));
      }
    } finally {
      await page.close();
    }
  };
  const verifyMenus = async () => {
    const target = new URL("Nara-설정-비교.html", catalog);
    const menuSpecs = [
      ["menuBot", "bot", "trigger-bot", true],
      ["menuThread", "thread", "trigger-thread", true],
      ["menuProject", "project", "trigger-project", true],
      ["menuMessage", "message", "trigger-message", false],
    ];
    const sizeMatrix = [
      ["mac", null, "b", "400x380"],
      ["mac", null, "b", "1440x900"],
      ["mac", null, "b", "1920x1080"],
      ["web", null, "b", "500x288"],
      ["web", null, "b", "1440x900"],
      ["web", null, "b", "1920x1080"],
      ["phone", "web", "b", "320x480"],
      ["phone", "web", "b", "568x320"],
      ["phone", null, "a", "320x480"],
    ];
    let checks = 0;
    for (const [platform, device, layout, size] of sizeMatrix) {
      for (const theme of themes) {
        const fpUrl = new URL(target);
        const fpQ = { platform, layout, screen: "firstProject", size, theme };
        if (device) fpQ.device = device;
        fpUrl.search = new URLSearchParams(fpQ).toString();
        await index.goto(fpUrl.href);
        const fpFrame = currentPreview(index);
        await fpFrame.locator("[data-testid=first-project-empty]").waitFor();
        const fpCheck = await fpFrame.locator("body").evaluate(() => {
          const side = document.querySelector("[data-testid=sidebar-add-project]").parentElement;
          const center = document.querySelector("[data-testid=first-project-empty]");
          const sideBtns = [side.textContent.trim(), ...[...side.querySelectorAll("button")].map(b => b.title)];
          const centerText = center.innerText;
          return {
            sideBtns,
            hasTitle: centerText.includes("첫 프로젝트를 추가하세요"),
            hasBody: centerText.includes("프로젝트마다 대화와 작업이 따로 모여요."),
            hasAdd: centerText.includes("프로젝트 추가"),
            hasSkip: centerText.includes("프로젝트 없이 시작"),
            overflowX: document.documentElement.scrollWidth > innerWidth + 1,
          };
        });
        assert.deepEqual(fpCheck, {
          sideBtns: ["프로젝트", "프로젝트 추가"],
          hasTitle: true,
          hasBody: true,
          hasAdd: true,
          hasSkip: true,
          overflowX: false,
        }, `firstProject ${platform}/${device || "-"}/${layout} ${size} ${theme}`);
        checks++;
      }
    }
    for (const [screen, kind, triggerId, hasDestructive] of menuSpecs) {
      for (const [platform, device, layout, size] of sizeMatrix) {
        for (const theme of themes) {
          const url = new URL(target);
          const q = { platform, layout, screen, size, theme };
          if (device) q.device = device;
          url.search = new URLSearchParams(q).toString();
          await index.goto(url.href);
          const frame = index.frameLocator("iframe");
          const menuLoc = frame.locator(`[data-testid=popup-menu-${kind}]`);
          await menuLoc.waitFor();
          const m = await frame.locator("body").evaluate((_, [k, isPhone, isAndroid]) => {
            const menu = document.querySelector(`[data-testid=popup-menu-${k}]`);
            const mr = menu.getBoundingClientRect();
            const items = [...menu.querySelectorAll(".naraPopupItem")];
            const firstLeft = items[0]?.getBoundingClientRect().left ?? 0;
            const aligned = items.every(el => Math.abs(el.getBoundingClientRect().left - firstLeft) <= 1);
            const noIcons = menu.querySelectorAll("svg, img").length === 0;
            const minH = isAndroid ? 48 : isPhone ? 44 : 28;
            const rowHeightsOk = items.every(el => el.getBoundingClientRect().height >= minH - 0.5);
            const fontOk = items.every(el => parseFloat(getComputedStyle(el).fontSize) === 14);
            const labels = items.map(el => el.textContent.trim());
            const lastItem = items.at(-1);
            const lastDestructive = lastItem?.dataset?.destructive === "true";
            const sideBadge = document.querySelector("[data-part=bot-status]")?.textContent?.trim() || "";
            return {
              inBounds: mr.left >= 0 && mr.top >= 0 && mr.right <= innerWidth + 1 && mr.bottom <= innerHeight + 1,
              aligned,
              noIcons,
              rowHeightsOk,
              fontOk,
              labels,
              lastDestructive,
              hasHeader: Boolean(menu.querySelector("h1, h2, h3, header")),
              sideBadge,
              overflowX: document.documentElement.scrollWidth > innerWidth + 1,
            };
          }, [kind, platform === "phone", platform === "phone" && layout === "a"]);
          const tag = `${screen} ${platform}/${device || "-"}/${layout} ${size} ${theme}`;
          assert.equal(m.inBounds, true, `${tag} inBounds`);
          assert.equal(m.aligned, true, `${tag} aligned`);
          assert.equal(m.noIcons, true, `${tag} noIcons`);
          assert.equal(m.rowHeightsOk, true, `${tag} rowHeights`);
          assert.equal(m.fontOk, true, `${tag} font14`);
          assert.equal(m.hasHeader, false, `${tag} noHeader`);
          assert.equal(m.overflowX, false, `${tag} overflowX`);
          assert.equal(m.sideBadge, kind === "bot" ? "멈춤" : "", `${tag} stopped badge`);
          if (hasDestructive) assert.equal(m.lastDestructive, true, `${tag} destructive bottom`);
          if (kind === "bot") {
            assert.equal(m.labels.some(t => t.includes("멈추기") || t.includes("다시 켜기")), false, `${tag} no legacy pause label in bot menu`);
            for (const req of ["대화 열기", "봇 ID 복사", "매번 확인", "위험할 때만 확인", "바로 실행", "봇 설정", "봇 삭제"]) {
              assert.equal(m.labels.some(t => t.includes(req)), true, `${tag} bot menu has ${req}`);
            }
            assert.equal(m.labels.some(t => t.includes("봇 재개") || t.includes("봇 일시 정지")), true, `${tag} bot menu has pause/resume`);
          }
          await index.keyboard.press("ArrowDown");
          await index.keyboard.press("ArrowUp");
          await index.keyboard.press("Escape");
          await menuLoc.waitFor({ state: "detached" });
          const returnedFocus = await frame.locator(`[data-testid=${triggerId}]`).evaluate(el => document.activeElement === el);
          assert.equal(returnedFocus, true, `${tag} esc focus return`);
          if (size === "1440x900" && theme === "dark" && platform === "mac") {
            await frame.locator(`[data-testid=${triggerId}]`).click();
            await menuLoc.waitFor();
            await frame.locator(".naraPopupBackdrop").click({ position: { x: 10, y: 10 } });
            await menuLoc.waitFor({ state: "detached" });
            assert.equal(await frame.locator(`[data-testid=${triggerId}]`).evaluate(el => document.activeElement === el), true, `${tag} outside focus return`);
            await frame.locator(`[data-testid=${triggerId}]`).click();
            await menuLoc.waitFor();
            await index.keyboard.press("ArrowDown");
            await index.keyboard.press("Enter");
            await menuLoc.waitFor({ state: "detached" });
            if (kind === "message") await frame.locator(".naraSideChatPanel").waitFor();
            else if (kind === "bot") await frame.locator(".naraPopupStatus").filter({hasText:/복사/}).waitFor();
            else if(kind==="thread")await frame.locator('.pinarea [data-testid="trigger-thread"]').waitFor();
            else assert.equal(await frame.locator('.sidebar .project').nth(1).getAttribute('data-target-id'),"project-0",`${tag} project moved`);
            if (kind === "bot") {
              const roUrl = new URL(url);
              roUrl.searchParams.set("readOnly", "1");
              await index.goto(roUrl.href);
              const roFrame = index.frameLocator("iframe");
              const roMenu = roFrame.locator(`[data-testid=popup-menu-${kind}]`);
              await roMenu.waitFor();
              for (const id of ["mode-always", "mode-risky", "mode-direct", "bot-toggle-pause", "bot-delete"]) {
                assert.equal(await roFrame.locator(`[data-item-id=${id}]`).isDisabled(), true, `${tag} readOnly disables ${id}`);
              }
              for (const id of ["bot-open", "bot-copy-id", "bot-settings"]) {
                assert.equal(await roFrame.locator(`[data-item-id=${id}]`).isDisabled(), false, `${tag} readOnly allows ${id}`);
              }
              await index.keyboard.press("Escape");
              await roMenu.waitFor({ state: "detached" });
              assert.equal(await roFrame.locator(`[data-testid=${triggerId}]`).evaluate(el => document.activeElement === el), true, `${tag} readOnly esc focus return`);
              await index.goto(url.href);
              await menuLoc.waitFor();
              await frame.locator("[data-item-id=mode-risky]").click();
              await menuLoc.waitFor({ state: "detached" });
              await frame.locator(`[data-testid=${triggerId}]`).click();
              await menuLoc.waitFor();
              await frame.locator("[data-item-id=bot-delete]").click();
              const confirmBox = frame.getByTestId("action579-archive-confirm");
              await confirmBox.waitFor();
              const dt = await confirmBox.innerText();
              assert.match(dt, /한결을 삭제할까요\?/);
              assert.match(dt, /대화와 기억은 남아요/);
              assert.equal(/DELETE|archived|TURN_ACTIVE|ROUTING|denied|estop/.test(dt), false, `${tag} no jargon in routed confirm`);
              assert.equal(await frame.getByTestId("inspector-toggle-bot-state").innerText(), "봇 재개", `${tag} routed preserves paused state`);
              assert.equal(await frame.getByTestId("inspector-archive-bot").innerText(), "봇 삭제", `${tag} unified delete label`);
              await frame.getByTestId("action579-archive-cancel").click();
              await confirmBox.waitFor({ state: "detached" });
              assert.equal(await frame.getByTestId("toggle-inspector-btn").evaluate(el => document.activeElement === el), true, `${tag} cancel restores focus`);
              await frame.getByTestId("toggle-inspector-btn").click();
              await frame.getByTestId("popup-menu-bot").waitFor();
              assert.equal(await frame.locator("[data-item-id=mode-risky]").getAttribute("aria-checked"), "true", `${tag} routed preserves approval mode`);
              await frame.locator("[data-item-id=bot-settings]").click();
              await frame.getByTestId("popup-menu-bot").waitFor({ state: "detached" });
              assert.equal(await frame.getByTestId("inspector-archive-bot").count(), 1, `${tag} settings stays open`);
              const roDirect = new URL(target);
              roDirect.search = new URLSearchParams({ platform, layout, screen: "action579", size, theme, readOnly: "1", botConfirm: "delete" }).toString();
              await index.goto(roDirect.href);
              const roDirectFrame = index.frameLocator("iframe");
              await roDirectFrame.getByTestId("toggle-inspector-btn").waitFor();
              assert.equal(await roDirectFrame.getByTestId("action579-archive-confirm").count(), 0, `${tag} readOnly blocks direct confirm`);
              const roPauseDirect = new URL(target);
              roPauseDirect.search = new URLSearchParams({ platform, layout, screen: "action579", size, theme, readOnly: "1", botConfirm: "pause" }).toString();
              await index.goto(roPauseDirect.href);
              await roDirectFrame.getByTestId("toggle-inspector-btn").waitFor();
              assert.equal(await roDirectFrame.getByTestId("action579-pause-confirm").count(), 0, `${tag} readOnly blocks direct pause confirm`);
              const pauseMenuUrl = new URL(url);
              pauseMenuUrl.searchParams.set("botPaused", "0");
              await index.goto(pauseMenuUrl.href);
              const pf = index.frameLocator("iframe");
              await pf.getByTestId("popup-menu-bot").waitFor();
              await pf.locator("[data-item-id=bot-toggle-pause]").click();
              const pauseBox = pf.getByTestId("action579-pause-confirm");
              await pauseBox.waitFor();
              await pf.getByTestId("action579-pause-cancel").click();
              await pauseBox.waitFor({ state: "detached" });
              assert.equal(await pf.getByTestId("toggle-inspector-btn").evaluate(el => document.activeElement === el), true, `${tag} pause cancel restores focus`);
              const a822Rw = new URL(target);
              a822Rw.search = new URLSearchParams({ platform, layout, screen: "action822", size, theme }).toString();
              await index.goto(a822Rw.href);
              const a822RwFrame = index.frameLocator("iframe");
              await a822RwFrame.getByTestId("action822-more-btn").click();
              await a822RwFrame.getByTestId("popup-menu-bot").waitFor();
              await a822RwFrame.locator("[data-item-id=bot-toggle-pause]").click();
              const a822PauseBox = a822RwFrame.getByTestId("action822-pause-confirm");
              await a822PauseBox.waitFor();
              await a822RwFrame.getByTestId("action822-pause-cancel").click();
              await a822PauseBox.waitFor({ state: "detached" });
              assert.equal(await a822RwFrame.getByTestId("action822-more-btn").evaluate(el => document.activeElement === el), true, `${tag} action822 pause cancel restores focus`);
              await a822RwFrame.getByTestId("action822-more-btn").click();
              await a822RwFrame.locator("[data-item-id=bot-toggle-pause]").click();
              await a822PauseBox.waitFor();
              await a822RwFrame.getByTestId("action822-more-btn").click();
              await a822RwFrame.locator("[data-item-id=bot-delete]").click();
              await a822RwFrame.getByTestId("action822-archive-confirm").waitFor();
              assert.equal(await a822PauseBox.count(), 0, tag);
              await a822RwFrame.getByTestId("action822-archive-submit").click();
              await a822RwFrame.getByTestId("action822-bot-state").filter({ hasText: "보관됨" }).waitFor();
              const a822Ro = new URL(target);
              a822Ro.search = new URLSearchParams({ platform, layout, screen: "action822", size, theme, readOnly: "1" }).toString();
              await index.goto(a822Ro.href);
              const a822Frame = currentPreview(index);
              await a822Frame.getByTestId("action822-more-btn").click();
              await a822Frame.getByTestId("popup-menu-bot").waitFor();
              for (const id of ["mode-always", "mode-risky", "mode-direct", "bot-toggle-pause", "bot-clone", "bot-workdirs", "bot-delete"]) {
                assert.equal(await a822Frame.locator(`[data-item-id=${id}]`).isDisabled(), true, `${tag} action822 readOnly disables ${id}`);
              }
            }
          }
          checks++;
        }
      }
    }
    for (const screen of ["action205", "action580", "action581", "action582", "action583", "action695"]) {
      const url = new URL("index.html", import.meta.url);
      url.search = new URLSearchParams({ screen, platform: "mac", layout: "b", size: "1440x900", theme: "dark", readOnly: "1" });
      await index.goto(url.href);
      for (const theme of ["light", "dark"]) {
        await index.selectOption("#theme", theme);
        const frame = index.frameLocator("iframe");
        await frame.getByTestId("toggle-inspector-btn").click();
        for (const id of ["bot-toggle-pause", "bot-delete"]) {
          assert.equal(await frame.locator(`[data-item-id=${id}]`).isDisabled(), true, `${screen} ${theme} readOnly ${id}`);
        }
        assert.equal(await frame.locator("[data-item-id=bot-settings]").isEnabled(), true, `${screen} ${theme} settings`);
        checks++;
      }
    }
    await verifyFeatureMapLinks([
      ["menuBot", "mac", 1006, "봇 메뉴", "menuBot"],
      ["menuThread", "mac", 1007, "대화 메뉴", "menuThread"],
      ["menuProject", "mac", 1008, "프로젝트 메뉴", "menuProject"],
      ["menuMessage", "mac", 1009, "메시지 메뉴", "menuMessage"],
      ["firstProject", "mac", 1010, "첫 프로젝트 안내", "firstProject"],
    ], true);
    return checks;
  };
  const verifyGallery = async () => {
    const target = new URL("Nara-설정-비교.html", catalog);
    let checks = 0;
    const menuPage = await context.newPage();
    try {
      for (const [plat, extra] of [["mac", {}], ["web", {}], ["phone", {}], ["phone", { device: "web" }]]) {
        const u = new URL(target);
        u.search = new URLSearchParams({ platform: plat, layout: "b", screen: plat === "phone" ? "paired" : "chat", ...extra }).toString();
        await menuPage.goto(u.href);
        const options = await menuPage.locator("#screen option").evaluateAll(els => els.map(e => e.value));
        for (const [k] of galleryScreens) {
          assert.equal(options.includes(k), plat === "mac", `${plat}${extra.device || ""} menu ${k}`);
        }
        checks++;
      }
      for (const [k] of galleryScreens) {
        await menuPage.setViewportSize({ width: 400, height: 380 });
        await menuPage.goto(new URL(`index.html?screen=${k}&dev=iPhone`, catalog).href);
        await menuPage.waitForURL(u => u.pathname === target.pathname && u.searchParams.get("screen") === k && u.searchParams.get("platform") === "mac");
        assert.equal(await menuPage.locator("#screen").inputValue(), k, `index route ${k}`);
        checks++;
      }
    } finally {
      await menuPage.close();
    }
    let autoChromeOffset = null;
    const openGallery = async (page, screen, w, h, theme, extra = {}) => {
      const useAuto = !(w === 400 && h === 380);
      if (useAuto) {
        if (!autoChromeOffset) {
          await page.setViewportSize({ width: w + 120, height: h + 160 });
          const initUrl = new URL(target);
          initUrl.search = new URLSearchParams({ platform: "mac", layout: "b", screen, theme, size: "auto", ...extra }).toString();
          await page.goto(initUrl.href);
          const f0 = page.frameLocator("iframe");
          const sz0 = await f0.locator("body").evaluate(() => ({ iw: window.innerWidth, ih: window.innerHeight }));
          autoChromeOffset = { dx: (w + 120) - sz0.iw, dy: (h + 160) - sz0.ih };
        }
        await page.setViewportSize({ width: w + autoChromeOffset.dx, height: h + autoChromeOffset.dy });
      } else {
        await page.setViewportSize({ width: 600, height: 560 });
      }
      const u = new URL(target);
      u.search = new URLSearchParams({ platform: "mac", layout: "b", screen, theme, size: useAuto ? "auto" : `${w}x${h}`, ...extra }).toString();
      await page.goto(u.href);
      const frame = page.frameLocator("iframe");
      await frame.locator("body").waitFor({ state: "attached" });
      const real = await frame.locator("body").evaluate(() => ({ iw: window.innerWidth, ih: window.innerHeight }));
      assert.equal(real.iw, w, `${screen} real innerWidth=${real.iw} expected=${w}`);
      assert.equal(real.ih, h, `${screen} real innerHeight=${real.ih} expected=${h}`);
      return frame;
    };
    const checkScrollEnd = async (target, container, tag) => {
      const bounds = await target.evaluate((node, selector) => {
        const scroller = node.closest(selector);
        scroller.scrollTop = scroller.scrollHeight;
        const top = scroller.getBoundingClientRect().top + scroller.clientTop;
        const r = node.getBoundingClientRect();
        return {
          overflow: getComputedStyle(scroller).overflowY,
          offset: scroller.scrollTop,
          height: r.height,
          start: r.top - top,
          end: top + scroller.clientHeight - r.bottom,
        };
      }, container);
      assert.match(bounds.overflow, /^(auto|scroll)$/, tag);
      assert.ok(bounds.offset > 0 && bounds.height > 0 && bounds.start >= -1 && bounds.end >= -1, `${tag} end ${JSON.stringify(bounds)}`);
    };
    const p = await context.newPage();
    try {
      for (const theme of themes) {
        for (const [w, h] of [[1120, 720], [400, 380]]) {
          const tag = `swarm@${w}x${h}:${theme}`;
          const f = await openGallery(p, "gallerySwarm", w, h, theme);
          await f.getByTestId("swarm-batches-panel").waitFor();
          const m = await f.locator("body").evaluate(() => {
            const d = document.querySelector("[data-testid='swarm-batches-panel']");
            const sc = d.querySelector(".naraApprovalsScroll");
            const pane = d.parentElement;
            const head = document.querySelector(".titlebar");
            const comp = document.querySelector(".chat > .compose");
            const dr = d.getBoundingClientRect();
            const hr = head.getBoundingClientRect();
            const cr = comp.getBoundingClientRect();
            const btns = ["swarm-batch-approve", "swarm-batch-reject", "swarm-batch-revise"].map(id => {
              const r = document.querySelector(`[data-testid='${id}']`).getBoundingClientRect();
              return r.top >= dr.top - 1 && r.bottom <= cr.top + 1 && r.left >= dr.left - 1 && r.right <= dr.right + 1;
            });
            return {
              themeLight: document.documentElement.classList.contains("light"),
              oldLeft: document.body.innerText.includes("대화 검색 속도 개선"),
              docOx: document.documentElement.scrollWidth > window.innerWidth + 1,
              dockOx: d.scrollWidth > d.clientWidth + 1,
              dockH: dr.height,
              paneH: pane.getBoundingClientRect().height,
              hitHead: dr.top < hr.bottom - 1,
              hitComp: dr.bottom > cr.top + 1,
              btnsReachable: btns.every(Boolean),
              scrollH: sc.scrollHeight,
              clientH: sc.clientHeight,
            };
          });
          assert.equal(m.themeLight, theme === "light", `${tag} theme`);
          assert.equal(m.oldLeft, false, `${tag} old topic`);
          assert.equal(m.docOx, false, `${tag} doc overflow`);
          assert.equal(m.dockOx, false, `${tag} dock overflow`);
          assert.equal(m.hitHead, false, `${tag} hit head`);
          assert.equal(m.hitComp, false, `${tag} hit compose`);
          assert.equal(m.btnsReachable, true, `${tag} btns`);
          assert.ok(m.dockH <= m.paneH * 0.45 + 1, `${tag} fraction ${m.dockH}/${m.paneH}`);
          if (w === 400) {
            const command = f.getByTestId("swarm-slice-row-batch-demo-1").getByText("node docs/design/nara/check-feature-links.mjs focused menus");
            await checkScrollEnd(command, ".naraApprovalsScroll", tag);
          }
          checks++;
        }
        const sf = await openGallery(p, "gallerySwarm", 1120, 720, theme);
        await sf.getByTestId("swarm-batch-revise").focus();
        await p.keyboard.press("Enter");
        const reviseMsg = await sf.locator(".naraApprovalsStatus").innerText();
        assert.ok(!reviseMsg.includes("action97"), `swarm internal id leaked: ${reviseMsg}`);
        assert.match(reviseMsg, /계획 수정/);
        assert.equal(await sf.getByTestId("swarm-batch-revise").evaluate(el => document.activeElement === el), true, `swarm revise focus:${theme}`);
        await sf.getByTestId("swarm-batch-approve").focus();
        await p.keyboard.press("Enter");
        assert.match(await sf.getByTestId("swarm-batches-panel").innerText(), /실행 대기/);
        assert.equal(await sf.getByTestId("swarm-batch-refresh").evaluate(el => document.activeElement === el), true, `swarm approve focus:${theme}`);
        await p.keyboard.press("Enter");
        await sf.getByTestId("swarm-batch-reject").click();
        assert.match(await sf.getByTestId("swarm-batches-panel").innerText(), /거절됨/);
        assert.equal(await sf.getByTestId("swarm-batch-refresh").evaluate(el => document.activeElement === el), true, `swarm reject focus:${theme}`);
        await sf.locator(".sidebar button.conversation").filter({ hasText: "설정 화면 정리" }).click();
        assert.equal(await sf.getByTestId("swarm-batches-panel").count(), 0, `swarm switch cleanup:${theme}`);
        assert.equal(await sf.locator(".naraGalleryChat").count(), 0, `swarm chat class cleanup:${theme}`);
        assert.equal(await sf.locator(".sidebar").evaluate(el => el.innerText.includes("갤러리 검사 정리")), false, `swarm sidebar restored:${theme}`);
        await sf.locator(".sidebar button.conversation").first().click();
        await sf.getByTestId("swarm-batches-panel").waitFor();
        assert.match(await sf.getByTestId("swarm-batches-panel").innerText(), /거절됨/);
        checks++;

        for (const [w, h] of [[1120, 720], [400, 380]]) {
          const tag = `draft@${w}x${h}:${theme}`;
          const f = await openGallery(p, "galleryDraft", w, h, theme);
          await f.getByTestId("starter-overwrite-dialog").waitFor();
          const m = await f.locator("body").evaluate(() => {
            const dlg = document.querySelector("[data-testid='starter-overwrite-dialog']");
            const r = dlg.getBoundingClientRect();
            const btns = [...dlg.querySelectorAll(".naraGalleryActions button")].map(b => b.getBoundingClientRect());
            let overlap = false;
            for (let i = 0; i < btns.length; i++) {
              for (let j = i + 1; j < btns.length; j++) {
                if (Math.min(btns[i].right, btns[j].right) > Math.max(btns[i].left, btns[j].left) + 1 &&
                    Math.min(btns[i].bottom, btns[j].bottom) > Math.max(btns[i].top, btns[j].top) + 1) overlap = true;
              }
            }
            return {
              tagName: dlg.tagName,
              parentTag: dlg.parentElement?.tagName,
              isModal: dlg.open && dlg.matches(":modal"),
              themeLight: document.documentElement.classList.contains("light"),
              clip: r.left < -1 || r.top < -1 || r.right > window.innerWidth + 1 || r.bottom > window.innerHeight + 1,
              docOx: document.documentElement.scrollWidth > window.innerWidth + 1,
              chips: document.querySelectorAll("[data-testid='composer-attachment-chip']").length,
              overlap,
            };
          });
          assert.equal(m.tagName, "DIALOG", tag);
          assert.equal(m.parentTag, "BODY", `${tag} parent`);
          assert.equal(m.isModal, true, `${tag} modal`);
          assert.equal(m.themeLight, theme === "light", tag);
          assert.equal(m.clip, false, tag);
          assert.equal(m.docOx, false, tag);
          assert.equal(m.chips, 2, tag);
          assert.equal(m.overlap, false, tag);
          const draft = f.getByTestId("starter-overwrite-dialog");
          await draft.click({ position: { x: 6, y: 18 } });
          assert.equal(await draft.isVisible(), true, `${tag} inner padding`);
          if (w === 400) {
            await f.getByTestId("starter-overwrite-keep").click();
            await f.getByTestId("starter-overwrite-dialog").waitFor({ state: "hidden" });
            const hitTa = await f.locator("body").evaluate(() => {
              const ta = document.querySelector('.compose textarea[aria-label="메시지"]');
              const r = ta.getBoundingClientRect();
              const hit = document.elementFromPoint(r.left + Math.min(20, r.width / 2), r.top + Math.min(12, r.height / 2));
              return hit === ta || (hit && ta.contains(hit));
            });
            assert.equal(hitTa, true, `${tag} textarea visible after close`);
          }
          checks++;
        }
        const origDraft = "월말 정산 배치가 두 번 연속 지연됐어요. 재시도 정책을 정리해 주세요.";
        const starter = "아래 글을 더 읽기 쉽게 다듬어 주세요.";
        for (const [act, expected] of [
          ["escape", origDraft],
          ["cancel", origDraft],
          ["replace", starter],
          ["append", `${origDraft}\n\n${starter}`],
        ]) {
          const df = await openGallery(p, "galleryDraft", 1120, 720, theme);
          await df.getByTestId("starter-overwrite-dialog").waitFor();
          if (act === "escape") {
            await p.keyboard.press("Shift+Tab");
            const insideAfterTab = await df.locator("body").evaluate(() => {
              const dlg = document.querySelector("[data-testid='starter-overwrite-dialog']");
              return dlg.contains(document.activeElement);
            });
            assert.equal(insideAfterTab, true, `draft focus trap:${theme}`);
            await p.keyboard.press("Escape");
          } else {
            await df.locator(`[data-draft-action="${act}"]`).click();
          }
          await df.getByTestId("starter-overwrite-dialog").waitFor({ state: "hidden" });
          const res = await df.locator("body").evaluate(() => {
            const ta = document.querySelector('.compose textarea[aria-label="메시지"]');
            return { val: ta.value, focused: document.activeElement === ta, chips: document.querySelectorAll("[data-testid='composer-attachment-chip']").length };
          });
          assert.equal(res.val, expected, `draft:${act}:${theme}`);
          assert.equal(res.focused, true, `draft:${act}:${theme} focus`);
          assert.equal(res.chips, 2, `draft:${act}:${theme} chips`);
          if (act === "cancel") {
            await df.locator(".sidebar button.conversation").filter({ hasText: "설정 화면 정리" }).click();
            assert.equal(await df.getByTestId("composer-attachment-chip").count(), 0, `draft switch cleanup:${theme}`);
            await df.locator(".sidebar button").filter({ hasText: "새 대화" }).first().click();
            await df.getByTestId("composer-attachment-chip").first().waitFor();
            assert.equal(await df.locator("dialog[open][data-testid='starter-overwrite-dialog']").count(), 0, `draft stays resolved:${theme}`);
          }
          checks++;
        }

        for (const [w, h] of [[1120, 720], [400, 380]]) {
          const tag = `firstRun@${w}x${h}:${theme}`;
          const f = await openGallery(p, "galleryFirstRun", w, h, theme);
          await f.getByTestId("first-run-af-banner").waitFor();
          const m = await f.locator("body").evaluate(() => {
            const b = document.querySelector("[data-testid='first-run-af-banner'] .note0");
            const head = document.querySelector(".titlebar");
            return {
              themeLight: document.documentElement.classList.contains("light"),
              oldLeft: document.body.innerText.includes("대화 검색 속도 개선"),
              docOx: document.documentElement.scrollWidth > window.innerWidth + 1,
              btnCount: b.querySelectorAll("button").length,
              hitHead: b.getBoundingClientRect().top < head.getBoundingClientRect().bottom - 1,
              text: b.textContent,
            };
          });
          assert.equal(m.themeLight, theme === "light", `${tag} theme`);
          assert.equal(m.oldLeft, false, `${tag} old topic`);
          assert.equal(m.docOx, false, `${tag} doc overflow`);
          assert.equal(m.btnCount, 1, `${tag} btn count`);
          assert.equal(m.hitHead, false, `${tag} hit head`);
          assert.match(m.text, /확인할 항목 3개/, tag);
          await f.locator("[data-open-details]").click();
          const dlg = f.getByTestId("first-run-af-dialog");
          await dlg.waitFor();
          const dm = await dlg.evaluate(el => {
            const r = el.getBoundingClientRect();
            return {
              ox: el.scrollWidth > el.clientWidth + 1,
              clip: r.left < -1 || r.top < -1 || r.right > window.innerWidth + 1 || r.bottom > window.innerHeight + 1,
              initialFocus: document.activeElement === el.querySelector("[data-dismiss],[data-copy],[data-recheck]"),
            };
          });
          assert.equal(dm.ox, false, `${tag} dlg ox`);
          assert.equal(dm.clip, false, `${tag} dlg clip`);
          assert.equal(dm.initialFocus, true, `${tag} dlg focus`);
          if (w === 400) {
            await checkScrollEnd(dlg.locator("[data-recheck='scope']"), ".naraGalleryFirstRunBody", tag);
          }
          await p.keyboard.press("Escape");
          await dlg.waitFor({ state: "hidden" });
          assert.equal(await f.locator("[data-open-details]").evaluate(el => document.activeElement === el), true, `${tag} esc focus`);
          checks++;
        }
        const fd = await openGallery(p, "galleryFirstRun", 1120, 720, theme, { details: "1" });
        await fd.getByTestId("first-run-af-dialog").waitFor();
        await p.keyboard.press("Escape");
        await fd.getByTestId("first-run-af-dialog").waitFor({ state: "hidden" });
        checks++;

        const ff = await openGallery(p, "galleryFirstRun", 1120, 720, theme);
        await ff.locator("[data-open-details]").click();
        await ff.locator("body").evaluate(() => {
          Object.defineProperty(navigator, "clipboard", {
            configurable: true,
            value: { writeText: () => Promise.reject(new Error("denied")) },
          });
        });
        await ff.locator("dialog[open] [data-copy='path']").click();
        await ff.locator("dialog[open] [data-copy='path']").filter({ hasText: "복사 실패" }).waitFor();
        assert.equal(await ff.locator("dialog[open] [data-copy='path']").evaluate(el => document.activeElement === el), true, `firstRun copy fail focus:${theme}`);
        await ff.locator("body").evaluate(() => {
          Object.defineProperty(navigator, "clipboard", {
            configurable: true,
            value: { writeText: () => Promise.resolve() },
          });
        });
        await ff.locator("dialog[open] [data-copy='path']").click();
        await ff.locator("dialog[open] [data-copy='path']").filter({ hasText: "복사됨" }).waitFor();
        assert.equal(await ff.locator("dialog[open] [data-copy='path']").evaluate(el => document.activeElement === el), true, `firstRun copy ok focus:${theme}`);
        await ff.locator("dialog[open] [data-dismiss='tools']").click();
        assert.match(await ff.getByTestId("first-run-af-banner").innerText(), /확인할 항목 2개/);
        await ff.locator("dialog[open] [data-dismiss='path']").click();
        assert.match(await ff.getByTestId("first-run-af-banner").innerText(), /확인할 항목 1개/);
        await p.keyboard.press("Escape");
        await ff.getByTestId("first-run-af-dialog").waitFor({ state: "hidden" });
        await ff.locator(".sidebar button.conversation").filter({ hasText: "설정 화면 정리" }).click();
        assert.equal(await ff.getByTestId("first-run-af-banner").count(), 0, `firstRun switch cleanup:${theme}`);
        assert.equal(await ff.locator("dialog[open][data-testid='first-run-af-dialog']").count(), 0, `firstRun dlg switch cleanup:${theme}`);
        await ff.locator(".sidebar button.conversation").first().click();
        await ff.getByTestId("first-run-af-banner").waitFor();
        assert.match(await ff.getByTestId("first-run-af-banner").innerText(), /확인할 항목 1개/);
        await ff.locator("[data-open-details]").click();
        await ff.locator("dialog[open] [data-recheck='scope']").click();
        await ff.getByTestId("first-run-af-banner").waitFor({ state: "detached" });
        await ff.getByTestId("first-run-af-dialog").waitFor({ state: "hidden" });
        assert.equal(await ff.locator('.compose textarea[aria-label="메시지"]').evaluate(el => document.activeElement === el), true, `firstRun empty focus:${theme}`);
        checks++;

        for (const [w, h] of [[1120, 720], [400, 380]]) {
          const tag = `decision@${w}x${h}:${theme}`;
          const f = await openGallery(p, "galleryDecision", w, h, theme);
          await f.getByTestId("decision-room-panel").waitFor();
          const m = await f.locator("body").evaluate(() => {
            const d = document.querySelector("[data-testid='decision-room-panel']");
            const sc = d.querySelector(".naraApprovalsScroll");
            const pane = d.parentElement;
            const head = document.querySelector(".titlebar");
            const comp = document.querySelector(".chat > .compose");
            const mine = document.querySelector(".historyLog .mine");
            const dr = d.getBoundingClientRect();
            const hr = head.getBoundingClientRect();
            const cr = comp.getBoundingClientRect();
            const mr = mine.getBoundingClientRect();
            const selectedCard = d.querySelector("[data-testid='decision-option-auto-clean']");
            const nestedInputs = d.querySelectorAll("button[role='radio'] input").length;
            return {
              themeLight: document.documentElement.classList.contains("light"),
              oldLeft: document.body.innerText.includes("대화 검색 속도 개선"),
              docOx: document.documentElement.scrollWidth > window.innerWidth + 1,
              dockOx: d.scrollWidth > d.clientWidth + 1,
              dockH: dr.height,
              paneH: pane.getBoundingClientRect().height,
              svgCount: d.querySelectorAll("svg").length,
              hitHead: dr.top < hr.bottom - 1,
              hitComp: dr.bottom > cr.top + 1,
              mineVisible: mr.top >= hr.bottom - 1 && mr.bottom <= dr.top + 1,
              outlineColor: getComputedStyle(selectedCard).outlineColor,
              nestedInputs,
              scrollH: sc.scrollHeight,
              clientH: sc.clientHeight,
            };
          });
          assert.equal(m.themeLight, theme === "light", `${tag} theme`);
          assert.equal(m.oldLeft, false, `${tag} old topic`);
          assert.equal(m.docOx, false, `${tag} doc overflow`);
          assert.equal(m.dockOx, false, `${tag} dock overflow`);
          assert.ok(m.svgCount >= 4, `${tag} svg=${m.svgCount}`);
          assert.equal(m.hitHead, false, `${tag} hit head`);
          assert.equal(m.hitComp, false, `${tag} hit compose`);
          assert.equal(m.nestedInputs, 0, `${tag} nested radio input`);
          if (theme === "dark") {
            assert.equal(m.outlineColor, "rgba(255, 255, 255, 0.2)", `${tag} dark outline token`);
          }
          if (w >= 860) {
            assert.equal(m.mineVisible, true, tag);
            assert.ok(m.scrollH <= m.clientH + 1, `${tag} scroll ${m.scrollH}/${m.clientH}`);
          } else {
            assert.ok(m.dockH <= m.paneH * 0.60 + 1, `${tag} fraction ${m.dockH}/${m.paneH}`);
            await checkScrollEnd(f.getByTestId("decision-unverified"), ".naraApprovalsScroll", tag);
          }
          checks++;
        }
        const dcf = await openGallery(p, "galleryDecision", 1120, 720, theme);
        await dcf.getByTestId("decision-radio-auto-clean").focus();
        await p.keyboard.press("ArrowDown");
        assert.equal(await dcf.getByTestId("decision-radio-keep-original").evaluate(el => document.activeElement === el && el.getAttribute("aria-checked") === "true" && el.tabIndex === 0), true, `decision arrow down:${theme}`);
        assert.equal(await dcf.getByTestId("decision-radio-auto-clean").evaluate(el => el.tabIndex === -1), true, `decision roving tabindex:${theme}`);
        assert.match(await dcf.getByTestId("decision-approve-btn").innerText(), /원본 유지 승인/);
        await dcf.getByTestId("decision-triangulate-btn").focus();
        await p.keyboard.press("Enter");
        assert.match(await dcf.getByTestId("decision-triangulation-note").innerText(), /같은 선택/);
        assert.equal(await dcf.getByTestId("decision-triangulate-btn").evaluate(el => document.activeElement === el), true, `decision tri focus:${theme}`);
        assert.ok(await dcf.getByTestId("decision-unverified").isVisible());
        await dcf.getByTestId("decision-approve-btn").focus();
        await p.keyboard.press("Enter");
        assert.match(await dcf.getByTestId("decision-room-panel").innerText(), /실행됨/);
        assert.equal(await dcf.getByTestId("decision-reopen-btn").evaluate(el => document.activeElement === el), true, `decision approve focus:${theme}`);
        await dcf.getByTestId("decision-copy-prompt").focus();
        await p.keyboard.press("Enter");
        assert.match(await dcf.locator('.compose textarea[aria-label="메시지"]').inputValue(), /파일 보관 방식 결정/);
        assert.equal(await dcf.getByTestId("decision-copy-prompt").evaluate(el => document.activeElement === el), true, `decision copy focus:${theme}`);
        await dcf.getByTestId("decision-reopen-btn").click();
        await dcf.getByTestId("decision-dismiss-btn").click();
        assert.match(await dcf.getByTestId("decision-room-panel").innerText(), /취소됨/);
        await dcf.getByTestId("decision-rerequest-btn").click();
        assert.match(await dcf.getByTestId("decision-room-panel").innerText(), /선택 대기/);
        await dcf.locator(".sidebar button.conversation").filter({ hasText: "설정 화면 정리" }).click();
        assert.equal(await dcf.getByTestId("decision-room-panel").count(), 0, `decision switch cleanup:${theme}`);
        assert.equal(await dcf.locator(".naraGalleryDecisionLog").count(), 0, `decision class cleanup:${theme}`);
        await dcf.locator(".sidebar button.conversation").first().click();
        await dcf.getByTestId("decision-room-panel").waitFor();
        checks++;
      }
    } finally {
      await p.close();
    }
    await verifyFeatureMapLinks(galleryScreens.map(([k, title, row]) => [k, "mac", row, title, k]), true);
    return checks;
  };
  const pmWorkTaskEntries = [
    ["pmWorkTasks", "PM 작업 목록 · 계획 승인", 1052],
    ["pmWorkTaskDetail", "PM 작업 세션 전환 · 결과·발송 승인", 1053],
  ];
  const verifyPmWorkTasks = async () => {
    let checks = 0;
    const p = await context.newPage();
    try {
      const openPm = async (urlQuery, w, h, theme) => {
        const u = new URL("Nara-설정-비교.html", catalog);
        for (const [k, v] of new URLSearchParams(urlQuery)) u.searchParams.set(k, v);
        u.searchParams.set("theme", theme);
        u.searchParams.set("size", `${w}x${h}`);
        await p.setViewportSize({ width: Math.max(w + 160, 640), height: Math.max(h + 220, 640) });
        await p.goto(u.href);
        const f = p.frameLocator("iframe").first();
        await f.locator('[data-part="input"] textarea').waitFor();
        await f.locator("[data-pm-body] .naraPmCenterScroll").waitFor();
        return f;
      };
      for (const theme of themes) {
        const f = await openPm("screen=pmWorkTasks&platform=mac&layout=b&view=rail", 1440, 900, theme);
        assert.equal(await f.locator(".compose [data-part='input']").count(), 1, `pm compose:${theme}`);
        assert.equal(await f.locator(".historyLog > article").count(), 1, `pm article preserved:${theme}`);
        assert.equal(await f.locator(".naraPmComposer, [data-testid='pm-rail-task-detail']").count(), 0, `pm no rail:${theme}`);
        assert.equal(await f.locator("[data-testid^='pm-work-task-row-']").count(), 4, `pm 4 rows:${theme}`);
        assert.equal(await f.locator(".sidebar .conversation").filter({ hasText: /앱 수정|포스터 시안|광고 문구|게시 준비/ }).count(), 0, `pm sidebar 0:${theme}`);
        const pmTa = f.locator(".compose [data-part='input'] textarea");
        await pmTa.fill("PM 초안");
        await f.locator(".compose [data-part='input'] button[aria-label='첨부']").click();
        assert.equal(await f.getByTestId("pm-draft-attachments").count(), 1, `pm attach:${theme}`);
        await f.getByTestId("pm-work-task-row-slice-poster").click();
        assert.equal(await f.locator(".historyLog > article").count(), 1, `pm task article preserved:${theme}`);
        assert.equal(await f.getByTestId("work-task-back-to-pm-count").count(), 0, `pm no fake unread:${theme}`);
        assert.equal(await pmTa.inputValue(), "", `pm task draft isolated:${theme}`);
        assert.equal(await f.getByTestId("pm-draft-attachments").count(), 0, `pm task attach isolated:${theme}`);
        await pmTa.fill("일정을 금요일로 바꿔 주세요");
        await pmTa.dispatchEvent("keydown", { key: "Enter", isComposing: true });
        assert.equal(await pmTa.inputValue(), "일정을 금요일로 바꿔 주세요", `pm ime guard:${theme}`);
        await f.locator(".compose [data-part='input'] button.send").click();
        assert.match(await f.getByTestId("pm-relay-status-slice-poster").innerText(), /PM에게 전달 대기/);
        assert.equal(await f.getByTestId("pm-task-decision-slice-poster").count(), 0, `pm stale card hidden:${theme}`);
        const sentVisible = await f.locator(".historyLog").evaluate(log => {
          const lr = log.getBoundingClientRect();
          const last = log.querySelectorAll(".naraPmTurn")[log.querySelectorAll(".naraPmTurn").length - 1];
          const r = last?.getBoundingClientRect();
          return Boolean(r && r.bottom <= lr.bottom + 2 && r.top >= lr.top - 2);
        });
        assert.equal(sentVisible, true, `pm sent visible:${theme}`);
        const sentTime = await f.locator(".naraPmTurn").last().locator("time").getAttribute("datetime");
        await f.getByTestId("work-task-back-to-pm").click();
        assert.equal(await pmTa.inputValue(), "PM 초안", `pm draft restored:${theme}`);
        await f.getByTestId("pm-relay-ack-btn").click();
        assert.equal(await f.locator(".naraPmImpactList li").count(), 4, `pm ack impacts:${theme}`);
        const ackTime = await f.locator(".naraPmTurn").last().locator(".naraPmTurnMeta").innerText();
        const sentM = (sentTime.match(/14:(\d{2})/) || [])[1];
        const ackM = (ackTime.match(/14:(\d{2})/) || [])[1];
        assert.ok(Number(ackM) > Number(sentM), `pm clock monotonic ${sentM} -> ${ackM}:${theme}`);
        await f.getByTestId("pm-work-task-row-slice-copy").click();
        await f.getByRole("button", { name: "수정 요청", exact: true }).click();
        assert.match(await f.getByTestId("pm-relay-status-slice-copy").innerText(), /PM에게 전달 대기/);
        await f.getByTestId("work-task-back-to-pm").click();
        await f.getByTestId("pm-relay-ack-btn").click();
        await f.getByTestId("pm-work-task-row-slice-copy").click();
        assert.equal(await f.getByTestId("pm-relay-status-slice-copy").innerText(), "PM 응답에 포함");
        await p.setViewportSize({ width: 1200, height: 960 });
        await p.setViewportSize({ width: 1600, height: 1120 });
        const pf = await openPm("screen=pmWorkTasks&platform=mac&layout=b&pmDemo=plan", 1440, 900, theme);
        assert.equal(await pf.getByTestId("pm-work-task-row-slice-mail").count(), 0, "no work before plan approval");
        await pf.getByTestId("pm-plan-reject-btn").click();
        assert.equal(await pf.getByTestId("pm-plan-rejected-card").count(), 1, `pm plan reject:${theme}`);
        await pf.getByTestId("pm-plan-reopen-btn").click();
        assert.equal(await pf.getByTestId("pm-plan-approval-card").count(), 1, `pm plan reopen:${theme}`);
        await pf.getByTestId("pm-plan-approve-btn").click();
        assert.equal(await pf.getByTestId("pm-work-task-row-slice-mail").count(), 1);
        const gate = await openPm("screen=pmWorkTasks&platform=web&layout=b&pmDemo=permission", 1440, 900, theme);
        const gatedTask = gate.getByTestId("pm-work-task-status-slice-page");
        const action = gate.getByTestId("pm-unblock-project_permission");
        const panel = gate.locator('[data-part="pm-permission"]');
        assert.equal(await gatedTask.count(), 0);
        assert.equal(await action.count(), 1);
        const reason = await panel.getByRole("status").innerText();
        await gate.getByTestId("pm-plan-approve-btn").click();
        assert.equal(await gatedTask.innerText(), "막힘");
        assert.equal(await action.count(), 1);
        assert.equal(await panel.getByRole("status").innerText(), reason);
        await action.click();
        await panel.getByRole("button", {name:"취소",exact:true}).click();
        assert.equal(await gatedTask.innerText(), "막힘");
        await action.click();
        await panel.getByRole("button", {name:"자동",exact:true}).click();
        assert.equal(await gatedTask.innerText(), "진행 중");
        assert.equal(await panel.count(), 0);
        checks++;
        const af = await openPm("screen=pmWorkTaskDetail&platform=mac&layout=b&pmDemo=acked", 1440, 900, theme);
        assert.equal(await af.getByTestId("pm-relay-status-slice-poster").innerText(), "PM 응답에 포함");
        assert.equal(await af.getByTestId("work-task-back-to-pm-count").innerText(), "+1");
        await af.getByTestId("work-task-back-to-pm").click();
        await af.getByTestId("pm-work-task-row-slice-poster").click();
        assert.equal(await af.getByTestId("work-task-back-to-pm-count").count(), 0);
        const sf = await openPm("screen=pmWorkTaskDetail&platform=mac&layout=b&pmTask=slice-mail", 1440, 900, theme);
        assert.match(await sf.getByTestId("pm-task-decision-slice-mail").innerText(), /press@example\.com/);
        await sf.getByTestId("pm-send-deny-slice-mail").click();
        assert.match(await sf.locator(".naraPmStaleNote").innerText(), /발송을 거절/);
        checks++;
        for (const [q, w, h] of [
          ["screen=pmWorkTasks&platform=mac&layout=b", 400, 380],
          ["screen=pmWorkTasks&platform=web&layout=b", 500, 288],
          ["screen=pmWorkTasks&platform=phone&layout=b", 390, 844],
          ["screen=pmWorkTasks&platform=phone&layout=a&pmDemo=results", 320, 480],
          ["screen=pmWorkTasks&platform=phone&device=web&layout=b", 568, 320],
        ]) {
          const mf = await openPm(q, w, h, theme);
          assert.equal(await mf.locator("body").evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1), true, `pm ox ${w}x${h}:${theme}`);
          assert.equal(await mf.locator('[data-part="input"] textarea').count(), 1, `pm input ${w}x${h}:${theme}`);
          if (q.includes("platform=phone")) {
            const field = mf.locator(".phonewrite textarea");
            const fits = await field.evaluate(el => {
              const rect = el.getBoundingClientRect();
              const ctx = document.createElement("canvas").getContext("2d");
              ctx.font = getComputedStyle(el).font;
              return rect.width >= 150 && rect.width >= ctx.measureText(el.placeholder).width
                && el.scrollHeight <= el.clientHeight + 1 && el.parentNode.scrollWidth <= el.parentNode.clientWidth + 1;
            });
            assert.ok(fits, `pm message ${w}x${h}:${theme}`);
            if (w === 320) {
              const row = mf.getByTestId("pm-result-row-slice-poster");
              const evidence = row.locator(".naraPmEvidence");
              assert.equal(await evidence.isVisible(), false);
              await row.getByRole("button", { name:"근거 보기" }).click();
              await evidence.waitFor();
              await field.fill("표지 제목을 바꿔 주세요.");
              assert.equal(await mf.locator(".phonewrite button").count(), 2);
              await mf.locator("[data-more=composer]").click();
              const menu = mf.locator("[data-part=composer-tools]");
              await menu.getByRole("button", { name:/모델.*선택/ }).waitFor();
              await menu.getByRole("button", { name:"닫기" }).click();
              assert.equal(await field.inputValue(), "표지 제목을 바꿔 주세요.");
            }
          }
          if (q.includes("platform=mac")) {
            const field = mf.locator(".compose textarea");
            const width = await field.evaluate(el => el.getBoundingClientRect().width);
            await mf.locator('.compose button[aria-label="첨부"]').click();
            await mf.getByTestId("pm-draft-attachments").waitFor();
            assert.ok(await field.evaluate((el, w) => el.getBoundingClientRect().width >= w - 1, width), theme);
          }
          checks++;
        }
        const phf = await openPm("screen=pmWorkTaskDetail&platform=phone&layout=b&pmTask=slice-poster", 390, 844, theme);
        const phTa = phf.locator(".phonewrite textarea");
        const before = await phTa.evaluate(el => el.getBoundingClientRect().width);
        await composerTool(phf, "첨부");
        await composerTool(phf, "첨부");
        assert.equal(await phf.locator(".naraPmAttachChip").count(), 2);
        assert.ok(await phTa.evaluate((el, width) => el.getBoundingClientRect().width >= width - 1, before), theme);
        await phTa.fill("줄바꿈 확인");
        await phTa.dispatchEvent("keydown", { key: "Enter" });
        assert.equal(await phTa.inputValue(), "줄바꿈 확인", `pm phone enter:${theme}`);
        await phf.getByTestId("pm-work-tasks-mobile-trigger").click();
        await phf.locator(".naraPmSheet").waitFor();
        await p.keyboard.press("Escape");
        assert.equal(await phf.locator(".naraPmSheet").count(), 0, `pm sheet esc:${theme}`);
        checks++;
      }
    } finally {
      await p.close();
    }
    await verifyFeatureMapLinks(pmWorkTaskEntries.map(([k, title, row]) => [k, "mac", row, title, k]), true);
    return checks;
  };
  const verifyThreadActivity = async () => {
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const open = async (activityCase, row, platform, layout, size, theme, device) => {
      const url = new URL("Nara-설정-비교.html", catalog);
      url.search = new URLSearchParams({ screen:"threadActivity", activityCase, platform, layout, size, theme, ...(device ? {device} : {}) });
      await page.goto(url.href);
      const root = currentPreview(page).locator('[data-part="thread-activity"][data-example="' + activityCase + '"]');
      await root.waitFor({state:"attached"});
      assert.deepEqual(await root.evaluate(() => [innerWidth, innerHeight]), size.split("x").map(Number));
      const href = new URL(await page.locator("#featureMap").getAttribute("href"), url);
      assert.equal(href.searchParams.get("row"), String(documentLines[row]), activityCase);
      return root;
    };
    try {
      const shapes = [
        ["web","b","1440x900","light"], ["mac","b","400x380","dark"],
        ["phone","a","320x480","light"], ["phone","b","320x568","dark"],
        ["phone","b","568x320","light","web"],
      ];
      for (const shape of shapes) {
        const root = await open("confirm",1414,...shape);
        const button = name => root.getByRole("button",{name,exact:true});
        const toggle = root.getByRole("switch");
        assert.deepEqual(await root.locator("time").allTextContents(), ["14:00","15:00","16:00"]);
        assert.equal(await toggle.count(),0);
        await button("편집").click();
        await root.getByRole("combobox").selectOption("daily");
        await button("미리 보기").click();
        assert.deepEqual(await root.locator("time").allTextContents(),["1월 3일 09:00","1월 4일 09:00","1월 5일 09:00"]);
        assert.equal(await toggle.count(),0);
        await button("확인하고 켜기").focus();
        await page.keyboard.press("Enter");
        assert.ok(await toggle.isChecked());
        await button("검색 속도 점검 · 지금 실행").click();
        await button("검색 속도 점검 · 편집").click();
        await button("변경 저장").click();
        await toggle.click();
        assert.ok(!await toggle.isChecked());
        assert.ok(await button("검색 속도 점검 · 지금 실행").isDisabled());
        await root.getByText("이 대화에서 실행 중",{exact:true}).waitFor();
        await root.getByRole("button",{name:/이전 작업/}).click();
        await root.getByRole("button",{name:/검색 기록 비교/}).click();
        await root.getByText("비교할 기록을 읽을 수 없었어요.").waitFor();
      }
      const once = await open("once",1414,...shapes[2]);
      assert.equal(await once.locator("time,[role=switch]").count(),0);
      assert.equal(await once.getByRole("button",{name:"확인하고 켜기"}).count(),0);
      await once.getByRole("button",{name:"반복 선택"}).click();
      await once.getByRole("button",{name:"매시간"}).click();
      assert.equal(await once.locator("time").count(),3);
      const change = await open("editing",1415,...shapes[3]);
      await change.getByRole("combobox").selectOption("daily");
      await change.getByRole("button",{name:"변경 확인"}).click();
      assert.equal(await change.locator("time").count(),3);
      await change.getByRole("button",{name:"확인하고 변경"}).click();
      await change.getByText("매일 오전 9시 · 다음 1월 3일 09:00",{exact:true}).waitFor();
      const drop = await open("changedList",1415,...shapes[0]);
      const dialog = currentPreview(page).getByRole("dialog",{name:"대화와 예약을 함께 삭제할까요?"});
      await dialog.getByRole("button",{name:"함께 삭제"}).click();
      await dialog.getByText("목록이 바뀌었어요. 다시 확인해 주세요.").waitFor();
      await dialog.getByRole("button",{name:"취소"}).click();
      assert.equal(await drop.getByRole("switch").count(),3);
      for (const key of ["archived","restored"]) {
        const toggle = (await open(key,1415,...shapes[1])).getByRole("switch");
        assert.equal(await toggle.isDisabled(),key==="archived");
        assert.ok(!await toggle.isChecked());
      }
      const unknown = await open("unknown",1416,...shapes[2]);
      assert.equal(await unknown.getByRole("switch").count(),0);
      await unknown.getByRole("button",{name:"상태 확인"}).click();
      assert.ok(await unknown.getByRole("switch").isChecked());
      const unseen = await open("unseen",1417,...shapes[0]);
      await unseen.getByText("작업 상태를 불러오지 못했어요.").waitFor();
      assert.equal(await unseen.getByRole("button",{name:/이전 작업/}).count(),0);
      assert.deepEqual(errors,[]);
      return shapes.length+4;
    } finally {
      await page.close();
    }
  };
  await index.goto(new URL("index.html", import.meta.url).href);
  await index.waitForURL(catalog.href);
  const documentLines = await index.evaluate(length =>
    Array.from({length: length + 1}, (_, key) => NaraScreens.sourceLine(key)), source.length);
  if (mode === "all") {
    const links = new Set();
    for (const name of readdirSync(new URL(".", catalog)).filter(name => name.endsWith(".md"))) {
      const doc = readFileSync(new URL(name, catalog), "utf8");
      for (const [, href] of doc.matchAll(/\]\((Nara-피처맵\.html\?(?:feature|row)=[^)]*)\)/g)) {
        assert.match(href, /\?feature=F\d+$/, name);
        links.add(href);
      }
    }
    const detail = await context.newPage();
    try {
      for (const href of links) {
        const key = Number(href.split("=F")[1]);
        const expected = documentLines[key];
        await detail.goto(new URL(href, catalog).href);
        const cards = detail.locator("#grid article");
        assert.equal(await cards.count(), 1, href);
        const heading = await cards.locator("h2").textContent();
        assert.equal(await detail.locator("#q").inputValue(), expected + "행", href);
        const name = source[expected - 1].split("|")[1].replaceAll("`", "").trim();
        assert.ok(heading === name || heading === name.replace(/ \([^()]+\)$/, ""), href + " " + heading);
      }
    } finally {
      await detail.close();
    }
  }
  if (mode === "all") {
    const demo = await context.newPage();
    demo.setDefaultTimeout(7000);
    const open = async (screen, width, extra = {}) => {
      const url = new URL("Nara-설정-비교.html", catalog);
      url.search = new URLSearchParams({ screen, platform:width === 320 ? "phone" : "web",
        layout:"a", size:width + (width === 320 ? "x480" : "x900"), ...extra });
      await demo.goto(url.href);
      const frame = demo.frameLocator("#stage iframe").first();
      assert.equal(await frame.locator("body").evaluate(() => innerWidth), width);
      return frame;
    };
    try {
      for (const screen of ["action814", "pmWorkTasks"]) {
        const pm = screen === "pmWorkTasks";
        const frame = await open(screen, 1440, { platform:"mac", layout:"b", composerCase:"normal" });
        const box = frame.locator(pm ? ".compose [data-part=input]" : "[data-part=input]").last();
        await box.locator("textarea").evaluate(() => Object.defineProperty(navigator, "clipboard", {
          configurable:true, value:{ writeText:async text => { window.copiedAnswer = text; } },
        }));
        for (const text of ["신청 · 안내", ""]) {
          const file = pm ? "pm-첨부-" + (text ? 1 : 2) + ".png" : text ? "검색 결과.png" : "변경 기록.txt";
          await box.locator("textarea").fill(text);
          await box.getByRole("button", { name:"첨부", exact:true }).click();
          if (pm) await frame.getByTestId("pm-draft-attachments").waitFor();
          else await frame.getByText(file, { exact:true }).last().click();
          await box.locator("button.send").click();
          const sent = frame.locator('[data-part="sent-message"]').filter({ hasText:text || file }).last();
          await sent.waitFor();
          const row = pm ? sent.locator("xpath=ancestor::*[contains(@class,'naraPmTurn')][1]") : sent;
          assert.equal((await row.textContent()).split(file).length, 2, screen);
          const meta = sent.locator("xpath=following-sibling::*[1]");
          await meta.locator("time").waitFor();
          const copy = meta.getByTestId("sent-msg-copy-btn");
          if (text) {
            await copy.click();
            assert.equal(await sent.evaluate(() => window.copiedAnswer), text, screen);
          } else assert.equal(await copy.count(), 0, screen);
        }
      }
      for (const composerCase of ["ended", "settled", "multi"]) {
        const f = await open("action814", 1440, { platform:"mac", layout:"b", composerCase });
        if (composerCase === "multi") await f.getByTestId("question-dock-cancel").click();
        await f.getByTestId("question-dock-closed").waitFor();
        assert.equal(await f.getByText("질문 다시 열기").count(), Number(composerCase === "multi"));
      }
      for (const platform of ["mac", "web"]) {
        const frame = await open("action916", 390, { platform, composerCase:"touch", size:"390x844" });
        await frame.locator(".replyDock").waitFor();
        assert.equal(await demo.locator("#platform").inputValue(), "phone");
      }
      const checkButtonSize = async (button, name) => {
        assert.ok(await button.evaluate(n => {
          const r = n.getBoundingClientRect();
          const style = getComputedStyle(n);
          const hit = parseFloat(style.getPropertyValue("--control-hit") || style.getPropertyValue("--sz-button-min"));
          return Math.min(r.width, r.height) >= hit;
        }), name);
      };
      for (const [platform, width, size] of [["mac", 400, "400x380"], ["web", 1440, "1440x900"]]) {
        const frame = await open("action674", width, { platform, layout:"b", size });
        const close = frame.locator('button[data-control="text-action"]').filter({ hasText:/^닫기$/ });
        await close.waitFor();
        await checkButtonSize(close, "Close action at " + width);
      }
      for (const width of [320, 639, 640, 1023, 1024]) {
        const frame = await open("action667", width);
        await frame.locator(".af-floor-wrap").waitFor();
        assert.equal(await frame.getByText("Both", { exact:true }).count(), Number(width >= 640));
        const compact = width < 1024;
        const opener = frame.getByTestId(compact ? "factory-view-chat-open" : "factory-view-chat-show");
        await opener.click();
        const chat = frame.locator(".af-chat-panel");
        assert.equal(await chat.getAttribute("data-placement"), compact ? "overlay" : "docked");
        assert.ok(await chat.evaluate(n => n.getBoundingClientRect().top < innerHeight));
        const input = chat.locator("input");
        const draft = "아직 전송 전";
        if (width === 320) {
          const before = await chat.locator(".af-msg").count();
          const send = chat.locator('button[type="submit"]');
          await input.fill(draft);
          await demo.locator("#drop").click();
          await frame.locator(".flowScroll[inert]").waitFor({ state:"attached" });
          assert.ok(await send.isDisabled());
          await send.evaluate(n => n.form.requestSubmit());
          assert.equal(await input.inputValue(), draft);
          await chat.getByRole("button", { name:"다시 연결", exact:true }).click();
          await frame.locator(".flowScroll[inert]").waitFor({ state:"detached" });
          assert.equal(await input.inputValue(), draft);
          assert.equal(await chat.locator(".af-msg").count(), before);
          await send.click();
          assert.equal(await chat.locator(".af-msg").count(), before + 1);
          assert.equal(await input.inputValue(), "");
        }
        if (width === 1024) {
          await input.fill(draft);
          await input.evaluate(n => n.setSelectionRange(1, 4, "backward"));
          for (const w of [1023, 1024]) {
            await demo.locator("#stage iframe").first().evaluate((n, w) => n.style.setProperty("width", w+"px", "important"), w);
            const placement = w < 1024 ? "overlay" : "docked";
            await frame.locator('.af-chat-panel[data-placement="' + placement + '"] input:focus').waitFor();
            assert.deepEqual(await input.evaluate(n => [innerWidth, n.value, n.selectionStart, n.selectionEnd, n.selectionDirection]), [w, draft, 1, 4, "backward"]);
          }
        }
        const fold = chat.getByTestId("factory-view-pm-chat-fold");
        await checkButtonSize(fold, "PM chat control at " + width);
        await fold.click();
        await opener.waitFor();
      }
      for (const width of [767, 768, 1180, 1181]) {
        const frame = await open("action796", width);
        if (width <= 1180) await frame.getByTestId("host-resource-bar-view").click();
        else await frame.getByTestId("host-location-row").waitFor();
        await frame.getByTestId("host-server-row").first().waitFor();
        assert.equal((await frame.getByTestId("host-server-copy").count()) > 0, width >= 768);
        await frame.getByTestId("host-location-row").click();
        await frame.getByText("호스트·연결 관리 화면 (/channels)", { exact:true }).waitFor();
        assert.equal(await frame.getByTestId("host-resources-sheet").count(), 0);
      }
      const side = await open("sideChat", 1440, { platform:"mac", layout:"b" });
      await side.getByPlaceholder("질문 입력", { exact:true }).fill("질문 본문");
      await side.getByRole("button", { name:"질문", exact:true }).click();
      const sent = side.locator('[data-part="sent-message"]').last();
      assert.equal(await sent.textContent(), "질문 본문");
      assert.ok(await sent.evaluate(n => !!n.nextElementSibling?.querySelector("time + button")));
    } finally {
      await demo.close();
    }
  }
  let dimensions;
  if (mode === "all" || mode === "approvals") {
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
      ["phone", "web", "b", "320x480", "dark", 1],
      ["phone", "web", "b", "320x480", "dark", 4],
      ["phone", "web", "b", "320x480", "light", 1],
      ["phone", "web", "b", "320x480", "light", 4],
      ["phone", "web", "b", "390x480", "dark", 4],
      ["phone", "web", "b", "390x480", "light", 4],
      ["phone", "web", "b", "390x844", "dark", 4],
      ["phone", "web", "b", "390x844", "light", 4],
      ["phone", "web", "b", "667x200", "dark", 4],
      ["phone", "web", "b", "667x200", "light", 4],
      ["phone", null, "a", "320x480", "dark", 4],
      ["phone", null, "a", "320x480", "light", 4],
      ["phone", null, "a", "390x480", "dark", 4],
      ["phone", null, "a", "390x480", "light", 4],
      ["phone", null, "a", "390x844", "dark", 4],
      ["phone", null, "a", "390x844", "light", 4],
      ["phone", null, "a", "667x200", "dark", 4],
      ["phone", null, "a", "667x200", "light", 4],
      ["phone", null, "b", "390x480", "dark", 4],
      ["phone", null, "b", "390x480", "light", 4],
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
      const frame = currentPreview(index);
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
      if (platform === "phone" && size === "320x480" && count === 4 && theme === "dark" && device === "web") {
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
      const frame = currentPreview(index);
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
      const frame = currentPreview(index);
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
      const ar = document.querySelector(".activityRow");
      let textVisiblePx = 0;
      let textHeightPx = 0;
      if (lastMine && hl) {
        const hlR = hl.getBoundingClientRect();
        const range = document.createRange();
        range.selectNodeContents(lastMine);
        const tR = range.getBoundingClientRect();
        textHeightPx = tR.height;
        textVisiblePx = Math.max(0, Math.min(tR.bottom, hlR.bottom) - Math.max(tR.top, hlR.top));
      }
      const vis = el => Boolean(el && getComputedStyle(el).display !== "none");
      return {
        innerH: innerHeight,
        textVisiblePx,
        textHeightPx,
        unread: ar?.querySelector(".latestSlot")?.dataset?.unread ?? "false",
        away: ar?.dataset?.away ?? "false",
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
      for (const sz of ["390x844", "320x480", "390x480", "568x320", "667x200"]) {
        for (const th of themes) {
          const url = new URL(target);
          url.search = new URLSearchParams({ platform, layout, screen: "threadApprovals", size: sz, theme: th, approvals: "4" }).toString();
          if (device) url.searchParams.set("device", device);
          await index.goto(url.href);
          const frame = currentPreview(index);
          await frame.locator("[data-part=input] textarea").fill("우선순위가 궁금합니다.\n예약도 유지해 주세요.");
          await frame.locator("[data-part=input] button[aria-label=보내기]").click();
          await frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(r))))));
          const s1 = await measureMobileText(frame);
          const tag = `small-send ${platform}${device ? "/" + device : ""} ${layout} ${sz} ${th}`;
          const stayExpanded = sz === "390x844";
          assert.equal(s1.collapsed, stayExpanded ? "false" : "true", tag);
          assert.ok(s1.textVisiblePx >= (stayExpanded ? s1.textHeightPx - 1 : Math.min(22, s1.textHeightPx - 1)), `${tag} s1.text=${s1.textVisiblePx}/${s1.textHeightPx}`);
          assert.equal(s1.unread, "false", `${tag} s1 unread`);
          assert.equal(s1.away, "false", `${tag} s1 away`);
          assert.ok(s1.toggleH >= minHit - 0.5, `${tag} toggleH=${s1.toggleH}`);
          assert.equal(s1.hdrVis, true, tag);
          assert.equal(s1.tabsClipped, false, tag);
          assert.ok(s1.compBottom <= s1.innerH + 1, `${tag} compBottom=${s1.compBottom}`);
          assert.equal(s1.tabsVis, sz !== "667x200", tag);
          if (stayExpanded) {
            await frame.locator("[data-testid=thread-approvals-dock]").evaluate(d => {
              const sb = d.scrollHeight > d.clientHeight + 1 ? d : d.querySelector("[data-testid=thread-approvals-scroll]");
              sb.scrollTop = sb.scrollHeight;
            });
            const lastHit = await frame.locator(".naraApprovalCard").last().locator("button[data-action=approve]").evaluate(b => {
              const r = b.getBoundingClientRect();
              const h = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
              return Boolean(h && b.contains(h));
            });
            assert.equal(lastHit, true, `${tag} expanded last approve reachable`);
            await frame.locator(".historyLog").evaluate(el => { el.scrollTop = 0; });
            await frame.locator("[data-action=toggle]").click();
            await frame.locator(".phonetabs button[aria-label=확인]").click();
            await frame.locator(".phonetabs button[aria-label=대화]").click();
            await frame.locator("[data-testid=thread-approvals-dock]").waitFor();
            assert.equal(await frame.locator("[data-testid=thread-approvals-dock]").getAttribute("data-collapsed"), "true", `${tag} manual collapse persists`);
            const afterTab = await frame.locator("body").evaluate(() => ({
              st: document.querySelector(".historyLog").scrollTop,
              away: document.querySelector(".activityRow")?.dataset?.away ?? "false",
            }));
            assert.equal(afterTab.st, 0, `${tag} tab-switch preserves scroll`);
            assert.equal(afterTab.away, "true", `${tag} tab-switch preserves away`);
            await frame.locator(".historyLog").evaluate(el => { el.scrollTop = el.scrollHeight; });
            await frame.locator("[data-action=toggle]").click();
          } else {
            await frame.locator("[data-action=toggle]").click();
          }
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
      const frame = currentPreview(index);
      await composerTool(frame, "첨부");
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
    {
      const url = new URL(target);
      url.search = new URLSearchParams({ platform: "web", layout: "b", screen: "reading", size: "960x720", theme: "dark" }).toString();
      await index.goto(url.href);
      const rf = index.frameLocator("iframe");
      await rf.locator(".historyLog").waitFor();
      await rf.locator(".toLatest").waitFor();
      const before = await rf.locator(".historyLog").evaluate(el => ({ st: el.scrollTop, max: el.scrollHeight - el.clientHeight }));
      assert.ok(before.st < before.max - 100, "reading-remount before scrolled up");
      await index.locator("#size").selectOption("500x288");
      await rf.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
      const mid = await rf.locator("body").evaluate(() => {
        const hl = document.querySelector(".historyLog");
        return {
          st: hl.scrollTop,
          max: hl.scrollHeight - hl.clientHeight,
          unread: document.querySelector(".latestSlot")?.dataset?.unread ?? "false",
        };
      });
      assert.ok(mid.st < mid.max - 100, `reading-remount 500x288 kept position ${mid.st}/${mid.max}`);
      assert.equal(mid.unread, "true", "reading-remount 500x288 kept unread");
    }
    assert.deepEqual(errors, []);
    if (mode === "approvals") console.log(JSON.stringify({ approvalsCases: cases.length, smallSendCases: 30, failures: [] }));
    else await index.goto(catalog.href);
  }
  if (mode === "all" || mode === "onboarding") {
    const target = new URL("Nara-설정-비교.html", catalog);
    const scenes = ["Tools", "Checking", "None", "StatusError", "Extras", "Project", "Added", "SaveError", "Reopen"].map(name => "onboard" + name);
    const matrix = [
      ["mac", null, ["400x380", "960x720", "1440x900", "1920x1080"], scenes.filter(scene => scene !== "onboardExtras")],
      ["web", null, ["500x288", "1440x900", "1920x1080"], scenes],
      ["phone", "web", ["390x844", "320x480", "568x320"], scenes],
    ];
    const openScene = async (page, platform, device, screen, size, theme) => {
      const url = new URL(target);
      url.search = new URLSearchParams({ platform, layout: "b", screen, size, theme }).toString();
      if (device) url.searchParams.set("device", device);
      await page.goto(url.href);
      const frame = currentPreview(page);
      await frame.getByTestId("onboarding").waitFor();
      return frame;
    };
    const queue = [];
    for (const [platform, device, sizes, names] of matrix)
      for (const size of sizes) for (const theme of themes) for (const screen of names) queue.push([platform, device, screen, size, theme]);
    const total = queue.length;
    const inspect = async () => {
      const page = await context.newPage();
      while (queue.length) {
        const [platform, device, screen, size, theme] = queue.shift();
        const label = [platform, screen, size, theme].join(" ");
        const frame = await openScene(page, platform, device, screen, size, theme);
        const expand = frame.locator("[data-tool=grok] button");
        if (await expand.count()) await expand.click({ timeout: 5000 }).catch(error => assert.fail(`${label}: ${error.message}`));
        const problems = await frame.locator("body").evaluate(async body => {
          await body.ownerDocument.fonts.ready;
          const root = body.querySelector(".npg");
          const { innerWidth, innerHeight } = body.ownerDocument.defaultView;
          const found = [];
          if (body.ownerDocument.documentElement.classList.contains("light") !== (new URLSearchParams(body.ownerDocument.defaultView.naraParams).get("theme") === "light")) found.push("theme");
          if (!body.querySelector("#root").inert || getComputedStyle(body.querySelector("#root")).visibility !== "hidden") found.push("shell");
          for (const button of root.querySelectorAll(".npgn button, .npgf .note0 button")) {
            const box = button.getBoundingClientRect();
            if (getComputedStyle(button).visibility === "hidden") continue;
            if (box.left < 0 || box.top < 0 || box.right > innerWidth + 1 || box.bottom > innerHeight + 1) found.push("outside " + button.textContent);
          }
          for (const node of root.querySelectorAll("button, h1, b, small, p, code, span")) {
            if (getComputedStyle(node).visibility === "hidden" || !node.offsetParent) continue;
            if (node.scrollWidth > node.clientWidth + 1 && getComputedStyle(node).display !== "inline") found.push("clipped " + node.textContent);
            const box = node.getBoundingClientRect();
            if (box.left < -1 || box.right > innerWidth + 1) found.push("overflow " + node.textContent);
          }
          const scroll = root.querySelector(".npgs");
          if (scroll.scrollWidth > scroll.clientWidth + 1) found.push("horizontal scroll");
          if (scroll.clientHeight < 96) found.push("content " + scroll.clientHeight);
          scroll.scrollTop = scroll.scrollHeight;
          const last = scroll.querySelector(".npgc").lastElementChild.getBoundingClientRect();
          if (last.bottom > scroll.getBoundingClientRect().bottom + 1) found.push("last row hidden");
          if (root.querySelectorAll('[data-kind="primary"]').length !== 1) found.push("primary");
          return found;
        });
        assert.deepEqual(problems, [], label);
      }
      await page.close();
    };
    const focusTo = async (page, frame, action) => {
      for (let count = 0; count < 30; count++) {
        if (await frame.locator("body").evaluate((body, wanted) => body.ownerDocument.activeElement?.dataset?.action === wanted, action)) return;
        await page.keyboard.press("Tab");
      }
      assert.fail(`키보드로 ${action}에 갈 수 없습니다.`);
    };
    const pressKey = async (page, frame, action, key = "Enter") => {
      await focusTo(page, frame, action);
      await page.keyboard.press(key);
    };
    const journey = async theme => {
      const page = await context.newPage();
      let frame = await openScene(page, "mac", null, "onboardTools", "960x720", theme);
      assert.deepEqual(await frame.locator("[data-tool]").evaluateAll(rows => rows.map(row => row.dataset.state)), ["ready", "login", "broken", "missing"]);
      assert.equal(await frame.locator(".ncm").count(), 0);
      await pressKey(page, frame, "tool-claude");
      await frame.locator(".ncm").getByText("npm install -g @anthropic-ai/claude-code").waitFor();
      await page.keyboard.press("Meta+k");
      await page.keyboard.press("Meta+n");
      await frame.getByTestId("onboarding").waitFor();
      await pressKey(page, frame, "next");
      await frame.getByRole("heading", { name: "첫 프로젝트를 추가하세요" }).waitFor();
      assert.equal(await frame.getByRole("button", { name: "첫 프로젝트" }).getAttribute("aria-current"), "step");
      await pressKey(page, frame, "step-tools");
      await frame.getByRole("heading", { name: "사용할 도구를 연결하세요" }).waitFor();
      assert.equal(await frame.getByRole("button", { name: "첫 프로젝트" }).isDisabled(), true);
      await pressKey(page, frame, "next");
      await pressKey(page, frame, "back");
      await frame.getByRole("heading", { name: "사용할 도구를 연결하세요" }).waitFor();
      await pressKey(page, frame, "next");
      await pressKey(page, frame, "next");
      await page.keyboard.type("우리 동네 지도");
      await page.keyboard.press("Enter");
      await frame.getByText("우리 동네 지도 프로젝트의 새 대화를 열었어요.").waitFor({ state: "attached" });
      assert.equal(await frame.getByTestId("onboarding").count(), 0);
      assert.equal(await frame.locator("#root").evaluate(node => node.inert), false);
      frame = await openScene(page, "mac", null, "onboardSaveError", "400x380", theme);
      await pressKey(page, frame, "retry");
      await frame.getByText(/새 대화를 열었어요/).waitFor({ state: "attached" });
      frame = await openScene(page, "mac", null, "onboardNone", "960x720", theme);
      await pressKey(page, frame, "skip");
      await frame.getByText("새 대화를 열었어요.", { exact: true }).waitFor({ state: "attached" });
      frame = await openScene(page, "mac", null, "onboardStatusError", "960x720", theme);
      await pressKey(page, frame, "recheck");
      await frame.locator("[data-state=ready]").waitFor();
      frame = await openScene(page, "mac", null, "onboardReopen", "960x720", theme);
      assert.equal(await frame.getByRole("button", { name: "건너뛰기" }).count(), 0);
      await page.frameLocator("iframe").getByRole("heading", { name: "사용할 도구를 연결하세요" }).press("Escape");
      await frame.getByText("설정으로 돌아왔어요.").waitFor({ state: "attached" });
      await frame.locator("dialog.config").waitFor();
      frame = await openScene(page, "web", null, "onboardExtras", "1440x900", theme);
      await pressKey(page, frame, "notify", "Space");
      assert.equal(await frame.getByRole("switch", { name: "브라우저 알림" }).getAttribute("aria-checked"), "true");
      await pressKey(page, frame, "skip");
      await frame.getByText("새 대화를 열었어요.", { exact: true }).waitFor({ state: "attached" });
      await page.close();
    };
    await verifyFeatureMapLinks([
      ["onboardTools", "mac", 992, "Mac (첫 실행 온보딩)", "onboardTools"],
      ["onboardNone", "mac", 992, "Mac (첫 실행 온보딩)", "onboardTools"],
      ["onboardProject", "mac", 992, "Mac (첫 실행 온보딩)", "onboardTools"],
      ["onboardChecking", "mac", 993, "Mac (도구 상태 확인)", "onboardStatusError"],
      ["onboardStatusError", "mac", 993, "Mac (도구 상태 확인)", "onboardStatusError"],
      ["onboardAdded", "mac", 994, "Mac (온보딩 저장 실패)", "onboardSaveError"],
      ["onboardSaveError", "mac", 994, "Mac (온보딩 저장 실패)", "onboardSaveError"],
      ["onboardReopen", "mac", 995, "Mac (온보딩 다시 열기)", "onboardReopen"],
      ["onboardExtras", "web", 996, "Web (첫 실행 온보딩)", "onboardExtras"],
      ["onboardTools", "web", 996, "Web (첫 실행 온보딩)", "onboardExtras"],
      ["onboardTools", "mobileWeb", 996, "Web (첫 실행 온보딩)", "onboardExtras"],
    ], true);
    await Promise.all([...Array.from({ length: 6 }, inspect), ...themes.map(journey)]);
    assert.deepEqual(errors, []);
    if (mode === "onboarding") console.log(JSON.stringify({ onboardingCases: total, journeys: 6 * themes.length, failures: [] }));
  }
  if (mode === "approvals" || mode === "onboarding") {
  } else if (mode === "all" || mode === "sizes") {
    const instructions = readFileSync(new URL("REQUESTS.md", import.meta.url), "utf8")
      .split("\n").filter(line => line.startsWith("| ")).slice(2).map(line => {
        const [title, state, description, links] = line.slice(2, -2).split(" | ");
        return [state, title, description, [...links.matchAll(/\[#(\d+)\]/g)].map(match => match[1])];
      });
    const byTitle = (a, b) => a[1].localeCompare(b[1], "ko");
    assert.deepEqual((await index.evaluate(() => requests)).sort(byTitle), instructions.sort(byTitle));
    await index.getByRole("button", { name: "지시 목록", exact: true }).click();
    await index.locator("#filter").selectOption("시안 검증");
    for (const [issue, title] of [["4658", "봇 우클릭 메뉴와 개별 일시 정지·삭제"], ["4660", "미등록 휴대폰 첫 실행 Mac 연결 안내"]]) {
      const card = index.locator("article").filter({ has: index.getByRole("link", { name: "#" + issue, exact: true }) });
      assert.equal(await card.locator("h2").textContent(), title);
    }
    await index.getByRole("button", { name: "최신 시안", exact: true }).click();
    const sizes = await index.locator("#size option").evaluateAll(options => options.slice(1).map(o => o.value));
    const presets = await index.evaluate(() => [...new Set(["phone","web","mac"].flatMap(NaraLayout.sizesFor))]);
    assert.deepEqual([...sizes].sort(), presets.sort());
    for (const size of ["320x480","400x380","500x288","568x320","667x200","859x720","860x720","1179x820","1180x820"]) {
      assert.ok(sizes.includes(size), size);
    }
    assert.equal(new Set(sizes).size, sizes.length);
    const routes = await index.evaluate(() => [
      ...[...shots, ...steps, ...details].map(row => row[4]),
      ...map.map(row => row[7]).filter(Boolean),
    ]);
    const routeSources = await index.evaluate(() => ({
      keys:[...shots,...steps,...details].map(row=>row[3]), links:map.filter(row=>row[7]).length, labels:labels.size,
      mismatchedSteps:steps.flatMap(step=>{
        const id=step[3].slice(1);
        const key={action58:58,action916:917}[id];
        const alias=key && NaraScreens.sourceLine(key);
        const entry=map.find(row=>alias?row[0].endsWith(" · "+alias+"행"):row[3].includes(step[3]));
        const number=Number(entry?.[0].match(/(\d+)행$/)?.[1]);
        const target=screenFrom(step[4]);
        const linked=alias?target==="answerOne":NaraScreens.sourceLine(NaraScreens.featureRows[id])===number&&NaraScreens.surfaces.get(id)?.title.startsWith(number+" · ");
        return linked&&step[2].endsWith(" · "+number+"행")?[]:[{id,number,title:step[2],target}];
      }),
      lost:[...NaraScreens.surfaces.keys()].filter(id=>!rowsByScreen.has(id) && !shots.some(row=>screenFrom(row[4])===id))
    }));
    assert.equal(routes.length, routeSources.labels + routeSources.links);
    assert.equal(new Set(routeSources.keys).size, routeSources.keys.length);
    assert.deepEqual(routeSources.lost, []);
    assert.deepEqual(routeSources.mismatchedSteps, []);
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
    const { checked, skippedChecked, skippedByPlatform } = await index.evaluate(({ routes, sizes, themes, phoneKeyboard }) => {
      const kb = new Set(phoneKeyboard);
      const supported = (platform, preset) => {
        const [w, h] = preset.split("x").map(Number);
        if (platform === "mac") return w >= 400 && h >= 380;
        if (platform === "web") return w >= 500 && h >= 288;
        if (platform === "phone") return (w >= 320 && h >= 480) || (w >= 568 && h >= 320) || kb.has(preset);
        return true;
      };
      const issues = new Set(work.map(row => row[0]));
      if (issues.size !== work.length) throw Error("중복 이슈");
      for (const id of [...requests.flatMap(row => row[3]), ...map.map(row => row[4]).filter(Boolean)]) {
        if (!issues.has(String(id))) throw Error("이슈 누락 #" + id);
      }
      const reachable = new Set([...shots, ...steps, ...audit.map(row => labels.get(row[3][0])).filter(Boolean)].map(row => row[3]));
      for (const id of labels.keys()) {
        if (!reachable.has(id)) throw Error("시안 진입점 누락 " + id);
      }
      const skippedByPlatform = { mac: [], web: [], phone: [] };
      for (const platform of ["mac", "web", "phone"]) {
        for (const preset of sizes) {
          if (!supported(platform, preset)) skippedByPlatform[platform].push(preset);
        }
      }
      let count = 0;
      let skipped = 0;
      for (const color of themes) {
        theme.value = color;
        theme.dispatchEvent(new Event("change"));
        for (const preset of sizes) {
          size.value = preset;
          size.dispatchEvent(new Event("change"));
          for (const raw of routes) {
            const wanted = new URL(raw, location.href);
            if (!supported(wanted.searchParams.get("platform"), preset)) {
              skipped++;
              continue;
            }
            wanted.searchParams.set("theme", color);
            wanted.searchParams.set("size", preset);
            if (previewLink(raw) !== wanted.href) throw Error(raw + " " + preset + " " + color);
            count++;
          }
          const links = [...document.querySelectorAll("#grid a, #compare")].filter(link=>decodeURI(new URL(link.href).pathname).endsWith("/Nara-설정-비교.html"));
          if (links.length < 2) throw Error("시안 링크 누락");
          for (const link of links) {
            const url = new URL(link.href);
            const expected = supported(url.searchParams.get("platform") || "mac",preset) ? preset : null;
            if (url.searchParams.get("size") !== expected || url.searchParams.get("theme") !== color) throw Error(url.href);
          }
        }
      }
      return { checked: count, skippedChecked: skipped, skippedByPlatform };
    }, { routes, sizes, themes, phoneKeyboard: [...phoneKeyboardSizes] });
    let measured = 0;
    let skippedMeasured = 0;
    for (const [variant, screens] of previews) {
      const [platform, device, layout] = variant.split("/");
      const supportedSizes = sizes.filter(preset => isSizeSupported(platform, preset));
      const minSize = platform === "mac" ? "400x380" : platform === "web" ? "500x288" : "667x200";
      const altSmallSize = platform === "mac" ? "400x380" : platform === "web" ? "500x288" : "320x480";
      for (const theme of themes) {
        const url = new URL(target);
        const screen = platform !== "phone" && layout === "a" ? "accounts" : "answerLong";
        const initialSize = platform === "phone" ? "320x480" : "1440x900";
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
        const selectable = await index.locator("#screen option").evaluateAll(options => options.map(o => o.value));
        const supported = new Set(selectable);
        assert.equal(supported.size, selectable.length, variant + " 시안 주소 중복");
        assert.deepEqual([...screens].filter(id => !supported.has(id)), [], variant);
        if (screen === "answerLong") {
          const thread = body.locator(".threadDock").first();
          const restoreThread = platform === "mac" && await thread.isVisible();
          await index.locator("#size").selectOption(minSize);
          if (restoreThread) {
            await thread.waitFor({ state: "hidden" });
            await index.locator("#size").selectOption("1440x900");
            await thread.waitFor({ state: "visible" });
            await index.locator("#size").selectOption(minSize);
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
        const frames = await index.evaluate(async ([question, allowedSizes, smallA, smallB]) => {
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
          for (const preset of allowedSizes) {
            await resize(preset);
            const view = frame.contentWindow;
            if (frame.getBoundingClientRect().width <= 0 || !view.document.body.innerText.trim()) throw Error(location.href);
            if (question) {
              const card = doc.querySelector(".replyCard");
              const composer = doc.querySelector(".compose>div,.phonewrite");
              const attach = composer.querySelector("button[aria-label=첨부],button[data-more=composer]");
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
            await resize(smallA);
            doc.querySelector(".replyContinue").click();
            await new Promise(requestAnimationFrame);
            if (doc.querySelector(".replyContinue").innerText !== "답변 보내기") throw Error(location.href);
            actions(doc.querySelector(".replyCard"));
            await resize(smallB);
            actions(doc.querySelector(".replyCard"));
            doc.querySelector(".replyActions button").click();
            await resize(smallA);
            if (doc.querySelector(".replyWrite textarea").value !== "직접 쓴 답\n두 번째 줄") throw Error(location.href);
            frame.contentWindow.dispatchEvent(new Event("nara-drop"));
            await new Promise(requestAnimationFrame);
            await new Promise(requestAnimationFrame);
            if (!doc.querySelector(".netline")) throw Error(location.href);
            actions(doc.querySelector(".replyCard"));
          }
          return results;
        }, [screen === "answerLong", supportedSizes, minSize, altSmallSize]);
        assert.deepEqual(frames, supportedSizes.map(value => [value, value]), variant + theme);
        measured += frames.length;
        skippedMeasured += sizes.length - supportedSizes.length;
        if (screen !== "answerLong") continue;
        url.searchParams.set("screen", "listen");
        url.searchParams.set("recording", "1");
        await index.goto(url.href);
        const voice = body.locator(".voiceComposer");
        await voice.waitFor();
        const voiceSizes = platform === "phone" ? ["320x480", "568x320", "667x200"] : [minSize, "1440x900"];
        for (const size of voiceSizes) {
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
        await composerTool(body, "말하기");
        const prompt = platform === "phone" && device !== "web" ? "시작" : "마이크 사용 권한";
        await body.getByText(prompt, { exact: true }).waitFor();
        assert.equal(await voice.count(), 0);
        await index.click("#reset");
        assert.equal(new URL(index.url()).searchParams.has("recording"), false);
        await index.selectOption("#screen", "listen");
        await index.frameLocator("iframe").first().getByText(prompt, { exact: true }).waitFor();
        assert.equal(await index.locator("iframe").first().contentFrame().locator(".voiceComposer").count(), 0);
      }
    }
    let measuredControls = 0;
    for (const [platform, layout, size, minHit] of [
      ["mobileWeb", "b", "320x480", 48],
      ["phone", "a", "320x480", 48],
      ["phone", "b", "320x480", 44],
      ["phone", "a", "884x852", 48],
      ["phone", "b", "1180x820", 44],
    ]) {
      const samples = [["forkConfirm", ".naraForkRoot button", 4]];
      if (size === "320x480") samples.push(["mirrorAndroid", ".mirTabs button", 3]);
      if (platform === "mobileWeb") samples.push(
        ["menuBot", ".naraPopupItem", 8],
        ["onboardTools", ".npgn button, .nitl button", 6],
        ["pmWorkTasks", ".naraPmInlineLink", 4],
        ["pmWorkTaskDetail", ".naraPmBackBtn, .naraPmIconBtn, .naraPmCardActions button", 4],
        ["answerMany", ".replyActions button", 2],
        ["rendered", ".latestAction", 1],
        ["botHeader", ".naraBotRow:not(.naraBotSearchRow) :is(.naraBotBack, .naraBotAction)", 3],
        ["botHeader", ".naraBotSearchRow .naraBotAction", 3, "대화에서 찾기"],
      );
      for (const theme of themes) for (const [screen, selector, expected, action] of samples) {
        const label = [platform, layout, size, theme, screen].join(" ");
        const url = new URL(target);
        url.search = new URLSearchParams({ platform, layout, size, theme, screen });
        await index.goto(url.href);
        const frame = currentPreview(index);
        if (action) await frame.getByRole("button", { name: action, exact: true }).click();
        const buttons = frame.locator(selector);
        await buttons.first().waitFor();
        const metrics = await buttons.evaluateAll(items => items.map(button => {
          const r = button.getBoundingClientRect();
          const box = button.parentElement.getBoundingClientRect();
          return [innerWidth + "x" + innerHeight, r.width, r.height, r.top, r.left - box.left, box.right - r.right];
        }));
        assert.equal(metrics.length, expected, label);
        for (const [viewport, width, height] of metrics) {
          assert.equal(viewport, size, label);
          assert.ok(Math.min(width, height) >= minHit - 0.5, label + " " + width + "x" + height);
        }
        if (screen === "mirrorAndroid") {
          assert.ok(metrics.every(([, , height, top, left, right]) =>
            height <= minHit + 0.5 && Math.abs(top - metrics[0][3]) < 1 && Math.min(left, right) >= 0), label);
        }
        measuredControls += metrics.length;
      }
    }
    await index.goto(new URL("index.html?at=ask_q&dev=Android&size=344x882&theme=light", catalog).href);
    await index.waitForURL(url => url.searchParams.get("screen") === "answerTask");
    assert.equal(await index.locator("#size").inputValue(), "344x882");
    for (const [key, value] of [["platform", "mobileWeb"], ["theme", "dark"], ["screen", "answerLong"], ["size", "568x320"]]) {
      await index.locator("#" + key).selectOption(value);
    }
    await index.reload();
    assert.deepEqual(await index.evaluate(() => [platform.value, theme.value, screenPick.value, size.value]),
      ["mobileWeb", "dark", "answerLong", "568x320"]);
    assert.ok(await index.locator('#size option[value="500x400"]').evaluate(n=>n.hidden));
    assert.deepEqual(errors, []);
    dimensions = {
      routes: routes.length,
      sizes: sizes.length,
      themes: themes.length,
      checked,
      measured,
      measuredControls,
      skipped: { rules: sizeRules, checked: skippedChecked, measured: skippedMeasured, byPlatform: skippedByPlatform },
    };
    if (mode === "sizes") console.log(JSON.stringify(dimensions));
    else await index.goto(catalog.href);
  }
  const verifyDesktopPreview = async () => {
    const dpJsSource = readFileSync(new URL("desktop-preview.js", catalog), "utf8");
    assert.ok(!dpJsSource.includes("EXTRA_ICONS"), "desktop-preview.js must not define EXTRA_ICONS");
    const target = new URL("Nara-설정-비교.html", catalog);
    let checks = 0;
    const p = await context.newPage();
    p.setDefaultTimeout(9000);
    const readDockState = frame =>
      frame.locator(".app").evaluate(a => {
        const t = Array.from(a.querySelectorAll("button[aria-expanded]")).find(
          b => b.textContent.includes("스레드") || b.ariaLabel?.includes("스레드")
        );
        return {
          expanded: t?.getAttribute("aria-expanded") ?? null,
          dockVisible: Boolean(a.querySelector(".threadDock")?.offsetWidth),
          chatVisible: Boolean(a.querySelector(".chat")?.offsetWidth),
        };
      });
    try {
      const cases = [
        ["mac", 400, 380, true],
        ["web", 640, 540, true],
        ["mac", 680, 720, true],
        ["mac", 720, 640, false],
        ["web", 720, 640, false],
        ["mac", 760, 640, false],
        ["web", 760, 640, false],
        ["mac", 1100, 800, false],
        ["web", 1100, 800, false],
      ];
      for (const theme of themes) {
        for (const [plat, w, h, narrow] of cases) {
          await p.setViewportSize({ width: Math.max(w + 80, 760), height: Math.max(h + 140, 540) });
          const u = new URL(target);
          u.search = new URLSearchParams({
            screen: "desktopPreview",
            platform: plat,
            layout: "b",
            theme,
            size: `${w}x${h}`,
          }).toString();
          await p.goto(u.href);
          if (plat === "mac" && w === 1100 && h === 800) {
            const fmHref = await p.locator("#featureMap").getAttribute("href");
            const fmUrl = new URL(fmHref, p.url());
            assert.equal(fmUrl.searchParams.get("row"), String(documentLines[936]), `dp:${theme} featureMap row 936`);
            assert.equal(fmUrl.searchParams.get("theme"), theme, `dp:${theme} featureMap theme`);
          }
          const f = currentPreview(p);
          const viewer = f.getByTestId("desktop-preview-viewer");
          await viewer.waitFor();
          const metrics = await f.locator(".app").evaluate(() => {
            const svgs = [...document.querySelectorAll(".naraPreviewDockHost svg path, .naraPreviewOutList svg path")];
            const emptyPaths = svgs.filter(node => !node.getAttribute("d") || node.getAttribute("d") === "undefined").length;
            const visibleBtns = [...document.querySelectorAll(".naraPreviewDockHost button")].filter(b => b.offsetWidth > 0 && b.offsetHeight > 0);
            const minBtnH = visibleBtns.reduce((m, b) => Math.min(m, b.getBoundingClientRect().height), Infinity);
            return {
              overflowX: document.documentElement.scrollWidth - window.innerWidth,
              light: document.documentElement.classList.contains("light"),
              hasProposalBar: !!document.querySelector(".proposal-bar"),
              hasInlineCard: !!document.querySelector(".inline-result-card"),
              svgCount: svgs.length,
              emptyPaths,
              minBtnH,
              text: document.body.innerText,
            };
          });
          assert.equal(metrics.light, theme === "light", `dp:${plat}:${w}x${h}:${theme} theme`);
          assert.ok(metrics.overflowX <= 1, `dp:${plat}:${w}x${h}:${theme} overflowX=${metrics.overflowX}`);
          assert.equal(metrics.hasProposalBar, false, `dp:${plat}:${w}x${h}:${theme} no proposal bar`);
          assert.equal(metrics.hasInlineCard, false, `dp:${plat}:${w}x${h}:${theme} no B-option card`);
          assert.ok(metrics.svgCount >= 10 && metrics.emptyPaths === 0, `dp:${plat}:${w}x${h}:${theme} icons`);
          assert.ok(metrics.minBtnH >= 27.5, `dp:${plat}:${w}x${h}:${theme} minBtnH=${metrics.minBtnH}`);
          assert.ok(!metrics.text.includes("61.3%"), `dp:${plat}:${w}x${h}:${theme} no 61.3%`);
          const openState = await readDockState(f);
          if (narrow) {
            assert.deepEqual(openState, { expanded: "true", dockVisible: true, chatVisible: false }, `dp:${plat}:${w}x${h}:${theme} single preview`);
            const viewerBottom = await f.locator(".naraPreviewBody").evaluate(el => {
              el.scrollTop = el.scrollHeight;
              const rows = el.querySelectorAll("tbody tr");
              const last = rows[rows.length - 1];
              const er = el.getBoundingClientRect();
              const lr = last.getBoundingClientRect();
              return { scrollTop: el.scrollTop, end: er.bottom - lr.bottom, h: lr.height };
            });
            assert.ok(viewerBottom.scrollTop > 0 && viewerBottom.h > 0 && viewerBottom.end >= -1, `dp:${plat}:${w}x${h}:${theme} viewer bottom ${JSON.stringify(viewerBottom)}`);
            if (w === 400) {
              const body = viewer.locator(".naraPreviewBody");
              const picker = f.getByRole("combobox", { name: "결과 파일 선택" });
              assert.equal(await f.locator(".naraPreviewFileStrip").isVisible(), false);
              await picker.selectOption({label:"노트북"});
              assert.ok(await body.evaluate(n => n.scrollTop <= 1), `dp:${theme} changed file starts at top`);
              await picker.selectOption({label:"HTML"});
              const source = viewer.getByTestId("file-viewer-mode-source");
              const find = viewer.getByTestId("file-viewer-find-input");
              await source.click();
              await find.dispatchEvent("compositionstart");
              await viewer.getByTestId("file-viewer-mode-preview").click();
              await source.click();
              await find.fill("</section>");
              const hit = viewer.locator('tr[data-match="true"]');
              assert.ok(await hit.evaluate(row => {
                const r = row.getBoundingClientRect();
                return ["pre", ".naraPreviewBody"].every(selector => {
                  const box = row.closest(selector).getBoundingClientRect();
                  return r.top >= box.top - 1 && r.bottom <= box.bottom + 1;
                });
              }), `dp:${theme} last search result visible after interrupted composition`);
            }
            await f.getByTestId("nara-dock-back").click();
            await p.waitForTimeout(80);
            assert.deepEqual(await readDockState(f), { expanded: "false", dockVisible: false, chatVisible: true }, `dp:${plat}:${w}x${h}:${theme} back to chat`);
            const firstBackPos = await f.locator(".app").evaluate(() => {
              const log = document.querySelector(".historyLog");
              const lastRow = document.querySelector('.naraPreviewOutRow[data-select-format="svg"]');
              const lr = lastRow.getBoundingClientRect();
              const logR = log.getBoundingClientRect();
              const comp = document.querySelector(".compose textarea").getBoundingClientRect();
              return {
                scrollTop: log.scrollTop,
                rowEnd: logR.bottom - lr.bottom,
                rowVisible: lr.height > 0,
                composerBottom: window.innerHeight - comp.bottom,
                composerH: comp.height,
              };
            });
            assert.ok(firstBackPos.scrollTop > 0 && firstBackPos.rowVisible && firstBackPos.rowEnd >= -1, `dp:${plat}:${w}x${h}:${theme} initial back shows bottom ${JSON.stringify(firstBackPos)}`);
            assert.ok(firstBackPos.composerH >= 20 && firstBackPos.composerBottom >= -1, `dp:${plat}:${w}x${h}:${theme} composer bottom ${JSON.stringify(firstBackPos)}`);
            if (plat === "web" && w === 640) {
              const threadToggle = f.locator(".titlebar .threadButton");
              await threadToggle.click();
              await p.waitForTimeout(60);
              assert.deepEqual(await readDockState(f), { expanded: "true", dockVisible: true, chatVisible: false }, `dp:640:${theme} thread toggle open`);
              await threadToggle.click();
              await p.waitForTimeout(60);
              assert.deepEqual(await readDockState(f), { expanded: "false", dockVisible: false, chatVisible: true }, `dp:640:${theme} thread toggle close`);
            }
            const composer = f.getByLabel("메시지", { exact: true });
            await composer.fill("좁은 창 초안 유지 확인");
            const midScroll = await f.locator(".historyLog").evaluate(el => {
              const targetTop = Math.min(220, Math.max(40, Math.floor((el.scrollHeight - el.clientHeight) / 2)));
              el.scrollTop = targetTop;
              el.dispatchEvent(new Event("scroll"));
              return el.scrollTop;
            });
            assert.ok(midScroll > 0, `dp:${plat}:${w}x${h}:${theme} midScroll > 0`);
            await f.locator('.naraPreviewOutRow[data-select-format="html"]').evaluate(b => b.click());
            assert.deepEqual(await readDockState(f), { expanded: "true", dockVisible: true, chatVisible: false }, `dp:${plat}:${w}x${h}:${theme} open html`);
            const picker = f.getByRole("combobox", { name: "결과 파일 선택" });
            for (const label of ["차트","표","노트북"]) {
              if (await picker.isVisible()) await picker.selectOption({label});
              else await f.locator(".naraPreviewFileStrip").getByRole("button", { name:label }).click();
            }
            assert.ok((await viewer.innerText()).includes("72.7%"), `dp:${plat}:${w}x${h}:${theme} nb 72.7%`);
            await f.getByTestId("nara-dock-back").click();
            await p.waitForTimeout(80);
            const afterMultiBack = await f.locator(".historyLog").evaluate(el => el.scrollTop);
            assert.ok(Math.abs(afterMultiBack - midScroll) <= 1, `dp:${plat}:${w}x${h}:${theme} narrow multi-file scroll preserved ${midScroll}->${afterMultiBack}`);
            assert.equal(await composer.inputValue(), "좁은 창 초안 유지 확인", `dp:${plat}:${w}x${h}:${theme} draft after back`);
          } else {
            assert.deepEqual(openState, { expanded: "true", dockVisible: true, chatVisible: true }, `dp:${plat}:${w}x${h}:${theme} split dock state`);
            const boxes = await f.locator(".app").evaluate(() => {
              const c = document.querySelector(".chat").getBoundingClientRect();
              const d = document.querySelector(".threadDock").getBoundingClientRect();
              return { chatW: c.width, chatRight: c.right, dockLeft: d.left, dockW: d.width };
            });
            assert.ok(boxes.chatW >= 220 && boxes.dockW >= 300 && boxes.dockLeft >= boxes.chatRight - 1, `dp:${plat}:${w}x${h}:${theme} split ${JSON.stringify(boxes)}`);
            if (w === 1100 && h === 800) {
              const label = `dp:${plat}:${w}x${h}:${theme}`;
              const threadToggle = f.locator(".titlebar .threadButton");
              await threadToggle.click();
              await p.waitForTimeout(40);
              assert.deepEqual(await readDockState(f), { expanded: "false", dockVisible: false, chatVisible: true }, `${label} close dock`);
              const fileList = f.getByTestId("desktop-preview-file-list");
              await fileList.scrollIntoViewIfNeeded();
              await fileList.getByRole("button", { name: /poster-channel-chart\.json/ }).click();
              await p.waitForTimeout(40);
              assert.deepEqual(await readDockState(f), { expanded: "true", dockVisible: true, chatVisible: true }, `${label} click file opens dock synced`);
              await threadToggle.click();
              await p.waitForTimeout(40);
              assert.deepEqual(await readDockState(f), { expanded: "false", dockVisible: false, chatVisible: true }, `${label} close dock first click`);
              await fileList.getByRole("button", { name: /poster-apply\.html/ }).click();
              await p.waitForTimeout(40);
              assert.deepEqual(await readDockState(f), { expanded: "true", dockVisible: true, chatVisible: true }, `${label} reopen html`);
              assert.ok((await viewer.innerText()).includes("현장 수령 · 연남 생활문화센터 2층 안내 데스크"), `${label} html preview parity`);
              const composer = f.getByLabel("메시지", { exact: true });
              const draftText = "인쇄소 넘기기 전 도련 3mm 확인";
              await composer.fill(draftText);
              const log = f.locator(".historyLog");
              const savedScroll = await log.evaluate(el => {
                const targetTop = Math.min(140, Math.max(24, Math.floor((el.scrollHeight - el.clientHeight) / 2)));
                el.scrollTop = targetTop;
                el.dispatchEvent(new Event("scroll"));
                return el.scrollTop;
              });
              assert.ok(savedScroll > 0, `${label} scroll > 0`);
              assert.equal(await viewer.locator("script, iframe, object, embed").count(), 0, `${label} html no active`);
              const sourceBtn = viewer.getByTestId("file-viewer-mode-source");
              await sourceBtn.click();
              await f.locator(".htmlResult pre").waitFor();
              assert.equal(await sourceBtn.evaluate(n => document.activeElement === n), true, `${label} focus stays on source btn`);
              assert.equal(await viewer.locator(".naraPreviewNotice").isVisible(), false, `${label} notice hidden in source`);
              const findInput = viewer.getByTestId("file-viewer-find-input");
              const imeDetached = await findInput.evaluate(n => {
                n.focus();
                n.dispatchEvent(new CompositionEvent("compositionstart", { bubbles: true }));
                n.value = "시";
                n.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertCompositionText", data: "시", isComposing: true }));
                const detached = !n.isConnected;
                n.dispatchEvent(new CompositionEvent("compositionend", { bubbles: true, data: "시" }));
                return detached;
              });
              assert.equal(imeDetached, false, `${label} IME input not detached`);
              await findInput.fill("</section>");
              assert.equal(await viewer.getByTestId("file-viewer-find-count").innerText(), "1 / 1", `${label} find last tag`);
              const lastHit = await viewer.locator(".naraPreviewSourcePre").evaluate(pre => {
                const row = pre.querySelector('tr[data-match="true"]');
                const pr = pre.getBoundingClientRect();
                const rr = row.getBoundingClientRect();
                return {
                  scrollTop: pre.scrollTop,
                  scrollHeight: pre.scrollHeight,
                  clientHeight: pre.clientHeight,
                  inView: rr.top >= pr.top - 1 && rr.bottom <= pr.bottom + 1,
                };
              });
              assert.ok(lastHit.scrollTop > 0 && lastHit.inView, `${label} last hit scrolled into view ${JSON.stringify(lastHit)}`);
              await findInput.fill("<tr>");
              assert.match(await viewer.getByTestId("file-viewer-find-count").innerText(), /^1 \/ [2-9]\d*$/, `${label} multi hit`);
              const nextBtn = viewer.getByRole("button", { name: "다음 일치" });
              await nextBtn.click();
              assert.match(await viewer.getByTestId("file-viewer-find-count").innerText(), /^2 \/ [2-9]\d*$/, `${label} next hit`);
              assert.equal(await nextBtn.evaluate(n => document.activeElement === n), true, `${label} focus stays on next btn`);
              const preScrollBeforeCopy = await viewer.locator(".naraPreviewSourcePre").evaluate(pre => {
                pre.scrollTop = pre.scrollHeight;
                return pre.scrollTop;
              });
              await viewer.getByTestId("desktop-preview-copy").click();
              await findInput.focus();
              await p.waitForTimeout(1650);
              const afterCopy = await viewer.locator(".naraPreviewSourcePre").evaluate(pre => pre.scrollTop);
              assert.ok(Math.abs(afterCopy - preScrollBeforeCopy) <= 1, `${label} copy timer keeps pre scroll ${preScrollBeforeCopy}->${afterCopy}`);
              assert.equal(await findInput.evaluate(n => document.activeElement === n), true, `${label} copy timer keeps find focus`);
              await viewer.getByTestId("desktop-preview-expand").click();
              await f.locator(".previewLarge").waitFor();
              await p.keyboard.press("Escape");
              await f.locator(".previewLarge").waitFor({ state: "hidden" });
              const focusedAfterEsc = await f.locator(".app").evaluate(() =>
                document.activeElement?.hasAttribute("data-fv-expand")
              );
              assert.equal(focusedAfterEsc, true, `${label} esc focus restore`);
              const scrollAfterViewerOps = await log.evaluate(el => el.scrollTop);
              assert.ok(Math.abs(scrollAfterViewerOps - savedScroll) <= 1, `${label} viewer ops scroll preserved ${savedScroll}->${scrollAfterViewerOps}`);
              await fileList.scrollIntoViewIfNeeded();
              const fileSwitchScroll = await log.evaluate(el => el.scrollTop);
              await fileList.getByRole("button", { name: /poster-channel-chart\.json/ }).click();
              assert.ok((await viewer.innerText()).includes("72.7%"), `${label} chart 72.7%`);
              const chartBar = viewer.getByRole("button", { name: /뉴스레터 링크/ });
              await chartBar.click();
              assert.ok((await viewer.locator(".naraPreviewChartNote").innerText()).includes("뉴스레터 링크"), `${label} chart select`);
              assert.equal(await chartBar.evaluate(n => document.activeElement === n), true, `${label} chart bar keeps focus`);
              await viewer.getByTestId("file-viewer-mode-source").click();
              assert.ok((await viewer.locator("pre").innerText()).includes('"value": 72.7'), `${label} chart source`);
              await fileList.getByRole("button", { name: /poster-registrations\.csv/ }).click();
              assert.ok((await viewer.innerText()).includes("=SUM(D2:D5)"), `${label} csv formula text`);
              const tsvBtn = viewer.getByRole("button", { name: "TSV", exact: true });
              await tsvBtn.click();
              assert.equal(await viewer.locator(".naraPreviewFileName").innerText(), "poster-registrations.tsv", `${label} tsv name`);
              assert.equal(await tsvBtn.evaluate(n => document.activeElement === n), true, `${label} tsv btn keeps focus`);
              const dialectStyles = await viewer.locator(".naraPreviewTableBar").evaluate(bar => {
                const csv = bar.querySelector('[data-table-dialect="csv"]');
                const tsv = bar.querySelector('[data-table-dialect="tsv"]');
                return {
                  csvBg: getComputedStyle(csv).backgroundColor,
                  tsvBg: getComputedStyle(tsv).backgroundColor,
                  tsvH: tsv.getBoundingClientRect().height,
                };
              });
              assert.notEqual(dialectStyles.csvBg, dialectStyles.tsvBg, `${label} csv/tsv active style distinct`);
              assert.ok(dialectStyles.tsvH >= 27.5, `${label} tsv height >= 28`);
              await viewer.getByTestId("file-viewer-mode-source").click();
              assert.ok((await viewer.locator("pre").innerText()).includes("\t"), `${label} tsv tabs`);
              await fileList.getByRole("button", { name: /poster-launch-brief\.md/ }).click();
              assert.ok((await viewer.innerText()).includes("72.7%"), `${label} md 72.7%`);
              await fileList.getByRole("button", { name: /poster-analysis\.ipynb/ }).click();
              const nbText = await viewer.innerText();
              const savedChart = await viewer.getByRole("img", { name: "저장된 노트북 수량 확인 막대" }).evaluate(n => n.outerHTML);
              assert.ok(nbText.includes("저장된 결과만 보여 줘요") && nbText.includes("72.7%"), `${label} nb 72.7%`);
              assert.equal(await viewer.getByRole("button", { name: /실행|Run/ }).count(), 0, `${label} nb no run`);
              await viewer.getByTestId("file-viewer-mode-source").click();
              const nbSource = (await viewer.locator("pre .lc").allTextContents()).join("\n");
              const nbOutputs = JSON.parse(nbSource).cells.flatMap(cell => cell.outputs ?? []);
              assert.equal(nbOutputs.find(out => out.data?.["image/svg+xml"])?.data["image/svg+xml"].join(""), savedChart, `${label} saved notebook figure`);
              assert.ok(nbSource.includes('"nbformat": 4') && nbSource.includes("image/svg+xml") && nbSource.includes("approved = sum(r[3]"), `${label} nb source parity`);
              await fileList.getByRole("button", { name: /poster-v2\.svg/ }).click();
              assert.equal(await viewer.locator("svg script").count(), 0, `${label} svg no script`);
              const zoomInBtn = viewer.getByRole("button", { name: "배율 확대", exact: true });
              await zoomInBtn.click();
              assert.ok((await viewer.innerText()).includes("125%"), `${label} svg zoom`);
              assert.equal(await zoomInBtn.evaluate(n => document.activeElement === n), true, `${label} svg zoom keeps focus`);
              await viewer.getByRole("button", { name: "화면에 맞추기", exact: true }).click();
              assert.ok((await viewer.innerText()).includes("100%"), `${label} svg reset`);
              await f.locator(".app").evaluate(() => {
                Object.defineProperty(navigator, "clipboard", {
                  configurable: true,
                  value: { writeText: () => Promise.reject(new Error("denied")) },
                });
                document.execCommand = () => false;
              });
              await viewer.getByTestId("desktop-preview-expand").click();
              const expViewer = f.getByTestId("desktop-preview-expanded");
              await expViewer.waitFor();
              const expandedHeader = await expViewer.locator(".naraPreviewHead").evaluate(node => {
                const css = getComputedStyle(node);
                return [css.borderBottomWidth, css.backgroundColor];
              });
              assert.deepEqual(expandedHeader, ["0px", "rgba(0, 0, 0, 0)"], label);
              await expViewer.getByTestId("desktop-preview-copy").click();
              const toastInDialog = await f.locator(".app").evaluate(() => {
                const dlg = document.querySelector(".naraPreviewDialog");
                const t = document.querySelector('[data-testid="desktop-preview-toast"]');
                return { inDialog: Boolean(dlg && t && dlg.contains(t)), hidden: t?.hidden, text: t?.textContent };
              });
              assert.equal(toastInDialog.inDialog, true, `${label} toast mounted inside open dialog`);
              assert.equal(toastInDialog.hidden, false, `${label} toast visible in dialog`);
              assert.equal(toastInDialog.text, "복사할 수 없어요. 원문에서 직접 선택해 주세요.", `${label} copy fail toast`);
              assert.equal(await expViewer.getByTestId("desktop-preview-copy").getAttribute("data-copied"), "false", `${label} copy fail state`);
              await f.getByTestId("desktop-preview-restore").click();
              await f.locator(".previewLarge").waitFor({ state: "hidden" });
              const focusedAfterRestore = await f.locator(".app").evaluate(() =>
                document.activeElement?.hasAttribute("data-fv-expand")
              );
              assert.equal(focusedAfterRestore, true, `${label} restore focus`);
              assert.equal(await composer.inputValue(), draftText, `${label} draft preserved`);
              const afterScroll = await log.evaluate(el => el.scrollTop);
              assert.ok(Math.abs(afterScroll - fileSwitchScroll) <= 1, `${label} scroll preserved ${fileSwitchScroll}->${afterScroll}`);
            }
          }
          checks++;
        }

        await p.setViewportSize({ width: 1200, height: 920 });
        const uResize = new URL(target);
        uResize.search = new URLSearchParams({
          screen: "desktopPreview",
          platform: "web",
          layout: "b",
          theme,
          size: "1100x800",
        }).toString();
        await p.goto(uResize.href);
        const rf = currentPreview(p);
        const rViewer = rf.getByTestId("desktop-preview-viewer");
        await rViewer.waitFor();
        await rf.getByTestId("desktop-preview-file-list").getByRole("button", { name: /poster-analysis\.ipynb/ }).click();
        assert.equal(await rViewer.getAttribute("data-format"), "notebook", `dp:resizeA:${theme} init nb`);
        const rComposer = rf.getByLabel("메시지", { exact: true });
        await rComposer.fill("리사이즈 초안 유지");
        const rScroll = await rf.locator(".historyLog").evaluate(el => {
          el.scrollTop = 160;
          el.dispatchEvent(new Event("scroll"));
          return el.scrollTop;
        });
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "720px";
          iframe.style.height = "640px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await p.waitForTimeout(80);
        assert.deepEqual(await readDockState(rf), { expanded: "true", dockVisible: true, chatVisible: true }, `dp:resizeA:${theme} 720 keeps side-by-side open`);
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "640px";
          iframe.style.height = "540px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await p.waitForTimeout(80);
        assert.deepEqual(await readDockState(rf), { expanded: "true", dockVisible: true, chatVisible: false }, `dp:resizeA:${theme} 640 single preview`);
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "1100px";
          iframe.style.height = "800px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await p.waitForTimeout(100);
        assert.deepEqual(await readDockState(rf), { expanded: "true", dockVisible: true, chatVisible: true }, `dp:resizeA:${theme} wide restores dock`);
        assert.equal(await rViewer.getAttribute("data-format"), "notebook", `dp:resizeA:${theme} wide keeps nb`);
        assert.equal(await rComposer.inputValue(), "리사이즈 초안 유지", `dp:resizeA:${theme} wide keeps draft`);
        const rScrollAfterA = await rf.locator(".historyLog").evaluate(el => el.scrollTop);
        assert.ok(Math.abs(rScrollAfterA - rScroll) <= 1, `dp:resizeA:${theme} wide keeps scroll ${rScroll}->${rScrollAfterA}`);

        await rf.locator(".titlebar .threadButton").click();
        await p.waitForTimeout(50);
        assert.deepEqual(await readDockState(rf), { expanded: "false", dockVisible: false, chatVisible: true }, `dp:resizeClosed:${theme} closed at 1100`);
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "640px";
          iframe.style.height = "540px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await p.waitForTimeout(80);
        assert.deepEqual(await readDockState(rf), { expanded: "false", dockVisible: false, chatVisible: true }, `dp:resizeClosed:${theme} stays closed at 640`);
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "1100px";
          iframe.style.height = "800px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await p.waitForTimeout(80);
        checks++;

        await rf.getByTestId("desktop-preview-file-list").getByRole("button", { name: /poster-v2\.svg/ }).evaluate(b => b.click());
        assert.equal(await rViewer.getAttribute("data-format"), "svg", `dp:resizeB:${theme} init svg`);
        await rComposer.fill("재생성 초안 유지");
        const rScrollB = await rf.locator(".historyLog").evaluate(el => {
          el.scrollTop = 150;
          el.dispatchEvent(new Event("scroll"));
          return el.scrollTop;
        });
        await rViewer.getByTestId("desktop-preview-expand").click();
        await rf.getByTestId("desktop-preview-expanded").waitFor();
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "500px";
          iframe.style.height = "400px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await rf.locator(".app.tightDesk").waitFor();
        assert.equal(await rf.locator(".phone").count(), 0, `dp:resizeB:${theme} keeps desktop preview`);
        const smallViewer = rf.getByTestId("desktop-preview-expanded");
        assert.equal(await smallViewer.getAttribute("data-format"), "svg");
        assert.ok(await smallViewer.evaluate(el => {
          const r = el.closest("dialog").getBoundingClientRect();
          return r.left >= -1 && r.right <= innerWidth + 1 && r.top >= -1 && r.bottom <= innerHeight + 1;
        }));
        await p.keyboard.press("Escape");
        await rf.locator(".previewLarge").waitFor({state:"hidden"});
        assert.equal(await rViewer.count(), 1);
        await rViewer.getByTestId("desktop-preview-expand").click();
        await smallViewer.waitFor();
        await p.evaluate(() => {
          const iframe = document.querySelector("iframe");
          iframe.style.width = "1100px";
          iframe.style.height = "800px";
          iframe.contentWindow.dispatchEvent(new Event("resize"));
        });
        await rf.getByTestId("desktop-preview-expanded").waitFor();
        await p.waitForTimeout(100);
        const focusedCloseOnRemount = await rf.locator(".app").evaluate(() =>
          document.activeElement?.hasAttribute("data-fv-close-expand")
        );
        assert.equal(focusedCloseOnRemount, true, `dp:resizeB:${theme} restored expansion focuses close`);
        await rf.getByTestId("desktop-preview-restore").click();
        await rf.locator(".previewLarge").waitFor({ state: "hidden" });
        assert.equal(await rViewer.getAttribute("data-format"), "svg", `dp:resizeB:${theme} resize keeps svg`);
        assert.equal(await rComposer.inputValue(), "재생성 초안 유지", `dp:resizeB:${theme} resize keeps draft`);
        const rScrollAfterB = await rf.locator(".historyLog").evaluate(el => el.scrollTop);
        assert.ok(Math.abs(rScrollAfterB - rScrollB) <= 1, `dp:resizeB:${theme} resize keeps scroll ${rScrollB}->${rScrollAfterB}`);
        await rViewer.getByRole("button", { name: "배율 확대", exact: true }).click();
        assert.ok((await rViewer.innerText()).includes("125%"), `dp:resizeB:${theme} single click zoom 125% no dup handler`);
        assert.ok(!(await rViewer.innerText()).includes("150%"), `dp:resizeB:${theme} no double zoom`);
        checks++;
      }
    } finally {
      await p.close();
    }
    return checks;
  };
  if (mode === "focused" && query === "pair") {
    const target = new URL("Nara-설정-비교.html", catalog);
    const { rows } = await index.evaluate(() => ({ rows: map }));
    for (const [key, dev, layout] of [[1032, "iPhone", "b"], [1033, "Android", "a"]]) {
      const line = documentLines[key];
      const row = rows.find(item => item[0].endsWith(" " + line + "행"));
      assert.ok(row, line + "행 누락");
      assert.equal(row[0].split(" · ")[1], "13.30", line + "행 절 불일치");
      const cell = source[line - 1].split("|").at(-2).trim();
      assert.equal(row[2], cell, line + "행 본문 불일치");
      assert.equal(row[7], `Nara-설정-비교.html?screen=pair&platform=phone&layout=${layout}&theme=THEME`, dev);
    }
    const viewports = [[320, 480], [568, 320], [390, 844], [360, 640], [667, 375]];
    const checked = [];
    for (const [dev, layout] of [["iPhone", "b"], ["Android", "a"]]) {
      await index.goto(new URL(`index.html?at=st_pair&dev=${dev}`, catalog).href);
      await index.waitForURL(url => url.pathname === target.pathname && url.searchParams.get("screen") === "pair" && url.searchParams.get("layout") === layout);
      for (const theme of themes) {
        for (const [w, h] of viewports) {
          await index.setViewportSize({ width: w, height: h });
          await index.goto(`${target.href}?screen=pair&platform=phone&layout=${layout}&theme=${theme}&size=${w}x${h}`);
          const frame = currentPreview(index);
          const phone = frame.locator(".phone");
          await phone.locator(".pairflow").waitFor();
          const stats = await phone.evaluate(el => {
            const buttons = [...el.querySelectorAll(".pairflow button")];
            const rect = el.getBoundingClientRect();
            const minHit = buttons.reduce((min, b) => Math.min(min, b.getBoundingClientRect().height), Infinity);
            const overflow = document.documentElement.scrollWidth > innerWidth + 1;
            const text = el.querySelector(".pairflow").innerText;
            const hasLight = document.documentElement.classList.contains("light");
            return { text, count: buttons.length, minHit, overflow, hasLight, w: rect.width, h: rect.height };
          });
          assert.equal(stats.hasLight, theme === "light", `${dev} ${theme} ${w}x${h} theme`);
          assert.equal(stats.overflow, false, `${dev} ${theme} ${w}x${h} overflow`);
          assert.equal(stats.count, 3, `${dev} ${theme} ${w}x${h} button count`);
          assert.ok(stats.minHit >= 44, `${dev} ${theme} ${w}x${h} minHit ${stats.minHit}`);
          for (const expected of ["휴대폰과 기기", "휴대폰 연결", "QR 코드 스캔", "주소와 코드로 연결", "나중에 연결"]) {
            assert.ok(stats.text.includes(expected), `${dev} ${theme} ${w}x${h} missing ${expected}`);
          }
          checked.push([dev, layout, theme, `${w}x${h}`]);
        }
        await index.setViewportSize({ width: 390, height: 844 });
        await index.goto(`${target.href}?screen=pair&platform=phone&layout=${layout}&theme=${theme}&size=390x844`);
        const frame = index.frameLocator("iframe");
        const flow = frame.locator(".pairflow");
        await flow.getByRole("button", { name: "주소와 코드로 연결" }).click();
        const host = flow.getByLabel("Mac 주소");
        const code = flow.getByLabel("연결 코드");
        await host.fill("bad host");
        await code.fill("DEMO-0000");
        await flow.getByRole("button", { name: "코드 확인" }).click();
        await flow.getByRole("alert").waitFor();
        assert.equal(await host.inputValue(), "bad host", `${dev} ${theme} keep host on error`);
        assert.equal(await code.inputValue(), "DEMO-0000", `${dev} ${theme} keep code on error`);
        await flow.getByRole("button", { name: "다시 시도" }).waitFor();
        await host.fill("nara.example.invalid");
        await code.fill("DEMO-1234");
        await flow.getByRole("button", { name: "코드 확인" }).click();
        await flow.getByText("482 913", { exact: true }).waitFor();
        await flow.getByRole("button", { name: "취소" }).click();
        await flow.getByRole("button", { name: "나중에 연결" }).click();
        await frame.locator(".emptyPhone").getByText("연결된 Mac이 없어요").waitFor();
        await frame.locator(".emptyPhone").getByRole("button", { name: "Mac 연결" }).click();
        await flow.getByRole("button", { name: "QR 코드 스캔" }).waitFor();
        await frame.locator(".phoneheader button").first().click();
        await frame.locator(".emptyPhone").waitFor();
        await index.goto(`${target.href}?screen=lost&platform=phone&layout=${layout}&theme=${theme}&size=320x480`);
        await frame.locator(".pairflow").getByText("권한을 거절했어요. 주소와 코드로 연결하거나 나중에 연결할 수 있어요.").waitFor();
        await frame.locator(".pairflow").getByRole("button", { name: "나중에 연결" }).click();
        await frame.locator(".emptyPhone").waitFor();
        await index.goto(`${target.href}?screen=paired&platform=phone&layout=${layout}&theme=${theme}&size=390x844`);
        assert.equal(await frame.locator(".pairflow").count(), 0, `${dev} ${theme} paired must not force pair`);
        await frame.locator(".phoneheader button").first().click();
        await frame.getByRole("dialog", { name: "왼쪽 메뉴" }).getByRole("button", { name: "MacBook Pro" }).click();
        await flow.getByRole("button", { name: "취소" }).click();
        assert.equal(await frame.locator(".pairflow").count(), 0, `${dev} ${theme} paired cancel returns`);
        await index.goto(`${target.href}?screen=offline&platform=phone&layout=${layout}&theme=${theme}&size=390x844`);
        assert.equal(await frame.locator(".pairflow").count(), 0, `${dev} ${theme} offline must not force pair`);
        await frame.locator(".phoneheader button").first().click();
        await frame.getByRole("dialog", { name: "왼쪽 메뉴" }).getByRole("button", { name: "설정" }).click();
        await frame.getByRole("button", { name: "기기 연결" }).click();
        await flow.getByRole("button", { name: "나중에 연결" }).waitFor();
      }
    }
    assert.deepEqual(errors, []);
    console.log(JSON.stringify({ mode: "focused-pair", routesChecked: checked.length, themes: themes.length, viewports: viewports.length, errors: errors.length }));
  } else if (mode === "pair") {
    const { tab, needle, screen } = await index.evaluate(target => {
      if (/^\d+행$/.test(target)) return { tab: "피처맵", needle: target };
      const matches = item => item[3] === target || new URL(address(item), location.href).searchParams.get("screen") === target;
      const shot = shots.find(matches);
      const step = steps.find(matches);
      const entry = shot ?? step ?? details.find(matches);
      const row = entry && map.find(item => item[3].includes(entry[3]));
      if (row) return { tab: "피처맵", needle: row[0].split(" · ").at(-1) };
      if (!entry) return { tab: "피처맵", needle: target };
      return {
        tab: shot ? "최신 시안" : step ? "세부 동작" : "동작 대조",
        needle: entry[3],
        screen: new URL(address(entry), location.href).searchParams.get("screen"),
      };
    }, query);
    await index.locator("#tabs").getByText(tab, { exact: true }).click();
    await index.locator("#q").fill(needle);
    const entries = index.locator("article");
    const shown = screen
      ? await entries.locator("a[href]").evaluateAll((links, name) => links.some(link => new URL(link.href).searchParams.get("screen") === name), screen)
      : await entries.filter({ hasText: needle }).first().isVisible();
    console.log(JSON.stringify({
      matched: screen ? Number(shown) : await entries.count(),
      targetVisible: shown,
      errors: errors.length,
    }));
  } else if (mode === "focused" && query === "menus") {
    try {
      const checks = await verifyMenus();
      assert.deepEqual(errors, []);
      console.log(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "menus",
        themes,
        executedRuns: checks,
        skipped: ["sizes", "routes", "unrelated-screens"],
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [],
      }));
    } catch (error) {
      console.error(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "menus",
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [summarizeError(error)],
      }));
      process.exitCode = 1;
    }
  } else if (mode === "focused" && query === "desktopPreview") {
    try {
      const checks = await verifyDesktopPreview();
      assert.deepEqual(errors, []);
      console.log(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "desktopPreview",
        themes,
        executedRuns: checks,
        skipped: ["sizes", "routes", "unrelated-screens"],
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [],
      }));
    } catch (error) {
      console.error(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "desktopPreview",
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [summarizeError(error)],
      }));
      process.exitCode = 1;
    }
  } else if (mode === "focused" && query === "threadActivity") {
    console.log(JSON.stringify({scope:"focused-screen",target:query,fullCheckPassed:false,executedRuns:await verifyThreadActivity()}));
  } else if (mode === "focused" && query === "pmWorkTasks") {
    try {
      const checks = await verifyPmWorkTasks();
      assert.deepEqual(errors, []);
      console.log(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "pmWorkTasks",
        themes,
        executedRuns: checks,
        skipped: ["sizes", "routes", "unrelated-screens"],
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [],
      }));
    } catch (error) {
      console.error(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "pmWorkTasks",
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [summarizeError(error)],
      }));
      process.exitCode = 1;
    }
  } else if (mode === "focused" && query === "gallery") {
    try {
      const checks = await verifyGallery();
      assert.deepEqual(errors, []);
      console.log(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "gallery",
        themes,
        executedRuns: checks,
        skipped: ["sizes", "routes", "unrelated-screens"],
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [],
      }));
    } catch (error) {
      console.error(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: "gallery",
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [summarizeError(error)],
      }));
      process.exitCode = 1;
    }
  } else if (mode === "focused") {
    let selectedEntries = 0;
    let selectedRuns = 0;
    let executedRuns = 0;
    try {
      const { rows, screens, coverage } = await index.evaluate(() => ({
        rows: map,
        screens: [...shots, ...steps, ...details].map(r => [r[3], address(r)]),
        coverage: audit,
      }));
      const matched = screens.filter(([id, addr]) => id === query || new URL(addr, catalog).searchParams.get("screen") === query);
      if (!matched.length) throw new Error(`대상을 찾을 수 없습니다: ${query}`);
      selectedEntries = matched.length;
      const matchedScreens = new Set(matched.map(([, addr]) => new URL(addr, catalog).searchParams.get("screen")));
      const sceneById = new Map();
      for (const prefix of composerPrefixes) {
        const phone = phonePrefixes.includes(prefix);
        for (const target of scenes) {
          if (phone && target === "updateConfirm") continue;
          sceneById.set("+" + prefix + target, { target, phone });
        }
      }
      const composerById = new Map();
      for (const prefix of composerPrefixes) {
        for (const purpose of composerPurposes) composerById.set("+" + prefix + purpose, purpose);
      }
      const coverageByRef = new Map();
      for (const [, label, , refs, , state, rowSteps, alias] of coverage) {
        if (state === "제외" || !refs.length) continue;
        if (!coverageByRef.has(refs[0])) coverageByRef.set(refs[0], []);
        coverageByRef.get(refs[0]).push({ label, steps: rowSteps, alias });
      }
      const jobsByUrl = new Map();
      for (const [label, , , , , , , href] of rows) {
        if (!href) continue;
        const sample = new URL(href.replace("THEME", "dark"), catalog);
        if (!matchedScreens.has(sample.searchParams.get("screen"))) continue;
        for (const theme of themes) {
          const url = new URL(href.replace("THEME", theme), catalog);
          jobsByUrl.set(url.href, { label, url: url.href, target: url.searchParams.get("screen"), theme, platform: url.searchParams.get("platform") });
        }
      }
      const composerRuns = [];
      const mirrorRuns = [];
      const pendingByKey = new Map();
      const pendingKey = item => {
        if (item.phone !== undefined) return `scene\0${item.url}`;
        if (item.steps?.length) return `steps\0${item.url}\0${item.label}\0${JSON.stringify(item.steps)}`;
        return `verify\0${item.url}`;
      };
      const putPending = item => {
        pendingByKey.set(pendingKey(item), item);
      };
      for (const job of jobsByUrl.values()) putPending(job);
      for (const [id, addr] of matched) {
        const baseUrl = new URL(addr, catalog);
        const target = baseUrl.searchParams.get("screen");
        const platform = baseUrl.searchParams.get("platform");
        const layout = baseUrl.searchParams.get("layout");
        const purpose = composerById.get(id);
        if (purpose) {
          assert.ok(rows.some(row => row[3].includes(id)), id);
          for (const theme of themes) {
            const themed = new URL(baseUrl);
            themed.searchParams.set("theme", theme);
            composerRuns.push({ id, address: themed.href, purpose, theme });
          }
        }
        if (target === "mirrorThread" && platform === "mac" && layout === "b") {
          for (const theme of themes) {
            const mirrorUrl = new URL("index.html?platform=mac&layout=b&screen=mirrorThread&theme=" + theme, catalog);
            mirrorRuns.push({ id, url: mirrorUrl.href, theme });
          }
        }
        const scene = sceneById.get(id);
        const auditEntries = coverageByRef.get(id) || [];
        if (scene) {
          for (const theme of themes) {
            const themed = new URL(baseUrl);
            themed.searchParams.set("theme", theme);
            putPending({ label: id, url: themed.href, target, theme, phone: scene.phone, platform });
          }
        }
        if (auditEntries.length) {
          for (const entry of auditEntries) {
            for (const theme of themes) {
              const themed = new URL(baseUrl);
              themed.searchParams.set("theme", theme);
              const url = theme === "dark" ? legacy(entry.alias) : themed.href;
              putPending({ label: entry.label, url, platform, target, theme, steps: entry.steps });
            }
          }
        }
        if (!purpose && !scene && !auditEntries.length) {
          for (const theme of themes) {
            const themed = new URL(baseUrl);
            themed.searchParams.set("theme", theme);
            const job = jobsByUrl.get(themed.href);
            putPending(job || { label: id, url: themed.href, target, theme, platform });
          }
        }
      }
      const pending = [...pendingByKey.values()];
      selectedRuns = composerRuns.length + mirrorRuns.length + pending.length;
      if (!selectedRuns) throw new Error(`실행할 경로가 없습니다: ${query}`);
      const sceneRuns = pending.filter(item => item.phone !== undefined).length;
      const stepRuns = pending.filter(item => item.steps?.length).length;
      const verifyRuns = pending.length;
      const actionChecks = Object.fromEntries(specialActions.map(key => [key, 0]));
      for (const run of composerRuns) {
        await verifyComposerFlow(run);
        executedRuns++;
      }
      for (const run of mirrorRuns) {
        await verifyMirrorThread(run.url, run.theme);
        executedRuns++;
      }
      await runPendingQueue(pending, actionChecks, () => {
        executedRuns++;
      });
      if (matchedScreens.has("rendered")) {
        executedRuns += await verifyDesktopPreview();
      }
      for (const actionKey of specialActions) {
        if (matchedScreens.has(actionKey)) {
          assert.ok(actionChecks[actionKey] >= themes.length, `${actionKey} 검증이 두 테마에서 실행되지 않았습니다: ${actionChecks[actionKey]}`);
        }
      }
      assert.deepEqual(errors, []);
      const actions = Object.fromEntries(Object.entries(actionChecks).filter(([, count]) => count > 0));
      console.log(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: query,
        themes,
        selectedEntries,
        selectedRuns,
        executedRuns,
        scenarios: { composer: composerRuns.length, mirror: mirrorRuns.length, verify: verifyRuns, scene: sceneRuns, steps: stepRuns, actions },
        skipped: ["sizes", "routes", "unrelated-screens"],
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [],
      }));
    } catch (error) {
      console.error(JSON.stringify({
        scope: "focused-screen",
        fullCheckPassed: false,
        target: query,
        selectedEntries,
        selectedRuns,
        executedRuns,
        elapsedMs: Math.round(performance.now() - startedAt),
        failures: [summarizeError(error)],
      }));
      process.exitCode = 1;
    }
  } else if (mode === "all") {
    await verifyThreadActivity();
    const { rows, screens, coverage, requestsCount } = await index.evaluate(() => ({
      rows: map,
      screens: [...shots, ...steps, ...details].map(r => [r[3], address(r)]),
      requestsCount: requests.length,
      coverage: audit,
    }));
    const sourceRequestCount = readFileSync(new URL("REQUESTS.md", import.meta.url), "utf8").split("\n").filter(line => line.startsWith("| ")).slice(2).length;
    assert.equal(requestsCount, sourceRequestCount);
    const tabs = index.locator("#tabs button");
    assert.deepEqual(await tabs.allTextContents(), ["최신 시안", "피처맵", "세부 동작", "지시 목록", "이슈", "동작 대조"]);
    for (const button of await tabs.all()) {
      await button.click();
      assert.ok(await index.locator("article").first().isVisible(), await button.innerText());
    }
    const ids = new Set(screens.map(([id]) => id));
    assert.equal(ids.size, screens.length);
    assert.deepEqual(ids, new Set(await index.evaluate(() => [...labels.keys()])));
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
    const noScreen = new Set(["서버", "정책", "노출 제한", "제외"]);
    const retired = new Set([64, 457, 459, 473, 474, 576, 648, 649, 653].map(key => documentLines[key]));
    const linkedStates = new Set(["시안 동작 확인", "일부 확인", "시안 연결", "설계만 있음", "보완 시안", "코드 경로 확인",
      "웹 설정 · 시안 보완", "화면 보완", "일부 연결 · 설계 보완", "시안 보완", "추가 경로 보완 시안", "정책 차이 확인",
      "기존 설정 · 문구와 실패 시안", "속도 표시 경로 확인 · 추가 모드 시안", "현재 제한과 다음 설계", "전달 단계 시안",
      "기존 진입과 보완 시안", "설계 보완", "웹 목록 있음 · 연결 보완", "연결 누락 보고 · 보완 시안"]);
    assert.equal(rows.length, expected.size);
    for (const [label, title, criteria, refs, , state, result, href] of rows) {
      const line = Number(label.match(/(\d+)행$/)?.[1]);
      const section = source.slice(0, line).reverse().find(s => /^#+ [0-9]/.test(s))?.split(" ")[1];
      assert.equal(label.split(" · ").at(-2), section, label);
      assert.ok(!seen.has(line) && /^\| [^ |:-].*\|$/.test(source[line - 1]), label);
      assert.ok(!/^\|[ :|-]+$/.test(source[line]), label);
      if (retired.has(line)) {
        assert.equal(state, "제외", label);
        assert.equal(criteria, "신규 시안에서 제외한 조작입니다. 이전 식별자는 원본 문서에서만 관리합니다.", label);
      } else {
        const cell = source[line - 1].split("|").at(-2).trim().replace(/\[([^\]]+)\]\([^)]+\)/g, "$1");
        assert.notEqual(state, "제외", label);
        assert.equal(criteria, cell, label);
      }
      assert.equal(new Set(refs).size, refs.length, label);
      seen.add(line);
      assert.ok(title && result, label);
      assert.ok(refs.every(id => ids.has(id)), label);
      if (!href) {
        assert.ok(noScreen.has(state), label);
        assert.equal(refs.length, 0, label);
        continue;
      }
      assert.ok(refs.length > 0 && linkedStates.has(state), label);
      for (const theme of themes) {
        const url = new URL(href.replace("THEME", theme), catalog);
        assert.equal(url.pathname, new URL("Nara-설정-비교.html", catalog).pathname, label);
        jobs.push({ label, url: url.href, target: url.searchParams.get("screen"), theme });
      }
    }
    assert.deepEqual(seen, expected, "정본에서 구버전 홈을 제외한 모든 행을 피처맵과 대조합니다.");
    assert.equal(jobs.length, rows.filter(row => linkedStates.has(row[5])).length * themes.length);
    for (const prefix of composerPrefixes) {
      for (const purpose of composerPurposes) {
        const id = "+" + prefix + purpose;
        const [, address] = screens.find(([key]) => key === id);
        assert.ok(rows.some(row => row[3].includes(id)), id);
        await verifyComposerFlow({ id, address, purpose, theme: null });
      }
    }
    for (const [path, expected] of [["dev=iPhone&at=chat&sheet=model", "action694"], ["dev=iPhone&at=chat", "paired"], ["dev=Android&at=set", "prefs"], ["dev=iPhone&at=ask", "pairedConfirm"]]) {
      await index.goto(new URL("index.html?" + path, catalog).href);
      await index.waitForURL(url => url.searchParams.get("screen") === expected);
      assert.equal(await index.locator("#screen").inputValue(), expected);
      const frame = currentPreview(index);
      await frame.locator(expected === "action694" ? '.flowPhone [data-flow="694"]' : ".phone").waitFor();
      if (expected === "action694") {
        assert.match(await frame.locator(".flowPhone").innerText(), /실행 권한/);
        assert.equal(await frame.locator(".phonetabs:visible").count(), 0);
      }
    }
    await verifyMirrorThread(new URL("index.html?platform=mac&layout=b&screen=mirrorThread", catalog).href, null);
    const pending = [];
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
    for (const size of ["320x480", "390x480", "344x882", "568x320", "884x852"]) {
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
      const frameSizes = platform === "mac" ? [[400, 380], [920, 450]] : [[920, 450], [901, 313]];
      for (const [width, height] of frameSizes) {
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
          return rect(".replyCard > [role=status]").bottom <= input.top + 1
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
      if (platform === "web") {
        await index.goto(url.href);
        await frame.locator(".replyWrite textarea").waitFor();
        await index.locator("iframe").evaluate(el => { el.style.width = "500px"; el.style.height = "288px"; });
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyCard").waitFor();
        assert.ok(await frame.locator(".replyCard").evaluate(el => {
          const rect = sel => el.querySelector(sel).getBoundingClientRect();
          const input = rect(".replyWrite textarea");
          const actions = rect(".replyActions");
          const cont = rect(".replyContinue");
          const card = el.getBoundingClientRect();
          const stEl = el.querySelector("[role=status]");
          const stOk = !stEl || (() => {
            const st = stEl.getBoundingClientRect();
            return st.bottom <= card.bottom + 1 && (st.right <= cont.left + 1 || st.bottom <= input.top + 1);
          })();
          return stOk && input.bottom <= actions.top + 1 && cont.bottom <= card.bottom + 1;
        }), "web500");
      }
    }
    const measureBox = (frame, sel) => frame.locator("body").evaluate((body, selector) => {
      const doc = body.ownerDocument;
      const el = selector === "last" ? [...doc.querySelectorAll(".replyScroll [role=checkbox]")].at(-1) : doc.querySelector(selector);
      const r = el.getBoundingClientRect();
      const x = Math.round(r.left + Math.min(20, r.width / 2));
      let vis = 0;
      for (let y = Math.max(0, Math.floor(r.top)); y < Math.min(doc.defaultView.innerHeight, Math.ceil(r.bottom)); y++) {
        const hit = doc.elementFromPoint(x, y + 0.5);
        if (hit && (hit === el || el.contains(hit))) vis++;
      }
      const co = doc.querySelector(".compose>div,.phonewrite");
      const cs = getComputedStyle(co);
      return { vis, h: Math.round(r.height), outline: `${cs.outlineStyle} ${cs.outlineWidth} ${cs.outlineOffset}` };
    }, sel);
    const setFrameSize = (w, h) => index.locator("iframe").evaluate((el, [cw, ch]) => {
      el.style.width = cw + "px";
      el.style.height = ch + "px";
    }, [w, h]);
    const waitFrames = frame => frame.locator("body").evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    for (const theme of themes) {
      for (const [w, h] of [[400, 380], [960, 640]]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(w, h);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await waitFrames(frame);
        const s1 = await measureBox(frame, "last");
        assert.ok(s1.vis >= s1.h - 1, `mac ${w}x${h} ${theme} s1 ${s1.vis}/${s1.h}`);
        const ta = frame.locator(".replyWrite textarea");
        await ta.fill("줄1\n줄2\n줄3");
        await waitFrames(frame);
        const s2 = await measureBox(frame, "last");
        assert.ok(s2.vis >= s2.h - 1, `mac ${w}x${h} ${theme} s2 ${s2.vis}/${s2.h}`);
        assert.equal(s2.outline, "solid 1px -1px", `mac ${w}x${h} ${theme} 1px`);
        assert.ok(await ta.evaluate(el => el.ownerDocument.activeElement === el), `mac ${w}x${h} ${theme} focus`);
        const chat = frame.locator(".compose textarea");
        await chat.fill("초안1\n초안2");
        await waitFrames(frame);
        const s3 = await measureBox(frame, "last");
        assert.ok(s3.vis >= s3.h - 1, `mac ${w}x${h} ${theme} s3 ${s3.vis}/${s3.h}`);
        if (h <= 440 && w === 400) {
          await chat.fill("초안1");
          await waitFrames(frame);
          await frame.locator(".replyScroll").evaluate(el => { el.scrollTop = 20; });
          await waitFrames(frame);
          const before = await frame.locator(".replyScroll").evaluate(el => ({ ch: el.clientHeight, st: el.scrollTop }));
          await chat.fill("초안1\n초안2");
          await waitFrames(frame);
          const after = await frame.locator(".replyScroll").evaluate(el => ({ ch: el.clientHeight, st: el.scrollTop }));
          assert.ok(after.ch < before.ch, `mac ${w}x${h} ${theme} shrink ${before.ch}->${after.ch}`);
          assert.equal(after.st, 20, `mac ${w}x${h} ${theme} manual`);
        }
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(400, 380);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]:focus").waitFor();
        await frame.locator(".replyScroll [role=checkbox]").first().focus();
        await index.keyboard.press("ArrowDown");
        await index.keyboard.press("ArrowDown");
        await index.keyboard.press("ArrowDown");
        await waitFrames(frame);
        assert.equal((await measureBox(frame, "last")).vis, (await measureBox(frame, "last")).h, `mac kbd ${theme} s1`);
        await index.keyboard.press("Tab");
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await waitFrames(frame);
        assert.equal((await measureBox(frame, "last")).vis, (await measureBox(frame, "last")).h, `mac kbd ${theme} s2`);
        await frame.locator(".compose textarea").fill("초안1\n초안2");
        await waitFrames(frame);
        assert.equal((await measureBox(frame, "last")).vis, (await measureBox(frame, "last")).h, `mac kbd ${theme} s3`);
      }
      for (const [w, h, expectBoth] of [[400, 500, true], [400, 484, false]]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(w, h);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await frame.locator(".compose textarea").fill("초안1\n초안2");
        await waitFrames(frame);
        const last = await measureBox(frame, "last");
        const taBox = await measureBox(frame, ".replyWrite textarea");
        assert.ok(last.vis >= last.h - 1, `mac handoff ${w}x${h} ${theme} last ${last.vis}/${last.h}`);
        assert.equal(taBox.vis, taBox.h, `mac handoff ${w}x${h} ${theme} ta ${taBox.vis}/${taBox.h}`);
        if (expectBoth) {
          await frame.locator(".compose textarea").fill("초안1");
          await waitFrames(frame);
          await frame.locator(".replyScroll").evaluate(el => { el.scrollTop = 10; });
          await waitFrames(frame);
          await frame.locator(".compose textarea").fill("초안1\n초안2");
          await waitFrames(frame);
          assert.equal(await frame.locator(".replyBody").evaluate(el => el.scrollTop), 10, `mac handoff manual ${w}x${h} ${theme}`);
        }
      }
      for (const [platform, device, sA, sB, needLastFull] of [
        ["phone", "web", [320, 568], [320, 480], true],
        ["phone", "web", [344, 882], [360, 360], true],
        ["web", null, [960, 720], [500, 288], true],
      ]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        const q = { screen: "answerLong", platform, layout: "b", size: "auto", theme };
        if (device) q.device = device;
        url.search = new URLSearchParams(q).toString();
        await index.goto(url.href);
        await setFrameSize(sA[0], sA[1]);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        const ta = frame.locator(".replyWrite textarea");
        await ta.fill("줄1\n줄2\n줄3");
        await ta.evaluate(el => el.setSelectionRange(3, 5));
        await waitFrames(frame);
        await setFrameSize(sB[0], sB[1]);
        await waitFrames(frame);
        const taBox = await measureBox(frame, ".replyWrite textarea");
        assert.ok(taBox.vis >= taBox.h - 1, `${platform} ${sA.join("x")}->${sB.join("x")} ${theme} ta ${taBox.vis}/${taBox.h}`);
        assert.ok(await ta.evaluate(el => el.ownerDocument.activeElement === el), `${platform} ${sB.join("x")} ${theme} focus`);
        assert.deepEqual(await ta.evaluate(el => [el.selectionStart, el.selectionEnd]), [3, 5], `${platform} ${sB.join("x")} ${theme} cursor`);
        if (needLastFull) {
          const last = await measureBox(frame, "last");
          assert.ok(last.vis >= last.h - 1, `${platform} ${sA.join("x")}->${sB.join("x")} ${theme} last ${last.vis}/${last.h}`);
        }
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "web", layout: "b", size: "960x720", theme }).toString();
        await index.goto(url.href);
        const frame = index.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await frame.locator(".compose textarea").fill("초안1\n초안2");
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await frame.locator(".replyWrite textarea").evaluate(el => el.setSelectionRange(3, 5));
        await waitFrames(frame);
        for (const [nextSize, expectShell, expectLast, expectTa] of [["500x288", "phone", 48, 44], ["960x720", "desk", 46, 84]]) {
          await index.locator("#size").selectOption(nextSize);
          await waitFrames(frame);
          const st = await frame.locator("body").evaluate(b => {
            const d = b.ownerDocument;
            const rw = d.querySelector(".replyWrite textarea");
            const ch = d.querySelector(".compose textarea,.phonewrite textarea");
            const last = [...d.querySelectorAll(".replyScroll [role=checkbox]")].at(-1);
            return {
              shell: d.querySelector(".phone") ? "phone" : "desk",
              checked: last.getAttribute("aria-checked"),
              replyVal: rw.value,
              chatVal: ch.value,
              active: d.activeElement === rw,
              sel: [rw.selectionStart, rw.selectionEnd],
            };
          });
          assert.deepEqual(st, { shell: expectShell, checked: "true", replyVal: "줄1\n줄2\n줄3", chatVal: "초안1\n초안2", active: true, sel: [3, 5] }, `web remount reply ${nextSize} ${theme}`);
          const lb = await measureBox(frame, "last");
          const tb = await measureBox(frame, ".replyWrite textarea");
          assert.ok(lb.vis >= expectLast, `web remount reply ${nextSize} ${theme} last ${lb.vis}/${lb.h}`);
          assert.ok(tb.vis >= expectTa, `web remount reply ${nextSize} ${theme} ta ${tb.vis}/${tb.h}`);
        }
        await frame.locator(".compose textarea").focus();
        await frame.locator(".compose textarea").evaluate(el => el.setSelectionRange(2, 4));
        await waitFrames(frame);
        for (const [nextSize, expectShell] of [["500x288", "phone"], ["960x720", "desk"]]) {
          await index.locator("#size").selectOption(nextSize);
          await waitFrames(frame);
          const st = await frame.locator("body").evaluate(b => {
            const d = b.ownerDocument;
            const ch = d.querySelector(".compose textarea,.phonewrite textarea");
            return {
              shell: d.querySelector(".phone") ? "phone" : "desk",
              chatVal: ch.value,
              active: d.activeElement === ch,
              sel: [ch.selectionStart, ch.selectionEnd],
            };
          });
          assert.deepEqual(st, { shell: expectShell, chatVal: "초안1\n초안2", active: true, sel: [2, 4] }, `web remount chat ${nextSize} ${theme}`);
        }
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "phone", device: "web", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(390, 640);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await waitFrames(frame);
        assert.equal((await measureBox(frame, "last")).vis, (await measureBox(frame, "last")).h, `phoneWeb 390x640 ${theme} s1`);
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await waitFrames(frame);
        assert.equal((await measureBox(frame, "last")).vis, (await measureBox(frame, "last")).h, `phoneWeb 390x640 ${theme} s2`);
        await frame.locator(".phonewrite textarea").fill("초안1\n초안2");
        await waitFrames(frame);
        assert.equal((await measureBox(frame, "last")).vis, (await measureBox(frame, "last")).h, `phoneWeb 390x640 ${theme} s3`);
      }
      for (const [platform, device, size] of [["web", null, "500x288"], ["phone", "web", "320x480"]]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        const q = { screen: "answerLong", platform, layout: "b", size, theme };
        if (device) q.device = device;
        url.search = new URLSearchParams(q).toString();
        await index.goto(url.href);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await waitFrames(frame);
        const ta = frame.locator(".replyWrite textarea");
        await ta.fill("첫번째 줄 텍스트입니다\n두번째 줄 텍스트");
        await waitFrames(frame);
        await frame.locator(".phonewrite textarea").fill("초안1\n초안2");
        await waitFrames(frame);
        const check = await frame.locator("body").evaluate(body => {
          const doc = body.ownerDocument;
          const rbNode = doc.querySelector(".replyBody");
          const isContents = getComputedStyle(rbNode).display === "contents";
          const rb = isContents ? doc.querySelector(".replyWrite textarea").getBoundingClientRect() : rbNode.getBoundingClientRect();
          const rs = doc.querySelector(".replyScroll").getBoundingClientRect();
          const ac = doc.querySelector(".replyActions").getBoundingClientRect();
          const co = doc.querySelector(".phonewrite");
          const cs = getComputedStyle(co);
          const btns = [...doc.querySelectorAll(".replyActions button")].map(b => [b.getBoundingClientRect().width, b.getBoundingClientRect().height]);
          return {
            noOverlap: (!isContents || rs.right <= rb.left + 1 || rs.bottom <= rb.top + 1)
              && (!isContents || rs.right <= ac.left + 1 || rs.bottom <= ac.top + 1)
              && rb.bottom <= ac.top + 1 && ac.bottom <= co.getBoundingClientRect().top + 1,
            touch: btns.every(([w, h]) => w >= 44 && h >= 44),
            outline: `${cs.outlineStyle} ${cs.outlineWidth} ${cs.outlineOffset}`,
          };
        });
        assert.deepEqual(check, { noOverlap: true, touch: true, outline: "solid 1px -1px" }, `${platform} ${size} ${theme}`);
        const reach = await frame.locator("body").evaluate(body => {
          const doc = body.ownerDocument;
          const rbNode = doc.querySelector(".replyBody");
          const isContents = getComputedStyle(rbNode).display === "contents";
          const scroller = isContents ? doc.querySelector(".replyScroll") : rbNode;
          const first = doc.querySelector(".replyScroll [role=checkbox]");
          const last = [...doc.querySelectorAll(".replyScroll [role=checkbox]")].at(-1);
          const rw = doc.querySelector(".replyWrite textarea");
          const cardR = doc.querySelector(".replyCard").getBoundingClientRect();
          scroller.scrollTop = 0;
          const fr = first.getBoundingClientRect();
          const hitFirst = doc.elementFromPoint(fr.left + 20, fr.top + fr.height / 2);
          scroller.scrollTop = scroller.scrollHeight;
          const rr = scroller.getBoundingClientRect(), lr = last.getBoundingClientRect(), tr = rw.getBoundingClientRect();
          const taBounds = isContents ? cardR : rr;
          return {
            topOk: hitFirst === first || first.contains(hitFirst),
            botOk: lr.top >= rr.top - 1 && lr.bottom <= rr.bottom + 1 && tr.top >= taBounds.top - 1 && tr.bottom <= taBounds.bottom + 1,
          };
        });
        assert.deepEqual(reach, { topOk: true, botOk: true }, `${platform} ${size} ${theme} reach`);
        if (platform === "web") {
          const getScroller = () => frame.locator("body").evaluate(b => {
            const rb = b.ownerDocument.querySelector(".replyBody");
            return getComputedStyle(rb).display === "contents" ? ".replyScroll" : ".replyBody";
          });
          const scrollerSel = await getScroller();
          await frame.locator(scrollerSel).evaluate(el => { el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight - 15); });
          await frame.locator(".phonewrite textarea").focus();
          await waitFrames(frame);
          const beforeSt = await frame.locator(scrollerSel).evaluate(el => el.scrollTop);
          const tb = await ta.boundingBox();
          await index.mouse.move(tb.x + 40, tb.y + 12);
          await index.mouse.down();
          await index.mouse.move(tb.x + 41, tb.y + 12);
          await index.mouse.up();
          await waitFrames(frame);
          const afterClick = await frame.locator("body").evaluate((body, sel) => {
            const d = body.ownerDocument;
            const rb = d.querySelector(sel);
            const t = d.querySelector(".replyWrite textarea");
            return { st: rb.scrollTop, end: t.selectionStart === t.value.length && t.value.length > 5 };
          }, scrollerSel);
          assert.equal(afterClick.st, beforeSt, `web 500x288 ${theme} partial click jump`);
          assert.equal(afterClick.end, false, `web 500x288 ${theme} partial click cursor jump`);
        }
      }
      for (const [platform, device, sA, sB] of [
        ["web", null, "960x720", "500x288"],
        ["phone", "web", "344x882", "320x480"],
      ]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        const q = { screen: "answerLong", platform, layout: "b", size: sA, theme };
        if (device) q.device = device;
        url.search = new URLSearchParams(q).toString();
        await index.goto(url.href);
        const frame = index.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").first().click();
        await waitFrames(frame);
        await index.locator("#size").selectOption(sB);
        await waitFrames(frame);
        const firstBox = await frame.locator("body").evaluate(b => {
          const d = b.ownerDocument;
          const el = d.querySelector(".replyScroll [role=checkbox]");
          const r = el.getBoundingClientRect();
          let vis = 0;
          for (let y = Math.max(0, Math.floor(r.top)); y < Math.min(d.defaultView.innerHeight, Math.ceil(r.bottom)); y++) {
            const h = d.elementFromPoint(Math.round(r.left + Math.min(20, r.width / 2)), y + 0.5);
            if (h && (h === el || el.contains(h))) vis++;
          }
          return { vis, h: Math.round(r.height), activeOpt: d.activeElement?.dataset?.opt || "" };
        });
        assert.ok(firstBox.vis >= firstBox.h - 1, `opt1 ${platform} ${sA}->${sB} ${theme} ${firstBox.vis}/${firstBox.h}`);
        if (platform === "web") assert.ok(firstBox.activeOpt, `opt1 ${platform} ${sA}->${sB} ${theme} focus`);
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(400, 500);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").nth(1).click();
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await frame.locator(".compose textarea").fill("초안1");
        await waitFrames(frame);
        await frame.locator(".replyScroll").evaluate(el => { el.scrollTop = 10; });
        await waitFrames(frame);
        await frame.locator(".compose textarea").fill("초안1\n초안2");
        await waitFrames(frame);
        assert.equal(await frame.locator(".replyBody").evaluate(el => el.scrollTop), 10, `mac opt2 st=10 W->B ${theme}`);
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "884x852", theme }).toString();
        await index.goto(url.href);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await frame.locator(".replyWrite textarea").evaluate(el => el.setSelectionRange(3, 5));
        await setFrameSize(400, 380);
        await waitFrames(frame);
        await frame.locator(".replyHead button").first().click();
        await waitFrames(frame);
        await frame.locator(".replyHead button").first().click();
        await waitFrames(frame);
        assert.notEqual(await frame.locator("body").evaluate(b => b.ownerDocument.activeElement?.getAttribute("aria-label") || ""), "기타 답변", `mac fold/unfold ${theme}`);
      }
      for (const [w, h] of [[360, 360], [667, 200]]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "phone", device: "web", layout: "b", size: `${w}x${h}`, theme }).toString();
        await index.goto(url.href);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await waitFrames(frame);
        const lb = await measureBox(frame, "last");
        const tb = await measureBox(frame, ".replyWrite textarea");
        assert.equal(lb.vis, lb.h, `phoneWeb ${w}x${h} ${theme} last ${lb.vis}/${lb.h}`);
        assert.equal(tb.vis, tb.h, `phoneWeb ${w}x${h} ${theme} ta ${tb.vis}/${tb.h}`);
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "web", layout: "b", size: "960x720", theme }).toString();
        await index.goto(url.href);
        const frame = index.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").first().focus();
        await index.keyboard.press("ArrowDown");
        await waitFrames(frame);
        const optBefore = await frame.locator("body").evaluate(b => b.ownerDocument.activeElement?.dataset?.opt);
        for (const [nextSize, expectShell] of [["500x288", "phone"], ["960x720", "desk"]]) {
          await index.locator("#size").selectOption(nextSize);
          await waitFrames(frame);
          const got = await frame.locator("body").evaluate(b => ({ opt: b.ownerDocument.activeElement?.dataset?.opt, shell: b.ownerDocument.querySelector(".phone") ? "phone" : "desk" }));
          assert.deepEqual(got, { opt: optBefore, shell: expectShell }, `web kbd opt remount ${nextSize} ${theme}`);
        }
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "web", layout: "b", size: "520x680", theme }).toString();
        await index.goto(url.href);
        const frame = index.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await frame.locator(".replyWrite textarea").fill("첫번째 줄\n두번째 줄\n세번째 줄");
        await waitFrames(frame);
        await index.locator("#size").selectOption("500x288");
        await waitFrames(frame);
        await frame.locator(".phonewrite textarea").focus();
        await frame.locator(".replyBody").evaluate(el => { el.scrollTop = Math.max(0, el.scrollHeight - el.clientHeight - 20); });
        await waitFrames(frame);
        const st0 = await frame.locator(".replyBody").evaluate(el => el.scrollTop);
        await frame.locator(".replyWrite textarea").evaluate(el => el.dispatchEvent(new TouchEvent("touchstart", { bubbles: true })));
        await index.waitForTimeout(300);
        await frame.locator(".replyWrite textarea").evaluate(el => {
          el.ownerDocument.defaultView.dispatchEvent(new TouchEvent("touchend", { bubbles: true }));
          el.focus({ preventScroll: true });
        });
        await waitFrames(frame);
        assert.equal(await frame.locator(".replyBody").evaluate(el => el.scrollTop), st0, `web touch long-press ${theme}`);
      }
      for (const [sA, sB, expTa] of [
        ["360x640", "360x360", 64],
        ["568x320", "667x200", 44],
      ]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "phone", device: "web", layout: "b", size: sA, theme }).toString();
        await index.goto(url.href);
        const frame = index.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await frame.locator(".phonewrite textarea").focus();
        await waitFrames(frame);
        await index.locator("#size").selectOption(sB);
        await waitFrames(frame);
        const lb = await measureBox(frame, "last");
        const tb = await measureBox(frame, ".replyWrite textarea");
        assert.equal(lb.vis, 48, `step shrink last ${sA}->${sB} ${theme} ${lb.vis}/${lb.h}`);
        assert.equal(tb.vis, expTa, `step shrink ta ${sA}->${sB} ${theme} ${tb.vis}/${tb.h}`);
      }
      for (const [sA, sB] of [[[700, 300], [500, 288]], [[700, 300], [580, 300]]]) {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "web", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(sA[0], sA[1]);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").first().click();
        await frame.locator(".replyScroll").evaluate(el => { el.scrollTop = el.scrollHeight; });
        await waitFrames(frame);
        const optBefore = await frame.locator("body").evaluate(b => b.ownerDocument.activeElement?.dataset?.opt);
        await setFrameSize(sB[0], sB[1]);
        await waitFrames(frame);
        const got = await frame.locator("body").evaluate(b => ({ opt: b.ownerDocument.activeElement?.dataset?.opt }));
        const tb = await measureBox(frame, ".replyWrite textarea");
        assert.equal(got.opt, optBefore, `wheel-bottom cross600 opt ${sA.join("x")}->${sB.join("x")} ${theme}`);
        assert.ok(tb.vis >= tb.h - 1, `wheel-bottom cross600 ta ${sA.join("x")}->${sB.join("x")} ${theme} ${tb.vis}/${tb.h}`);
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "web", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(700, 300);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").last().click();
        await frame.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        await frame.locator(".compose textarea").focus();
        await waitFrames(frame);
        for (const [w, h] of [[580, 300], [500, 288]]) {
          await setFrameSize(w, h);
          await waitFrames(frame);
          const lb = await measureBox(frame, "last");
          const tb = await measureBox(frame, ".replyWrite textarea");
          assert.equal(lb.vis, lb.h, `chain shrink ${w}x${h} ${theme} last ${lb.vis}/${lb.h}`);
          assert.equal(tb.vis, tb.h, `chain shrink ${w}x${h} ${theme} ta ${tb.vis}/${tb.h}`);
        }
      }
      {
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "web", layout: "b", size: "auto", theme }).toString();
        await index.goto(url.href);
        await setFrameSize(700, 300);
        const frame = currentPreview(index);
        await frame.locator(".replyWrite textarea").waitFor();
        await waitFrames(frame);
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        await frame.locator(".replyScroll [role=checkbox]").first().click();
        await frame.locator(".replyScroll").evaluate(el => { el.scrollTop = 30; });
        await waitFrames(frame);
        await setFrameSize(500, 288);
        await waitFrames(frame);
        const stAfter = await frame.locator("body").evaluate(b => {
          const rb = b.ownerDocument.querySelector(".replyBody");
          return getComputedStyle(rb).display === "contents" ? b.ownerDocument.querySelector(".replyScroll").scrollTop : rb.scrollTop;
        });
        assert.equal(stAfter, 30, `manual cross600 st=30 ${theme}`);
      }
      const url = new URL("Nara-설정-비교.html", catalog);
      url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "344x882", theme }).toString();
      await index.goto(url.href);
      const frame = index.frameLocator("iframe");
      await frame.locator(".replyWrite textarea").waitFor();
      await frame.getByRole("radio").first().click();
      await frame.locator(".replyContinue").click();
      await frame.locator(".replyScroll [role=checkbox]").last().click();
      const ta = frame.locator(".replyWrite textarea");
      await ta.fill("줄1\n줄2\n줄3");
      await ta.evaluate(el => el.setSelectionRange(2, 4));
      await frame.locator(".compose textarea").fill("초안1\n초안2");
      for (const nextSize of ["884x852", "344x882"]) {
        await index.locator("#size").selectOption(nextSize);
        await waitFrames(frame);
        assert.equal(await ta.inputValue(), "줄1\n줄2\n줄3", `mac ${nextSize} ${theme}`);
        assert.deepEqual(await ta.evaluate(el => [el.selectionStart, el.selectionEnd]), [2, 4], `mac ${nextSize} ${theme} cursor`);
        assert.equal(await frame.locator(".compose textarea").inputValue(), "초안1\n초안2", `mac ${nextSize} ${theme} draft`);
        assert.equal(await frame.locator(".replyScroll [role=checkbox]").last().getAttribute("aria-checked"), "true", `mac ${nextSize} ${theme} checked`);
        const lb = await measureBox(frame, "last");
        const tb = await measureBox(frame, ".replyWrite textarea");
        assert.ok(lb.vis >= lb.h - 1, `mac ${nextSize} ${theme} last ${lb.vis}/${lb.h}`);
        assert.ok(tb.vis >= tb.h - 1, `mac ${nextSize} ${theme} ta ${tb.vis}/${tb.h}`);
      }
      for (const [platform, device, layout, size] of [
        ["mac", null, "b", "400x380"],
        ["web", null, "b", "500x288"],
        ["web", null, "b", "960x720"],
        ["phone", "web", "b", "320x480"],
        ["phone", "web", "b", "568x320"],
        ["phone", "web", "b", "667x200"],
        ["phone", null, "b", "667x200"],
        ["phone", null, "a", "320x480"],
        ["phone", null, "a", "667x200"],
      ]) {
        const q = { screen: "answerLong", platform, layout, size, theme };
        if (device) q.device = device;
        const pUrl = new URL("Nara-설정-비교.html", catalog);
        pUrl.search = new URLSearchParams(q).toString();
        await index.goto(pUrl.href);
        const pf = currentPreview(index);
        await pf.locator(".replyWrite textarea").waitFor();
        await pf.getByRole("radio").first().click();
        await pf.locator(".replyContinue").click();
        await pf.locator(".replyScroll [role=checkbox]").last().click();
        await pf.locator(".replyWrite textarea").fill("줄1\n줄2\n줄3");
        const msg = pf.getByLabel("메시지", { exact: true });
        await msg.fill("추가 질문 1회");
        await pf.getByRole("button", { name: "메시지 보내기", exact: true }).click();
        await msg.fill("일반 초안 1\n일반 초안 2");
        await pf.locator(".replyContinue").click();
        await pf.getByRole("button", { name: "이전", exact: true }).click();
        await pf.locator(".replyContinue").click();
        await pf.getByRole("radio").last().click();
        await pf.getByRole("button", { name: "답변 보내기", exact: true }).click();
        await pf.locator(".replySent").waitFor();
        await waitFrames(pf);
        const post = await pf.locator("body").evaluate((body, isAndroid) => {
          const doc = body.ownerDocument;
          const phone = !!doc.querySelector(".phone");
          const log = doc.querySelector(".historyLog");
          const lr = log.getBoundingClientRect();
          const sent = doc.querySelector(".replySent");
          const range = doc.createRange();
          range.selectNodeContents(sent);
          const rects = [...range.getClientRects()].filter(x => x.height > 0 && x.width > 0);
          const last = rects.at(-1);
          const lastVis = last ? Math.round(Math.min(lr.bottom, last.bottom) - Math.max(lr.top, last.top)) : 0;
          const lastH = last ? Math.round(last.height) : 0;
          const hit = last ? doc.elementFromPoint(last.left + Math.min(10, last.width / 2), last.top + last.height / 2) : null;
          const ta = doc.querySelector(".compose textarea,.phonewrite textarea");
          const co = doc.querySelector(".compose>div,.phonewrite");
          const cs = getComputedStyle(co);
          const minHit = isAndroid ? 48 : 44;
          const attach = co.querySelector('button[title="첨부"],button[aria-label="첨부"],button[data-more="composer"]');
          const mic = co.querySelector('button[title="말하기"],button[aria-label="말하기"]');
          const send = co.querySelector('button[title="메시지 보내기"],button[aria-label="메시지 보내기"]');
          const ar = attach.getBoundingClientRect(), mr = mic?.getBoundingClientRect(), sbr = send.getBoundingClientRect(), tr = ta.getBoundingClientRect(), cr = co.getBoundingClientRect();
          const picker = co.querySelector("[data-part=model-mode]")?.getBoundingClientRect();
          const ctrlOk = phone
            ? ar.right <= tr.left + 1 && tr.width >= 150 && tr.right <= (picker || mr || sbr).left + 1
              && (!picker || (picker.width >= minHit && picker.height >= minHit && picker.right <= (mr || sbr).left + 1))
              && (mr ? mr.right <= sbr.left + 1 && mr.width >= minHit && mr.height >= minHit :
                attach.dataset.more === "composer" && attach.getAttribute("aria-haspopup") === "dialog")
              && ar.height >= minHit && ar.width >= minHit && sbr.height >= 48 && sbr.width >= 48
            : ar.left >= cr.left - 1 && ar.bottom <= cr.bottom + 1 && mr.bottom <= cr.bottom + 1 && sbr.bottom <= cr.bottom + 1;
          const tabs = [...doc.querySelectorAll(".phonetabs button")];
          const tabsOk = !phone || (tabs.length === 3 && tabs.every(t => {
            const br = t.getBoundingClientRect();
            return br.height >= 44 && br.width >= 44 && br.bottom <= doc.defaultView.innerHeight + 1;
          }));
          const mines = [...doc.querySelectorAll(".historyLog .mine")];
          const followup = mines.find(el => el.textContent === "추가 질문 1회");
          const prev = log.scrollTop;
          followup.scrollIntoView({ block: "nearest" });
          const fr = followup.getBoundingClientRect();
          const visTop = Math.max(lr.top, fr.top), visBot = Math.min(lr.bottom, fr.bottom);
          const fHit = doc.elementFromPoint(fr.left + Math.min(15, fr.width / 2), visTop + Math.min(9, Math.max(1, (visBot - visTop) / 2)));
          const scrollOk = visBot - visTop >= 18 && !!(fHit && (fHit === followup || followup.contains(fHit)));
          log.scrollTop = prev;
          const menuOk = !phone || (() => {
            const m = doc.querySelector('button[aria-label="메뉴"]');
            const t = doc.querySelector('button[title="스레드"]');
            const mr2 = m && m.getBoundingClientRect(), tr2 = t && t.getBoundingClientRect();
            const mh = m && doc.elementFromPoint(mr2.left + mr2.width / 2, mr2.top + mr2.height / 2);
            const th = t && doc.elementFromPoint(tr2.left + tr2.width / 2, tr2.top + tr2.height / 2);
            return !!(m && t && mr2.width >= minHit && mr2.height >= minHit && tr2.width >= minHit && tr2.height >= minHit
              && (mh === m || m.contains(mh)) && (th === t || t.contains(th)));
          })();
          return {
            logOk: lr.height > 0 && lastVis >= lastH && !!(hit && (hit === sent || sent.contains(hit))),
            taOk: ta.scrollHeight <= ta.clientHeight + 1 && ta.value === "일반 초안 1\n일반 초안 2",
            sepOk: doc.querySelectorAll(".replySent").length === 1 && mines.filter(el => el.textContent === "추가 질문 1회").length === 1 && sent.innerText.includes("줄1\n줄2\n줄3") && !sent.innerText.includes("일반 초안"),
            outline: `${cs.outlineStyle} ${cs.outlineWidth} ${cs.outlineOffset}`,
            ctrlOk, tabsOk, scrollOk, menuOk,
          };
        }, layout === "a");
        assert.deepEqual(post, { logOk: true, taOk: true, sepOk: true, outline: "solid 1px -1px", ctrlOk: true, tabsOk: true, scrollOk: true, menuOk: true }, `post-submit ${platform}/${device || "-"}/${layout} ${size} ${theme}`);
        if (platform === "phone" && device === "web" && size === "667x200") {
          const railHidden = await pf.locator("body").evaluate(() => getComputedStyle(document.querySelector(".historyHead")).display === "none");
          assert.equal(railHidden, true, `phone hides rail ${size} ${theme}`);
          assert.equal(await pf.locator(".threadDock,.other").count(), 0, `phone no thread ${size} ${theme}`);
          await pf.getByRole("button", { name: "확인", exact: true }).click();
          await pf.getByRole("button", { name: "대화", exact: true }).click();
          assert.equal(await msg.inputValue(), "일반 초안 1\n일반 초안 2", `post-submit tab draft ${theme}`);
        }
        if (platform === "phone" && size === "320x480" && (device === "web" || layout === "a")) {
          const isA = layout === "a";
          const railHidden = await pf.locator("body").evaluate(() => {
            const d = document;
            const hidden = el => !el || getComputedStyle(el).display === "none" || el.getBoundingClientRect().height === 0;
            return hidden(d.querySelector(".historyHead")) && hidden(d.querySelector(".waypoints")) && hidden(d.querySelector("[data-testid=\"turn-rail-mobile-trigger\"]"));
          });
          assert.equal(railHidden, true, `phone hides rail ${platform}/${device || "-"}/${layout} ${size} ${theme}`);
          assert.equal(await pf.locator(".threadDock,.other").count(), 0, `phone no thread ${platform}/${device || "-"}/${layout} ${size} ${theme}`);
          await pf.locator(".historyLog").evaluate(el => { el.scrollTop = 0; });
          await pf.locator(".activityRow[data-away=\"true\"]").waitFor();
          await pf.locator("body").evaluate(async b => {
            await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
            const ar = b.ownerDocument.querySelector(".activityRow");
            if (ar) await Promise.all(ar.getAnimations({ subtree: true }).map(a => a.finished.catch(() => {})));
          });
          const upOk = await pf.locator("body").evaluate((b, isAndroid) => {
            const d = b.ownerDocument, minHit = isAndroid ? 48 : 44;
            const rs = ["button[aria-label=\"메뉴\"]", ".mirDock button:first-child", ".mirDock button:last-child", ".activityRow .latestAction", "button[title=\"스레드\"]"].map(s => [d.querySelector(s), d.querySelector(s).getBoundingClientRect()]);
            return rs.every(([el, r]) => {
              const h = d.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
              return r.width >= minHit - 0.5 && r.height >= minHit - 0.5 && !!(h && (h === el || el.contains(h)));
            }) && rs.every(([, a], i) => rs.every(([, b2], j) => i >= j || !(Math.min(a.right, b2.right) - Math.max(a.left, b2.left) > 1 && Math.min(a.bottom, b2.bottom) - Math.max(a.top, b2.top) > 1)));
          }, isA);
          assert.equal(upOk, true, `scrollUp bar ${platform}/${device || "-"}/${layout} ${size} ${theme}`);
          await pf.locator(".activityRow .latestAction").click();
          await pf.locator(".activityRow[data-away=\"false\"]").waitFor();
        }
      }
      for (const [platform, device, layout, size] of [
        ["phone", "web", "b", "320x480"],
        ["phone", null, "a", "320x480"],
        ["phone", "web", "b", "667x200"],
      ]) {
        const rq = { screen: "reading", platform, layout, size, theme };
        if (device) rq.device = device;
        const rUrl = new URL("Nara-설정-비교.html", catalog);
        rUrl.search = new URLSearchParams(rq).toString();
        await index.goto(rUrl.href);
        const rf = currentPreview(index);
        await rf.locator(".activityRow[data-away=\"true\"] .latestSlot[data-unread=\"true\"]").waitFor();
        await rf.locator("body").evaluate(async b => {
          await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
          const ar = b.ownerDocument.querySelector(".activityRow");
          if (ar) await Promise.all(ar.getAnimations({ subtree: true }).map(a => a.finished.catch(() => {})));
        });
        const unreadOk = await rf.locator("body").evaluate((b, isAndroid) => {
          const d = b.ownerDocument, minHit = isAndroid ? 48 : 44;
          const rs = ["button[aria-label=\"메뉴\"]", ".mirDock button:first-child", ".mirDock button:last-child", ".activityRow .latestAction", "button[title=\"스레드\"]"].map(s => [d.querySelector(s), d.querySelector(s).getBoundingClientRect()]);
          return d.querySelector(".historyLog").getBoundingClientRect().height >= 30
            && rs.every(([el, r]) => {
              const h = d.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
              return r.width >= minHit - 0.5 && r.height >= minHit - 0.5 && !!(h && (h === el || el.contains(h)));
            })
            && rs.every(([, a], i) => rs.every(([, b2], j) => i >= j || !(Math.min(a.right, b2.right) - Math.max(a.left, b2.left) > 1 && Math.min(a.bottom, b2.bottom) - Math.max(a.top, b2.top) > 1)));
        }, layout === "a");
        assert.equal(unreadOk, true, `reading unread ${platform}/${device || "-"}/${layout} ${size} ${theme}`);
      }
    }
    {
      const fbPage = await index.context().newPage();
      fbPage.setDefaultTimeout(9000);
      try {
        await fbPage.addInitScript(() => {
          const orig = CSS.supports.bind(CSS);
          CSS.supports = (a, b) => (a === "field-sizing" ? false : orig(a, b));
        });
        const url = new URL("Nara-설정-비교.html", catalog);
        url.search = new URLSearchParams({ screen: "answerLong", platform: "mac", layout: "b", size: "884x852", theme: "dark" }).toString();
        await fbPage.goto(url.href);
        const frame = fbPage.frameLocator("iframe");
        await frame.locator(".replyWrite textarea").waitFor();
        await frame.locator("body").evaluate(b => {
          const s = b.ownerDocument.createElement("style");
          s.textContent = ".replyWrite textarea{field-sizing:fixed!important}";
          b.ownerDocument.head.append(s);
        });
        await frame.getByRole("radio").first().click();
        await frame.locator(".replyContinue").click();
        const ta = frame.locator(".replyWrite textarea");
        await ta.fill("긴 한 줄 텍스트를 입력해서 창이 좁아질 때 줄바꿈이 늘어나도록 만듭니다.");
        await waitFrames(frame);
        const before = await ta.evaluate(el => ({ inline: el.style.height, h: el.clientHeight, sh: el.scrollHeight }));
        await fbPage.locator("#size").selectOption("344x882");
        await waitFrames(frame);
        const after = await ta.evaluate(el => ({ inline: el.style.height, h: el.clientHeight, sh: el.scrollHeight }));
        assert.ok(before.inline && after.inline && parseFloat(after.inline) > parseFloat(before.inline), `field-sizing fallback ${before.inline}->${after.inline}`);
      } finally {
        await fbPage.close();
      }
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
    const features = [];
    for (const prefix of composerPrefixes) {
      for (const target of scenes) {
        const phone = phonePrefixes.includes(prefix);
        if (phone && target === "updateConfirm") continue;
        const label = "+" + prefix + target;
        const link = new URL(byId.get(label), catalog);
        assert.equal(link.searchParams.get("screen"), target, label);
        if (target.startsWith("update")) {
          for (const key of [221, 229, 704]) assert.ok(rows.find(row => row[0].endsWith(" " + documentLines[key] + "행"))[3].includes(label), label);
        }
        for (const theme of themes) {
          link.searchParams.set("theme", theme);
          features.push({ label, url: link.href, target, theme, phone });
        }
      }
    }
    assert.equal(features.length, 274);
    pending.unshift(...features);
    pending.push(...jobs);
    const actionChecks = Object.fromEntries(specialActions.map(key => [key, 0]));
    await runPendingQueue(pending, actionChecks);
    for (const [key, count] of Object.entries(actionChecks)) {
      assert.ok(count >= 2, `${key} 검증이 두 테마에서 실행되지 않았습니다: ${count}`);
    }
    await verifyMenus();
    await verifyGallery();
    await verifyDesktopPreview();
    await verifyPmWorkTasks();
    assert.deepEqual(errors, []);
    const checks = { rows: seen.size, links: jobs.length, screens: ids.size, requests: requestsCount, coverage: coverage.length, features: features.length, actionChecks };
    console.log(JSON.stringify({ ...checks, dimensions }));
  }
} finally {
  await browser.close();
}
