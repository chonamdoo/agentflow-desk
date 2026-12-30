import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

async function readSurfaceColors(sheet: Locator) {
  return sheet.evaluate((el) => {
    const resolveVar = (name: string) => {
      const probe = document.createElement("div");
      probe.style.backgroundColor = `var(${name})`;
      probe.style.display = "none";
      document.body.appendChild(probe);
      const value = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return value;
    };
    return {
      dialogBg: getComputedStyle(el).backgroundColor,
      popoverBg: resolveVar("--popover"),
      canvasBg: resolveVar("--bg"),
      railBg: resolveVar("--s1"),
      isDark: document.documentElement.classList.contains("dark"),
    };
  });
}

async function assertSheetBoundsAndCloseHit(sheet: Locator, expectCoarseTouch: boolean) {
  await expect(sheet).toBeVisible();
  await expect
    .poll(async () => sheet.evaluate((el) => Number.parseFloat(getComputedStyle(el).opacity)))
    .toBeGreaterThanOrEqual(0.99);
  const closeBtn = sheet.getByTestId("action-sheet-close-btn");
  await expect(closeBtn).toBeVisible();
  const audit = await sheet.evaluate((el) => {
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const sr = el.getBoundingClientRect();
    const header = el.querySelector<HTMLElement>('[data-slot="dialog-header"]');
    const close = el.querySelector<HTMLElement>('[data-testid="action-sheet-close-btn"]');
    const cr = close?.getBoundingClientRect();
    const probePoints: Array<[number, number]> = cr
      ? [
          [cr.left + cr.width / 2, cr.top + cr.height / 2],
          [cr.left + 4, cr.top + 4],
          [cr.right - 4, cr.top + 4],
          [cr.left + 4, cr.bottom - 4],
          [cr.right - 4, cr.bottom - 4],
        ]
      : [];
    const allHit =
      Boolean(close) &&
      probePoints.length === 5 &&
      probePoints.every(([x, y]) => {
        const hit = document.elementFromPoint(x, y);
        return Boolean(hit && close && (hit === close || close.contains(hit)));
      });
    return {
      coarse: window.matchMedia("(pointer: coarse)").matches,
      overflowX: Math.max(0, document.documentElement.scrollWidth - vw),
      sheetLeftClip: sr.left < 0,
      sheetRightClip: sr.right > vw + 0.5,
      sheetTopClip: sr.top < 0,
      sheetBottomClip: sr.bottom > vh + 0.5,
      sheetWidth: Math.round(sr.width),
      closeInsideHeader: Boolean(header && close && header.contains(close)),
      closeAllEdgesUnoccluded: allHit,
      closeW: cr ? Math.round(cr.width) : 0,
      closeH: cr ? Math.round(cr.height) : 0,
    };
  });
  expect(audit.coarse).toBe(expectCoarseTouch);
  expect(audit.overflowX).toBe(0);
  expect(audit.sheetLeftClip).toBe(false);
  expect(audit.sheetRightClip).toBe(false);
  expect(audit.sheetTopClip).toBe(false);
  expect(audit.sheetBottomClip).toBe(false);
  expect(audit.closeInsideHeader).toBe(true);
  expect(audit.closeAllEdgesUnoccluded).toBe(true);
  if (expectCoarseTouch) {
    expect(audit.closeW).toBeGreaterThanOrEqual(44);
    expect(audit.closeH).toBeGreaterThanOrEqual(44);
  }
  return { closeBtn, audit };
}

async function seedTwoBots(page: Page, server: Awaited<ReturnType<typeof startE2eServer>>) {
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

  for (const id of ["alpha-sheet-bot", "beta-sheet-bot"]) {
    await api("bots", {
      botId: id,
      slug: id,
      displayName: id,
      role: "writer",
      agentHarness: "claude",
      model: discoveredModel,
      instructionsMd: "Answer briefly.",
    });
  }
  await api("bots/rooms", {
    name: "보존 그룹방",
    members: ["alpha-sheet-bot", "beta-sheet-bot"],
  });
}

