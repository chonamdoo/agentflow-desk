import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const ANSWER = "정원에서 신청한 사람 수를 빼요.";
const HELPER_SUMMARY = "조사를 마쳤어요";

const SCRIPTED_CLI = `#!/bin/sh
case "$1" in
  --version) echo '2.1.353 (Claude Code)'; exit 0 ;;
  auth) echo '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","apiKeySource":"none","subscriptionType":"max","email":"owner@example.invalid","orgId":"org-e2e"}'; exit 0 ;;
esac
case " $* " in
  *" -p "*)
    while IFS= read -r line; do :; done
    echo '{"type":"assistant","message":{"id":"m1","role":"assistant","content":[{"type":"tool_use","id":"toolu_helper","name":"Agent","input":{"description":"자료 조사","subagent_type":"research","prompt":"work"}}]}}'
    echo '{"type":"system","subtype":"task_started","task_id":"task-helper","tool_use_id":"toolu_helper","task_type":"local_agent","description":"자료 조사"}'
    echo '{"type":"assistant","parent_tool_use_id":"toolu_helper","message":{"id":"m2","role":"assistant","content":[{"type":"text","text":"명단 파일을 읽었어요."}]}}'
    echo '{"type":"system","subtype":"task_notification","task_id":"task-helper","tool_use_id":"toolu_helper","status":"completed","summary":"${HELPER_SUMMARY}"}'
    echo '{"type":"assistant","message":{"id":"m3","role":"assistant","content":[{"type":"text","text":"${ANSWER}"}]}}'
    echo '{"type":"result","subtype":"success","is_error":false,"result":"${ANSWER}"}' ;;
esac
`;

async function startWith(page: Page, role: "pm" | "agent" = "pm") {
  const server: E2eServer = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "scripted-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), SCRIPTED_CLI, { mode: 0o755 });
      writeFileSync(join(base, "af-state", "cost.json"), JSON.stringify({ usd: 0 }));
      return {
        ...env,
        AFDESK_ISOLATED_BIN_DIR: bin,
        AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-0000000000aa",
      };
    },
  });
  const api = async (method: string, path: string, data?: unknown) => {
    const res = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
    return res.json();
  };
  await api("POST", "/setup/complete", {});
  await api("PATCH", "/settings", { appearance: { language: "ko" } });
  const { project } = await api("POST", "/projects", {
    source: { type: "local", path: server.repo },
  });
  const { session } = await api("POST", "/sessions", {
    projectId: project.id,
    provider: "claude",
    role,
    input: { text: "남은 자리는 어떻게 계산해?" },
  });
  await expect
    .poll(async () => (await api("GET", `/sessions/${session.id}`)).turns[0]?.status)
    .toBe("completed");
  await page.goto(server.launchUrl);
  return { server, api, projectId: project.id as string, sessionId: session.id as string };
}

async function attachFactory(api: Awaited<ReturnType<typeof startWith>>["api"], projectId: string) {
  await api("PATCH", "/settings", { factory: { enabled: true } });
  await api("PUT", `/projects/${projectId}/vision`, { vision: "# Vision\n- Keep seats right\n" });
  await api("PUT", `/projects/${projectId}/autonomy`, {
    mode: "software_factory",
    limits: { dailyBudgetUsd: 25 },
  });
  await expect
    .poll(async () => {
      await api("POST", `/projects/${projectId}/factory/tick`, {});
      return (await api("GET", `/projects/${projectId}/factory`)).worker;
    })
    .toMatchObject({ attached: true });
}

