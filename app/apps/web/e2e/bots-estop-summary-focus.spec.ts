import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

for (const [width, height] of [
  [390, 844],
  [1440, 900],
] as const) {
  test(`status menu summary keeps focus across remote bot.estop_changed at ${width}x${height}`, async ({
    page,
  }) => {
    const server = await startE2eServer({ legacyFixture: true });
    try {
      const headers = { authorization: `Bearer ${server.token}` };
      const post = (path: string, data: object) =>
        page.request.post(`${server.url}/api/${path}`, { headers, data });
      expect((await post("setup/complete", {})).ok()).toBe(true);
      expect(
        (
          await post("bots", {
            botId: "summary-focus",
            slug: "summary-focus",
            displayName: "Summary focus",
            role: "writer",
            instructionsMd: "Answer briefly.",
          })
        ).ok(),
      ).toBe(true);

      await page.setViewportSize({ width, height });
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/bots/summary-focus`);
      const statusBar = page.getByTestId("bots-status-bar");
      const more = statusBar.getByLabel("운영 상태 더보기");
      const diagnostics = statusBar.locator("summary", { hasText: "문제 해결 정보" });
      await expect(statusBar).toContainText("정상 동작 중");

      await more.focus();
      await expect(more).toBeFocused();
      expect((await post("bots/estop", { active: true })).ok()).toBe(true);
      await expect(statusBar).toContainText("전체 봇 멈춤 활성");
      await expect(diagnostics).toBeFocused();

      expect((await post("bots/estop", { active: false })).ok()).toBe(true);
      await expect(statusBar).toContainText("정상 동작 중");
      await expect(more).toBeFocused();

      const inspector = page.getByTestId("toggle-inspector-btn");
      await inspector.focus();
      await expect(inspector).toBeFocused();
      expect((await post("bots/estop", { active: true })).ok()).toBe(true);
      await expect(statusBar).toContainText("전체 봇 멈춤 활성");
      await expect(inspector).toBeFocused();
      await expect(diagnostics).not.toBeFocused();
      expect((await post("bots/estop", { active: false })).ok()).toBe(true);
      await expect(statusBar).toContainText("정상 동작 중");
      await expect(inspector).toBeFocused();
      await expect(more).not.toBeFocused();
    } finally {
      await server.stop();
    }
  });
}
