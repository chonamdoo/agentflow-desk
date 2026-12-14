import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("shared 590px sheet hosts 새 그룹 대화 and 답장할 봇 선택 with --sheet-scrim", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  try {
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

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`);
    await page.goto(`${server.url}/bots`);

    let createRoomPostCount = 0;
    page.on("request", (req) => {
      if (req.method() === "POST" && new URL(req.url()).pathname === "/api/bots/rooms") {
        createRoomPostCount += 1;
      }
    });

    const openCreateRoomBtn = page.getByTestId("open-create-room-btn");
    await openCreateRoomBtn.click();
    const createModal = page.getByTestId("room-create-modal");
    await expect(createModal).toBeVisible();
    const createOverlayStyle = await page.locator('[data-slot="dialog-overlay"]').evaluate((el) => {
      const style = window.getComputedStyle(el);
      return {
        backgroundColor: style.backgroundColor,
        backdropFilter: style.backdropFilter,
      };
    });
    expect(createOverlayStyle.backgroundColor).toBe("rgba(10, 8, 18, 0.54)");
    expect(createOverlayStyle.backdropFilter).toBe("blur(3px)");
    const createBox = await createModal.boundingBox();
    expect(createBox).not.toBeNull();
    expect(Math.round(createBox?.width ?? 0)).toBeLessThanOrEqual(590);
    expect(Math.round(createBox?.width ?? 0)).toBeGreaterThanOrEqual(540);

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
    await page.getByTestId("room-create-name-input").fill("릴리즈 점검");
    await page.getByTestId("room-create-submit-btn").click();
    await expect(page.getByTestId("room-create-modal")).toHaveCount(0);
    expect(createRoomPostCount).toBe(1);

    const replyPill = page.getByTestId("room-reply-target-pill");
    await expect(replyPill).toBeVisible();
    await replyPill.click();
    const replySheet = page.getByTestId("room-reply-target-menu");
    await expect(replySheet).toBeVisible();
    const replyOverlayStyle = await page.locator('[data-slot="dialog-overlay"]').evaluate((el) => {
      const style = window.getComputedStyle(el);
      return {
        backgroundColor: style.backgroundColor,
        backdropFilter: style.backdropFilter,
      };
    });
    expect(replyOverlayStyle.backgroundColor).toBe("rgba(10, 8, 18, 0.54)");
    expect(replyOverlayStyle.backdropFilter).toBe("blur(3px)");
    const replyBox = await replySheet.boundingBox();
    expect(replyBox).not.toBeNull();
    expect(Math.round(replyBox?.width ?? 0)).toBeLessThanOrEqual(590);
    expect(Math.round(replyBox?.width ?? 0)).toBeGreaterThanOrEqual(540);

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
  } finally {
    await server.stop();
  }
});
