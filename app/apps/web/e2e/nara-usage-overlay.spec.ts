import { execFileSync } from "node:child_process";
import { readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

function findIsolatedServerDb(dataDir: string): string {
  for (const name of readdirSync(dataDir)) {
    if (!/\.(db|sqlite|sqlite3)$/.test(name)) continue;
    const fullPath = join(dataDir, name);
    const out = execFileSync(
      "/usr/bin/sqlite3",
      [
        fullPath,
        "SELECT name FROM sqlite_master WHERE type='table' AND name='rate_limit_windows';",
      ],
      { encoding: "utf8" },
    );
    if (out.includes("rate_limit_windows")) {
      return fullPath;
    }
  }
  throw new Error(`rate_limit_windows table not found under ${dataDir}`);
}

function seedIsolatedSqlite(dbPath: string, sql: string): void {
  execFileSync("/usr/bin/sqlite3", [dbPath], { input: sql, encoding: "utf8" });
}

async function completeSetup(page: Page, server: Awaited<ReturnType<typeof startE2eServer>>) {
  const api = async (path: string, data?: object, method = data ? "POST" : "GET") => {
    const response = await page.request.fetch(`${server.url}/api/${path}`, {
      method,
      data,
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(response.ok(), `${path}: ${response.status()} ${await response.text()}`).toBe(true);
    return response.json();
  };

  await api("setup/complete", {});
  await api(
    "settings",
    {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    },
    "PATCH",
  );
}

test("desktop usage overlay opens over chat, switches tabs, keeps menus inside viewport, and closes on Esc", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);

    const startUrl = page.url();
    await page.getByTestId("sidebar-usage-btn").click();
    const overlay = page.getByTestId("usage-overlay");
    await expect(overlay).toBeVisible();
    expect(page.url()).toBe(startUrl);

    await overlay.getByTestId("usage-tab-cost").click();
    await expect(overlay.getByTestId("usage-tab-cost")).toHaveAttribute("aria-selected", "true");
    await overlay.getByTestId("usage-tab-tokens").click();
    await expect(overlay.getByTestId("usage-tab-tokens")).toHaveAttribute("aria-selected", "true");
    await overlay.getByTestId("usage-tab-limits").click();
    await expect(overlay.getByTestId("usage-tab-limits")).toHaveAttribute("aria-selected", "true");

    const hostBtn = overlay.getByTestId("usage-filter-host");
    await hostBtn.click();
    const hostMenu = overlay.getByTestId("usage-filter-host-menu");
    await expect(hostMenu).toBeVisible();
    const hostMenuBox = await hostMenu.boundingBox();
    const overlayBox = await overlay.boundingBox();
    expect(hostMenuBox).not.toBeNull();
    expect(overlayBox).not.toBeNull();
    if (hostMenuBox && overlayBox) {
      expect(hostMenuBox.x).toBeGreaterThanOrEqual(0);
      expect(hostMenuBox.x + hostMenuBox.width).toBeLessThanOrEqual(1280);
      expect(hostMenuBox.x).toBeGreaterThanOrEqual(overlayBox.x - 1);
    }

    await page.keyboard.press("Escape");
    await expect(hostMenu).toBeHidden();
    await expect(overlay).toBeVisible();

    const aiBtn = overlay.getByTestId("usage-filter-provider");
    await aiBtn.click();
    const aiMenu = overlay.getByTestId("usage-filter-provider-menu");
    await expect(aiMenu).toBeVisible();
    const aiMenuBox = await aiMenu.boundingBox();
    expect(aiMenuBox).not.toBeNull();
    if (aiMenuBox) {
      expect(aiMenuBox.x).toBeGreaterThanOrEqual(0);
      expect(aiMenuBox.x + aiMenuBox.width).toBeLessThanOrEqual(1280);
    }

    await page.keyboard.press("Escape");
    await expect(aiMenu).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(overlay).toBeHidden();
    expect(page.url()).toBe(startUrl);
  } finally {
    await server.stop();
  }
});

