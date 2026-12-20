import { expect, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

test.describe("Settings canonical single-sidebar rail and workspace header (#1042)", () => {
  test.setTimeout(90_000);

  let server: E2eServer;

  test.beforeAll(async ({ request }) => {
    server = await startE2eServer({ builtin: true });
    const headers = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };
    const res = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers,
      body: "{}",
    });
    expect(res.ok, await res.text()).toBe(true);
    const account = await request.post(`${server.url}/api/provider-accounts`, {
      headers: { authorization: `Bearer ${server.token}` },
      data: {
        id: "desk-priority",
        label: "검증 계정",
        providerKind: "codex",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        profileDir: "profiles/desk-priority",
        enabled: true,
      },
    });
    expect(account.ok()).toBeTruthy();
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("renders the settings-only rail on desktop 1280x800, filters settings, and exits in one click after multiple section switches", async ({
    page,
  }) => {
    const pageErrors: string[] = [];
    page.on("pageerror", (err) => pageErrors.push(err.message));

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await expect(page.getByTestId("ambient-bar")).toBeVisible();

    await page.getByTestId("sidebar-settings-link").click();
    const rail = page.getByTestId("settings-rail");
    await expect(rail).toBeVisible();
    await expect(page.getByTestId("ambient-bar")).toHaveCount(0);
    await expect(page.getByTestId("ambient-footer")).toHaveCount(0);

    const layout = await page.evaluate(() => {
      const asides = Array.from(document.querySelectorAll("aside")).filter((el) => {
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && getComputedStyle(el).display !== "none";
      });
      const railRect = document
        .querySelector('[data-testid="settings-rail"]')
        ?.getBoundingClientRect();
      const headRect = document
        .querySelector('[data-testid="settings-head"]')
        ?.getBoundingClientRect();
      const h1 = document.querySelector('[data-testid="settings-section-heading"]');
      const h1Rect = h1?.getBoundingClientRect();
      const shellChrome =
        document.querySelector('[data-e810-shell="true"]')?.getAttribute("data-shell-chrome") ??
        null;
      return {
        visibleAsideCount: asides.length,
        railWidth: railRect ? Math.round(railRect.width) : 0,
        railHeight: railRect ? Math.round(railRect.height) : 0,
        headHeight: headRect ? Math.round(headRect.height) : 0,
        h1X: h1Rect ? Math.round(h1Rect.x) : 0,
        h1Width: h1Rect ? Math.round(h1Rect.width) : 0,
        h1FontSize: h1 ? getComputedStyle(h1).fontSize : null,
        overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        shellChrome,
      };
    });

    expect(layout.visibleAsideCount).toBe(1);
    expect(layout.railWidth).toBe(243);
    expect(layout.railHeight).toBe(800);
    expect(layout.headHeight).toBe(56);
    expect(layout.h1X).toBe(372);
    expect(layout.h1Width).toBe(780);
    expect(layout.h1FontSize).toBe("27px");
    expect(layout.overflowX).toBe(0);
    expect(layout.shellChrome).toBe("route-footer");

    const search = page.getByTestId("settings-search-input");
    await search.fill("단축키");
    await expect(rail.locator('[data-section="shortcuts"]')).toBeVisible();
    await expect(rail.locator('[data-section="network"]')).toHaveCount(0);
    await search.fill("존재하지않는항목xyz");
    await expect(page.getByTestId("settings-search-empty")).toBeVisible();
    await search.fill("");

    await rail.locator('[data-section="providers"]').click();
    await expect(page.getByTestId("settings-breadcrumb")).toHaveText("설정 / 작업 공간");
    await rail.locator('[data-section="autonomy"]').click();
    await rail.locator('[data-section="about"]').click();
    await expect(page.getByTestId("settings-breadcrumb")).toHaveText("설정 / 시스템");
    await expect(page.getByTestId("settings-section-heading")).toHaveText("기기 · 업데이트");

    await page.getByTestId("settings-exit-btn").click();
    await page.waitForURL((u) => u.pathname === "/");
    await expect(page.getByTestId("ambient-bar")).toBeVisible();
    await expect(page.getByTestId("ambient-footer")).toHaveCount(1);
    await expect(page.getByTestId("statusbar-connection")).toHaveCount(0);
    expect(pageErrors).toEqual([]);
  });

  test("keeps voice deep links and search in the shared notification section", async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/voice`);
    const rail = page.getByTestId("settings-rail");
    const entry = rail.locator('[data-section="notifications"]');
    await expect(entry).toHaveAttribute("aria-current", "page");
    await expect(rail.locator('[data-section="voice"]')).toHaveCount(0);
    const headings = page.locator(".set-detail h2");
    await expect(headings.first()).toHaveText("음성 입력");
    await rail.getByTestId("settings-search-input").fill("마이크");
    await expect(entry).toBeVisible();
    await entry.click();
    await expect(headings.first()).toHaveText("알림");
    await expect(headings.filter({ hasText: "음성 입력" })).toHaveCount(1);
  });

  test("shows the quota summary only in account details", async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await Promise.all([
      page.waitForResponse(
        (response) => new URL(response.url()).pathname === "/api/usage/limits" && response.ok(),
      ),
      page.goto(server.launchUrl),
    ]);
    const responses: string[] = [];
    page.on("response", (response) => {
      if (new URL(response.url()).pathname === "/api/usage/limits") responses.push(response.url());
    });
    const reading = page.waitForResponse(
      (response) => new URL(response.url()).pathname === "/api/usage/limits" && response.ok(),
    );
    await page.goto(`${server.url}/settings/providers`);
    const payload = await (await reading).json();
    const entry = payload.summary.entries.find(
      (item: { accountId: string }) => item.accountId === "desk-priority",
    );
    expect(entry.accountLabel).toBe("검증 계정");
    const rail = page.getByTestId("settings-rail");
    await expect(rail.getByRole("button", { name: /검증 계정/ })).toHaveCount(0);
    await page
      .getByTestId("provider-accounts-section")
      .getByRole("button", { name: /서비스별 남은 한도/ })
      .click();
    await expect(
      page.getByRole("dialog").getByText(entry.accountLabel, { exact: true }),
    ).toBeVisible();
    expect(responses).toHaveLength(1);
  });

  test("keeps account details and search available without duplicating the workspace", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);
    const rail = page.getByTestId("settings-rail");
    const defaults = page.getByTestId("settings-default-roles");
    const picker = 'button[data-composer-picker="model"]';
    await expect(defaults.locator(picker)).toHaveCount(2);
    await expect(defaults.locator(".set-label").first()).toHaveCSS("font-size", "15px");
    await expect(defaults.locator(".set-help").first()).toHaveCSS("font-size", "13px");
    await expect(defaults.locator(".set-help").first()).toHaveCSS("font-weight", "400");
    await expect(page.getByTestId("settings-section-heading")).toHaveCSS("line-height", "37.8px");
    await expect(page.getByTestId("settings-agent-default").locator(picker)).toHaveCount(1);
    await expect(defaults.locator(".card")).toHaveCount(0);
    await expect(defaults.locator(picker).first()).toHaveCSS("height", "40px");
    await expect(defaults.locator(picker).first()).toHaveCSS("border-top-width", "1px");
    const section = page.getByTestId("provider-accounts-section");
    const codexGroup = section.getByTestId("provider-account-group-codex");
    await codexGroup.scrollIntoViewIfNeeded();
    await expect(codexGroup.getByText("Codex", { exact: true })).toBeInViewport();
    await expect(codexGroup.getByText("검증 계정", { exact: true })).toBeInViewport();
    const bundle = section.getByRole("button", { name: /서비스별 남은 한도/ });
    await expect(rail.getByRole("navigation")).toHaveCount(0);
    await expect(rail.getByRole("searchbox")).toHaveCount(1);
    await expect(rail.locator(".set-footer")).toHaveCount(0);
    await expect(rail.getByTestId("sidebar-search-btn")).toHaveCount(0);
    await bundle.click();
    await expect(page.getByRole("dialog").last()).toContainText("검증 계정");
    await page.keyboard.press("Escape");
    await expect(bundle).toBeFocused();
    await page.setViewportSize({ width: 820, height: 600 });
    await page.reload();
    await expect(rail.locator('[data-section="providers"]')).toBeInViewport({ ratio: 1 });
    await page.setViewportSize({ width: 820, height: 550 });
    const filter = rail.getByTestId("settings-search-input");
    await filter.fill("업데이트");
    await expect(filter).toBeFocused();
    await expect(filter).toBeInViewport({ ratio: 1 });
    await expect(rail.locator('[data-section="providers"]')).toHaveCount(1);
    await expect(rail.locator('[data-section="shortcuts"]')).toHaveCount(0);
    await rail.locator('[data-section="about"]').click();
    await expect(page.getByTestId("settings-section-heading")).toHaveText("기기 · 업데이트");
    await rail.getByTestId("settings-exit-btn").click();
    await page.waitForURL((u) => u.pathname === "/");
  });

  test("saves the chosen theme and restores the workspace when leaving settings", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl);
    await expect(page.getByTestId("sidebar-tree-root")).toBeVisible();
    await page.getByTestId("sidebar-settings-link").click();
    const rail = page.getByTestId("settings-rail");
    await rail.locator('[data-section="general"]').click();
    for (const theme of ["dark", "light"]) {
      const choice = page.getByRole("button", {
        name: theme === "dark" ? /^(다크|Dark)$/i : /^(라이트|Light)$/i,
      });
      await choice.click();
      await expect
        .poll(async () => {
          const response = await page.request.get(`${server.url}/api/settings`, {
            headers: { authorization: `Bearer ${server.token}` },
          });
          return (await response.json()).appearance?.theme;
        })
        .toBe(theme);
      await page.reload();
      await expect(choice).toHaveAttribute("aria-pressed", "true");
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(theme === "dark");
      await expect(page.getByTestId("sidebar-tree-root")).toHaveCount(0);
      await expect(rail.getByRole("searchbox")).toHaveCount(1);
      await expect(rail.locator(".set-footer")).toHaveCount(0);
      await page.screenshot({
        path: test.info().outputPath(`settings-${theme}.png`),
        animations: "disabled",
      });
    }
    await page.getByTestId("settings-exit-btn").click();
    await expect(page.getByTestId("sidebar-tree-root")).toBeVisible();
    await expect(page.getByTestId("sidebar-search-btn")).toBeVisible();
    await expect(rail).toHaveCount(0);
  });

  test("preserves navigation, subscription detail and return across both compact boundaries", async ({
    page,
  }) => {
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);
    const back = page.getByTestId("settings-mobile-back-btn");
    const picker = page.getByTestId("settings-section-picker");
    const rail = page.getByTestId("settings-rail");
    const section = page.getByTestId("provider-accounts-section");
    for (const [width, height, compact] of [
      [721, 541, false],
      [720, 541, true],
      [721, 540, true],
      [820, 541, false],
      [820, 460, true],
      [820, 420, true],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(rail).toBeVisible({ visible: !compact });
      await expect(back).toBeVisible({ visible: compact });
      if (!compact) {
        await expect(page.getByTestId("mobile-bottom-nav")).toBeHidden();
        await expect(rail.locator('[data-section="providers"]')).toBeInViewport({ ratio: 1 });
        continue;
      }
      await expect(back).toHaveText("설정");
      await expect(back).toHaveCSS("height", "44px");
      const roles = page.getByTestId("settings-default-roles");
      const firstRow = roles.locator(".set-option").first();
      expect((await firstRow.boundingBox())?.height).toBeGreaterThanOrEqual(44);
      await expect(roles.locator('button[data-composer-picker="model"]').first()).toHaveCSS(
        "height",
        "44px",
      );
      await back.click();
      await expect(picker).toBeVisible();
      await expect(picker.locator('[data-section="providers"]')).toBeFocused();
      await picker.locator('[data-section="general"]').press("Enter");
      await expect(page.getByTestId("settings-section-heading")).toHaveText("일반");
      await expect(back).toBeFocused();
      await back.press("Enter");
      await picker.locator('[data-section="providers"]').click();
      await expect(page.getByTestId("settings-section-heading")).toHaveText("모델 · 계정");
      const bundle = section.getByRole("button", { name: /서비스별 남은 한도/ });
      await bundle.click();
      await expect(page.getByRole("dialog").last()).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(bundle).toBeFocused();
      await expect(back).toBeInViewport({ ratio: 1 });
      await page.getByTestId("settings-close-btn").click();
      await expect(page.getByTestId("settings-section-heading")).toHaveCount(0);
      await page.goto(`${server.url}/settings/providers`);
      await expect(section).toBeVisible();
    }
  });

  test("reveals the current item from a hidden rail and keeps it visible through repeated resizes", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 360, height: 740 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);
    const rail = page.getByTestId("settings-rail");
    const selected = rail.locator('[data-section="providers"]');
    await expect(page.getByTestId("settings-section-heading")).toHaveText("모델 · 계정");
    await expect(rail).toBeHidden();
    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(selected).toBeInViewport({ ratio: 1 });
    for (const height of [600, 595, 590, 580, 570, 560, 800, 680, 715, 541]) {
      await page.setViewportSize({ width: 820, height });
      await expect(selected).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("settings-section-heading")).toBeInViewport({ ratio: 1 });
    }
    await rail.locator('[data-section="about"]').click();
    await expect(rail.locator('[data-section="about"]')).toHaveAttribute("aria-current", "page");
    await rail.locator('[data-section="general"]').click();
    await expect(rail.locator('[data-section="general"]')).toBeInViewport({ ratio: 1 });
  });

  test("keeps >=44px coarse touch targets and single-tap exit at 360x740", async ({ browser }) => {
    const context = await browser.newContext({
      viewport: { width: 360, height: 740 },
      hasTouch: true,
      isMobile: true,
    });
    try {
      const page = await context.newPage();
      const pageErrors: string[] = [];
      page.on("pageerror", (err) => pageErrors.push(err.message));

      await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
      const origin = new URL(server.launchUrl).origin;
      await page.goto(`${origin}/settings/general`, { waitUntil: "domcontentloaded" });
      await expect(page.getByTestId("settings-section-heading")).toHaveText("일반");

      const mobileLayout = await page.evaluate(() => {
        const backRect = document
          .querySelector('[data-testid="settings-mobile-back-btn"]')
          ?.getBoundingClientRect();
        const closeRect = document
          .querySelector('[data-testid="settings-close-btn"]')
          ?.getBoundingClientRect();
        const visibleAsides = Array.from(document.querySelectorAll("aside")).filter((el) => {
          const r = el.getBoundingClientRect();
          return r.width > 0 && r.height > 0 && getComputedStyle(el).display !== "none";
        }).length;
        return {
          overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
          visibleAsides,
          backW: backRect?.width ?? 0,
          backH: backRect?.height ?? 0,
          closeH: closeRect?.height ?? 0,
          closeW: closeRect?.width ?? 0,
        };
      });

      expect(mobileLayout.overflowX).toBe(0);
      expect(mobileLayout.visibleAsides).toBe(0);
      expect(mobileLayout.backW).toBeGreaterThanOrEqual(43.5);
      expect(mobileLayout.backH).toBeGreaterThanOrEqual(43.5);
      expect(mobileLayout.closeH).toBeGreaterThanOrEqual(43.5);
      expect(mobileLayout.closeW).toBeGreaterThanOrEqual(43.5);

      const picker = page.getByTestId("settings-section-picker");
      const back = page.getByTestId("settings-mobile-back-btn");
      await back.tap();
      const providers = picker.locator('[data-section="providers"]');
      await expect(providers).toBeVisible();
      expect((await providers.boundingBox())?.height).toBeGreaterThanOrEqual(44);
      await providers.tap();
      await expect(page.getByTestId("settings-section-heading")).toHaveText("모델 · 계정");
      const shortcut = page
        .getByTestId("provider-accounts-section")
        .getByText("모델 설정", { exact: true });
      await expect(shortcut).toBeVisible();
      expect((await shortcut.boundingBox())?.height).toBeGreaterThanOrEqual(43.5);
      await shortcut.tap();
      if (await picker.locator('[data-section="utility"]').count()) {
        await page.getByRole("menuitem", { name: "이미지 생성" }).tap();
      }
      await expect(page.getByTestId("settings-section-heading")).toHaveText("이미지 생성");
      await back.tap();
      await page.getByTestId("settings-search-input").fill("업데이트");
      await picker.locator('[data-section="about"]').tap();
      await expect(page.getByTestId("settings-section-heading")).toHaveText("기기 · 업데이트");

      await page.getByTestId("settings-close-btn").tap();
      await page.waitForURL((u) => u.pathname === "/");
      expect(pageErrors).toEqual([]);
    } finally {
      await context.close();
    }
  });
});
