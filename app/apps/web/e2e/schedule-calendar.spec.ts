import { expect, test } from "@playwright/test";
import { proxyPageTraffic, startProxiedServer } from "./support/proxied-server";
import { startE2eServer } from "./support/server";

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

test("settings schedules real-server create paused, preserve existing fields on edit, toggle detail only, and clear URL query", async ({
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
    expect(
      (
        await page.request.post(`${server.url}/api/bots`, {
          headers,
          data: {
            botId: "sched-alpha",
            slug: "sched-alpha",
            displayName: "알파 일정 봇",
            role: "existing routine owner",
          },
        })
      ).ok(),
    ).toBe(true);
    expect(
      (
        await page.request.post(`${server.url}/api/bots`, {
          headers,
          data: {
            botId: "sched-beta",
            slug: "sched-beta",
            displayName: "베타 일정 봇",
            role: "new routine owner",
          },
        })
      ).ok(),
    ).toBe(true);
    const seedRes = await page.request.post(`${server.url}/api/bots/sched-alpha/routines`, {
      headers,
      data: {
        title: "기존 심화 루틴",
        scheduleMode: "interval",
        intervalMinutes: 90,
        timezone: "Asia/Seoul",
        missedPolicy: "catch_up",
        overlapPolicy: "queue",
        quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
        promptMd: "기존 지침",
        paused: false,
      },
    });
    expect(seedRes.ok(), await seedRes.text()).toBe(true);
    const existingRoutineId = ((await seedRes.json()) as { routine: { routineId: string } }).routine
      .routineId;
    const mobileWeeklyRes = await page.request.post(`${server.url}/api/bots/sched-alpha/routines`, {
      headers,
      data: {
        title: "모바일 주간 일정",
        scheduleMode: "weekdays",
        timeOfDay: "08:15",
        daysOfWeek: [1, 3, 5],
        timezone: "Asia/Seoul",
        overlapPolicy: "queue",
        quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
        promptMd: "모바일에서 만든 일정",
        paused: true,
      },
    });
    expect(mobileWeeklyRes.ok(), await mobileWeeklyRes.text()).toBe(true);
    const mobileWeeklyId = ((await mobileWeeklyRes.json()) as { routine: { routineId: string } })
      .routine.routineId;

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/schedules`);

    const existingRow = page.getByTestId(`settings-schedule-row-${existingRoutineId}`);
    await expect(existingRow).toBeVisible();
    await expect(existingRow).toContainText("활성");
    await expect(existingRow.getByRole("button")).toHaveCount(0);
    await expect(page.getByTestId(`settings-schedule-row-${mobileWeeklyId}`)).toContainText(
      "모바일 주간 일정",
    );

    await page.getByTestId("settings-schedules-create-btn").click();
    await page.getByTestId("settings-schedule-bot-select").selectOption("sched-beta");
    await page.getByTestId("routine-title-input").fill("새 일시정지 일정");
    const preview = page.waitForResponse((response) =>
      response.url().endsWith("/api/schedules/preview") &&
      response.request().method() === "POST" &&
      response.request().postDataJSON()?.timeOfDay === "09:30" &&
      response.request().postDataJSON()?.timezone === "Asia/Seoul",
    );
    await page.getByTestId("routine-time-input").fill("09:30");
    await page.getByTestId("routine-timezone-select").selectOption("Asia/Seoul");
    await page.getByTestId("routine-prompt-input").fill("실서버 점검 요약");
    const response = await preview;
    expect(response.ok()).toBe(true);
    expect(response.request().postDataJSON()).toEqual({
      timezoneRule: "local", timezone: "Asia/Seoul", scheduleMode: "daily", timeOfDay: "09:30",
    });
    const { nextRunsMs } = (await response.json()) as { nextRunsMs: number[] };
    expect(nextRunsMs).toHaveLength(3);
    expect(nextRunsMs.map((t) => t % 86_400_000)).toEqual([1_800_000, 1_800_000, 1_800_000]);
    await expect(page.getByTestId("routine-next-runs-preview")).toContainText(/09:30.*09:30.*09:30/);
    await page.getByTestId("routine-save-btn").click();

    await expect(page.getByTestId("settings-schedules-list")).toContainText("새 일시정지 일정");
    const betaListRes = await page.request.get(`${server.url}/api/bots/sched-beta/routines`, {
      headers,
    });
    expect(betaListRes.ok()).toBe(true);
    const betaRoutines = (
      (await betaListRes.json()) as {
        routines: Array<{ routineId: string; title: string; paused: boolean; promptMd?: string }>;
      }
    ).routines;
    const created = betaRoutines.find((r) => r.title === "새 일시정지 일정");
    expect(created).toBeTruthy();
    expect(created).toMatchObject({ paused: true, timezoneRule: "local", timezone: "Asia/Seoul" });
    expect(created?.promptMd).toBe("실서버 점검 요약");

    const createdId = created?.routineId ?? "";
    const createdRow = page.getByTestId(`settings-schedule-row-${createdId}`);
    await expect(createdRow).toContainText("일시정지");
    await createdRow.click();

    const toggle = page.getByTestId("settings-schedule-detail-toggle");
    await expect(toggle).toHaveText("일정 켜기");
    await toggle.click();
    await expect(toggle).toHaveText("일시정지");
    await toggle.click();
    await expect(toggle).toHaveText("일정 켜기");
    await toggle.click();
    await expect(toggle).toHaveText("일시정지");

    await page.getByTestId("settings-schedule-back-btn").click();
    await expect(page).toHaveURL(/\/settings\/schedules$/);

    await page.goto(
      `${server.url}/settings/schedules?bot=sched-alpha&routine=${encodeURIComponent(existingRoutineId)}`,
    );
    await expect(page.getByTestId("settings-schedule-detail-edit")).toBeEnabled();
    await page.getByTestId("settings-schedule-detail-edit").click();
    await expect(page.getByTestId("routine-interval-value")).toHaveValue("90");
    await page.getByTestId("routine-title-input").fill("기존 심화 루틴 수정");
    await page.getByTestId("routine-save-btn").click();
    await expect(page.getByTestId("settings-schedule-detail")).toContainText("기존 심화 루틴 수정");

    const alphaListRes = await page.request.get(`${server.url}/api/bots/sched-alpha/routines`, {
      headers,
    });
    expect(alphaListRes.ok()).toBe(true);
    const alphaRoutine = (
      (await alphaListRes.json()) as {
        routines: Array<{
          routineId: string;
          title: string;
          paused: boolean;
          intervalMinutes?: number;
          missedPolicy?: string;
          overlapPolicy?: string;
          quietHours?: { start: string; end: string };
        }>;
      }
    ).routines.find((r) => r.routineId === existingRoutineId);
    expect(alphaRoutine).toMatchObject({
      title: "기존 심화 루틴 수정",
      paused: false,
      intervalMinutes: 90,
      missedPolicy: "catch_up",
      overlapPolicy: "queue",
      quietHours: { start: "22:00", end: "07:00" },
    });

    await page.getByTestId("settings-schedule-back-btn").click();
    await expect(page).toHaveURL(/\/settings\/schedules$/);

    await page.getByTestId(`settings-schedule-row-${mobileWeeklyId}`).click();
    await expect(page.getByTestId("settings-schedule-detail-edit")).toBeEnabled();
    await page.getByTestId("settings-schedule-detail-edit").click();
    await expect(page.getByTestId("routine-mode-select")).toHaveValue("weekly");
    await expect(page.getByTestId("routine-time-input")).toHaveValue("08:15");
    await expect(page.getByTestId("routine-missed-policy-select")).toHaveValue("skip");

    const otherClientPatch = await page.request.patch(
      `${server.url}/api/bots/sched-alpha/routines/${encodeURIComponent(mobileWeeklyId)}`,
      {
        headers,
        data: { timeOfDay: "10:15", promptMd: "타 기기에서 바꾼 지침" },
      },
    );
    expect(otherClientPatch.ok(), await otherClientPatch.text()).toBe(true);

    await page.getByTestId("routine-title-input").fill("모바일 주간 제목만 수정");
    await page.getByTestId("routine-save-btn").click();
    await expect(page.getByTestId("settings-schedule-detail")).toContainText(
      "모바일 주간 제목만 수정",
    );

    const mobileAfterRes = await page.request.get(`${server.url}/api/bots/sched-alpha/routines`, {
      headers,
    });
    expect(mobileAfterRes.ok()).toBe(true);
    const mobileAfter = (
      (await mobileAfterRes.json()) as {
        routines: Array<{
          routineId: string;
          title: string;
          scheduleMode?: string;
          timeOfDay?: string;
          promptMd?: string;
          missedPolicy?: string;
          overlapPolicy?: string;
          quietHours?: { start: string; end: string; timezone?: string };
        }>;
      }
    ).routines.find((r) => r.routineId === mobileWeeklyId);
    expect(mobileAfter).toMatchObject({
      title: "모바일 주간 제목만 수정",
      scheduleMode: "weekdays",
      timeOfDay: "10:15",
      promptMd: "타 기기에서 바꾼 지침",
      overlapPolicy: "queue",
      quietHours: { start: "22:00", end: "07:00", timezone: "Asia/Seoul" },
    });
    expect(mobileAfter?.missedPolicy).toBeUndefined();

    await page.getByTestId("settings-schedule-back-btn").click();
    await expect(page).toHaveURL(/\/settings\/schedules$/);
    await page.reload();
    await expect(page.getByTestId("settings-schedules-list")).toContainText("기존 심화 루틴 수정");
    await expect(page.getByTestId("settings-schedules-list")).toContainText("새 일시정지 일정");
    await expect(page.getByTestId("settings-schedules-list")).toContainText(
      "모바일 주간 제목만 수정",
    );
  } finally {
    await server.stop();
  }
});

test("settings schedules locks all write actions for mobile:readonly paired device", async ({
  browser,
  request,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    expect(
      (
        await request.patch(`${server.url}/api/settings`, {
          headers,
          data: { appearance: { language: "ko" } },
        })
      ).ok(),
    ).toBe(true);
    expect(
      (
        await request.post(`${server.url}/api/setup/complete`, {
          headers,
          data: {},
        })
      ).ok(),
    ).toBe(true);
    expect(
      (
        await request.post(`${server.url}/api/bots`, {
          headers,
          data: {
            botId: "ro-bot",
            slug: "ro-bot",
            displayName: "읽기 전용 봇",
            role: "readonly check",
          },
        })
      ).ok(),
    ).toBe(true);
    const seedRes = await request.post(`${server.url}/api/bots/ro-bot/routines`, {
      headers,
      data: {
        title: "잠긴 일정",
        scheduleMode: "daily",
        timeOfDay: "09:00",
        timezone: "Asia/Seoul",
        promptMd: "읽기 전용 확인",
        paused: true,
      },
    });
    expect(seedRes.ok(), await seedRes.text()).toBe(true);
    const routineId = ((await seedRes.json()) as { routine: { routineId: string } }).routine
      .routineId;

    const pairRes = await request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.ok(), await pairRes.text()).toBe(true);
    const pair = (await pairRes.json()) as { code: string; environmentId: string };
    const exRes = await request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pair.code,
        deviceName: "readonly-sched",
        scope: "mobile:readonly",
        env: pair.environmentId,
      },
    });
    expect(exRes.ok(), await exRes.text()).toBe(true);
    const device = (await exRes.json()) as { sessionToken: string; boundHost: string };

    const preview = await request.post(`http://${device.boundHost}/api/schedules/preview`, {
      headers: { authorization: `Bearer ${device.sessionToken}` },
      data: { timezoneRule: "local", timezone: "Asia/Seoul", scheduleMode: "daily", timeOfDay: "09:00" },
    });
    expect(preview.status()).toBe(403);
    expect(await preview.json()).not.toHaveProperty("nextRunsMs");
    const traffic = await proxyPageTraffic(`http://${device.boundHost}`);
    const context = await browser.newContext({
      viewport: { width: 1280, height: 900 },
      extraHTTPHeaders: { authorization: `Bearer ${device.sessionToken}` },
    });
    try {
      const page = await context.newPage();
      const writes: Array<{ method: string; path: string; status: number }> = [];
      page.on("response", (res) => {
        const method = res.request().method();
        if (["POST", "PATCH", "DELETE", "PUT"].includes(method)) {
          writes.push({ method, path: new URL(res.url()).pathname, status: res.status() });
        }
      });
      await page.goto(`${traffic.proxy.url}/settings/schedules`);
      await page.getByTestId(`settings-schedule-row-${routineId}`).click();
      await page.getByTestId("settings-schedule-detail-toggle").click();
      await expect(page.getByTestId("settings-schedules-view-only")).toBeVisible();
      await expect(page.getByTestId("settings-schedule-detail-error")).toContainText(
        "보기만 권한에서는 변경할 수 없습니다.",
      );
      await expect(page.getByTestId("settings-schedule-detail-toggle")).toBeDisabled();
      await expect(page.getByTestId("settings-schedule-detail-edit")).toBeDisabled();
      await expect(page.getByTestId("settings-schedule-detail-dry-run")).toBeDisabled();
      await expect(page.getByTestId("settings-schedule-detail-delete")).toBeDisabled();
      await page.getByTestId("settings-schedule-back-btn").click();
      await expect(page.getByTestId("settings-schedules-create-btn")).toBeDisabled();
      expect(writes).toEqual([
        {
          method: "PATCH",
          path: `/api/bots/ro-bot/routines/${encodeURIComponent(routineId)}`,
          status: 403,
        },
      ]);
      const checkRes = await request.get(`${server.url}/api/bots/ro-bot/routines`, { headers });
      expect(checkRes.ok()).toBe(true);
      const saved = (
        (await checkRes.json()) as {
          routines: Array<{ routineId: string; paused: boolean }>;
        }
      ).routines.find((r) => r.routineId === routineId);
      expect(saved?.paused).toBe(true);
    } finally {
      await context.close();
      await traffic.proxy.close();
    }
  } finally {
    await server.stop();
  }
});
