import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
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
  const emitAskUserQuestion = () => {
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
              header: "방식",
              question: "어떻게 이어 갈까요?",
              options: [
                { label: "정리 후 머지 (추천)", description: "한 번에 정리해요" },
                { label: "먼저 실행" }
              ],
              multiSelect: false,
              allowFreeText: true
            }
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
        emitAskUserQuestion();
      }
      return;
    }
    if (argsText.includes("ASK_USER_Q_MARKER") || line.includes("ASK_USER_Q_MARKER")) {
      emitAskUserQuestion();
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
    };
  });
  expect(style.borderTopWidth).toBe("0px");
  expect(style.borderRightWidth).toBe("0px");
  expect(style.borderBottomWidth).toBe("0px");
  expect(style.borderLeftWidth).toBe("0px");
  expect(style.boxShadow).toBe("none");
  expect(style.outlineStyle).toBe("none");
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
    await expect(panelToggle).toHaveAttribute("aria-expanded", "false");

    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "wide",
    );
    await expect(panelToggle).toHaveAttribute("aria-expanded", "true");

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator("[data-e810-shell='true']")).toHaveAttribute(
      "data-responsive-tier",
      "phone",
    );
    await expect(page.getByTestId("question-dock-keycap-0")).toHaveCount(0);
    const mobileOptBox = await page.getByTestId("question-dock-option-0").boundingBox();
    expect(mobileOptBox).not.toBeNull();
    expect(mobileOptBox!.height).toBeGreaterThanOrEqual(44);
    const mobileOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(mobileOverflow).toBeLessThanOrEqual(0);

    await page.setViewportSize({ width: 667, height: 375 });
    const landscapeBox = await page.getByTestId("question-dock-composer").boundingBox();
    const submitBox = await page.getByTestId("question-dock-submit").boundingBox();
    expect(landscapeBox).not.toBeNull();
    expect(submitBox).not.toBeNull();
    expect(landscapeBox!.y + landscapeBox!.height).toBeLessThanOrEqual(375);
    expect(submitBox!.y + submitBox!.height).toBeLessThanOrEqual(375);
    await expect(page.getByTestId("mobile-bottom-nav")).toBeHidden();
    const landscapeOverflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(landscapeOverflow).toBeLessThanOrEqual(0);

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-submit").click();
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문 2 / 3");
    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-option-1").click();
    await page.getByTestId("question-dock-submit").click();
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문 3 / 3");
    await expect(page.getByTestId("question-dock-submit")).toHaveText("보내기");
    await page.getByTestId("question-dock-option-1").click();
    await page.getByTestId("question-dock-submit").click();

    await expect(page.getByText("ACK_EXPRESS_MULTI_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    expect(postedTexts[0]).toBe(
      "앱 화면 맞추기\n어느 앱부터 맞출까요?: 웹\n어느 화면을 넣을까요?: 대화, 확인\n결과는 언제 알려 드릴까요?: 모두 끝난 뒤 한 번에",
    );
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
      input: { text: "ASK_USER_Q_MARKER" },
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

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${session.sessionId}`);

    const dock = page.getByTestId("nara-question-dock");
    await expect(dock).toBeVisible({ timeout: 30_000 });
    await expect(dock).toHaveAttribute("data-question-via", "respond");
    await expect(page.getByTestId("question-dock-header")).toHaveText("질문");
    await expect(page.getByTestId("question-dock-recommended-0")).toHaveText("추천");
    await expect(page.getByTestId("question-dock-submit")).toHaveText("보내기");
    await assertBorderlessLift(page);

    const input = page.getByTestId("question-dock-input");
    await input.click();
    await page.keyboard.type("2번으로");
    await expect(input).toHaveValue("2번으로");
    await expect(page.getByTestId("question-dock-option-1")).toHaveAttribute(
      "aria-checked",
      "false",
    );
    await input.fill("");

    await page.getByTestId("question-dock-option-0").click();
    await page.getByTestId("question-dock-submit").click();

    await expect(page.getByText("ACK_ASK_USER_Q_SUBMITTED")).toBeVisible({ timeout: 30_000 });
    expect(respondBodies).toHaveLength(1);
    expect(pageErrors).toEqual([]);
  });
});