test("the tab picked in the PM chat panel is the one shown", async ({ page }, info) => {
  test.setTimeout(90_000);
  page.setDefaultTimeout(15_000);
  await page.setViewportSize({ width: 1280, height: 800 });
  const { server, projectId } = await startWith(page);
  try {
    await page.goto(`${server.url}/projects/${projectId}`);
    const main = page.getByRole("main");
    await expect(main.getByText(ANSWER, { exact: true }).last()).toBeVisible();
    const box = main.getByRole("combobox", { name: "메시지" });
    await box.fill("/btw 남은 일은?");
    await box.press("Enter");
    const side = page.getByTestId("side-chat-panel");
    await expect(side).toBeVisible();

    await main.getByTestId("subagent-card").first().getByRole("button").first().click();
    const panel = page.locator("aside").filter({ has: page.getByRole("tablist") });
    const brief = panel.getByTestId("child-thread-brief");
    await expect(brief).toContainText("완료");
    await expect(brief).toContainText(HELPER_SUMMARY);
    await expect(side).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("subagent-tab.png") });

    await panel.getByRole("tab", { name: "잠깐 물어보기" }).click();
    await expect(side).toBeVisible();
    await expect(brief).toHaveCount(0);

    await panel.getByRole("tab", { name: "서브에이전트" }).click();
    await expect(brief).toContainText(HELPER_SUMMARY);
    await expect(side).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("a closed side chat can be opened again while the factory PM chat sheet stays open", async ({
  page,
}, info) => {
  test.setTimeout(150_000);
  page.setDefaultTimeout(15_000);
  const { server, api, projectId } = await startWith(page);
  try {
    await attachFactory(api, projectId);

    for (const [width, height, opener] of [
      [1100, 800, "factory-view-chat-show"],
      [390, 844, "factory-view-chat-open"],
    ] as const) {
      await page.setViewportSize({ width, height });
      await page.goto(`${server.url}/projects/${projectId}/factory/view`);
      await page.getByTestId(opener).click();
      await expect(
        page.getByRole("dialog").getByText(ANSWER, { exact: true }).last(),
      ).toBeVisible();
      await page
        .getByRole("dialog")
        .getByTestId("subagent-card")
        .getByRole("button")
        .first()
        .click();
      const brief = page.getByTestId("child-thread-brief");
      await expect(brief).toContainText(HELPER_SUMMARY);
      await page.getByRole("button", { name: "Close panel" }).click();
      await expect(brief).toHaveCount(0);
      await expect(page.getByRole("dialog")).toHaveCount(1);
      const box = page.getByRole("combobox", { name: "메시지" });
      await box.fill(`/btw ${width} 화면에서 남은 일은?`);
      await box.press("Enter");
      const side = page.getByTestId("side-chat-panel");
      await expect(side.getByText(ANSWER, { exact: true }).last()).toBeVisible();
      await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).click();
      await expect(side).toHaveCount(0);
      await expect(page.getByRole("dialog")).toHaveCount(1);
      await expect(page.getByText("물어본 내용은 이 대화의 기록에 남아요.")).toBeVisible();
      await page.screenshot({
        path: info.outputPath(`closed-${width}.png`),
        animations: "disabled",
      });
      await page.getByRole("button", { name: "다시 열기", exact: true }).click();
      await expect(side).toBeVisible();
      await expect(page.locator('[role="dialog"]')).toHaveCount(2);
      await expect(page.locator('[aria-label="받아쓰기 취소"]')).toHaveCount(0);
    }
  } finally {
    await server.stop();
  }
});

test.describe("touch at 390px", () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });

  test("a subagent card opens its panel in a PM chat with no side chat", async ({ page }, info) => {
    test.setTimeout(90_000);
    page.setDefaultTimeout(15_000);
    const { server, projectId } = await startWith(page);
    try {
      await page.goto(`${server.url}/projects/${projectId}`);
      await page.getByTestId("subagent-card").first().getByRole("button").first().tap();
      const brief = page.getByTestId("right-sheet").getByTestId("child-thread-brief");
      await expect(brief).toContainText(HELPER_SUMMARY);
      await page.screenshot({ path: info.outputPath("card-open-390.png"), animations: "disabled" });
    } finally {
      await server.stop();
    }
  });

  test("touching reopen on the closed side chat note keeps the session sheet open", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    page.setDefaultTimeout(15_000);
    const { server, sessionId } = await startWith(page, "agent");
    try {
      await page.goto(`${server.url}/sessions/${sessionId}`);
      const box = page.getByRole("combobox", { name: "메시지" }).first();
      await box.fill("/btw 남은 일은?");
      await box.press("Enter");
      const sheet = page.getByTestId("right-sheet");
      const side = sheet.getByTestId("side-chat-panel");
      await expect(side.getByText(ANSWER, { exact: true }).last()).toBeVisible();
      await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).tap();
      await expect(side).toHaveCount(0);
      await page.getByRole("button", { name: "다시 열기", exact: true }).tap();
      await expect(side).toBeVisible();
      await page.waitForTimeout(1_000);
      await expect(sheet).toHaveAttribute("data-state", "open");
      await expect(side).toBeVisible();
      await page.screenshot({ path: info.outputPath("reopened-390.png"), animations: "disabled" });
    } finally {
      await server.stop();
    }
  });

  test("touching reopen keeps the factory subagent sheet open", async ({ page }, info) => {
    test.setTimeout(150_000);
    page.setDefaultTimeout(15_000);
    const { server, api, projectId } = await startWith(page);
    try {
      await attachFactory(api, projectId);
      await page.goto(`${server.url}/projects/${projectId}/factory/view`);
      await page.getByTestId("factory-view-chat-open").tap();
      const box = page.getByRole("combobox", { name: "메시지" });
      await box.fill("/btw 남은 일은?");
      await box.press("Enter");
      const side = page.getByTestId("side-chat-panel");
      await expect(side.getByText(ANSWER, { exact: true }).last()).toBeVisible();
      await side.getByRole("button", { name: "잠깐 물어보기 닫기" }).tap();
      await expect(side).toHaveCount(0);
      await expect(page.getByRole("dialog")).toHaveCount(1);
      await page.getByRole("dialog").getByTestId("subagent-card").getByRole("button").first().tap();
      await expect(page.getByTestId("child-thread-brief")).toContainText(HELPER_SUMMARY);
      await page.getByRole("button", { name: "다시 열기", exact: true }).tap();
      await expect(side).toBeVisible();
      await page.waitForTimeout(1_000);
      await expect(page.locator('[role="dialog"]')).toHaveCount(2);
      await expect(side).toBeVisible();
      await page.screenshot({
        path: info.outputPath("factory-reopened-390.png"),
        animations: "disabled",
      });
    } finally {
      await server.stop();
    }
  });
});
