import { createServer, type Server } from "node:http";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { expect, type Locator, test } from "@playwright/test";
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
      rect.right > window.innerWidth ||
      rect.left < 0;
    return {
      inset: right - rect.right,
      clipped,
      overlap: label.getBoundingClientRect().right > rect.left,
    };
  });
  expect({ clipped, overlap }).toEqual({ clipped: false, overlap: false });
  expect(inset).toBe(spacing.tokens.find((token) => token.id === "s3u")?.px);
}

interface FeedState {
  mode: "available" | "current" | "error";
  latest: string;
  requests: number;
  delayMs: number;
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
          notes: [
            "답장 칸에 커서를 놓으면 바깥 테두리만 강조됩니다.",
            "프로젝트를 펼쳐 대화를 바로 찾을 수 있습니다.",
          ],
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

  test.afterAll(async () => {
    await srv?.stop();
    await new Promise<void>((resolve) => feedServer?.close(() => resolve()));
  });

  for (const theme of ["dark", "light"] as const) {
    test(`update controls follow shared tokens at desktop and narrow widths in ${theme}`, async ({
      page,
    }) => {
      const headers = { authorization: `Bearer ${srv.token}` };
      await page.request.post(`${srv.url}/api/setup/complete`, { headers });
      const settings = await page.request.patch(`${srv.url}/api/settings`, {
        headers,
        data: { appearance: { theme } },
      });
      expect(settings.ok()).toBe(true);
      const refresh = await page.request.get(`${srv.url}/api/updates?refresh=1`, { headers });
      expect(refresh.ok()).toBe(true);
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(srv.launchUrl);
      const notice = page.getByTestId("sidebar-update-notice");
      const info = async (control: Locator) => {
        await expect(control).toHaveCSS("background-color", themeColor(theme, "tile_bg"));
        await expect(control).toHaveCSS("color", themeColor(theme, "tile_fg"));
      };
      await info(notice);
      await expectChevronInset(notice);
      await notice.click();
      for (const width of [1280, 360, 320]) {
        await page.setViewportSize({ width, height: 800 });
        await info(page.getByTestId("web-update-mark"));
        const primary = page.getByTestId("web-update-guide-btn");
        await expect(primary).toHaveCSS("background-color", themeColor(theme, "action"));
        await expect(primary).toHaveCSS("color", themeColor(theme, "action_ink"));
        const summary = page.getByTestId("web-update-notes-details").locator("summary");
        await expectChevronInset(summary);
        await page.keyboard.press("Tab");
        await summary.focus();
        await expect(summary).toHaveCSS("outline-color", themeColor(theme, "ring"));
        await expect(summary).toHaveCSS("outline-style", "solid");
        expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBe(
          0,
        );
      }
    });
  }

  test("verifies sidebar notice, update states, explicit refresh guide without reload, draft preservation, and composer geometry", async ({
    page,
  }) => {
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
    await fileInput.setInputFiles({
      name: "login.ts",
      mimeType: "text/typescript",
      buffer: Buffer.from("export const ok = true;\n"),
    });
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
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("첨부 1개");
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
    await page.locator(".message-box textarea.message-body").first().fill("");

    await page.locator('a[href="/bots/update-draft-bot"]').first().click();
    await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("  \n  ");
    await page.getByTestId("bot-run-prompt-input").fill("");

    await page.getByTestId("sidebar-update-notice").click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await page.getByTestId("web-update-guide-btn").click();
    await expect(page.getByTestId("web-refresh-guide-dialog")).toBeVisible();
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("초안 1건");
    await expect(page.getByTestId("web-refresh-guide-unsaved")).toContainText("첨부 1개");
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
