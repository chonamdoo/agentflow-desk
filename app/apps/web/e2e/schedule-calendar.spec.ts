import { expect, test } from "@playwright/test";
import { startProxiedServer } from "./support/proxied-server";

test.use({ locale: "ko-KR", timezoneId: "Asia/Seoul", reducedMotion: "reduce" });

for (const [zone, local, calendarDate] of [
  ["Asia/Seoul", "00:30", "2027년 1월 1일 금요일 일정 있음"],
  ["America/Los_Angeles", "07:30", "2026년 12월 31일 목요일 일정 있음"],
  ["Asia/Kathmandu", "21:15", "2026년 12월 31일 목요일 일정 있음"],
  ["Australia/Adelaide", "02:00", "2027년 1월 1일 금요일 일정 있음"],
  ["Pacific/Kiritimati", "05:30", "2027년 1월 1일 금요일 일정 있음"],
] as const) {
  test.describe(zone, () => {
    test.use({ timezoneId: zone, hasTouch: true });
    test("the same UTC run lands on the local device date", async ({ page }) => {
      const server = await startProxiedServer({ useAfStub: true, pinPath: true });
      try {
        const headers = { authorization: `Bearer ${server.token}` };
        expect(
          (
            await page.request.patch(`${server.url}/api/settings`, {
              headers,
              data: { appearance: { language: "ko" } },
            })
          ).ok(),
        ).toBe(true);
        const ready = await page.request.post(`${server.url}/api/setup/complete`, {
          headers,
          data: {},
        });
        expect(ready.ok()).toBe(true);
        await page.clock.setFixedTime(new Date("2026-12-31T15:01:00Z"));
        server.onPageRequest("/api/automations/upcoming", () => ({
          status: 200,
          json: [
            {
              automationId: "calendar-check",
              projectId: null,
              name: "Local midnight",
              workKey: "automation:calendar-test",
              at: "2026-12-31T15:30:00Z",
              skipped: false,
            },
          ],
        }));
        await page.goto(server.launchUrl);
        await page.goto(`${server.url}/schedules`);
        const calendar = page.getByTestId("schedule-calendar");
        await expect(calendar.getByText("Local midnight", { exact: true })).toBeVisible();
        const event = calendar.locator('time[datetime="2026-12-31T15:30:00Z"]');
        await expect(event).toHaveText(local);
        const selected = calendar.locator('button[aria-current="date"][aria-pressed="true"]');
        await expect(selected).toHaveAttribute("aria-label", calendarDate);
        const hint = calendar.getByTestId("info-hint");
        await hint.tap();
        await expect(page.getByRole("tooltip")).toContainText("이 기기의 시간");
        await hint.tap();
        await expect(page.getByRole("tooltip")).toHaveCount(0);
        console.log({ zone, local, calendarDate });
      } finally {
        await server.stop();
      }
    });
  });
}