test("mobile 390x844 usage sheet keeps AI filter menu inside viewport with zero overflow", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl);

    await page.getByTestId("mobile-nav-button").click();
    await page.getByTestId("mobile-nav").getByTestId("sidebar-usage-btn").click();
    const overlay = page.getByTestId("usage-overlay");
    await expect(overlay).toBeVisible();
    await expect(overlay).toHaveAttribute("data-mobile", "true");

    await overlay.getByTestId("usage-mobile-filter-toggle").click();
    await expect(overlay.getByTestId("usage-mobile-filters")).toBeVisible();

    await overlay.getByTestId("usage-filter-provider").click();
    const aiMenu = overlay.getByTestId("usage-filter-provider-menu");
    await expect(aiMenu).toBeVisible();
    const aiBox = await aiMenu.boundingBox();
    expect(aiBox).not.toBeNull();
    if (aiBox) {
      expect(aiBox.x).toBeGreaterThanOrEqual(0);
      expect(aiBox.x + aiBox.width).toBeLessThanOrEqual(390);
    }
    const overflowX = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowX).toBeLessThanOrEqual(0);

    await page.keyboard.press("Escape");
    await overlay.getByTestId("usage-filter-host").click();
    const hostMenu = overlay.getByTestId("usage-filter-host-menu");
    await expect(hostMenu).toBeVisible();
    const hostBox = await hostMenu.boundingBox();
    expect(hostBox).not.toBeNull();
    if (hostBox) {
      expect(hostBox.x).toBeGreaterThanOrEqual(0);
      expect(hostBox.x + hostBox.width).toBeLessThanOrEqual(390);
    }
    await page.keyboard.press("Escape");

    await overlay.getByTestId("usage-tab-cost").click();
    await expect(overlay.getByTestId("usage-tab-cost")).toHaveAttribute("aria-selected", "true");
    await overlay.getByTestId("usage-tab-tokens").click();
    await expect(overlay.getByTestId("usage-tab-tokens")).toHaveAttribute("aria-selected", "true");
  } finally {
    await server.stop();
  }
});

test("landscape phone 667x375 keeps both host and AI filter menus inside viewport", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 667, height: 375 });
    await page.goto(server.launchUrl);

    await page.getByTestId("mobile-nav-button").click();
    await page.getByTestId("mobile-nav").getByTestId("sidebar-usage-btn").click();
    const overlay = page.getByTestId("usage-overlay");
    await expect(overlay).toBeVisible();
    await expect(overlay).toHaveAttribute("data-mobile", "true");

    await overlay.getByTestId("usage-mobile-filter-toggle").click();
    await expect(overlay.getByTestId("usage-mobile-filters")).toBeVisible();

    await overlay.getByTestId("usage-filter-host").click();
    const hostMenu = overlay.getByTestId("usage-filter-host-menu");
    await expect(hostMenu).toBeVisible();
    const hostBox = await hostMenu.boundingBox();
    expect(hostBox).not.toBeNull();
    if (hostBox) {
      expect(hostBox.x).toBeGreaterThanOrEqual(0);
      expect(hostBox.x + hostBox.width).toBeLessThanOrEqual(667);
    }

    await page.keyboard.press("Escape");
    await overlay.getByTestId("usage-filter-provider").click();
    const aiMenu = overlay.getByTestId("usage-filter-provider-menu");
    await expect(aiMenu).toBeVisible();
    const aiBox = await aiMenu.boundingBox();
    expect(aiBox).not.toBeNull();
    if (aiBox) {
      expect(aiBox.x).toBeGreaterThanOrEqual(0);
      expect(aiBox.x + aiBox.width).toBeLessThanOrEqual(667);
    }
    const overflowX = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowX).toBeLessThanOrEqual(0);
  } finally {
    await server.stop();
  }
});

