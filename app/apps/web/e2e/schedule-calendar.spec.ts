import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test.use({ locale: "ko-KR", timezoneId: "Asia/Seoul", reducedMotion: "reduce" });
test("scheduled runs use server occurrences across calendar views", async ({ page }, info) => {
  await inspectViews(page, info, false);
});

test.describe("mobile calendar", () => {
  test.use({ hasTouch: true, viewport: { width: 360, height: 740 } });
  test("scheduled runs support tapping day, week and month", async ({ page }, info) => {
    await inspectViews(page, info, true);
  });
});

async function inspectViews(page: Page, info: TestInfo, touch: boolean) {
  expect(await page.evaluate(() => navigator.maxTouchPoints > 0)).toBe(touch);

  const server = await startE2eServer({ useAfStub: true, pinPath: true });
  try {
    const request = async (method: string, path: string, data?: object) => {
      const response = await page.request.fetch(`${server.url}/api/${path}`, {
        method,
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path} ${response.status()}`).toBe(true);
      return response.json();
    };
    await request("POST", "setup/complete", {});
    const { project } = await request("POST", "projects", {
      source: { type: "local", path: server.repo },
    });
    await request("PATCH", "settings", {
      appearance: { language: "ko", theme: "light" },
      automations: { enabled: true },
    });
    const planned = new Date(Date.now() + 30 * 60000);
    const name = "아침 점검";
    await request("POST", "automations", {
      name,
      enabled: true,
      trigger: {
        type: "cron",
        expression: `${planned.getUTCMinutes()} ${planned.getUTCHours()} * * *`,
        timezone: "UTC",
      },
      action: { type: "start_session", prompt: "Read the daily status" },
      target: { type: "project", projectId: project.id },
      workKey: "automation:calendar-test",
    });
    const upcoming = await request("GET", "automations/upcoming?limit=20");
    expect(upcoming).toHaveLength(1);
    expect(upcoming[0].name).toBe(name);
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/schedules`);
    const root = page.getByTestId("schedules-page");
    await expect(root.getByText(name, { exact: true }).first()).toBeVisible();
    await page.screenshot({ path: info.outputPath("real.png"), animations: "disabled" });
    const calendar = page.getByTestId("schedule-calendar");
    await expect(calendar).toBeVisible({ timeout: 2500 });
    await expect(calendar.getByRole("button", { name: "주간", exact: true })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await page.clock.setFixedTime(new Date("2026-12-12T07:00:00Z"));
    let fail = false;
    await page.route("**/api/automations/upcoming?*", (route) =>
      route.fulfill(
        fail
          ? { status: 503, json: { error: "offline" } }
          : {
              json: [
                { ...upcoming[0], at: "2026-12-12T07:30:00Z", name: "주간 요약" },
                { ...upcoming[0], at: "2026-12-13T15:00:00Z", skipped: true },
                { ...upcoming[0], at: "2027-01-01T07:30:00Z", name: "새해 점검" },
              ],
            },
      ),
    );
    const click = async (label: string) =>
      calendar.getByRole("button", { name: label, exact: true }).click();
    for (const theme of ["light", "dark"]) {
      await request("PATCH", "settings", { appearance: { language: "ko", theme } });
      for (const [width, height] of [
        [1280, 800],
        [320, 740],
        [360, 740],
        [390, 844],
        [1440, 900],
      ] as const) {
        if (width < 768 !== touch) continue;
        await page.setViewportSize({ width, height });
        await page.reload();
        await expect(page.locator("html")).toHaveClass(
          theme === "dark" ? /\bdark\b/ : /^(?!.*\bdark\b)/,
        );
        for (const [label, mode] of [
          ["주간", "week"],
          ["일간", "day"],
          ["월간", "month"],
        ] as const) {
          const picker = calendar.getByRole("group", { name: "일정 보기" });
          const view = picker.getByRole("button", { name: label, exact: true });
          if (width < 768) await view.tap();
          else await click(label);
          await expect(view).toHaveAttribute("aria-pressed", "true");
          if (width < 768) {
            const layout = await picker.evaluate((group) => {
              const boxes = [...group.querySelectorAll("button")].map((button) =>
                button.getBoundingClientRect(),
              );
              return {
                panel: getComputedStyle(group).backgroundColor,
                heights: boxes.map((r) => r.height),
                widths: boxes.map((r) => r.width),
                gaps: boxes.slice(1).map((r, i) => r.left - (boxes[i]?.right ?? 0)),
              };
            });
            expect(layout.panel).toBe("rgba(0, 0, 0, 0)");
            expect(layout.gaps).toEqual([8, 8]);
            expect(Math.min(...layout.heights)).toBeGreaterThanOrEqual(44);
            expect(Math.max(...layout.widths) - Math.min(...layout.widths)).toBeLessThan(0.02);
            await info.attach(`views-${width}-${theme}-${mode}`, {
              body: JSON.stringify(layout),
              contentType: "application/json",
            });
          }

          await expect(calendar.getByText("주간 요약", { exact: true })).toBeVisible();
          await expect(calendar.getByText(name, { exact: true })).toHaveCount(0);
          const agenda = await calendar.boundingBox();
          const later = await root.getByRole("complementary").boundingBox();
          if (!agenda || !later) throw new Error("Missing schedules");
          expect(
            width >= 1280
              ? later.x >= agenda.x + agenda.width
              : later.y >= agenda.y + agenda.height,
          ).toBe(true);
          await expect(calendar.getByText(/Asia\/Seoul/)).toHaveCount(0);
          expect(await root.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
          await page.screenshot({
            path: info.outputPath(`${mode}-${theme}-${width}.png`),
            animations: "disabled",
          });
        }
        const week = calendar.getByRole("button", { name: "주간", exact: true });
        await week.focus();
        await page.keyboard.press("Enter");
        await expect(week).toHaveAttribute("aria-pressed", "true");
        await page.keyboard.press("Tab");
        const month = calendar.getByRole("button", { name: "월간", exact: true });
        await expect(month).toBeFocused();
        await page.keyboard.press("Space");
        await expect(month).toHaveAttribute("aria-pressed", "true");
        const hint = calendar.getByTestId("info-hint");
        const tip = page.getByRole("tooltip");
        await expect(tip).toHaveCount(0);
        await hint.hover();
        await expect(tip).toContainText("Asia/Seoul");
        await page.keyboard.press("Escape");
        await expect(tip).toHaveCount(0);
        await calendar.getByRole("button", { name: "월간", exact: true }).focus();
        await page.keyboard.press("Tab");
        await expect(hint).toBeFocused();
        await expect(tip).toContainText("이 기기의 시간");
        await page.keyboard.press("Escape");
        const choose = (n: number) =>
          calendar.getByRole("button", { name: new RegExp(`월 ${n}일.*일정 있음`) }).click();
        await choose(14);
        await expect(calendar.getByText(name, { exact: true })).toBeVisible();
        await expect(calendar.getByText("주간 요약")).toHaveCount(0);
        await expect(root.getByText(name, { exact: true })).toHaveCount(1);
        await click("다음");
        await choose(1);
        await expect(calendar.getByText("새해 점검", { exact: true })).toBeVisible();
        await click("이전");
        await click("오늘");
        await click("주간");
        await click("다음");
        await choose(14);
        await expect(calendar.getByText("건너뜀", { exact: true })).toBeVisible();
        await click("오늘");
        await expect(calendar.getByText("주간 요약", { exact: true })).toBeVisible();
      }
    }
    fail = true;
    await page.reload();
    await expect(page.getByTestId("schedules-error")).toBeVisible();
    await expect(calendar).toHaveCount(0);
    fail = false;
    await page.getByRole("button", { name: "다시 시도" }).click();
    await expect(calendar).toBeVisible();
    await root.getByRole("link", { name: "일정 관리" }).first().click();
    await expect(page).toHaveURL(new RegExp(`/projects/${project.id}/automations`));
  } finally {
    await server.stop();
  }
}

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
      const server = await startE2eServer({ useAfStub: true, pinPath: true });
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
        await page.route("**/api/automations/upcoming?*", (r) =>
          r.fulfill({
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
          }),
        );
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

test.describe("device zone changes without a reload", () => {
  test.use({ timezoneId: undefined });
  test("keeps the selected date and regroups runs, including a skipped local date", async ({
    page,
  }) => {
    const server = await startE2eServer({ useAfStub: true, pinPath: true });
    try {
      const headers = { authorization: `Bearer ${server.token}` };
      expect(
        (await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} })).ok(),
      ).toBe(true);
      expect(
        (
          await page.request.patch(`${server.url}/api/settings`, {
            headers,
            data: { appearance: { language: "ko" } },
          })
        ).ok(),
      ).toBe(true);
      const cdp = await page.context().newCDPSession(page);
      const setZone = (timezoneId: string) =>
        cdp.send("Emulation.setTimezoneOverride", { timezoneId });
      await setZone("Asia/Seoul");
      await page.clock.setFixedTime(new Date("2011-12-29T07:00:00Z"));
      await page.route("**/api/automations/upcoming?*", (r) =>
        r.fulfill({
          json: [
            {
              automationId: "calendar-check",
              projectId: null,
              name: "기기 시간 점검",
              workKey: "automation:calendar-test",
              at: "2011-12-30T11:00:00Z",
              skipped: false,
            },
          ],
        }),
      );
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/schedules`);
      const calendar = page.getByTestId("schedule-calendar");
      const select = (n: number) =>
        calendar.getByRole("button", { name: new RegExp(`12월 ${n}일`) });
      await select(30).click();
      await expect(calendar.locator("time")).toHaveText("20:00");
      await setZone("Asia/Shanghai");
      await calendar.getByRole("button", { name: "월간", exact: true }).click();
      await expect(select(30)).toHaveAttribute("aria-pressed", "true");
      await expect(calendar.locator("time")).toHaveText("19:00");
      await setZone("Pacific/Apia");
      await calendar.getByRole("button", { name: "주간", exact: true }).click();
      await expect(select(30)).toHaveAttribute("aria-pressed", "true");
      await expect(calendar.locator("time")).toHaveCount(0);
      await select(31).click();
      await expect(calendar.locator("time")).toHaveText("01:00");
    } finally {
      await server.stop();
    }
  });
});
