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
    const turnedOn = (await api("GET", "/bots")).bots.filter(
      (bot: { state: string }) => !["paused", "estopped", "archived"].includes(bot.state),
    ).length;
    const stopped = async () => (await api("GET", "/bots/status")).estop;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    await page.getByRole("button", { name: "열기", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "전체 정지" });
    await expect(dialog).toContainText("아침 정리");
    await expect(dialog.getByRole("listitem").first()).toContainText(`봇${turnedOn}개 켜짐`);
    await expect(dialog).toContainText("직접 시작한 대화와 작업 세션의 답변도 바로 멈춰요.");
    await expect(dialog).toContainText("봇 답변과 진행 중인 대화가 도중에 멈춰요.");
    await page.screenshot({ path: info.outputPath("before.png"), animations: "disabled" });
    await page.setViewportSize({ width: 390, height: 844 });
    const stop = dialog.getByRole("button", { name: "모두 멈추기" });
    await expect(stop).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: info.outputPath("before-narrow.png"), animations: "disabled" });
    expect(await stopped()).toBe(false);
    await stop.click();
    await expect(dialog).toHaveCount(0);
    expect(await stopped()).toBe(true);

    await page.getByRole("button", { name: "열기", exact: true }).click();
    const halted = page.getByRole("dialog", { name: "모든 자동 실행이 멈춰 있어요" });
    await expect(halted).toContainText("에 멈췄어요.");
    await halted.getByRole("button", { name: "자동 실행 다시 켜기" }).click();
    await expect(halted).toContainText("다시 켜면 기다리던 작업이 바로 시작될 수 있어요.");
    expect(await stopped()).toBe(true);
    await page.screenshot({ path: info.outputPath("stopped-narrow.png"), animations: "disabled" });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: info.outputPath("stopped.png"), animations: "disabled" });
    await halted.getByRole("button", { name: "다시 켜기", exact: true }).click();
    await expect(halted).toHaveCount(0);
    expect(await stopped()).toBe(false);
    await page.screenshot({ path: info.outputPath("settings.png"), animations: "disabled" });
  } finally {
    await server.stop();
  }
});
