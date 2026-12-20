import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function readings(expired = false) {
  const observedAt = new Date().toISOString();
  const resetsAt = new Date(Date.now() + 3600000).toISOString();
  const firstReset = expired ? "2020-01-01T01:00:00Z" : resetsAt;
  const entry = (provider: string, accountId: string, accountLabel: string) => ({
    provider,
    accountId,
    accountLabel,
    displayName: provider === "codex" ? "Codex" : "Claude",
    source: "account",
    state: "available",
    remainingPercent: null,
    observedAt,
    resetsAt,
    windowId: "5h",
  });
  const period = (accountId: string, usedPercent: number | null, windowId = "5h") => ({
    provider: "codex",
    accountId,
    windowId,
    label: windowId,
    status: "ok",
    usedPercent,
    usedPercentAt: observedAt,
    observedAt,
    resetsAt,
    stale: false,
  });
  return {
    warnPercent: 85,
    billing: { codex: "subscription", claude: "subscription" },
    summary: {
      refreshAfterSeconds: 60,
      entries: [
        { ...entry("codex", "first", "개인 계정"), resetsAt: firstReset },
        entry("codex", "second", "업무 계정"),
        { ...entry("claude", "outside", "다른 서비스"), state: "unknown" },
      ],
    },
    windows: [
      { ...period("first", 25), resetsAt: firstReset },
      period("first", 52, "weekly"),
      period("second", 88),
      { ...period("second", null, "weekly"), resetsAt: null },
      { ...period("first", 3), provider: "claude" },
      period("unlisted", 7),
      { ...period("first", 9, "daily"), stale: true },
      { ...period("first", 4, "weekly-opus"), resetsAt: "2020-01-01T01:00:00Z" },
    ],
  };
}

