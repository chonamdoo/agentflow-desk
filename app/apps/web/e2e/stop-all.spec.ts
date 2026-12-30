import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("stopping everything says what is on and what stops, on a phone too", async ({
  page,
}, info) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      appearance: { language: "ko" },
      automations: { enabled: true },
    });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PATCH", `/projects/${project.id}/automations/settings`, { enabled: true });
    await api("POST", "/automations", {
      name: "아침 정리",
      enabled: true,
      target: { type: "project", projectId: project.id },
      source: "database",
      trigger: { type: "cron", cron: "0 9 * * *" },
      action: { type: "start_session", prompt: "정리해 주세요." },
      guards: {
        overlapPolicy: "skip-if-running",
        maxConcurrent: 1,
        maxPerDay: 1,
        quietHours: null,
        catchUpMissed: false,
      },
    });
    await api("POST", "/bots", {
      botId: "writer",
      slug: "writer",
      displayName: "글 다듬기",
      role: "writer",
      instructionsMd: "짧게 답해요.",
    });
    const stopped = async () => (await api("GET", "/bots/status")).estop;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    await expect(page.getByRole("button", { name: "열기", exact: true })).toHaveCount(0);
    await expect(page.getByRole("button", { name: "전체 봇 멈춤" })).toHaveCount(0);

    await api("POST", "/bots/estop", { active: true, reason: "e2e_seed_estop" });
    expect(await stopped()).toBe(true);
    await page.reload();
    await page.getByRole("button", { name: "전체 봇 다시 켜기" }).click();
    const halted = page.getByRole("dialog", { name: "전체 봇 멈춤이 켜져 있어요" });
    await expect(halted).toContainText("에 멈췄어요.");
    await page.setViewportSize({ width: 390, height: 844 });
    await halted.getByRole("button", { name: "전체 봇 다시 켜기" }).click();
    await expect(halted).toContainText("다시 켜면 기다리던 작업이 바로 시작될 수 있어요.");
    expect(await stopped()).toBe(true);
    await page.screenshot({ path: info.outputPath("stopped-narrow.png"), animations: "disabled" });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: info.outputPath("stopped.png"), animations: "disabled" });
    await halted.getByRole("button", { name: "다시 켜기", exact: true }).click();
    await expect(halted).toHaveCount(0);
    expect(await stopped()).toBe(false);
    await expect(page.getByRole("button", { name: "전체 봇 다시 켜기" })).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("settings.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});

const HELD_ANSWER = `#!${process.execPath}
const args = process.argv.slice(2);
const emit = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
if (args[0] === "--version") {
  process.stdout.write("2.1.353 (Claude Code)\\n");
} else if (args[0] === "auth") {
  emit({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", apiKeySource: "none", subscriptionType: "max" });
} else if (args.includes("-p")) {
  emit({ type: "system", subtype: "init", session_id: "held" });
  setInterval(() => {}, 1000);
}
`;

test("an answer in progress and a running factory are named, then the answer stops", async ({
  page,
}, info) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "held-cli");
      mkdirSync(bin);
      writeFileSync(join(bin, "claude"), HELD_ANSWER, { mode: 0o755 });
      return { ...env, AFDESK_ISOLATED_BIN_DIR: bin };
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", {
      appearance: { language: "ko" },
      factory: { enabled: true },
    });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    await api("PUT", `/projects/${project.id}/vision`, { content: "# 목표\n\n소개 글을 쓴다.\n" });
    await api("PUT", `/projects/${project.id}/autonomy`, {
      mode: "software_factory",
      limits: { dailyBudgetUsd: 1 },
    });
    const { sessionId } = await api("POST", "/sessions", {
      projectId: project.id,
      role: "agent",
      provider: "claude",
      purpose: "소개 글 쓰기",
      workKey: "task:held-answer",
    });
    const status = async () => (await api("GET", `/sessions/${sessionId}`)).session.status;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/sessions/${sessionId}`);
    const message = page.getByRole("combobox", { name: "메시지" });
    await message.fill("소개 글을 써 줘");
    await message.press("Enter");
    const answering = page.getByRole("button", { name: "답변 멈추기" });
    await expect(answering).toBeVisible();
    expect(await status()).toBe("running");

    const actions = page.getByTestId("ambient-actions");
    await actions.click();
    await expect(page.getByRole("menu")).toBeVisible();
    await expect(page.getByTestId("ambient-estop-btn")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toHaveCount(0);
    await answering.click();
    await expect.poll(status).not.toBe("running");
    await expect(answering).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("answer-stopped.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});

test("command palette opens the shared stop-all dialog and reflects stopped state", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = async (method: string, path: string, data?: unknown) => {
      const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
      expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
      return res.json();
    };
    await api("POST", "/setup/complete", {});
    await api("PATCH", "/settings", { appearance: { language: "ko" } });
    const { project } = await api("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const stopped = async () => (await api("GET", "/bots/status")).estop;

    await page.goto(server.launchUrl);
    const trigger = page.getByTestId("ambient-palette-trigger");
    await trigger.click();
    await expect(page.getByTestId("palette-global-estop")).toHaveCount(0);
    await page.keyboard.press("Escape");

    await api("POST", "/bots/estop", { active: true, reason: "e2e_palette_recovery" });
    expect(await stopped()).toBe(true);
    await page.reload();
    await expect(page.getByTestId("ambient-estop-latched")).toBeVisible();

    await trigger.click();
    await page.getByTestId("palette-global-estop").click();
    const halted = page.getByRole("dialog", { name: "전체 봇 멈춤이 켜져 있어요" });
    await expect(halted).toContainText("에 멈췄어요.");
    await expect(halted.getByTestId("ambient-estop-step1")).toBeVisible();
    await expect(halted.getByRole("button", { name: "취소" })).toBeFocused();
    await halted.getByTestId("ambient-estop-step1").click();
    await halted.getByTestId("ambient-estop-step2").click();
    await expect(halted).toHaveCount(0);
    expect(await stopped()).toBe(false);
    await expect(page.getByTestId("ambient-estop-latched")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
