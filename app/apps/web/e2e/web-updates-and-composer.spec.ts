import { createServer, type Server } from "node:http";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { expectComposerValue } from "./support/composer";
import { type E2eServer, startE2eServer } from "./support/server";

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
    await expect(notice).toHaveAttribute("aria-label", "확인된 새 버전 업데이트 있음");
    await expect(page.getByTestId("update-banner")).toHaveCount(0);

    await page.evaluate(() => {
      (window as unknown as { __noReloadToken: string }).__noReloadToken = "alive";
    });

    await page.locator('a[href="/settings"]').first().click();
    await expect(page.getByTestId("settings-nav-updates-dot")).toBeVisible();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
    await expect(page.getByTestId("settings-nav-updates-dot")).toHaveCount(0);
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
    await expectComposerValue(botPromptInput, "  \n  ");

    await page.getByTestId("sidebar-update-notice").click();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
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
    await expectComposerValue(page.getByTestId("bot-run-prompt-input"), "  \n  ");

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

    const textarea = composerBox.locator(".message-body");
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
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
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

    await page.locator('a[href="/settings"]').first().click();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await page.getByTestId("web-update-later-btn").click();
    await expect(page.getByTestId("web-update-deferred-note")).toHaveCount(0);

    const updateMode = page.getByTestId("update-mode");
    await updateMode.getByRole("button", { name: "버전 확인" }).click();
    await expect(updateMode.getByRole("button", { name: "버전 확인" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await page.locator('[data-testid="settings-rail"] a[href="/settings/general"]').click();
    await expect(page.getByTestId("update-mode")).toHaveCount(0);
    await expect(page.getByTestId("update-mode-readonly-value")).toHaveText("버전 확인");
    await page.getByRole("link", { name: "업데이트 화면에서 변경" }).click();
    await expect(page.getByTestId("web-update-card")).toBeVisible();
    await expect(
      page.getByTestId("update-mode").getByRole("button", { name: "버전 확인" }),
    ).toHaveAttribute("aria-pressed", "true");

    await page.getByTestId("update-mode").getByRole("button", { name: "끄기" }).click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "disabled");
    await page.getByTestId("settings-exit-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toHaveCount(0);

    await page.locator('a[href="/settings"]').first().click();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "disabled");
    await page.getByTestId("update-mode").getByRole("button", { name: "알림 받기" }).click();
    await expect(page.getByTestId("web-update-card")).toHaveAttribute("data-phase", "available");

    await page.getByTestId("settings-exit-btn").click();
    await expect(page.getByTestId("sidebar-update-notice")).toBeVisible();
    await expectComposerValue(
      page.locator(".message-box .message-body").first(),
      "첫째 줄 초안\n둘째 줄 초안\n셋째 줄 초안   ",
    );
    await expect(page.locator(".message-box").getByText("login.ts", { exact: true })).toBeVisible();
    await expect(page.locator(".message-box").getByText("점검.txt", { exact: true })).toBeVisible();
    await page.locator(".message-box .message-body").first().fill("");

    await page.locator('a[href="/bots/update-draft-bot"]').first().click();
    await expectComposerValue(page.getByTestId("bot-run-prompt-input"), "  \n  ");
    await page.getByTestId("bot-run-prompt-input").fill("");

    await page.getByTestId("sidebar-update-notice").click();
    await page.locator('[data-testid="settings-rail"] a[href="/settings/updates"]').click();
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