test("settings expand remaining limits by service and account without changing report usage", async ({
  page,
}, info) => {
  test.setTimeout(90000);
  const server = await startE2eServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    const api = async (method: string, path: string, data: unknown) => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, { headers, method, data });
      expect(res.ok()).toBe(true);
      return res.json();
    };
    await api("POST", "setup/complete", {});
    await api("POST", "provider-accounts", {
      id: "desk-quota",
      label: "격리 계정",
      providerKind: "codex",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: "profiles/desk-quota",
      enabled: true,
    });
    await api("PATCH", "settings", { appearance: { language: "ko", theme: "light" } });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    const rail = page.getByTestId("settings-rail");
    const usageLink = rail.getByTestId("settings-nav-usage");
    await expect(page.getByTestId("settings-nav-usage")).toHaveCount(1);
    await expect(usageLink).toHaveAttribute("data-section", "usage");
    await expect(usageLink).toHaveAttribute("href", "/settings/usage");
    await expect(rail.locator('a[data-section="usage"]')).toHaveCount(1);
    await expect(rail.locator('a[data-section="general"]')).toHaveAttribute(
      "href",
      "/settings/general",
    );
    await rail.getByTestId("settings-search-input").fill("예산");
    await rail.getByTestId("settings-nav-usage").click();
    await expect(page).toHaveURL(`${server.url}/settings/usage`);
    const body = page.getByTestId("settings-usage");
    await expect(body.getByRole("button", { name: "격리 계정" })).toBeVisible();
    await expect(body).toContainText("한도 정보 미제공");
    await expect(body.getByRole("progressbar")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("server-unknown.png") });
    let expired = false;
    let failure = false;
    let calls = 0;
    await page.route("**/api/usage/limits", (r) => {
      calls++;
      return failure
        ? r.fulfill({ status: 503, json: { error: "offline" } })
        : r.fulfill({ json: readings(expired) });
    });
    for (const theme of ["light", "dark"]) {
      await api("PATCH", "settings", { appearance: { theme, language: "ko" } });
      for (const [width, height] of [
        [1280, 800],
        [360, 740],
        [390, 844],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await page.reload();
        await expect(page.locator("html")).toHaveClass(
          theme === "dark" ? /\bdark\b/ : /^(?!.*\bdark\b)/,
        );
        const service = body.getByRole("button", { name: /codex/i });
        await expect(service).toHaveAttribute("aria-expanded", "true");
        const before = calls;
        const meters = body.getByRole("progressbar");
        await expect(meters).toHaveCount(2);
        await expect(meters.first()).toHaveAttribute("aria-valuenow", "75");
        await expect(meters.last()).toHaveAttribute("aria-valuenow", "48");
        await expect(body.getByText(/초기화 .*:/).filter({ visible: true })).toHaveCount(2);
        await expect(body.getByText("대화 중")).toHaveCount(0);
        const size = await meters.first().evaluate((el) => ({
          outer: el.getBoundingClientRect().width,
          inner: el.firstElementChild?.getBoundingClientRect().width ?? 0,
        }));
        console.log({ theme, width, height, ...size });
        expect(size.outer).toBeGreaterThan(0);
        expect(Math.abs(size.inner - size.outer * 0.75)).toBeLessThan(1);
        expect(await body.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
        await page.screenshot({
          path: info.outputPath(`remaining-${theme}-${width}.png`),
          animations: "disabled",
        });
        await service.press("Enter");
        await expect(meters).toHaveCount(0);
        await service.press("Space");
        await expect(meters).toHaveCount(2);
        await body.getByRole("button", { name: "개인 계정" }).click();
        await body.getByRole("button", { name: "업무 계정" }).click();
        await expect(meters).toHaveCount(1);
        await expect(meters.first()).toHaveAttribute("aria-valuenow", "12");
        await expect(
          body.getByText("한도 정보 미제공", { exact: true }).filter({ visible: true }),
        ).toBeVisible();
        await expect(body.getByText("초기화 시각 미제공", { exact: true })).toBeVisible();
        await body.getByRole("button", { name: /claude/i }).click();
        await expect(body.getByRole("button", { name: "다른 서비스" })).toBeVisible();
        await expect(meters).toHaveCount(1);
        expect(calls).toBe(before);
      }
    }
    expired = true;
    await page.reload();
    const weekly = body.getByRole("progressbar");
    await expect(weekly).toHaveCount(1);
    await expect(weekly).toHaveAccessibleName("개인 계정 · 주간");
    await expect(weekly).toHaveAttribute("aria-valuenow", "48");
    await page.screenshot({ path: info.outputPath("weekly-after-expiry.png") });
    expired = false;
    await page.reload();
    await body.getByRole("link", { name: "예산 및 알림" }).click();
    await expect(page.getByTestId("budgets-panel")).toBeInViewport();
    await page.getByRole("button", { name: "Add budget" }).click();
    await expect(page.getByLabel("Limit in USD")).toBeEditable();
    await expect(page.getByLabel("Alert at percent")).toBeEditable();
    await page.goto(`${server.url}/settings/usage`);
    await body.getByRole("link", { name: "전체 사용량 리포트" }).click();
    await expect(page).toHaveURL(`${server.url}/reports`);
    await expect(page.getByTestId("rate-limit-meters")).toContainText("25% used");
    await api("POST", "provider-accounts", {
      id: "second",
      label: "업무 계정",
      providerKind: "codex",
      authMode: "subscription_cli",
      profileIsolation: "isolated_dir",
      profileDir: "profiles/second",
      enabled: true,
    });
    const { project } = await api("POST", "projects", {
      source: { type: "local", path: server.repo },
    });
    const { sessionId } = await api("POST", "sessions", {
      projectId: project.id,
      role: "agent",
      provider: "codex",
      accountId: "second",
      purpose: "한도 확인",
    });
    await page.goto(`${server.url}/sessions/${sessionId}`);
    await page.getByTestId("sidebar-settings-link").click();
    await rail.getByTestId("settings-nav-usage").click();
    await expect(body.getByRole("button", { name: /업무 계정.*대화 중/ })).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    await expect(body.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "12");
    await page.screenshot({ path: info.outputPath("session-account.png") });
    failure = true;
    await page.goto(`${server.url}/settings/usage`);
    await expect(body.getByRole("alert")).toHaveText("사용량 조회 실패");
    await expect(body.getByRole("progressbar")).toHaveCount(0);
    await page.screenshot({ path: info.outputPath("unavailable.png") });
  } finally {
    await server.stop();
  }
});
