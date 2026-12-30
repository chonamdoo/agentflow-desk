import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { type E2eServer, startE2eServer } from "./support/server";

const EXPRESS_MULTI_REPLY = [
  "시작하기 전에 정해 주실 것이 있어요.",
  "<a2ui>",
  '$/order = ""',
  "$/screens = []",
  '$/when = ""',
  "root = Card(Column([title, order, screens, when, send]))",
  'title = Text("앱 화면 맞추기", "h3")',
  "order = ChoicePicker([",
  '  {id: "web", label: "웹", description: "바로 확인할 수 있어요", recommended: true},',
  '  {id: "mac", label: "Mac"},',
  '  {id: "phone", label: "휴대폰"}',
  '], $/order, "어느 앱부터 맞출까요?")',
  "screens = ChoicePicker([",
  '  {id: "chat", label: "대화", recommended: true},',
  '  {id: "ask", label: "확인"},',
  '  {id: "usage", label: "사용량"},',
  '  {id: "set", label: "설정"}',
  '], $/screens, "어느 화면을 넣을까요?", "multipleSelection")',
  "when = ChoicePicker([",
  '  {id: "each", label: "하나씩 끝날 때마다"},',
  '  {id: "all", label: "모두 끝난 뒤 한 번에"}',
  '], $/when, "결과는 언제 알려 드릴까요?")',
  'send = Button("보내기", action=Event("choice.submit", {order: $/order, screens: $/screens, when: $/when}))',
  "</a2ui>",
].join("\n");

