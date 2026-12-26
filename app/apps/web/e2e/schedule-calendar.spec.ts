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
        await expect(calendar).toHaveAttribute("data-part", "cal");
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

test("real server bot routine appears on /schedules and persists across reload", async ({
  page,
}) => {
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
    expect(
      (
        await page.request.post(`${server.url}/api/setup/complete`, {
          headers,
          data: {},
        })
      ).ok(),
    ).toBe(true);
    const botRes = await page.request.post(`${server.url}/api/bots`, {
      headers,
      data: {
        botId: "schedule-e2e-bot",
        slug: "schedule-e2e-bot",
        displayName: "일정 봇",
        role: "Daily schedule check",
      },
    });
    expect(botRes.ok(), await botRes.text()).toBe(true);
    const routineRes = await page.request.post(`${server.url}/api/bots/schedule-e2e-bot/routines`, {
      headers,
      data: {
        title: "실제 봇 점검 루틴",
        scheduleMode: "daily",
        timeOfDay: "09:00",
        timezone: "Asia/Seoul",
        promptMd: "상태 요약",
        paused: false,
      },
    });
    expect(routineRes.ok(), await routineRes.text()).toBe(true);
    const routineJson = (await routineRes.json()) as { routine: { routineId: string } };
    const routineId = routineJson.routine.routineId;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/schedules`);
    await expect(page.getByTestId(`schedules-bot-routine-${routineId}`)).toBeVisible();
    await expect(page.getByTestId("schedules-bot-routines")).toContainText("실제 봇 점검 루틴");
    await expect(page.getByTestId(`schedule-bot-item-${routineId}`).first()).toContainText(
      "실제 봇 점검 루틴",
    );

    const liveRes = await page.request.post(`${server.url}/api/bots/schedule-e2e-bot/routines`, {
      headers,
      data: {
        title: "실시간 추가 루틴",
        scheduleMode: "daily",
        timeOfDay: "10:00",
        timezone: "Asia/Seoul",
        promptMd: "실시간 반영 확인",
        paused: false,
      },
    });
    expect(liveRes.ok(), await liveRes.text()).toBe(true);
    const liveRoutineId = ((await liveRes.json()) as { routine: { routineId: string } }).routine
      .routineId;
    await expect(page.getByTestId(`schedules-bot-routine-${liveRoutineId}`)).toBeVisible();
    await expect(page.getByTestId("schedules-bot-routines")).toContainText("실시간 추가 루틴");

    await page.reload();
    await expect(page.getByTestId(`schedules-bot-routine-${routineId}`)).toBeVisible();
    await expect(page.getByTestId("schedules-bot-routines")).toContainText("실제 봇 점검 루틴");
    await expect(page.getByTestId(`schedules-bot-routine-${liveRoutineId}`)).toBeVisible();
  } finally {
    await server.stop();
  }
});