test("/usage direct route mounts a single overlay and navigates cleanly without reopening", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/usage`);

    await expect(page.getByTestId("usage-overlay")).toHaveCount(1);
    await expect(page.getByTestId("usage-overlay")).toBeVisible();

    await page.getByTestId("usage-overlay").getByRole("button", { name: "어디에 썼나요" }).click();
    await expect(page).toHaveURL(/\/reports/);
    await expect(page.getByTestId("usage-overlay")).toHaveCount(0);

    await page.goto(`${server.url}/usage`);
    await expect(page.getByTestId("usage-overlay")).toHaveCount(1);
    await page.context().setOffline(true);
    await expect(page.getByTestId("host-disconnect-banner")).toHaveCount(0);
    await expect(page.getByTestId("usage-connection-notice")).toBeVisible();
    await expect(page.getByTestId("usage-connection-retry")).toBeVisible();
    await expect(page.getByTestId("usage-stale-banner")).toHaveCount(0);
    await expect(page.getByTestId("usage-refresh-btn")).toBeDisabled();
    await page.getByTestId("usage-connection-retry").click();
    await expect(page.getByTestId("usage-connection-notice")).toBeVisible();
    await page.context().setOffline(false);
    await expect(page.getByTestId("usage-connection-notice")).toHaveCount(0);
    await expect(page.getByTestId("usage-refresh-btn")).toBeEnabled();
    await page.getByTestId("usage-overlay-close").click();
    await expect(page.getByTestId("usage-overlay")).toHaveCount(0);
    await expect(page).not.toHaveURL(/\/usage/);
  } finally {
    await server.stop();
  }
});

test("BrandLogo keeps square aspect ratio in both light and dark themes", async ({ page }) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);

    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((nextTheme) => {
        document.documentElement.classList.toggle("dark", nextTheme === "dark");
        document.documentElement.setAttribute("data-theme", nextTheme);
      }, theme);
      await page.evaluate(
        () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())),
      );

      const geometry = await page
        .locator('[data-slot="brand-mark"]')
        .first()
        .evaluate((el) => {
          const markRect = el.getBoundingClientRect();
          const img = el.querySelector('img[data-slot="brand-logo"]');
          const imgRect = img?.getBoundingClientRect();
          const afterStyle = getComputedStyle(el, "::after");
          const probe = document.createElement("div");
          probe.style.backgroundColor = "var(--mkl)";
          probe.style.display = "none";
          document.body.appendChild(probe);
          const expectedMkl = getComputedStyle(probe).backgroundColor;
          probe.remove();
          return {
            markW: markRect.width,
            markH: markRect.height,
            imgW: imgRect?.width ?? 0,
            imgH: imgRect?.height ?? 0,
            afterW: Number.parseFloat(afterStyle.width),
            afterH: Number.parseFloat(afterStyle.height),
            afterBg: afterStyle.backgroundColor,
            expectedMkl,
          };
        });

      expect(geometry.markW).toBeGreaterThan(0);
      expect(geometry.markW).toBeCloseTo(geometry.markH, 1);
      expect(geometry.imgW).toBeCloseTo(geometry.imgH, 1);
      expect(geometry.imgW).toBeCloseTo(geometry.markW, 1);
      expect(geometry.afterW).toBeCloseTo(geometry.markW, 1);
      expect(geometry.afterH).toBeCloseTo(geometry.markH, 1);
      expect(geometry.afterBg).toBe(geometry.expectedMkl);
      if (theme === "light") {
        expect(geometry.afterBg).not.toBe("rgba(0, 0, 0, 0)");
      }
    }

    await page.getByTestId("sidebar-collapse-btn").click();
    const rail = page.getByTestId("app-sidebar-rail");
    await expect(rail).toBeVisible();
    const railGeometry = await rail
      .locator('[data-slot="brand-mark"]')
      .first()
      .evaluate((el) => {
        const markRect = el.getBoundingClientRect();
        const img = el.querySelector('img[data-slot="brand-logo"]');
        const imgRect = img?.getBoundingClientRect();
        const afterStyle = getComputedStyle(el, "::after");
        return {
          markW: markRect.width,
          markH: markRect.height,
          imgW: imgRect?.width ?? 0,
          imgH: imgRect?.height ?? 0,
          afterW: Number.parseFloat(afterStyle.width),
          afterH: Number.parseFloat(afterStyle.height),
        };
      });

    expect(railGeometry.markW).toBeCloseTo(22, 1);
    expect(railGeometry.markH).toBeCloseTo(22, 1);
    expect(railGeometry.imgW).toBeCloseTo(22, 1);
    expect(railGeometry.imgH).toBeCloseTo(22, 1);
    expect(railGeometry.afterW).toBeCloseTo(22, 1);
    expect(railGeometry.afterH).toBeCloseTo(22, 1);
  } finally {
    await server.stop();
  }
});

test("displays paired used/remaining limits, zero/exhausted/unknown/expired states, and device date/timezone across midnight and DST without server timezone", async ({
  browser,
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await completeSetup(page, server);
    const dbPath = findIsolatedServerDb(server.home);
    const now = new Date();
    const nowIso = now.toISOString();
    const targetYear =
      now.getTime() < Date.parse(`${now.getUTCFullYear()}-12-31T15:00:00Z`)
        ? now.getUTCFullYear()
        : now.getUTCFullYear() + 1;
    const midnightKstIso = `${targetYear}-12-31T15:00:00Z`;
    const summerDstIso = `${targetYear + 1}-06-15T15:00:00Z`;
    const pastIso = new Date(now.getTime() - 3_600_000).toISOString();
    const profileDir = join(server.home, "profiles", "acct-4750").replaceAll("'", "''");
    seedIsolatedSqlite(
      dbPath,
      `PRAGMA busy_timeout = 5000;
       PRAGMA foreign_keys = OFF;
       BEGIN;
       INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
       VALUES ('acct-4750', 'claude', '내 계정', 'subscription_cli', 'isolated_dir', '${profileDir}', 1, 0, 1, '${nowIso}', '${nowIso}');
       INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
       VALUES ('acct-4750', 'claude', 1, 'five_hour', 'ok', 20.0, '${nowIso}', '${midnightKstIso}', 300, '${nowIso}', NULL, 'official_cli');
       INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
       VALUES ('acct-4750', 'claude', 1, 'weekly', 'ok', 0.0, '${nowIso}', '${summerDstIso}', 10080, '${nowIso}', NULL, 'official_cli');
       INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
       VALUES ('acct-4750', 'claude', 1, 'daily', 'limited', 100.0, '${nowIso}', '${midnightKstIso}', 1440, '${nowIso}', NULL, 'official_cli');
       INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
       VALUES ('acct-4750', 'claude', 1, 'unknown_win', 'unknown', NULL, NULL, NULL, NULL, '${nowIso}', NULL, 'official_cli');
       INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
       VALUES ('acct-4750', 'claude', 1, 'expired_win', 'ok', 62.0, '${pastIso}', '${pastIso}', 300, '${pastIso}', NULL, 'official_cli');
       COMMIT;`,
    );

    writeFileSync(
      join(server.home, "provider-account-probes.json"),
      JSON.stringify({
        "acct-4750": {
          authState: "ready",
          lastCheckedAt: nowIso,
          verificationState: "verified",
          isolationStatus: "isolated_verified",
          identitySource: "official_cli",
          identitySubject: "subject-4750",
          boundSubject: "subject-4750",
          identityOrg: "org-4750",
          boundOrg: "org-4750",
          authGeneration: 1,
        },
      }),
      { mode: 0o600 },
    );

    const kstContext = await browser.newContext({
      timezoneId: "Asia/Seoul",
      viewport: { width: 1280, height: 800 },
    });
    const nyContext = await browser.newContext({
      timezoneId: "America/New_York",
      viewport: { width: 1280, height: 800 },
    });
    try {
      const kstPage = await kstContext.newPage();
      await kstPage.goto(server.launchUrl);
      await kstPage.goto(`${server.url}/usage`);
      const kstOverlay = kstPage.getByTestId("usage-overlay");
      await expect(kstOverlay).toBeVisible();

      const fiveHourKst = kstOverlay.locator('[data-window-id="five_hour"]');
      await expect(fiveHourKst).toContainText("80% 남음");
      await expect(fiveHourKst.getByTestId("usage-used-pair")).toHaveText("20% 사용");
      const fiveHourBar = fiveHourKst.getByTestId("usage-limit-bar");
      await expect(fiveHourBar).toHaveAttribute("aria-label", /80% 남음\(20% 사용\)/);
      await expect(fiveHourBar).toHaveAttribute("aria-label", /막대 방향 남음/);
      await expect(fiveHourBar).toHaveAttribute("aria-label", /호출량 아님/);
      await expect(fiveHourKst.getByTestId("usage-time-ratio")).toContainText("호출량 아님");
      await expect(fiveHourKst.getByTestId("usage-reset-instant")).toContainText(
        `${targetYear + 1}.1/1 00:00 KST (UTC+9)`,
      );
      await expect(fiveHourKst.getByTestId("usage-reset-server-tz")).toHaveCount(0);

      const weeklyKst = kstOverlay.locator('[data-window-id="weekly"]');
      await expect(weeklyKst).toContainText("100% 남음");
      await expect(weeklyKst.getByTestId("usage-used-pair")).toHaveText("0% 사용");
      await expect(weeklyKst.getByTestId("usage-quota-origin-badge")).toHaveText("실측 한도");
      await expect(weeklyKst.getByTestId("usage-reset-instant")).toContainText(
        `${targetYear + 1}.6/16 00:00 KST (UTC+9)`,
      );

      const dailyKst = kstOverlay.locator('[data-window-id="daily"]');
      await expect(dailyKst).toContainText("0% 남음");
      await expect(dailyKst.getByTestId("usage-used-pair")).toHaveText("100% 사용");
      await expect(dailyKst.getByTestId("usage-quota-origin-badge")).toHaveText("소진됨");

      const unknownKst = kstOverlay.locator('[data-window-id="unknown_win"]');
      await expect(unknownKst).toContainText("확인 안 됨");
      await expect(unknownKst.getByTestId("usage-used-pair")).toHaveText(
        "측정 기록 없음 (0% 아님)",
      );
      await expect(unknownKst.getByTestId("usage-limit-bar")).toHaveCount(0);

      const expiredKst = kstOverlay.locator('[data-window-id="expired_win"]');
      await expect(expiredKst).toContainText("초기화 후 미확인");
      await expect(expiredKst.getByTestId("usage-used-pair")).toHaveText(
        "이전 측정 38% 남음 · 62% 사용",
      );
      await expect(expiredKst.getByTestId("usage-limit-bar")).toHaveCount(0);

      const nyPage = await nyContext.newPage();
      await nyPage.goto(server.launchUrl);
      await nyPage.goto(`${server.url}/usage`);
      const nyOverlay = nyPage.getByTestId("usage-overlay");
      await expect(nyOverlay).toBeVisible();

      const fiveHourNy = nyOverlay.locator('[data-window-id="five_hour"]');
      await expect(fiveHourNy.getByTestId("usage-reset-instant")).toContainText(
        "12/31 10:00 EST (UTC-5)",
      );
      await expect(fiveHourNy.getByTestId("usage-reset-server-tz")).toHaveCount(0);

      const weeklyNy = nyOverlay.locator('[data-window-id="weekly"]');
      await expect(weeklyNy.getByTestId("usage-reset-instant")).toContainText(
        `${targetYear + 1}.6/15 11:00 EDT (UTC-4)`,
      );
    } finally {
      await kstContext.close();
      await nyContext.close();
    }
  } finally {
    await server.stop();
  }
});