function writeCombinedProviderBin(base: string): string {
  const scriptPath = join(base, "nara-q-provider.mjs");
  const script = `
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const isStreamJson = args.includes("stream-json") || args.includes("--input-format");

const write = (obj) => {
  process.stdout.write(JSON.stringify(obj) + "\\n");
};

const emitTextResult = (text) => {
  if (args.includes("exec")) {
    write({ type: "thread.started", thread_id: "e2e-nq-thread" });
    write({ type: "item.completed", item: { id: "m1", type: "agent_message", text } });
    write({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
  } else {
    write({
      type: "result",
      subtype: "success",
      session_id: "e2e-nq-session",
      result: text,
    });
  }
};

if (isStreamJson) {
  const rl = createInterface({ input: process.stdin, crlfDelay: Infinity });
  const argsText = args.join(" ");
  let waitingForAnswer = false;
  let emitted = false;
  const emitAskUserQuestion = (line) => {
    const multi = (argsText + line).includes("ASK_USER_Q_MARKER_MULTI");
    emitted = true;
    waitingForAnswer = true;
    write({
      type: "control_request",
      request_id: "req-uq-e2e-1",
      request: {
        subtype: "can_use_tool",
        tool_name: "AskUserQuestion",
        input: {
          questions: [
            {
              id: "q0",
              header: "방식",
              question: "어떻게 이어 갈까요?",
              options: [
                { id: "opt_merge_id", label: "정리 후 머지 (추천)", description: "한 번에 정리해요" },
                { id: "opt_first_id", label: "먼저 실행" }
              ],
              multiSelect: false,
              allowFreeText: false
            },
            ...(multi ? [{
              id: "q1",
              header: "범위",
              question: "어디까지 진행할까요?",
              options: [{ id: "opt_test", label: "시험" }, { id: "opt_review", label: "검토" }],
              multiSelect: false,
              allowFreeText: true
            }] : [])
          ]
        }
      }
    });
  };
  rl.on("line", (line) => {
    let msg = null;
    try { msg = JSON.parse(line); } catch {}
    if (waitingForAnswer) {
      if (msg?.type === "control_response" && msg?.response?.request_id === "req-uq-e2e-1") {
        waitingForAnswer = false;
        write({
          type: "assistant",
          message: {
            id: "msg_uq_done",
            model: "claude-sonnet-4-5",
            content: [{ type: "text", text: "ACK_ASK_USER_Q_SUBMITTED" }]
          }
        });
        write({ type: "result", subtype: "success", result: "ACK_ASK_USER_Q_SUBMITTED", session_id: "e2e-uq-1" });
        process.exit(0);
      }
      return;
    }
    if (emitted) return;
    if (msg?.type === "control_request" && msg?.request?.subtype === "initialize") {
      if (argsText.includes("ASK_USER_Q_MARKER")) {
        emitAskUserQuestion(line);
      }
      return;
    }
    if (argsText.includes("ASK_USER_Q_MARKER") || line.includes("ASK_USER_Q_MARKER")) {
      emitAskUserQuestion(line);
      return;
    }
    if (argsText.includes("EXPRESS_MULTI_MARKER") || line.includes("EXPRESS_MULTI_MARKER")) {
      emitted = true;
      emitTextResult(${JSON.stringify(EXPRESS_MULTI_REPLY)});
      process.exit(0);
    }
    if (argsText.includes("앱 화면 맞추기") || line.includes("앱 화면 맞추기")) {
      emitted = true;
      emitTextResult("ACK_EXPRESS_MULTI_SUBMITTED");
      process.exit(0);
    }
  });
} else {
  const stdinText = (() => {
    try { return readFileSync(0, "utf8"); } catch { return ""; }
  })();
  const input = args.join(" ") + "\\n" + stdinText;
  if (input.includes("앱 화면 맞추기")) {
    emitTextResult("ACK_EXPRESS_MULTI_SUBMITTED");
  } else if (input.includes("General chat E2E")) {
    emitTextResult("ACK_GENERAL_CHAT_E2E");
  } else {
    emitTextResult(${JSON.stringify(EXPRESS_MULTI_REPLY)});
  }
}
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(base, "nara-q-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

function makeApi(page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  return async <T>(method: string, path: string, data?: unknown): Promise<T> => {
    const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
    expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
    return (await res.json()) as T;
  };
}

async function assertBorderlessLift(page: Page) {
  const style = await page.getByTestId("nara-question-card").evaluate((el) => {
    const cs = getComputedStyle(el);
    return {
      borderTopWidth: cs.borderTopWidth,
      borderRightWidth: cs.borderRightWidth,
      borderBottomWidth: cs.borderBottomWidth,
      borderLeftWidth: cs.borderLeftWidth,
      boxShadow: cs.boxShadow,
      outlineStyle: cs.outlineStyle,
      cardBg: cs.backgroundColor,
    };
  });
  expect(style.borderTopWidth).toBe("0px");
  expect(style.borderRightWidth).toBe("0px");
  expect(style.borderBottomWidth).toBe("0px");
  expect(style.borderLeftWidth).toBe("0px");
  expect(style.boxShadow).toBe("none");
  expect(style.outlineStyle).toBe("none");

  const composer = page.getByTestId("question-dock-composer");
  if ((await composer.count()) > 0) {
    const composerBg = await composer.evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(composerBg).not.toBe(style.cardBg);

    const cardBox = await page.getByTestId("nara-question-card").boundingBox();
    const composerBox = await composer.boundingBox();
    expect(cardBox).not.toBeNull();
    expect(composerBox).not.toBeNull();
    if (cardBox && composerBox) {
      expect(composerBox.x).toBeGreaterThanOrEqual(cardBox.x);
      expect(composerBox.x + composerBox.width).toBeLessThanOrEqual(cardBox.x + cardBox.width);
      expect(composerBox.y + composerBox.height).toBeLessThanOrEqual(cardBox.y + cardBox.height);
    }
  }
}

test.describe("Nara Wave 3 docked question card and 3->2->1 responsive shell", () => {
  let server: E2eServer;

  test.beforeAll(async () => {
    test.setTimeout(120_000);
    server = await startE2eServer({
      env: (base, e2eEnv) => ({
        ...e2eEnv,
        AFDESK_TEST: "1",
        AFDESK_TEST_PROVIDER_BIN: writeCombinedProviderBin(base),
      }),
    });
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("flat A2UI Express multi-question docks borderlessly in dark/light, guards shortcuts, resizes 3->2->1->3, fits mobile & landscape, and submits", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "codex",
      role: "agent",
      purpose: "Docked multi express e2e",
      input: { text: "EXPRESS_MULTI_MARKER" },
    });
    expect(session.status).toBe("started");

    const postedTexts: string[] = [];
    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        req.url().includes(`/api/sessions/${session.sessionId}/messages`)
      ) {
        const body = req.postDataJSON() as { input?: { text?: string } } | null;
        if (body?.input?.text) postedTexts.push(body.input.text);
      }
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${session.sessionId}`);

    const dock = page.getByTestId("nara-question-dock");
    await expect(dock).toBeVisible({ timeout: 30_000 });
    await expect(dock).toHaveAttribute("data-question-via", "messages");
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문 1 / 3");
    await expect(page.getByTestId("question-dock-recommended-0")).toHaveText("추천");
    await expect(page.getByTestId("question-dock-keycap-0")).toBeVisible();
    await expect(page.getByTestId("question-dock-submit")).toHaveText("다음");
    const desktopNextMetrics = await page.getByTestId("question-dock-submit").evaluate((el) => {
      const style = getComputedStyle(el);
      const svg = el.querySelector("svg")?.getBoundingClientRect();
      return {
        borderTopWidth: Number.parseFloat(style.borderTopWidth),
        svgW: svg ? Math.round(svg.width) : 0,
        svgH: svg ? Math.round(svg.height) : 0,
      };
    });
    expect(desktopNextMetrics).toEqual({ borderTopWidth: 0, svgW: 16, svgH: 16 });
    const desktopSendMetrics = await page
      .locator(".voice-composer .message-tools button[data-composer-submit]")
      .first()
      .evaluate((el) => {
        const style = getComputedStyle(el);
        const svg = el.querySelector("svg")?.getBoundingClientRect();
        return {
          borderTopWidth: Number.parseFloat(style.borderTopWidth),
          offsetWidth: (el as HTMLElement).offsetWidth,
          offsetHeight: (el as HTMLElement).offsetHeight,
          svgW: svg ? Math.round(svg.width) : 0,
          svgH: svg ? Math.round(svg.height) : 0,
        };
      });
    expect(desktopSendMetrics).toEqual({
      borderTopWidth: 1,
      offsetWidth: 44,
      offsetHeight: 44,
      svgW: 21,
      svgH: 21,
    });
    await assertBorderlessLift(page);

    await page.evaluate(() => document.documentElement.classList.remove("dark"));
    await assertBorderlessLift(page);
    await page.evaluate(() => document.documentElement.classList.add("dark"));

    const input = page.getByTestId("question-dock-input");
    await input.click();
    await page.keyboard.type("10개");
    await expect(input).toHaveValue("10개");
    await expect(page.getByTestId("question-dock-option-0")).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await input.fill("");

    await page.getByTestId("question-dock-toggle").click();
    await expect(page.getByTestId("question-dock-toggle")).toContainText("질문 3개 남음");
    await page.getByTestId("question-dock-toggle").click();

    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "wide",
    );
    const panelToggle = page.getByRole("button", { name: /오른쪽 패널|right panel/i }).first();
    await expect(panelToggle).toHaveAttribute("aria-expanded", "true");

    await page.setViewportSize({ width: 960, height: 720 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "medium",
    );
    await expect(panelToggle).toHaveAttribute("aria-expanded", "false");

    await page.setViewportSize({ width: 680, height: 720 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "narrow",
    );
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
    await expect(panelToggle).toHaveAttribute("aria-expanded", "false");

    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "wide",
    );
    await expect(panelToggle).toHaveAttribute("aria-expanded", "true");

    await page.setViewportSize({ width: 680, height: 720 });
    await expect(panelToggle).toHaveAttribute("aria-expanded", "false");
    await panelToggle.click();
    const narrowSheetBox = await page.getByTestId("right-sheet").boundingBox();
    expect(narrowSheetBox).not.toBeNull();
    expect(narrowSheetBox!.width).toBeLessThanOrEqual(400);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("right-sheet")).toHaveCount(0);

    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(panelToggle).toHaveAttribute("aria-expanded", "false");
    await panelToggle.click();
    await expect(panelToggle).toHaveAttribute("aria-expanded", "true");

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "phone",
    );
    await expect(page.getByTestId("question-dock-keycap-0")).toHaveCount(0);
    await page.evaluate(() => document.documentElement.classList.remove("dark"));
    const answerBox = page.getByTestId("question-dock-composer");
    await expect(answerBox).not.toHaveCSS("box-shadow", "none");
    await answerBox.click({ position: { x: 5, y: 20 } });
    await expect(input).toBeFocused();
    await input.blur();
    await page.evaluate(() => document.documentElement.classList.add("dark"));
    const mobileOptBox = await page.getByTestId("question-dock-option-0").boundingBox();
    expect(mobileOptBox).not.toBeNull();
    expect(mobileOptBox!.height).toBeGreaterThanOrEqual(44);
    const mobileNextMetrics = await page.getByTestId("question-dock-submit").evaluate((el) => {
      const button = el as HTMLElement;
      const style = getComputedStyle(button);
      const svg = button.querySelector("svg")?.getBoundingClientRect();
      return {
        offsetHeight: button.offsetHeight,
        clientHeight: button.clientHeight,
        clientWidth: button.clientWidth,
        backgroundClip: style.backgroundClip,
        svgW: svg ? Math.round(svg.width) : 0,
        svgH: svg ? Math.round(svg.height) : 0,
      };
    });
    expect(mobileNextMetrics.offsetHeight).toBe(44);
    expect(mobileNextMetrics.clientHeight).toBe(40);
    expect(mobileNextMetrics.clientWidth).toBeGreaterThanOrEqual(80);
    expect(mobileNextMetrics.backgroundClip).toBe("padding-box");
    expect(mobileNextMetrics.svgW).toBe(14);
    expect(mobileNextMetrics.svgH).toBe(14);
    const mobileOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(mobileOverflow).toBeLessThanOrEqual(0);

    await page.evaluate(() => {
      const origDesc = Object.getOwnPropertyDescriptor(window, "visualViewport");
      (window as unknown as { __origVvDesc?: PropertyDescriptor }).__origVvDesc = origDesc;
      const target = new EventTarget();
      const vv = {
        height: 460,
        width: 390,
        scale: 1,
        offsetTop: 64,
        offsetLeft: 0,
        pageTop: 64,
        pageLeft: 0,
        addEventListener: target.addEventListener.bind(target),
        removeEventListener: target.removeEventListener.bind(target),
        dispatchEvent: target.dispatchEvent.bind(target),
      };
      (window as unknown as { __e2eVV?: typeof vv }).__e2eVV = vv;
      Object.defineProperty(window, "visualViewport", {
        configurable: true,
        get: () => vv,
      });
      vv.dispatchEvent(new Event("resize"));
      window.dispatchEvent(new Event("resize"));
    });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-keyboard-open",
      "true",
    );
    const shellVvRect = await page.locator("[data-e810-shell='true']").evaluate((el) => {
      const rect = el.getBoundingClientRect();
      return {
        top: Math.round(rect.top),
        height: Math.round(rect.height),
        position: getComputedStyle(el).position,
      };
    });
    expect(shellVvRect).toEqual({ top: 64, height: 460, position: "fixed" });
    const vvComposerBox = await page.getByTestId("question-dock-composer").boundingBox();
    const vvSubmitBox = await page.getByTestId("question-dock-submit").boundingBox();
    expect(vvComposerBox).not.toBeNull();
    expect(vvSubmitBox).not.toBeNull();
    expect(vvComposerBox!.y).toBeGreaterThanOrEqual(64);
    expect(vvComposerBox!.y + vvComposerBox!.height).toBeLessThanOrEqual(524);
    expect(vvSubmitBox!.y + vvSubmitBox!.height).toBeLessThanOrEqual(524);
    await page.evaluate(() => {
      const win = window as unknown as {
        __e2eVV?: {
          height: number;
          offsetTop: number;
          pageTop: number;
          dispatchEvent: (e: Event) => boolean;
        };
        __origVvDesc?: PropertyDescriptor;
      };
      if (win.__e2eVV) {
        win.__e2eVV.height = 844;
        win.__e2eVV.offsetTop = 0;
        win.__e2eVV.pageTop = 0;
        win.__e2eVV.dispatchEvent(new Event("resize"));
      }
      window.dispatchEvent(new Event("resize"));
      if (win.__origVvDesc) {
        Object.defineProperty(window, "visualViewport", win.__origVvDesc);
      } else {
        delete (window as unknown as { visualViewport?: unknown }).visualViewport;
      }
    });
    await expect(page.locator("[data-e810-shell='true']")).not.toHaveAttribute(
      "data-keyboard-open",
      "true",
    );

    await page.getByTestId("question-dock-input").focus();
    await page.setViewportSize({ width: 390, height: 460 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-keyboard-open",
      "true",
    );
    const androidComposerBox = await page.getByTestId("question-dock-composer").boundingBox();
    const androidSubmitBox = await page.getByTestId("question-dock-submit").boundingBox();
    expect(androidComposerBox).not.toBeNull();
    expect(androidSubmitBox).not.toBeNull();
    expect(androidComposerBox!.y + androidComposerBox!.height).toBeLessThanOrEqual(460);
    expect(androidSubmitBox!.y + androidSubmitBox!.height).toBeLessThanOrEqual(460);
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator("[data-e810-shell='true']")).not.toHaveAttribute(
      "data-keyboard-open",
      "true",
    );

    await page.setViewportSize({ width: 667, height: 375 });
    const landscapeBox = await page.getByTestId("question-dock-composer").boundingBox();
    const submitBox = await page.getByTestId("question-dock-submit").boundingBox();
    expect(landscapeBox).not.toBeNull();
    expect(submitBox).not.toBeNull();
    expect(landscapeBox!.y + landscapeBox!.height).toBeLessThanOrEqual(375);
    expect(submitBox!.y + submitBox!.height).toBeLessThanOrEqual(375);
    const landscapeFontSize = await page
      .getByTestId("question-dock-input")
      .evaluate((el) => getComputedStyle(el).fontSize);
    expect(landscapeFontSize).toBe("16px");
    await expect(page.getByTestId("nara-question-title")).toBeHidden();
    await page.getByTestId("question-dock-toggle").click();
    await expect(dock).toHaveAttribute("data-question-dock-expanded", "false");
    await page.getByTestId("question-dock-toggle").click();
    await expect(dock).toHaveAttribute("data-question-dock-expanded", "true");
    const landscapeOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(landscapeOverflow).toBeLessThanOrEqual(0);

    await page.setViewportSize({ width: 844, height: 390 });
    await expect(page.getByTestId("question-dock-body")).toHaveCSS("mask-image", "none");
    await expect(page.getByTestId("question-dock-option-2")).toBeInViewport({ ratio: 1 });
    const wideLandBox = await page.getByTestId("question-dock-composer").boundingBox();
    const wideLandSubmitBox = await page.getByTestId("question-dock-submit").boundingBox();
    expect(wideLandBox).not.toBeNull();
    expect(wideLandSubmitBox).not.toBeNull();
    expect(wideLandBox!.y + wideLandBox!.height).toBeLessThanOrEqual(390);
    expect(wideLandSubmitBox!.y + wideLandSubmitBox!.height).toBeLessThanOrEqual(390);

    await page.setViewportSize({ width: 667, height: 375 });
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "wide",
    );
    await expect(panelToggle).toHaveAttribute("aria-expanded", "true");
    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-submit").click();
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문 2 / 3");
    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-option-1").click();
    const followUp = page.getByTestId("question-dual-composer").locator("[data-composer-editor]");
    const extraText = "우선순위가 궁금합니다.";
    const longAnswer = "알림을 요청합니다.\n".repeat(14).trim();
    await followUp.fill(extraText);
    await input.fill(longAnswer);
    await input.blur();
    for (const [width, height] of [
      [500, 400],
      [320, 568],
      [344, 882],
      [884, 852],
      [512, 768],
      [568, 320],
      [844, 390],
      [320, 480],
      [390, 844],
      [1024, 288],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(input).toHaveValue(longAnswer);
      await expectComposerValue(followUp, extraText);
      await expect(page.getByTestId("question-dock-option-1")).toHaveAttribute(
        "aria-checked",
        "true",
      );
      const body = page.getByTestId("question-dock-body");
      await expect.poll(() => body.evaluate((el) => el.clientHeight)).toBeGreaterThanOrEqual(88);
      await expect(page.getByTestId("question-dock-submit")).toBeInViewport({ ratio: 1 });
      await expect(followUp).toBeInViewport({ ratio: 1 });
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth - innerWidth),
      ).toBeLessThanOrEqual(0);
    }
    const dual = page.getByTestId("question-dual-composer");
    const plus = dual.locator("button.message-attach");
    for (const [width, height] of [
      [500, 288],
      [320, 480],
      [568, 320],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(page.getByTestId("question-dock-submit")).toBeInViewport({ ratio: 1 });
      await expect(dual.locator("[data-composer-submit]")).toBeInViewport({ ratio: 1 });
      await plus.click();
      await expect(page.getByRole("menu").last()).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(page.getByRole("menu")).toHaveCount(0);
      const field = await followUp.boundingBox();
      const button = await plus.boundingBox();
      if (!field || !button) throw new Error("Missing composer editor or attachment button");
      expect(field.width).toBeGreaterThanOrEqual(160);
      expect(button.x).toBeLessThanOrEqual(field.x);
      await page.getByTestId("question-dock-prev").click();
      await page.getByTestId("question-dock-submit").click();
      await expect(input).toHaveValue(longAnswer);
      await expectComposerValue(followUp, extraText);
      await expect(page.getByTestId("question-dock-option-0")).toBeInViewport({ ratio: 1 });
      const card = await dock.boundingBox();
      const composer = await dual.locator(".message-box").boundingBox();
      if (!card || !composer) throw new Error("Missing question card or composer");
      expect(composer.y - (card.y + card.height)).toBeGreaterThanOrEqual(8);
      await input.scrollIntoViewIfNeeded();
      await expect(input).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("question-dock-prev")).toBeInViewport({ ratio: 1 });
      await page.getByTestId("question-dock-toggle").click();
      await expect(input).toBeHidden();
      await expect(page.getByTestId("question-dock-submit")).toBeHidden();
      await expect(plus).toBeInViewport({ ratio: 1 });
      await expectComposerValue(followUp, extraText);
      await page.getByTestId("question-dock-toggle").click();
      await expect(input).toHaveValue(longAnswer);
    }
    await input.fill("");
    await page.getByTestId("question-dock-submit").click();
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문 3 / 3");
    await expect(page.getByTestId("question-dock-submit")).toHaveText("답변 보내기");
    await page.getByTestId("question-dock-option-1").click();
    await page.getByTestId("question-dock-submit").click();

    await expect(page.getByText("ACK_EXPRESS_MULTI_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("session-inline-decision")).toHaveCount(0);
    await expectComposerValue(page.locator("[data-composer-editor]").first(), extraText);
    expect(postedTexts).toHaveLength(1);
    expect(postedTexts[0]).toBe(
      "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 확인\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에",
    );

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.url}/new`);
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();
    const newComposer = page.locator("[data-composer-editor]").first();
    await newComposer.focus();
    await page.setViewportSize({ width: 390, height: 460 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-keyboard-open",
      "true",
    );
    await expect(page.getByTestId("mobile-bottom-nav")).toBeHidden();
    const newComposerBox = await newComposer.boundingBox();
    expect(newComposerBox).not.toBeNull();
    expect(newComposerBox!.y + newComposerBox!.height).toBeLessThanOrEqual(460);
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator("[data-e810-shell='true']")).not.toHaveAttribute(
      "data-keyboard-open",
      "true",
    );
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();

    await page.setViewportSize({ width: 667, height: 375 });
    await page.goto(`${server.url}/inbox`);
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();
    await page.setViewportSize({ width: 680, height: 720 });
    await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test("AskUserQuestion /respond docks borderlessly, guards numeric shortcuts, and settles cleanly", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      autonomy: "supervised",
      purpose: "Docked respond e2e",
      input: { text: "ASK_USER_Q_MARKER_MULTI" },
    });
    expect(session.status).toBe("started");

    const respondBodies: unknown[] = [];
    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        req.url().includes(`/api/sessions/${session.sessionId}/respond`)
      ) {
        respondBodies.push(req.postDataJSON());
      }
    });

    await page.setViewportSize({ width: 320, height: 568 });
    await page.goto(`${server.url}/inbox`);
    await expect(
      page.locator('[data-mode="standalone"][data-question-dock-expanded="true"]').first(),
    ).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${session.sessionId}`);

    const dock = page.getByTestId("nara-question-dock");
    await expect(dock).toBeVisible({ timeout: 30_000 });
    await expect(dock).toHaveAttribute("data-question-via", "respond");
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문 1 / 2");
    await expect(page.getByTestId("question-dock-recommended-0")).toHaveText("추천");
    await expect(page.getByTestId("question-dock-submit")).toHaveText("다음");
    await assertBorderlessLift(page);

    await expect(page.getByTestId("question-dock-input")).toHaveCount(0);

    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-submit").click();

    const submit = page.getByTestId("question-dock-submit");
    await expect(submit).toHaveText("답변 보내기");
    await page.getByTestId("question-dock-input").fill("반영 전에 알려 주세요");
    await page.getByTestId("question-dock-input").blur();
    for (const [width, height] of [
      [500, 400],
      [320, 480],
    ] as const) {
      await page.setViewportSize({ width, height });
      for (const part of ["prev", "stop", "submit"]) {
        await expect(page.getByTestId(`question-dock-${part}`)).toBeInViewport({ ratio: 1 });
      }
      await page.screenshot({ path: test.info().outputPath(`answer-${width}x${height}.png`) });
    }
    await submit.click();
    await expect(page.getByText("ACK_ASK_USER_Q_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    expect(respondBodies).toHaveLength(1);
    expect(respondBodies[0]).toEqual({
      requestId: "req-uq-e2e-1",
      response: {
        kind: "answer",
        answers: { q0: ["opt_merge_id"], q1: ["반영 전에 알려 주세요"] },
      },
    });
    expect(pageErrors).toEqual([]);
  });

  test("409 request_already_settled closes /respond without resurrecting a standalone dock", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      autonomy: "supervised",
      purpose: "Docked respond 409 e2e",
      input: { text: "ASK_USER_Q_MARKER" },
    });
    expect(session.status).toBe("started");

    await page.route(`**/api/sessions/${session.sessionId}/respond`, (route) =>
      route.fulfill({
        status: 409,
        contentType: "application/json",
        body: JSON.stringify({
          error: { code: "request_already_settled", message: "Request already settled" },
        }),
      }),
    );

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${session.sessionId}`);

    await expect(page.getByTestId("nara-question-dock")).toBeVisible({ timeout: 30_000 });
    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-submit").click();

    await expect(page.getByTestId("question-dock-closed")).toHaveCount(1);
    await expect(page.getByTestId("nara-question-dock")).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test("lost /respond response after real server commit recovers via check-first without resending POST", async ({
    page,
  }) => {
    const isolated = await startE2eServer({
      env: (base, e2eEnv) => ({
        ...e2eEnv,
        AFDESK_TEST: "1",
        AFDESK_TEST_PROVIDER_BIN: writeCombinedProviderBin(base),
      }),
    });
    try {
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));
      const api = makeApi(page, isolated);

      await page.goto(isolated.launchUrl);
      await api("POST", "/setup/complete", {});
      const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
        source: { type: "local", path: isolated.repo },
      });

      const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
        projectId: project.id,
        provider: "claude",
        role: "agent",
        autonomy: "supervised",
        purpose: "Docked respond lost-response check-first e2e",
        input: { text: "ASK_USER_Q_MARKER" },
      });
      expect(session.status).toBe("started");

      let respondPostCount = 0;
      let dropAfterCommit = false;
      let snapshotRequeryCount = 0;

      await page.routeWebSocket("**/ws", (ws) => {
        const upstream = ws.connectToServer();
        ws.onMessage((msg) => {
          if (!dropAfterCommit) upstream.send(msg);
        });
        upstream.onMessage((msg) => {
          if (!dropAfterCommit) ws.send(msg);
        });
        ws.onClose(() => upstream.close());
        upstream.onClose(() => ws.close());
      });

      await page.route(`**/api/sessions/${session.sessionId}/snapshot*`, async (route) => {
        if (dropAfterCommit) {
          await route.abort("failed");
          return;
        }
        snapshotRequeryCount += 1;
        await route.continue();
      });

      await page.route(`**/api/sessions/${session.sessionId}/respond`, async (route) => {
        respondPostCount += 1;
        dropAfterCommit = true;
        const upstream = await route.fetch();
        expect(upstream.status()).toBe(200);
        await route.abort("failed");
      });

      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto(`${isolated.url}/sessions/${session.sessionId}`);

      await expect(page.getByTestId("nara-question-dock")).toBeVisible({ timeout: 30_000 });
      await page.getByTestId("question-dock-option-0").click();
      await page.getByTestId("question-dock-submit").click();

      await expect(page.getByTestId("nara-ask-check-first")).toHaveCount(1, { timeout: 10_000 });
      await expect(page.getByTestId("question-dock-submit")).toHaveCount(0);
      await expect(page.getByTestId("question-dock-cancel")).toHaveCount(0);
      await expect(page.getByTestId("question-dock-stop")).toHaveCount(0);
      expect(respondPostCount).toBe(1);

      const readsBeforeCheck = snapshotRequeryCount;
      dropAfterCommit = false;
      await page.getByTestId("nara-ask-check-first").click();

      await expect(page.getByTestId("nara-question-dock")).toHaveCount(0, { timeout: 30_000 });
      await expect(page.getByTestId("answered-question-card")).toBeVisible({ timeout: 30_000 });
      expect(snapshotRequeryCount).toBeGreaterThan(readsBeforeCheck);
      expect(respondPostCount).toBe(1);
      expect(pageErrors).toEqual([]);
    } finally {
      await isolated.stop();
    }
  });

  test("/new omits home label, phone landscape compacts composer, and mobile search uses 1-row bar", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/new`);
    await expect(page.locator("h1").first()).toHaveText("새 대화");

    await page.setViewportSize({ width: 667, height: 375 });
    await expect(page.locator('[data-e810-shell="true"]')).toHaveAttribute(
      "data-phone-landscape",
      "true",
    );
    const boxHeight = await page
      .locator(".message-box")
      .first()
      .evaluate((el) => el.getBoundingClientRect().height);
    expect(boxHeight).toBeLessThanOrEqual(84);

    const newLandscapeOverlaps = await page
      .locator(".message-tools")
      .first()
      .evaluate((el) => {
        const rects = Array.from(el.querySelectorAll("button"))
          .map((btn) => btn.getBoundingClientRect())
          .filter((r) => r.width > 0 && r.height > 0);
        let overlaps = 0;
        for (let i = 0; i < rects.length; i += 1) {
          for (let j = i + 1; j < rects.length; j += 1) {
            const a = rects[i]!;
            const b = rects[j]!;
            if (
              Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
              Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1
            ) {
              overlaps += 1;
            }
          }
        }
        return { count: rects.length, overlaps };
      });
    expect(newLandscapeOverlaps.count).toBeGreaterThanOrEqual(3);
    expect(newLandscapeOverlaps.overlaps).toBe(0);

    const projectless = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      provider: "codex",
      role: "agent",
      purpose: "General chat E2E",
      input: { text: "General chat E2E" },
    });
    expect(projectless.status).toBe("started");

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${projectless.sessionId}`);
    const generalSection = page.getByTestId("sidebar-general-chats-section");
    await expect(generalSection).toBeVisible({ timeout: 20_000 });
    await expect(generalSection).toContainText("General chat E2E");

    await page.setViewportSize({ width: 667, height: 375 });
    await expect(page.locator('[data-e810-shell="true"]')).toHaveAttribute(
      "data-phone-landscape",
      "true",
    );
    const sessionLandscapeOverlaps = await page
      .locator(".message-tools")
      .first()
      .evaluate((el) => {
        const rects = Array.from(el.querySelectorAll("button"))
          .map((btn) => btn.getBoundingClientRect())
          .filter((r) => r.width > 0 && r.height > 0);
        let overlaps = 0;
        for (let i = 0; i < rects.length; i += 1) {
          for (let j = i + 1; j < rects.length; j += 1) {
            const a = rects[i]!;
            const b = rects[j]!;
            if (
              Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
              Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1
            ) {
              overlaps += 1;
            }
          }
        }
        return { count: rects.length, overlaps };
      });
    expect(sessionLandscapeOverlaps.count).toBeGreaterThanOrEqual(3);
    expect(sessionLandscapeOverlaps.overlaps).toBe(0);

    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByTestId("mobile-nav-button").click();
    await expect(page.getByTestId("sidebar-general-chats-section")).toBeVisible();
    await expect(page.getByTestId("sidebar-general-chats-section")).toContainText(
      "General chat E2E",
    );
    await page.keyboard.press("Escape");

    await page.goto(`${server.url}/search`);
    const searchInput = page.locator('input[type="search"]').first();
    await expect(searchInput).toBeVisible();
    const inputHeight = await searchInput.evaluate((el) => el.getBoundingClientRect().height);
    expect(inputHeight).toBeGreaterThanOrEqual(44);
    const headerHeight = await searchInput.evaluate((el) => {
      const bar = el.closest("header") ?? el.parentElement?.parentElement;
      return bar ? bar.getBoundingClientRect().height : 0;
    });
    expect(headerHeight).toBeGreaterThanOrEqual(44);
    expect(headerHeight).toBeLessThanOrEqual(56);
    expect(pageErrors).toEqual([]);
  });

  test("unifies mobile web top bar heights across tabs with zero overflow or overlap", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const createdProject = await api<{ id?: string; project?: { id: string } }>(
      "POST",
      "/projects",
      {
        path: server.repo,
        name: "Topbar Audit Project",
      },
    );
    const projectId = createdProject.id ?? createdProject.project?.id ?? "";
    expect(projectId).not.toBe("");
    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId,
      provider: "codex",
      role: "agent",
      purpose: "Long mobile top bar title for truncation and unified height check",
      input: { text: "hello topbar" },
    });
    expect(session.status).toBe("started");

    const automation = await api<{ id: string }>("POST", "/automations", {
      name: "Long mobile top bar automation detail check",
      enabled: false,
      source: "database",
      trigger: { type: "manual" },
      action: { type: "start_session", prompt: "Run smoke checks on {{project.name}}." },
      target: { type: "project", projectId },
      guards: {
        overlapPolicy: "skip-if-running",
        maxConcurrent: 1,
        maxPerDay: 1,
        quietHours: null,
        catchUpMissed: false,
      },
    });
    expect(automation.id).not.toBe("");

    const routes = [
      "/new",
      `/sessions/${session.sessionId}`,
      "/inbox",
      `/projects/${projectId}`,
      "/search",
      "/bots",
      "/settings/general",
      "/reports",
      "/channels",
      `/projects/${projectId}/automations`,
      `/projects/${projectId}/automations/new`,
      `/projects/${projectId}/automations/${automation.id}`,
      "/schedules",
      "/studios",
      "/incidents",
    ];

    for (const vp of [
      { width: 390, height: 844, expectedHeight: 48 },
      { width: 667, height: 375, expectedHeight: 48 },
    ]) {
      await page.setViewportSize({ width: vp.width, height: vp.height });
      const heights: number[] = [];
      for (const route of routes) {
        await page.goto(`${server.url}${route}`);
        const header = page.locator("header").first();
        await expect(header, `${vp.width}x${vp.height} ${route}`).toBeVisible({ timeout: 15_000 });
        const result = await page.evaluate(() => {
          const headers = Array.from(document.querySelectorAll("header")).filter((h) => {
            const rect = h.getBoundingClientRect();
            return rect.width > 0 && rect.height > 0 && rect.top < 120;
          });
          const topHeader = headers[0];
          if (!topHeader) {
            return {
              found: false,
              top: -1,
              height: 0,
              docOverflow:
                document.documentElement.scrollWidth - document.documentElement.clientWidth,
              headerOverflow: 0,
              overlaps: 0,
              smallIconButtons: [] as Array<{ label: string; width: number; height: number }>,
              styledIconButtons: [] as Array<{
                label: string;
                bg: string;
                borderTop: string;
                borderRight: string;
                borderBottom: string;
                borderLeft: string;
              }>,
            };
          }
          const hr = topHeader.getBoundingClientRect();
          const hasVisibleText = (node: Node): boolean => {
            if (node.nodeType === Node.TEXT_NODE) {
              return (node.textContent ?? "").trim().length > 0;
            }
            if (!(node instanceof Element)) return false;
            if (node.tagName.toLowerCase() === "svg") return false;
            const cs = window.getComputedStyle(node);
            if (cs.display === "none" || cs.visibility === "hidden") return false;
            if (cs.position === "absolute" && cs.width === "1px" && cs.height === "1px") {
              return false;
            }
            return Array.from(node.childNodes).some(hasVisibleText);
          };
          const controls = Array.from(topHeader.querySelectorAll("button, a")).filter((el) => {
            const r = el.getBoundingClientRect();
            return r.width > 0 && r.height > 0;
          });
          const btns = controls.map((b) => b.getBoundingClientRect());
          let overlaps = 0;
          for (let i = 0; i < btns.length; i += 1) {
            for (let j = i + 1; j < btns.length; j += 1) {
              const a = btns[i]!;
              const b = btns[j]!;
              if (
                Math.min(a.right, b.right) - Math.max(a.left, b.left) > 1 &&
                Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 1
              ) {
                overlaps += 1;
              }
            }
          }
          const smallIconButtons = controls
            .filter((el) => !hasVisibleText(el))
            .map((el) => {
              const r = el.getBoundingClientRect();
              return {
                label:
                  el.getAttribute("aria-label") ?? el.getAttribute("data-testid") ?? "icon-btn",
                width: Math.round(r.width * 10) / 10,
                height: Math.round(r.height * 10) / 10,
              };
            })
            .filter((item) => item.width < 44 || item.height < 44);
          const styledIconButtons = controls
            .filter(
              (el) =>
                el.getAttribute("data-testid") === "mobile-nav-button" ||
                (el.getAttribute("data-size") ?? "").startsWith("icon"),
            )
            .map((el) => {
              const cs = window.getComputedStyle(el);
              return {
                label:
                  el.getAttribute("aria-label") ?? el.getAttribute("data-testid") ?? "icon-btn",
                bg: cs.backgroundColor,
                borderTop: cs.borderTopWidth,
                borderRight: cs.borderRightWidth,
                borderBottom: cs.borderBottomWidth,
                borderLeft: cs.borderLeftWidth,
              };
            })
            .filter(
              (item) =>
                item.bg !== "rgba(0, 0, 0, 0)" ||
                item.borderTop !== "0px" ||
                item.borderRight !== "0px" ||
                item.borderBottom !== "0px" ||
                item.borderLeft !== "0px",
            );
          return {
            found: true,
            top:
              Math.round(
                (hr.top -
                  (document
                    .querySelector('[data-part="host-resources-bar"]')
                    ?.getBoundingClientRect().bottom ?? 0)) *
                  10,
              ) / 10,
            height: Math.round(hr.height * 10) / 10,
            docOverflow:
              document.documentElement.scrollWidth - document.documentElement.clientWidth,
            headerOverflow: Math.round((topHeader.scrollWidth - topHeader.clientWidth) * 10) / 10,
            overlaps,
            smallIconButtons,
            styledIconButtons,
          };
        });
        expect(result.found, `${vp.width}x${vp.height} ${route} header found`).toBe(true);
        expect(result.top, `${vp.width}x${vp.height} ${route} top`).toBe(0);
        expect(
          Math.abs(result.height - vp.expectedHeight),
          `${vp.width}x${vp.height} ${route} height=${result.height} expected=${vp.expectedHeight}`,
        ).toBeLessThanOrEqual(1);
        expect(
          result.docOverflow,
          `${vp.width}x${vp.height} ${route} docOverflow`,
        ).toBeLessThanOrEqual(0);
        expect(
          result.headerOverflow,
          `${vp.width}x${vp.height} ${route} headerOverflow`,
        ).toBeLessThanOrEqual(1);
        expect(result.overlaps, `${vp.width}x${vp.height} ${route} overlaps`).toBe(0);
        expect(
          result.smallIconButtons,
          `${vp.width}x${vp.height} ${route} icon buttons >= 44px`,
        ).toEqual([]);
        expect(
          result.styledIconButtons,
          `${vp.width}x${vp.height} ${route} icon buttons transparent & borderless at rest`,
        ).toEqual([]);
        heights.push(result.height);
      }
      expect(Math.max(...heights) - Math.min(...heights)).toBeLessThanOrEqual(1);
    }

    expect(pageErrors).toEqual([]);
  });

  test("conversation pin persists across reload, deduplicates into 고정됨, keeps composer draft, and mobile search uses bottom sheet filters", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      autonomy: "supervised",
      workspace: "repo_root",
      purpose: "Pin E2E session",
      input: { text: "pin e2e check" },
    });
    expect(session.status).toBe("started");

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${session.sessionId}`);

    const draftInput = page.locator("[data-composer-editor]").first();
    await expect(draftInput).toBeVisible();
    await draftInput.fill("keep my draft while pinning");

    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("thread-pin-session").click();

    const pinnedSection = page.getByTestId("sidebar-pinned-conversations-section");
    await expect(pinnedSection).toBeVisible();
    await expect(pinnedSection).toContainText("고정됨 · 1");
    await expect(
      pinnedSection.getByTestId(`sidebar-project-task-${session.sessionId}`),
    ).toBeVisible();
    await expect(
      pinnedSection.getByTestId(`sidebar-task-subtitle-${session.sessionId}`),
    ).toBeVisible();
    await expect(
      page
        .getByTestId(`sidebar-project-tasks-${project.id}`)
        .getByTestId(`sidebar-project-task-${session.sessionId}`),
    ).toHaveCount(0);
    await expectComposerValue(draftInput, "keep my draft while pinning");

    await page.reload();
    await expect(
      page
        .getByTestId("sidebar-pinned-conversations-section")
        .getByTestId(`sidebar-project-task-${session.sessionId}`),
    ).toBeVisible();

    await page.goto(`${server.url}/projects/${project.id}?tab=work`);
    await expect(
      page.getByTestId(`project-session-pin-indicator-${session.sessionId}`),
    ).toBeVisible();

    await page
      .getByTestId("sidebar-pinned-conversations-section")
      .getByTestId(`sidebar-project-task-pin-${session.sessionId}`)
      .click();
    await expect(page.getByTestId("sidebar-pinned-conversations-section")).toHaveCount(0);
    await expect(
      page
        .getByTestId(`sidebar-project-tasks-${project.id}`)
        .getByTestId(`sidebar-project-task-${session.sessionId}`),
    ).toBeVisible();

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.url}/search`);
    await expect(page.getByTestId("search-recent-list")).toBeVisible();
    await expect(page.getByTestId(`search-recent-row-${session.sessionId}`)).toBeVisible();
    await expect(page.getByTestId("search-location-chips")).toHaveCount(0);

    await page.getByTestId("mobile-search-filter-btn").click();
    const filterSheet = page.getByTestId("mobile-search-filter-sheet");
    await expect(filterSheet).toBeVisible();
    await expect(filterSheet.getByTestId("search-filter-status")).toBeVisible();
    await expect(filterSheet.getByTestId("search-filter-provider")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(filterSheet).toHaveCount(0);

    expect(pageErrors).toEqual([]);
  });

  test("enforces 1-depth floating capsule bottom tabs, 2-depth hidden tabs, borderless topbar icons, and borderless 16px user bubbles", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    const api = makeApi(page, server);
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});

    await page.setViewportSize({ width: 390, height: 844 });
    for (const rootPath of ["/new", "/inbox", "/projects"]) {
      await page.goto(`${server.url}${rootPath}`);
      const pill = page.getByTestId("mobile-bottom-nav-pill");
      await expect(pill).toBeVisible();
      await expect(page.getByTestId("mobile-nav-button")).toBeVisible();

      const navMetrics = await page.evaluate(() => {
        const pillEl = document.querySelector<HTMLElement>(
          '[data-testid="mobile-bottom-nav-pill"]',
        );
        const activeEl = pillEl?.querySelector<HTMLElement>('a[data-active="true"]');
        const menuBtn = document.querySelector<HTMLElement>('[data-testid="mobile-nav-button"]');
        if (!pillEl || !activeEl || !menuBtn) return null;
        const pStyle = getComputedStyle(pillEl);
        const aStyle = getComputedStyle(activeEl);
        const mStyle = getComputedStyle(menuBtn);
        const mRect = menuBtn.getBoundingClientRect();
        const menuSvg = menuBtn.querySelector("svg")?.getBoundingClientRect();
        const activeSvg = activeEl.querySelector("svg")?.getBoundingClientRect();
        const afterStyle = getComputedStyle(activeEl, "::after");
        return {
          pillBg: pStyle.backgroundColor,
          pillPadTop: parseFloat(pStyle.paddingTop),
          pillRadius: parseFloat(pStyle.borderTopLeftRadius),
          activeBg: aStyle.backgroundColor,
          activeRadius: parseFloat(aStyle.borderTopLeftRadius),
          activeTextDeco: aStyle.textDecorationLine,
          activeOffsetH: activeEl.offsetHeight,
          activeClientH: activeEl.clientHeight,
          activeBgClip: aStyle.backgroundClip,
          activeShadow: aStyle.boxShadow,
          activeSvgW: activeSvg ? Math.round(activeSvg.width) : 0,
          activeSvgH: activeSvg ? Math.round(activeSvg.height) : 0,
          afterContent: afterStyle.content,
          menuBg: mStyle.backgroundColor,
          menuBorder: parseFloat(mStyle.borderTopWidth),
          menuW: mRect.width,
          menuH: mRect.height,
          menuSvgW: menuSvg ? Math.round(menuSvg.width) : 0,
          menuSvgH: menuSvg ? Math.round(menuSvg.height) : 0,
        };
      });
      expect(navMetrics, `nav metrics missing on ${rootPath}`).not.toBeNull();
      expect(navMetrics!.pillBg).not.toBe("rgba(0, 0, 0, 0)");
      expect(navMetrics!.pillPadTop).toBeGreaterThanOrEqual(5);
      expect(navMetrics!.pillRadius).toBeGreaterThanOrEqual(100);
      expect(navMetrics!.activeBg).not.toBe("rgba(0, 0, 0, 0)");
      expect(navMetrics!.activeRadius).toBeGreaterThanOrEqual(100);
      expect(navMetrics!.activeTextDeco).toBe("none");
      expect(navMetrics!.activeOffsetH).toBe(53);
      expect(navMetrics!.activeClientH).toBe(49);
      expect(navMetrics!.activeBgClip).toBe("padding-box");
      expect(navMetrics!.activeShadow).toBe("none");
      expect(navMetrics!.activeSvgW).toBe(20);
      expect(navMetrics!.activeSvgH).toBe(20);
      expect(navMetrics!.afterContent === "none" || navMetrics!.afterContent === "").toBe(true);
      expect(navMetrics!.menuBg).toBe("rgba(0, 0, 0, 0)");
      expect(navMetrics!.menuBorder).toBe(0);
      expect(navMetrics!.menuW).toBeGreaterThanOrEqual(44);
      expect(navMetrics!.menuH).toBeGreaterThanOrEqual(44);
      expect(navMetrics!.menuSvgW).toBe(20);
      expect(navMetrics!.menuSvgH).toBe(20);
      if (rootPath === "/new") {
        const mobileComposerMetrics = await page.evaluate(() => {
          const send = document.querySelector<HTMLElement>(
            ".voice-composer .message-tools button[data-composer-submit]",
          );
          const attachSvg = document
            .querySelector(".voice-composer .message-tools button.message-attach svg")
            ?.getBoundingClientRect();
          const voiceSvg = document
            .querySelector(".voice-composer .message-voice button svg")
            ?.getBoundingClientRect();
          if (!send) return null;
          const sendStyle = getComputedStyle(send);
          const sendSvg = send.querySelector("svg")?.getBoundingClientRect();
          return {
            sendOffsetW: send.offsetWidth,
            sendOffsetH: send.offsetHeight,
            sendClientW: send.clientWidth,
            sendClientH: send.clientHeight,
            sendBgClip: sendStyle.backgroundClip,
            sendSvgW: sendSvg ? Math.round(sendSvg.width) : 0,
            sendSvgH: sendSvg ? Math.round(sendSvg.height) : 0,
            attachSvgW: attachSvg ? Math.round(attachSvg.width) : null,
            attachSvgH: attachSvg ? Math.round(attachSvg.height) : null,
            voiceSvgW: voiceSvg ? Math.round(voiceSvg.width) : null,
            voiceSvgH: voiceSvg ? Math.round(voiceSvg.height) : null,
          };
        });
        expect(mobileComposerMetrics).not.toBeNull();
        expect(mobileComposerMetrics!.sendOffsetW).toBe(48);
        expect(mobileComposerMetrics!.sendOffsetH).toBe(48);
        expect(mobileComposerMetrics!.sendClientW).toBe(44);
        expect(mobileComposerMetrics!.sendClientH).toBe(44);
        expect(mobileComposerMetrics!.sendBgClip).toBe("padding-box");
        expect(mobileComposerMetrics!.sendSvgW).toBe(16);
        expect(mobileComposerMetrics!.sendSvgH).toBe(16);
        if (mobileComposerMetrics!.attachSvgW !== null) {
          expect(mobileComposerMetrics!.attachSvgW).toBe(16);
          expect(mobileComposerMetrics!.attachSvgH).toBe(16);
        }
        if (mobileComposerMetrics!.voiceSvgW !== null) {
          expect(mobileComposerMetrics!.voiceSvgW).toBe(16);
          expect(mobileComposerMetrics!.voiceSvgH).toBe(16);
        }
      }
    }

    for (const depthPath of ["/search", "/settings"]) {
      await page.goto(`${server.url}${depthPath}`);
      await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
    }

    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const session = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      autonomy: "supervised",
      workspace: "repo_root",
      purpose: "Verify borderless 16px user bubble",
      input: { text: "bubble alignment check" },
    });
    expect(session.status).toBe("started");
    await page.goto(`${server.url}/sessions/${session.sessionId}`);
    await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await expect(page.getByTestId("nara-msg-user-box").first()).toBeVisible();

    const bubbleMetrics = await page.evaluate(() => {
      const box = document.querySelector<HTMLElement>('[data-testid="nara-msg-user-box"]');
      if (!box) return null;
      const st = getComputedStyle(box);
      return {
        borderTopWidth: parseFloat(st.borderTopWidth),
        tl: parseFloat(st.borderTopLeftRadius),
        tr: parseFloat(st.borderTopRightRadius),
        br: parseFloat(st.borderBottomRightRadius),
        bl: parseFloat(st.borderBottomLeftRadius),
      };
    });
    expect(bubbleMetrics).not.toBeNull();
    expect(bubbleMetrics!.borderTopWidth).toBe(0);
    expect(bubbleMetrics!.tl).toBe(16);
    expect(bubbleMetrics!.tr).toBe(16);
    expect(bubbleMetrics!.br).toBe(16);
    expect(bubbleMetrics!.bl).toBe(16);

    const longSpacelessKo = "가".repeat(360);
    const longInput = `알림 내역\n${longSpacelessKo}`;
    await page.setViewportSize({ width: 390, height: 844 });
    const longSession = await api<{ status: string; sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      autonomy: "supervised",
      workspace: "repo_root",
      purpose: "Verify 390px long spaceless Korean wrap",
      input: { text: longInput },
    });
    expect(longSession.status).toBe("started");
    await page.goto(`${server.url}/sessions/${longSession.sessionId}`);
    await expect(page.getByTestId("nara-msg-user-box").first()).toBeVisible();

    const wrapMetrics = await page.evaluate(() => {
      const box = document.querySelector<HTMLElement>('[data-testid="nara-msg-user-box"]');
      const parent = box?.parentElement;
      if (!box || !parent) return null;
      const boxRect = box.getBoundingClientRect();
      const parentRect = parent.getBoundingClientRect();
      const st = getComputedStyle(box);
      return {
        left: boxRect.left,
        right: boxRect.right,
        width: boxRect.width,
        parentWidth: parentRect.width,
        overflowWrap: st.overflowWrap,
        whiteSpace: st.whiteSpace,
        text: box.innerText,
        viewportWidth: document.documentElement.clientWidth,
        scrollWidth: document.documentElement.scrollWidth,
      };
    });
    expect(wrapMetrics).not.toBeNull();
    if (wrapMetrics) {
      expect(wrapMetrics.left).toBeGreaterThanOrEqual(-0.5);
      expect(wrapMetrics.right).toBeLessThanOrEqual(wrapMetrics.viewportWidth + 0.5);
      expect(wrapMetrics.width).toBeLessThanOrEqual(wrapMetrics.parentWidth + 1);
      expect(wrapMetrics.scrollWidth).toBeLessThanOrEqual(wrapMetrics.viewportWidth);
      expect(wrapMetrics.overflowWrap).toBe("anywhere");
      expect(wrapMetrics.whiteSpace).toBe("pre-wrap");
      expect(wrapMetrics.text).toContain("알림 내역\n");
      expect(wrapMetrics.text).toContain(longSpacelessKo);
    }

    expect(pageErrors).toEqual([]);
  });

  test("mobile project header omits duplicate menu, drawer uses 2x2 filters, and inbox uses Korean labels", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const prevSettings = await api<{ appearance?: { language?: string; theme?: string } }>(
      "GET",
      "/settings",
    );
    const prevAppearance = {
      language: prevSettings.appearance?.language ?? "ko",
      theme: prevSettings.appearance?.theme ?? "dark",
    };

    try {
      await api("PATCH", "/settings", {
        appearance: { language: "ko", theme: "light" },
      });

      const createdProject = await api<{ project: { id: string } }>("POST", "/projects", {
        source: { type: "local", path: server.repo },
      });
      const projectId = createdProject.project.id;

      await api("POST", "/sessions", {
        projectId,
        role: "pm",
        provider: "codex",
        purpose: "운동 저장할 때 앱이 죽음",
      });

      await page.goto(`${server.url}/projects/${projectId}`);
      await expect(page.getByTestId("mobile-back-button")).toBeVisible();
      await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);

      await page.goto(`${server.url}/inbox`);
      await expect(page.getByRole("heading", { name: "확인" })).toBeVisible();
      await page.getByTestId("mobile-nav-button").click();

      const drawer = page.getByTestId("mobile-nav");
      await expect(drawer).toBeVisible();
      await expect(drawer.getByTestId("sidebar-filter-toggle")).toHaveCount(0);
      await expect(drawer.getByTestId("sidebar-status-filter")).toHaveCount(0);
      expect(pageErrors).toEqual([]);
    } finally {
      await api("PATCH", "/settings", { appearance: prevAppearance });
    }
  });

  test("short-height wide composers expose attach and model pickers via expand across /new, session, bot, and room, and forms keep 0px side padding under 768px", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));
    const api = makeApi(page, server);
    const suffix = Date.now().toString(36);
    const botA = `short-bot-a-${suffix}`;
    const botB = `short-bot-b-${suffix}`;
    const roomId = `short-room-${suffix}`;

    await page.goto(server.launchUrl);
    await api("POST", "/setup/complete", {});
    const { project } = await api<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const session = await api<{ sessionId: string }>("POST", "/sessions", {
      projectId: project.id,
      provider: "claude",
      role: "agent",
      autonomy: "supervised",
      purpose: "Short-height expand verification",
    });
    for (const id of [botA, botB]) {
      await api("POST", "/bots", {
        botId: id,
        slug: id,
        displayName: id,
        role: "writer",
        instructionsMd: "Answer briefly.",
      });
    }
    await api("POST", "/bots/rooms", {
      roomId,
      name: "짧은 높이 확장 검증",
      mode: "coordinator",
      coordinatorBotId: botA,
      members: [botA, botB],
    });

    const surfaces = [
      { label: "new", url: `${server.url}/new`, isForm: false, hasOverflowMenu: false },
      {
        label: "session",
        url: `${server.url}/sessions/${session.sessionId}`,
        isForm: false,
        hasOverflowMenu: true,
      },
      { label: "bot", url: `${server.url}/bots/${botA}`, isForm: true, hasOverflowMenu: false },
      {
        label: "room",
        url: `${server.url}/bots?room=${roomId}`,
        isForm: true,
        hasOverflowMenu: false,
      },
    ] as const;

    for (const surface of surfaces) {
      await page.setViewportSize({ width: 1440, height: 400 });
      await page.goto(surface.url, { waitUntil: "domcontentloaded" });
      await expect(page.locator('[data-e810-shell="true"]')).toHaveAttribute(
        "data-phone-landscape",
        "true",
      );
      const attach = surface.hasOverflowMenu
        ? page.locator('button.message-attach[aria-haspopup="menu"]').first()
        : page.locator("button.message-attach").first();
      await expect(attach).toBeVisible();

      if (surface.isForm) {
        for (const formSize of [
          { width: 500, height: 288 },
          { width: 568, height: 320 },
          { width: 667, height: 320 },
        ] as const) {
          await page.setViewportSize(formSize);
          const pads = await page
            .locator("form.message-dock")
            .first()
            .evaluate((el) => {
              const cs = getComputedStyle(el);
              return {
                left: Number.parseFloat(cs.paddingLeft),
                right: Number.parseFloat(cs.paddingRight),
              };
            });
          expect(
            pads,
            `${surface.label} form.message-dock side padding at ${formSize.width}x${formSize.height}`,
          ).toEqual({
            left: 0,
            right: 0,
          });
        }
      }

      for (const size of [
        { width: 1024, height: 288 },
        { width: 1440, height: 288 },
        { width: 1440, height: 400 },
      ] as const) {
        await page.setViewportSize(size);
        await expect(page.locator('[data-e810-shell="true"]')).toHaveAttribute(
          "data-phone-landscape",
          "true",
        );
        await expect(
          attach,
          `${surface.label} attach at ${size.width}x${size.height}`,
        ).toBeVisible();
        if (surface.hasOverflowMenu) {
          await attach.click();
          await expect(page.getByRole("menuitem", { name: "파일 첨부" })).toBeVisible();
          const moreToggle = page.getByRole("menuitemcheckbox", { name: "더보기" });
          await expect(moreToggle).toBeVisible();
          await moreToggle.click();
          await expect(page.getByRole("menu")).toHaveCount(0);
          await expect(
            page.locator('.message-responsive[data-expanded="true"]').first(),
          ).toBeVisible();
          await expect(
            page.locator(".message-settings").getByRole("button", { name: "계획" }),
          ).toBeVisible();
          const queueToggle = page
            .locator(".message-actions")
            .getByRole("button", { name: "대기열" });
          const steerToggle = page
            .locator(".message-actions")
            .getByRole("button", { name: "즉시 전달" });
          if ((await queueToggle.count()) > 0) {
            await expect(queueToggle).toBeVisible();
            await expect(steerToggle).toBeVisible();
            await steerToggle.click();
            await expect(steerToggle).toHaveAttribute("aria-pressed", "true");
            await queueToggle.click();
            await expect(queueToggle).toHaveAttribute("aria-pressed", "true");
          }
        } else {
          expect(
            await page.locator(".message-settings button, .message-actions button").count(),
            `${surface.label} must not hide buttons without overflow toggle`,
          ).toBe(0);
        }

        const modelPicker = page.locator('button[data-composer-picker="model"]').first();
        if ((await modelPicker.count()) > 0 && (await modelPicker.isVisible())) {
          await modelPicker.click();
          await expect(
            page.locator('[role="menu"], [role="dialog"], [role="listbox"]').last(),
          ).toBeVisible();
          await page.keyboard.press("Escape");
        }

        if (surface.hasOverflowMenu) {
          await attach.click();
          await expect(page.getByRole("menuitemcheckbox", { name: "더보기" })).toBeVisible();
          await page.getByRole("menuitemcheckbox", { name: "더보기" }).click();
          await expect(page.getByRole("menu")).toHaveCount(0);
          await expect(page.locator('.message-responsive[data-expanded="true"]')).toHaveCount(0);
        }
      }
    }
    expect(pageErrors).toEqual([]);
  });
});