test("bot pause and delete are scoped to the confirmed target and preserve non-target bots and rooms", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await seedTwoBots(page, server);
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/alpha-sheet-bot`);
    const changes: string[] = [];
    page.on("request", (req) => {
      const path = new URL(req.url()).pathname;
      if (req.method() === "PATCH" && path.startsWith("/api/bots/")) changes.push(path);
    });
    await expect(page.getByTestId("bot-guidance-toggle-state-btn")).toHaveCount(0);
    await expect(page.getByTestId("ambient-estop-btn")).toHaveCount(0);
    await page.getByTestId("ambient-actions").click();
    const headerMenu = page.getByRole("menu");
    await expect(headerMenu.getByText("이 봇 멈추기")).toHaveCount(0);
    await expect(headerMenu.getByText("전체 봇 멈춤")).toHaveCount(0);
    await expect(headerMenu.getByRole("menuitem", { name: "봇 일시 정지" })).toBeVisible();
    await expect(headerMenu.getByRole("menuitem", { name: "봇 삭제" })).toBeVisible();
    await expect(headerMenu.getByRole("menuitem", { name: "봇 설정" })).toBeVisible();
    await headerMenu.getByRole("menuitem", { name: "봇 설정" }).click();
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    await expect(page.getByTestId("inspector-toggle-bot-state")).toBeFocused();
    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeHidden();

    const betaLink = page.locator('a[href="/bots/beta-sheet-bot"]').first();
    await betaLink.click({ button: "right" });
    const ctxMenu = page.getByTestId("ds-context-menu");
    await expect(ctxMenu).toBeVisible();
    await expect(ctxMenu.getByRole("menuitem", { name: "봇 설정" })).toBeVisible();
    await expect(ctxMenu.getByRole("menuitem", { name: "봇 일시 정지" })).toBeVisible();
    await expect(ctxMenu.getByRole("menuitem", { name: "봇 삭제" })).toBeVisible();
    await expect(ctxMenu.getByText("대화 열기")).toBeVisible();
    await ctxMenu.getByRole("menuitem", { name: "봇 일시 정지" }).click();
    const sheet = page.getByTestId("bot-pause-dialog");
    await expect(sheet).toContainText("beta-sheet-bot");
    await sheet.getByTestId("bot-pause-cancel").click();
    await expect(sheet).toBeHidden();
    expect(changes).toEqual([]);

    await betaLink.focus();
    await page.keyboard.press("Shift+F10");
    await expect(ctxMenu).toBeVisible();
    await ctxMenu.getByRole("menuitem", { name: "봇 일시 정지" }).click();
    await expect(sheet).toContainText("beta-sheet-bot");
    await sheet.getByTestId("bot-pause-confirm").click();
    await expect(sheet).toBeHidden();
    await expect(
      page.locator('a[href="/bots/beta-sheet-bot"] [data-bot-state]').first(),
    ).toHaveAttribute("data-bot-state", "PAUSED");
    await expect(
      page.locator('a[href="/bots/alpha-sheet-bot"] [data-bot-state]').first(),
    ).toHaveAttribute("data-bot-state", "IDLE");
    expect(changes).toEqual(["/api/bots/beta-sheet-bot"]);

    await betaLink.click({ button: "right" });
    await ctxMenu.getByRole("menuitem", { name: "봇 재개" }).click();
    await expect(
      page.locator('a[href="/bots/beta-sheet-bot"] [data-bot-state]').first(),
    ).toHaveAttribute("data-bot-state", "IDLE");
    changes.length = 0;

    await page.getByTestId("bot-guidance-settings-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    const toggle = page.getByTestId("inspector-toggle-bot-state");
    await expect(toggle).toBeFocused();
    await toggle.click();
    await assertSheetBoundsAndCloseHit(sheet, false);
    const initialTheme = await page.evaluate(() => ({
      hadDark: document.documentElement.classList.contains("dark"),
    }));
    const readThemeColors = async (theme: "light" | "dark") => {
      await page.evaluate((nextTheme) => {
        document.documentElement.classList.toggle("dark", nextTheme === "dark");
        document.documentElement.setAttribute("data-theme", nextTheme);
      }, theme);
      await page.evaluate(
        () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())),
      );
      return readSurfaceColors(sheet);
    };
    const lightColors = await readThemeColors("light");
    await expect
      .poll(async () => (await readSurfaceColors(sheet)).dialogBg)
      .toBe(lightColors.popoverBg);
    expect(lightColors.popoverBg).toBe(lightColors.canvasBg);
    expect(lightColors.popoverBg).not.toBe(lightColors.railBg);
    const darkColors = await readThemeColors("dark");
    await expect
      .poll(async () => (await readSurfaceColors(sheet)).dialogBg)
      .toBe(darkColors.popoverBg);
    expect(darkColors.popoverBg).toBe(darkColors.railBg);
    await page.evaluate((hadDark) => {
      document.documentElement.classList.toggle("dark", hadDark);
      document.documentElement.setAttribute("data-theme", hadDark ? "dark" : "light");
    }, initialTheme.hadDark);
    await expect(sheet).toContainText("alpha-sheet-bot");
    await sheet.getByRole("button", { name: /^(취소|Cancel)$/ }).click();
    await expect(sheet).toBeHidden();
    await expect(toggle).toBeFocused();
    expect(changes).toEqual([]);

    await toggle.click();
    await sheet.getByTestId("bot-pause-confirm").click();
    await expect(toggle).toHaveText("봇 재개");
    expect(changes).toEqual(["/api/bots/alpha-sheet-bot"]);
    const response = await page.request.get(`${server.url}/api/bots`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(response.status()).toBe(200);
    expect((await response.json()).bots).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ botId: "alpha-sheet-bot", state: "paused" }),
        expect.objectContaining({ botId: "beta-sheet-bot", state: "active" }),
      ]),
    );
    const alphaSidebarState = page
      .locator('a[href="/bots/alpha-sheet-bot"] [data-bot-state]')
      .first();
    await expect(alphaSidebarState).toHaveAttribute("data-bot-state", "PAUSED");

    await toggle.click();
    await expect(toggle).toHaveText("봇 일시 정지");
    expect(changes).toEqual(["/api/bots/alpha-sheet-bot", "/api/bots/alpha-sheet-bot"]);
    const resumedResponse = await page.request.get(`${server.url}/api/bots`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(resumedResponse.status()).toBe(200);
    expect((await resumedResponse.json()).bots).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ botId: "alpha-sheet-bot", state: "active" }),
        expect.objectContaining({ botId: "beta-sheet-bot", state: "active" }),
      ]),
    );
    await expect(alphaSidebarState).toHaveAttribute("data-bot-state", "IDLE");

    const alphaSidebarLink = page.locator('a[href="/bots/alpha-sheet-bot"]').first();
    await alphaSidebarLink.click({ button: "right" });
    await ctxMenu.getByRole("menuitem", { name: "봇 설정" }).click();
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    await expect.poll(() => new URL(page.url()).searchParams.has("settings")).toBe(false);
    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeHidden();

    await alphaSidebarLink.click({ button: "right" });
    await ctxMenu.getByRole("menuitem", { name: "봇 설정" }).click();
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    await expect.poll(() => new URL(page.url()).searchParams.has("settings")).toBe(false);
    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeHidden();

    await betaLink.click({ button: "right" });
    await ctxMenu.getByRole("menuitem", { name: "봇 설정" }).click();
    await expect(page).toHaveURL(/\/bots\/beta-sheet-bot$/);
    await expect(page.getByTestId("bot-inspector")).toBeVisible();
    await page.getByTestId("toggle-inspector-btn").click();
    await expect(page.getByTestId("bot-inspector")).toBeHidden();
    await page.reload();
    await expect(page.getByTestId("bot-inspector")).toBeHidden();

    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.url}/`);
    await page.getByTestId("mobile-nav-button").click();
    const drawer = page.getByTestId("mobile-nav");
    await expect(drawer).toBeVisible();
    await drawer.getByTestId("sidebar-bot-menu-btn-beta-sheet-bot").click();
    await expect(ctxMenu).toBeVisible();
    await ctxMenu.getByRole("menuitem", { name: "봇 일시 정지" }).click();
    await expect(sheet).toContainText("beta-sheet-bot");
    await sheet.getByTestId("bot-pause-confirm").click();
    await expect(sheet).toBeHidden();
    await expect(
      drawer.locator('a[href="/bots/beta-sheet-bot"] [data-bot-state]').first(),
    ).toHaveAttribute("data-bot-state", "PAUSED");
    await expect(
      drawer.locator('a[href="/bots/alpha-sheet-bot"] [data-bot-state]').first(),
    ).toHaveAttribute("data-bot-state", "IDLE");

    const roomsRes = await page.request.get(`${server.url}/api/bots/rooms`, {
      headers: { authorization: `Bearer ${server.token}` },
    });
    expect(roomsRes.status()).toBe(200);
    expect((await roomsRes.json()).rooms).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ name: "보존 그룹방", activeChainStatus: "idle" }),
      ]),
    );
  } finally {
    await server.stop();
  }
});
