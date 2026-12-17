import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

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
}

async function scrollContent(content: Locator) {
  let top = 0;
  await expect
    .poll(async () => {
      top = await content.evaluate((el) => {
        el.scrollTop = 120;
        return el.scrollTop;
      });
      return top;
    })
    .toBeGreaterThan(0);
  return top;
}

async function createRoomAndCheckUrl(page: Page, name: string, touch: boolean) {
  await page.getByTestId("room-create-name-input").fill(name);
  const created = page.waitForResponse(
    (res) => res.request().method() === "POST" && new URL(res.url()).pathname === "/api/bots/rooms",
  );
  const submit = page.getByTestId("room-create-submit-btn");
  if (touch) await submit.tap();
  else await submit.click();
  const response = await created;
  expect(response.ok()).toBe(true);
  const body = await response.json();
  const id = body.room?.roomId ?? body.roomId;
  expect(id).toEqual(expect.any(String));
  expect(id.length).toBeGreaterThan(0);
  await expect(page.getByTestId("room-create-modal")).toHaveCount(0);
  await expect(page).toHaveURL(
    (url) => url.pathname === "/bots" && url.searchParams.get("room") === id,
  );
}

async function assertRoomAfterReload(page: Page, name: string) {
  const heading = page.getByTestId("room-thread-view").getByRole("heading", { name });
  await expect(heading).toBeVisible();
  await page.reload();
  await expect(heading).toBeVisible();
}

