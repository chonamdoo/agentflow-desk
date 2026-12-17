import { createServer, type Server } from "node:http";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { expect, type Locator, type Page, test } from "@playwright/test";
import colors from "../../../../design/tokens/colors.json" with { type: "json" };
import spacing from "../../../../design/tokens/spacing.json" with { type: "json" };
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { type E2eServer, startE2eServer } from "./support/server";

function themeColor(theme: "dark" | "light", name: string) {
  const hex = colors.tokens.find((token) => token.id === name)?.[theme].web;
  if (!hex || !/^#[0-9a-f]{6}$/i.test(hex)) throw new Error(`Expected opaque web color ${name}`);
  return `rgb(${[1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16)).join(", ")})`;
}

async function expectChevronInset(control: Locator) {
  const arrow = control.locator(":scope > svg:last-child");
  await expect(arrow).toBeVisible();
  await arrow.evaluate(async (icon) => {
    const transitions = document.getAnimations().filter((animation) => {
      const effect = animation.effect;
      return (
        effect instanceof KeyframeEffect &&
        effect.target?.contains(icon) &&
        Number.isFinite(effect.getComputedTiming().endTime)
      );
    });
    await Promise.allSettled(transitions.map((animation) => animation.finished));
  });
  const { inset, clipped, overlap } = await arrow.evaluate((icon) => {
    const parent = icon.parentElement;
    const label = parent?.querySelector(":scope > span");
    if (!parent || !label) throw new Error("Chevron has no control or label");
    const box = parent.getBoundingClientRect();
    const rect = icon.getBoundingClientRect();
    const style = getComputedStyle(parent);
    const right = box.right - Number.parseFloat(style.borderRightWidth);
    const clipped =
      rect.left < box.left + Number.parseFloat(style.borderLeftWidth) ||
      rect.right > right ||
      rect.top < box.top + Number.parseFloat(style.borderTopWidth) ||
      rect.bottom > box.bottom - Number.parseFloat(style.borderBottomWidth) ||
      rect.right > document.documentElement.clientWidth ||
      rect.left < 0;
    return {
      inset: right - rect.right,
      clipped,
      overlap: label.getBoundingClientRect().right > rect.left,
    };
  });
  expect({ clipped, overlap }).toEqual({ clipped: false, overlap: false });
  const target = spacing.tokens.find((token) => token.id === "s3u")?.px;
  if (typeof target !== "number") throw new Error("Missing s3u spacing");
  expect(Math.abs(inset - target)).toBeLessThanOrEqual(0.5);
}

async function expectKeyboardRing(control: Locator, ring: string) {
  await expect(control).toBeVisible();
  if (await control.evaluate((element) => element === document.activeElement)) {
    await control.page().keyboard.press("Shift+Tab");
    await expect(control).not.toBeFocused();
  }
  for (let i = 0; i < 50; i++) {
    await control.page().keyboard.press("Tab");
    if (await control.evaluate((element) => element.matches(":focus-visible"))) break;
  }
  await expect(control).toBeFocused();
  await expect(control).toHaveCSS("outline-color", ring);
  await expect(control).toHaveCSS("outline-style", "solid");
  await expect(control).toHaveCSS("outline-width", "2px");
  await expect(control).toHaveCSS("outline-offset", "2px");
}

async function expectCardFits(card: Locator) {
  const overflow = await card.evaluate((element) => {
    const root = document.documentElement;
    const box = element.getBoundingClientRect();
    let ancestor = 0;
    let child = 0;
    let left = -box.left;
    let right = box.right - root.clientWidth;
    for (let node = element.parentElement; node && node !== root; node = node.parentElement) {
      if (!node.clientWidth || getComputedStyle(node).overflowX === "visible") continue;
      ancestor = Math.max(ancestor, node.scrollWidth - node.clientWidth);
      const start = node.getBoundingClientRect().left + node.clientLeft;
      left = Math.max(left, start - box.left);
      right = Math.max(right, box.right - start - node.clientWidth);
    }
    for (const node of element.querySelectorAll("*")) {
      if (!(node instanceof HTMLElement) || node.clientWidth <= 1 || node.clientHeight <= 1)
        continue;
      const bounds = node.getBoundingClientRect();
      child = Math.max(
        child,
        node.scrollWidth - node.clientWidth,
        bounds.right - box.right,
        box.left - bounds.left,
      );
    }
    return {
      page: root.scrollWidth - root.clientWidth,
      card: element.scrollWidth - element.clientWidth,
      ancestor,
      child,
      left,
      right,
    };
  });
  for (const [name, amount] of Object.entries(overflow)) {
    expect(amount, name).toBeLessThanOrEqual(0.5);
  }
}

test("the update layout check detects clipped content and scrollable ancestors", async ({
  page,
}) => {
  await page.setContent(
    '<div style="width:200px"><section><p style="white-space:nowrap;overflow:hidden">Long release notes without wrapping in a narrow box</p></section></div>',
  );
  const card = page.locator("section");
  await expect(expectCardFits(card)).rejects.toThrow(/child/);
  await page.setContent(
    '<div style="width:200px;overflow:auto"><section style="width:260px">Update</section></div>',
  );
  await expect(expectCardFits(card)).rejects.toThrow(/ancestor/);
});

interface FeedState {
  mode: "available" | "current" | "error";
  latest: string;
  requests: number;
  delayMs: number;
  notes: string[];
}

function nextPatchVersion(base: string): string {
  const clean = base.trim().replace(/^v/, "").split("-")[0] ?? "0.7.14";
  const parts = clean.split(".").map((n) => Number.parseInt(n, 10) || 0);
  const major = parts[0] ?? 0;
  const minor = parts[1] ?? 7;
  const patch = (parts[2] ?? 14) + 1;
  return `${major}.${minor}.${patch}`;
}

async function startFeedServer(state: FeedState): Promise<{ server: Server; url: string }> {
  const server = createServer((_req, res) => {
    state.requests += 1;
    const reply = () => {
      if (state.mode === "error") {
        res.writeHead(500, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: "feed unavailable" }));
        return;
      }
      const version = state.mode === "available" ? state.latest : CODEDEN_VERSION;
      res.writeHead(200, { "content-type": "application/json" });
      res.end(
        JSON.stringify({
          latest: version,
          notes: state.notes,
        }),
      );
    };
    if (state.delayMs > 0) {
      setTimeout(reply, state.delayMs);
    } else {
      reply();
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", () => resolve()));
  const address = server.address();
  if (!address || typeof address === "string") {
    throw new Error("Feed server failed to bind");
  }
  return { server, url: `http://127.0.0.1:${address.port}/updates.json` };
}

test.describe("Web update flow and reply composer (#1045)", () => {
  let srv: E2eServer;
  let feedServer: Server;
  const feedState: FeedState = {
    mode: "available",
    latest: nextPatchVersion(CODEDEN_VERSION),
    requests: 0,
    delayMs: 0,
    notes: [],
  };

  test.beforeAll(async () => {
    const feed = await startFeedServer(feedState);
    feedServer = feed.server;
    srv = await startE2eServer({
      env: (base, env) => ({
        ...withClaudeDiscovery(base, env),
        CODEDEN_UPDATE_CHECK: "1",
        AFDESK_UPDATE_CHECK: "1",
        AFDESK_UPDATE_CHECK_URL: feed.url,
        AFDESK_INSTALL_SOURCE: "packaged",
      }),
    });
  });

  test.beforeEach(() => {
    feedState.mode = "available";
    feedState.notes = [];
  });

  test.afterAll(async () => {
    await srv?.stop();
    await new Promise<void>((resolve) => feedServer?.close(() => resolve()));
  });

  async function launchUpdates(page: Page, theme: "dark" | "light") {
    const headers = { authorization: `Bearer ${srv.token}` };
    await page.request.post(`${srv.url}/api/setup/complete`, { headers });
    const settings = await page.request.patch(`${srv.url}/api/settings`, {
      headers,
      data: { appearance: { theme, language: "ko" } },
    });
    expect(settings.ok()).toBe(true);
    const refresh = await page.request.get(`${srv.url}/api/updates?refresh=1`, { headers });
    expect(refresh.ok()).toBe(true);
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(srv.launchUrl);
  }

  for (const theme of ["dark", "light"] as const) {
    test(`long release notes stay readable at narrow widths in ${theme}`, async ({ page }) => {
      const longNote = "그룹대화에서프로젝트별업데이트내역을확인할수있습니다".repeat(3);
      feedState.notes = [longNote];
      await launchUpdates(page, theme);
      await page.getByTestId("sidebar-update-notice").click();
      await page.getByTestId("web-update-notes-details").locator("summary").click();
      const item = page.getByTestId("web-update-notes-list").getByRole("listitem");
      await expect(item).toHaveText(longNote);
      for (const width of [320, 360, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        await expect(item).toBeVisible();
        const overflow = await item.evaluate((node) => ({
          x: node.scrollWidth - node.clientWidth,
          y: node.scrollHeight - node.clientHeight,
        }));
        expect(overflow).toEqual({ x: 0, y: 0 });
        await expectCardFits(page.getByTestId("web-update-card"));
      }
    });

    test(`update controls follow shared tokens at desktop and narrow widths in ${theme}`, async ({
      page,
    }) => {
      await launchUpdates(page, theme);

      const notice = page.getByTestId("sidebar-update-notice");
      const info = async (control: Locator) => {
        await expect(control).toHaveCSS("background-color", themeColor(theme, "tile_bg"));
        await expect(control).toHaveCSS("color", themeColor(theme, "tile_fg"));
      };
      const ring = themeColor(theme, "ring");
      const ink = themeColor(theme, "tile_fg");
      await page.getByRole("button", { name: "사이드바 접기" }).click();
      const rail = page.getByTestId("sidebar-rail-update-notice");
      await info(rail);
      await expectKeyboardRing(rail, ring);
      await page.getByRole("button", { name: "사이드바 펼치기" }).click();
      await info(notice);
      await expectChevronInset(notice);
      await expectKeyboardRing(notice, ring);
      await page.keyboard.press("Enter");
      const card = page.getByTestId("web-update-card");
      await expect(page.getByTestId("web-update-section").locator("h4")).toHaveCSS("color", ink);
      await expect(page.getByTestId("web-update-version").locator("b")).toHaveCSS("color", ink);
      for (const width of [1280, 360, 320]) {
        await page.setViewportSize({ width, height: 800 });
        await info(page.getByTestId("web-update-mark"));
        const primary = page.getByTestId("web-update-guide-btn");
        await expect(primary).toHaveCSS("background-color", themeColor(theme, "action"));
        await expect(primary).toHaveCSS("color", themeColor(theme, "action_ink"));
        const details = page.getByTestId("web-update-notes-details");
        const summary = details.locator("summary");
        await expectChevronInset(summary);
        await expectCardFits(card);
        await expectKeyboardRing(summary, ring);
        await page.keyboard.press("Enter");
        await expect(details).toHaveAttribute("open", "");
        const link = details.getByRole("link");
        await expect(link).toHaveCSS("color", ink);
        await expectKeyboardRing(link, ring);
        await expectChevronInset(summary);
        await expectCardFits(card);
        await page.keyboard.press("Shift+Tab");
        await expect(summary).toBeFocused();
        await page.keyboard.press("Enter");
        await expect(details).not.toHaveAttribute("open", "");
      }
    });
  }

  test("verifies sidebar notice, update states, explicit refresh guide without reload, draft preservation, and composer geometry", async ({
    page,
  }) => {
    feedState.notes = [
      "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
      "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다.",
    ];
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.request.post(`${srv.url}/api/setup/complete`, {
      headers: { authorization: `Bearer ${srv.token}` },
    });
    await page.request.patch(`${srv.url}/api/settings`, {
      headers: {
        authorization: `Bearer ${srv.token}`,
        "content-type": "application/json",
      },
      data: {
        appearance: { language: "ko" },
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
        },
      },
    });
    const seedBotRes = await page.request.post(`${srv.url}/api/bots`, {
      headers: {
        authorization: `Bearer ${srv.token}`,
        "content-type": "application/json",
      },
      data: {
        botId: "update-draft-bot",
        slug: "update-draft-bot",
        displayName: "업데이트 초안 봇",
        role: "writer",
        agentHarness: "claude",
        model: discoveredModel,
        instructionsMd: "Answer briefly.",
      },
    });
    expect(seedBotRes.ok()).toBe(true);
    const refreshRes = await page.request.get(`${srv.url}/api/updates?refresh=1`, {
      headers: { authorization: `Bearer ${srv.token}` },
    });
    expect(refreshRes.ok()).toBe(true);

    const addProjectRes = await page.request.post(`${srv.url}/api/projects`, {
      headers: {
        authorization: `Bearer ${srv.token}`,
        "content-type": "application/json",
      },
      data: { source: { type: "local", path: srv.repo } },
    });
    expect(addProjectRes.ok()).toBe(true);
    const projectJson = (await addProjectRes.json()) as { project: { id: string } };

    await page.goto(srv.launchUrl);
    await page.waitForSelector('[data-testid="app-sidebar"]');

    const notice = page.getByTestId("sidebar-update-notice");
    await expect(notice).toBeVisible();
    await expect(notice).toContainText(`새 버전 ${feedState.latest}`);
    await expect(page.getByTestId("update-banner")).toHaveCount(0);

    const noticeMetrics = await notice.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      return {
        height: Math.round(rect.height),
        borderRadius: cs.borderRadius,
        gap: cs.gap,
      };
    });
    expect(noticeMetrics.height).toBeGreaterThanOrEqual(44);
    expect(noticeMetrics.borderRadius).toBe("12px");
    expect(noticeMetrics.gap).toBe("8px");

    await page.evaluate(() => {
      (window as unknown as { __noReloadToken: string }).__noReloadToken = "alive";
    });

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await page.getByTestId("web-update-guide-btn").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeVisible();
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toHaveCount(0);
    await page.getByTestId("web-refresh-guide-confirm").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeHidden();
    expect(
      await page.evaluate(
        () => (window as unknown as { __noReloadToken?: string }).__noReloadToken,
      ),
    ).toBe("alive");

    await page.getByTestId("settings-exit-btn").click();
    await page.locator('a[href="/bots/update-draft-bot"]').first().click();
    const botPromptInput = page.getByTestId("bot-run-prompt-input");
    await expect(botPromptInput).toBeVisible({ timeout: 15_000 });
    await botPromptInput.fill("  \n  ");
    await expect(botPromptInput).toHaveValue("  \n  ");

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await page.getByTestId("web-update-guide-btn").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeVisible();
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("초안 1건");
    await page.getByTestId("web-refresh-guide-confirm").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeHidden();
    expect(
      await page.evaluate(
        () => (window as unknown as { __noReloadToken?: string }).__noReloadToken,
      ),
    ).toBe("alive");

    await page.getByTestId("settings-exit-btn").click();
    await page.locator('a[href="/bots/update-draft-bot"]').first().click();
    await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("  \n  ");

    await page.locator(`a[href="/projects/${projectJson.project.id}"]`).first().click();
    await page.waitForSelector(".message-box, [data-testid='new-session-btn']", {
      timeout: 10_000,
    });
    const newSessionLink = page
      .locator(`a[href="/projects/${projectJson.project.id}/new"]`)
      .first();
    if ((await newSessionLink.count()) > 0) {
      await newSessionLink.click();
    }
    const composerBox = page.locator(".message-box").first();
    await expect(composerBox).toBeVisible();

    const textarea = composerBox.locator("textarea.message-body");
    await textarea.focus();
    await expect(composerBox).toHaveCSS("outline-style", "solid");
    await expect(textarea).toHaveCSS("outline-style", "none");
    await expect(textarea).toHaveCSS("border-top-width", "0px");
    await textarea.fill("첫째 줄 초안\n둘째 줄 초안\n셋째 줄 초안   ");

    const fileInput = composerBox.locator('input[type="file"]');
    await fileInput.setInputFiles([
      {
        name: "login.ts",
        mimeType: "text/typescript",
        buffer: Buffer.from("export const ok = true;\n"),
      },
      { name: "점검.txt", mimeType: "text/plain", buffer: Buffer.from("점검 결과") },
    ]);
    await expect(composerBox.getByText("login.ts", { exact: true })).toBeVisible();

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await expect(page.getByTestId("web-update-title")).toHaveText("새 버전이 있습니다");
    await expect(page.getByTestId("update-banner")).toHaveCount(0);

    await page.getByTestId("web-update-notes-details").locator("summary").click();
    await expect(page.getByTestId("web-update-notes-details")).toHaveAttribute("open", "");
    await expect(page.getByTestId("web-update-notes-list")).toContainText(
      "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
    );
    await expect(page.getByTestId("web-update-notes-list")).toContainText(
      "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다.",
    );

    await page.getByTestId("web-update-guide-btn").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeVisible();
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("초안 2건");
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("첨부 2개");
    await page.getByTestId("web-refresh-guide-confirm").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeHidden();

    const tokenAfterGuide = await page.evaluate(
      () => (window as unknown as { __noReloadToken?: string }).__noReloadToken,
    );
    expect(tokenAfterGuide).toBe("alive");

    await page.getByTestId("web-update-later-btn").click();
    await expect(page.getByTestId("web-update-deferred-note")).toBeVisible();
    await page.getByTestId("settings-exit-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toHaveCount(0);

    await page.locator('a[href="/settings/general"]').first().click();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await page.getByTestId("web-update-later-btn").click();
    await expect(page.getByTestId("web-update-deferred-note")).toHaveCount(0);

    const noticeToggle = page.getByTestId("web-update-notice-toggle");
    await noticeToggle.click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "disabled");
    await page.getByTestId("settings-exit-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toHaveCount(0);

    await page.locator('a[href="/settings/general"]').first().click();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "disabled");
    await page.getByTestId("web-update-notice-toggle").click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "available");

    await page.getByTestId("settings-exit-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toBeVisible();
    await expect(page.locator(".message-box textarea.message-body").first()).toHaveValue(
      "첫째 줄 초안\n둘째 줄 초안\n셋째 줄 초안   ",
    );
    await expect(page.locator(".message-box").getByText("login.ts", { exact: true })).toBeVisible();
    await expect(page.locator(".message-box").getByText("점검.txt", { exact: true })).toBeVisible();
    await page.locator(".message-box textarea.message-body").first().fill("");

    await page.locator('a[href="/bots/update-draft-bot"]').first().click();
    await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("  \n  ");
    await page.getByTestId("bot-run-prompt-input").fill("");

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await page.getByTestId("web-update-guide-btn").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeVisible();
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("초안 1건");
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("첨부 2개");
    await page.getByTestId("web-refresh-guide-confirm").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeHidden();
    expect(
      await page.evaluate(
        () => (window as unknown as { __noReloadToken?: string }).__noReloadToken,
      ),
    ).toBe("alive");

    feedState.mode = "error";
    await page.request.get(`${srv.url}/api/updates?refresh=1`, {
      headers: { authorization: `Bearer ${srv.token}` },
    });
    await page.reload();
    await page.waitForSelector('[data-testid="web-update-card"]');
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "error");
    await expect(page.getByTestId("web-update-title")).toHaveText("버전을 확인하지 못했어요");

    feedState.mode = "current";
    await page.getByTestId("web-update-check-btn").click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "current");
    await expect(page.getByTestId("web-update-title")).toHaveText("최신 버전입니다");
    await expect(page.getByTestId("web-update-guide-btn")).toHaveCount(0);
  });
});
