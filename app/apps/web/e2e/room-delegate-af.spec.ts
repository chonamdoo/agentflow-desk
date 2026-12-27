import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("group room delegates coding work through /api/bots/rooms/:roomId/delegate-af on real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  const post = async (path: string, data: object) => {
    const res = await page.request.post(`${server.url}${path}`, { headers, data });
    expect(res.ok(), `${path} ${await res.text()}`).toBe(true);
    return res.json();
  };

  try {
    await post("/api/setup/complete", {});
    await post("/api/projects", { path: server.repo, name: "room-delegate-repo" });
    const level2Bot = await post("/api/bots", {
      displayName: "보조 봇",
      role: "ops",
      kind: "assistant",
      autonomyLevel: 2,
    });
    const level3Bot = await post("/api/bots", {
      displayName: "구현 봇",
      role: "ops",
      kind: "assistant",
      autonomyLevel: 3,
    });
    const level2Id = String(level2Bot.bot?.botId ?? level2Bot.botId);
    const level3Id = String(level3Bot.bot?.botId ?? level3Bot.botId);
    const madeRoom = await post("/api/bots/rooms", {
      name: "위임 확인 그룹",
      memberBotIds: [level2Id, level3Id],
      mode: "pipeline",
      autoRun: false,
    });
    const roomId = String(madeRoom.room?.roomId ?? madeRoom.roomId);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots?room=${roomId}`);
    const openBtn = page.getByTestId("room-delegate-af-open");
    await expect(openBtn).toBeVisible();
    await expect(openBtn).toBeEnabled();
    await openBtn.click();

    await expect(page.getByTestId("room-delegate-af-dialog")).toBeVisible();
    const botSelect = page.getByTestId("room-delegate-af-bot");
    await expect(botSelect).toHaveValue(level3Id);
    await expect(botSelect.locator("option")).toHaveCount(1);

    await page.getByTestId("bot-delegate-af-task").fill("그룹 방 위임 확인 작업");
    const submitBtn = page.getByTestId("bot-delegate-af-submit");
    await expect(submitBtn).toBeEnabled();

    const responsePromise = page.waitForResponse(
      (res) =>
        res.request().method() === "POST" &&
        res.url().includes(`/api/bots/rooms/${encodeURIComponent(roomId)}/delegate-af`),
    );
    await submitBtn.click();
    const response = await responsePromise;
    expect([200, 409]).toContain(response.status());
    await expect(page.getByTestId("bot-delegate-af-result")).toBeVisible();
  } finally {
    await server.stop();
  }
});