test("shared 590px sheet hosts 새 그룹 대화 and 답장할 봇 선택 with --sheet-scrim (desktop pointer)", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
    await seedTwoBots(page, server);

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`);
    await page.goto(`${server.url}/bots`);

    let createRoomPostCount = 0;
    page.on("request", (req) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/bots/rooms") {
        createRoomPostCount += 1;
      }
    });

    const content = page.getByTestId("bots-content-scroll");
    const scrollBefore = await scrollContent(content);

    const openCreateRoomBtn = page.getByTestId("open-create-room-btn");
    await openCreateRoomBtn.click();
    const createModal = page.getByTestId("room-create-modal");
    const { closeBtn: createCloseBtn, audit: createAudit } = await assertSheetBoundsAndCloseHit(
      createModal,
      false,
    );
    expect(createAudit.sheetWidth).toBeLessThanOrEqual(590);
    expect(createAudit.sheetWidth).toBeGreaterThanOrEqual(540);
    const createOverlayStyle = await page.locator('[data-slot="dialog-overlay"]').evaluate((el) => {
      const style = window.getComputedStyle(el);
      return {
        backgroundColor: style.backgroundColor,
        backdropFilter: style.backdropFilter,
      };
    });
    expect(createOverlayStyle.backgroundColor).toBe("rgba(10, 8, 18, 0.54)");
    expect(createOverlayStyle.backdropFilter).toBe("blur(3px)");

    await createCloseBtn.click();
    await expect(createModal).toHaveCount(0);
    await expect(openCreateRoomBtn).toBeFocused();
    expect(createRoomPostCount).toBe(0);
    expect(await content.evaluate((el) => el.scrollTop)).toBe(scrollBefore);

    await openCreateRoomBtn.click();
    await expect(createModal).toBeVisible();
    await page.getByTestId("room-create-cancel-btn").click();
    await expect(createModal).toHaveCount(0);
    await expect(openCreateRoomBtn).toBeFocused();
    expect(createRoomPostCount).toBe(0);

    await openCreateRoomBtn.click();
    await expect(createModal).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(createModal).toHaveCount(0);
    await expect(openCreateRoomBtn).toBeFocused();
    expect(createRoomPostCount).toBe(0);

    await openCreateRoomBtn.click();
    await createRoomAndCheckUrl(page, "릴리즈 점검", false);
    expect(createRoomPostCount).toBe(1);

    const replyPill = page.getByTestId("room-reply-target-pill");
    await expect(replyPill).toBeVisible();
    await replyPill.click();
    const replySheet = page.getByTestId("room-reply-target-menu");
    const { closeBtn: replyCloseBtn, audit: replyAudit } = await assertSheetBoundsAndCloseHit(
      replySheet,
      false,
    );
    expect(replyAudit.sheetWidth).toBeLessThanOrEqual(590);
    expect(replyAudit.sheetWidth).toBeGreaterThanOrEqual(540);
    const replyOverlayStyle = await page.locator('[data-slot="dialog-overlay"]').evaluate((el) => {
      const style = window.getComputedStyle(el);
      return {
        backgroundColor: style.backgroundColor,
        backdropFilter: style.backdropFilter,
      };
    });
    expect(replyOverlayStyle.backgroundColor).toBe("rgba(10, 8, 18, 0.54)");
    expect(replyOverlayStyle.backdropFilter).toBe("blur(3px)");

    await replyCloseBtn.click();
    await expect(replySheet).toHaveCount(0);
    await expect(replyPill).toBeFocused();
    await expect(replyPill).toContainText("자동");

    await replyPill.click();
    await expect(replySheet).toBeVisible();
    await page.getByTestId("room-reply-cancel-btn").click();
    await expect(replySheet).toHaveCount(0);
    await expect(replyPill).toBeFocused();
    await expect(replyPill).toContainText("자동");

    await replyPill.click();
    await expect(replySheet).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(replySheet).toHaveCount(0);
    await expect(replyPill).toBeFocused();
    await expect(replyPill).toContainText("자동");

    await replyPill.click();
    await page.getByTestId("room-reply-option-bot-beta-sheet-bot").click();
    await expect(replySheet).toHaveCount(0);
    await expect(replyPill).toBeFocused();
    await expect(replyPill).toContainText("beta-sheet-bot");
    await assertRoomAfterReload(page, "릴리즈 점검");
    expect(createRoomPostCount).toBe(1);
  } finally {
    await server.stop();
  }
});

test("shared 590px sheet applies shared touch-targets.css (>=44px) under hasTouch + pointer: coarse with real tap on create and reply flows", async ({
  browser,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  const page = await context.newPage();
  try {
    await seedTwoBots(page, server);
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`);
    await page.goto(`${server.url}/bots`);

    const content = page.getByTestId("bots-content-scroll");
    const scrollBefore = await scrollContent(content);

    const openCreateRoomBtn = page.getByTestId("open-create-room-btn");
    await openCreateRoomBtn.tap();
    const createModal = page.getByTestId("room-create-modal");
    const { closeBtn: createCloseBtn } = await assertSheetBoundsAndCloseHit(createModal, true);

    const createTouchHeights = await createModal.evaluate((el) => {
      const measure = (sel: string) => {
        const node = el.querySelector<HTMLElement>(sel);
        if (!node) return null;
        const r = node.getBoundingClientRect();
        return { w: Math.round(r.width), h: Math.round(r.height) };
      };
      return {
        close: measure('[data-testid="action-sheet-close-btn"]'),
        cancel: measure('[data-testid="room-create-cancel-btn"]'),
        submit: measure('[data-testid="room-create-submit-btn"]'),
        nameInput: measure('[data-testid="room-create-name-input"]'),
        memberRow: measure('[data-testid^="room-member-option-"]'),
      };
    });
    expect(createTouchHeights.close?.w).toBeGreaterThanOrEqual(44);
    expect(createTouchHeights.close?.h).toBeGreaterThanOrEqual(44);
    expect(createTouchHeights.cancel?.h).toBeGreaterThanOrEqual(44);
    expect(createTouchHeights.submit?.h).toBeGreaterThanOrEqual(44);
    expect(createTouchHeights.nameInput?.h).toBeGreaterThanOrEqual(44);
    expect(createTouchHeights.memberRow?.h).toBeGreaterThanOrEqual(44);

    await createCloseBtn.tap();
    await expect(createModal).toHaveCount(0);
    await expect(openCreateRoomBtn).toBeFocused();
    expect(await content.evaluate((el) => el.scrollTop)).toBe(scrollBefore);

    await openCreateRoomBtn.tap();
    await expect(createModal).toBeVisible();
    await createRoomAndCheckUrl(page, "터치 배포 점검", true);

    const replyPill = page.getByTestId("room-reply-target-pill");
    await expect(replyPill).toBeVisible();
    await replyPill.tap();
    const replySheet = page.getByTestId("room-reply-target-menu");
    const { closeBtn: replyCloseBtn } = await assertSheetBoundsAndCloseHit(replySheet, true);

    const replyTouchHeights = await replySheet.evaluate((el) => {
      const measure = (sel: string) => {
        const node = el.querySelector<HTMLElement>(sel);
        if (!node) return null;
        const r = node.getBoundingClientRect();
        return { w: Math.round(r.width), h: Math.round(r.height) };
      };
      return {
        close: measure('[data-testid="action-sheet-close-btn"]'),
        cancel: measure('[data-testid="room-reply-cancel-btn"]'),
        autoOpt: measure('[data-testid="room-reply-option-auto"]'),
        allOpt: measure('[data-testid="room-reply-option-all"]'),
      };
    });
    expect(replyTouchHeights.close?.w).toBeGreaterThanOrEqual(44);
    expect(replyTouchHeights.close?.h).toBeGreaterThanOrEqual(44);
    expect(replyTouchHeights.cancel?.h).toBeGreaterThanOrEqual(44);
    expect(replyTouchHeights.autoOpt?.h).toBeGreaterThanOrEqual(44);
    expect(replyTouchHeights.allOpt?.h).toBeGreaterThanOrEqual(44);

    await replyCloseBtn.tap();
    await expect(replySheet).toHaveCount(0);
    await expect(replyPill).toBeFocused();

    await replyPill.tap();
    await expect(replySheet).toBeVisible();
    await page.getByTestId("room-reply-option-bot-beta-sheet-bot").tap();
    await expect(replySheet).toHaveCount(0);
    await expect(replyPill).toBeFocused();
    await expect(replyPill).toContainText("beta-sheet-bot");
    await assertRoomAfterReload(page, "터치 배포 점검");
  } finally {
    await context.close();
    await server.stop();
  }
});

test("bot pause is scoped to the confirmed target and writes nothing on cancellation", async ({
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
    const toggle = page.getByTestId("bot-guidance-toggle-state-btn");
    const sheet = page.getByTestId("bot-pause-dialog");
    await toggle.click();
    await assertSheetBoundsAndCloseHit(sheet, false);
    await expect(sheet).toContainText("alpha-sheet-bot");
    await sheet.getByRole("button", { name: /^(취소|Cancel)$/ }).click();
    await expect(sheet).toBeHidden();
    await expect(toggle).toBeFocused();
    await page.locator('a[href="/bots/beta-sheet-bot"]').first().click({ button: "right" });
    await page.getByTestId("ds-context-menu").getByText("이 봇 멈추기").click();
    await expect(sheet).toContainText("beta-sheet-bot");
    await page.keyboard.press("Escape");
    await expect(sheet).toBeHidden();
    expect(changes).toEqual([]);

    await toggle.click();
    await sheet.getByTestId("bot-pause-confirm").click();
    await expect(toggle).toHaveText("다시 켜기");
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
  } finally {
    await server.stop();
  }
});
