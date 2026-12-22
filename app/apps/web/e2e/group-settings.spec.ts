import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("members change on the server and a stopped group ends after a second press", async ({
  page,
}, info) => {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  const post = async (path: string, data: object) => {
    const res = await page.request.post(`${server.url}${path}`, { headers, data });
    expect(res.ok(), await res.text()).toBe(true);
    return res.json();
  };
  try {
    await post("/api/setup/complete", {});
    const ids: string[] = [];
    for (const displayName of ["정리 봇", "검토 봇", "일정 봇"]) {
      const made = await post("/api/bots", { displayName, role: "도우미", kind: "assistant" });
      ids.push(made.bot?.botId ?? made.botId);
    }
    const made = await post("/api/bots/rooms", {
      name: "모집 준비",
      memberBotIds: ids.slice(0, 2),
      mode: "pipeline",
      autoRun: false,
    });
    const roomId = made.room?.roomId ?? made.roomId;
    const read = async () => {
      const body = await (
        await page.request.get(`${server.url}/api/bots/rooms/${roomId}`, { headers })
      ).json();
      return body.room ?? body;
    };

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots?room=${roomId}`);
    await page.getByRole("button", { name: "그룹 설정" }).click();
    const sheet = page.getByTestId("room-settings");
    await sheet.getByRole("button", { name: "멤버 추가" }).click();
    await sheet.getByRole("button", { name: "일정 봇 넣기" }).click();
    await expect(sheet.getByRole("region", { name: "멤버 3" })).toBeVisible();
    await expect.poll(async () => (await read()).members).toEqual(ids);
    await page.screenshot({ path: info.outputPath("settings.png") });

    await sheet.getByRole("button", { name: "검토 봇 내보내기" }).click();
    await expect(sheet.getByRole("region", { name: "멤버 2" })).toBeVisible();
    await expect.poll(async () => (await read()).members).toEqual([ids[0], ids[2]]);
    await sheet.getByRole("combobox").click();
    await page.getByRole("option", { name: "2번" }).click();
    await expect.poll(async () => (await read()).maxHops).toBe(2);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: info.outputPath("settings-narrow.png") });
    await page.keyboard.press("Escape");
    await expect(sheet).toBeHidden();

    await post(`/api/bots/rooms/${roomId}/stop`, {});
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.reload();
    await page.getByRole("button", { name: "여기서 끝내기" }).click();
    await page.screenshot({ path: info.outputPath("end.png") });
    expect((await read()).state).not.toBe("ARCHIVED");
    await page.getByRole("button", { name: "그룹 끝내기" }).click();
    await expect.poll(async () => (await read()).state).toBe("ARCHIVED");
    await expect(page.getByTestId("room-thread-view")).toBeHidden();
    await expect(page.getByText("모집 준비")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
