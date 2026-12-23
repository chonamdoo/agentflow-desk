import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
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

test("only the answering bot stays in while the rest of the group changes, and its answer still arrives", async ({
  page,
}, info) => {
  test.setTimeout(90_000);
  let release = "";
  const server = await startE2eServer({
    env: (base, env) => {
      release = join(base, "release");
      const reply = join(base, "reply.json");
      writeFileSync(
        reply,
        `${JSON.stringify({ type: "result", subtype: "success", session_id: "s", result: "늦게 온 답" })}\n`,
      );
      const bin = join(base, "af-bin", "group-provider");
      writeFileSync(
        bin,
        `#!/bin/sh\n/bin/cat >/dev/null\nuntil [ -f '${release}' ]; do /bin/sleep 0.2; done\n/bin/cat '${reply}'\n`,
        { mode: 0o755 },
      );
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  const headers = { authorization: `Bearer ${server.token}` };
  const send = (method: string, path: string, data: object) =>
    page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
  const call = async (method: string, path: string, data: object) => {
    const res = await send(method, path, data);
    expect(res.ok(), `${method} ${path} ${await res.text()}`).toBe(true);
  };
  const read = async () => {
    const res = await page.request.get(`${server.url}/api/bots/rooms/live-group`, { headers });
    const body = await res.json();
    return body.room ?? body;
  };
  try {
    await page.goto(server.launchUrl);
    await call("POST", "/setup/complete", {});
    await call("PATCH", "/settings", {
      appearance: { language: "ko" },
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    for (const [botId, displayName] of [
      ["bot-a", "정리 봇"],
      ["bot-b", "검토 봇"],
      ["bot-c", "일정 봇"],
    ])
      await call("POST", "/bots", {
        botId,
        slug: botId,
        displayName,
        role: "assistant",
        agentHarness: "claude",
        model: discoveredModel,
      });
    await call("POST", "/bots/rooms", {
      roomId: "live-group",
      name: "모집 준비",
      memberBotIds: ["bot-a", "bot-b"],
      mode: "pipeline",
      maxHops: 4,
    });
    await page.goto(`${server.url}/bots?room=live-group`);
    await call("POST", "/bots/rooms/live-group/messages", { content: "@bot-b 살펴봐 줘" });
    await expect.poll(async () => (await read()).turnOwner).toBe("bot-b");

    await page.getByRole("button", { name: "그룹 설정" }).click();
    const sheet = page.getByTestId("room-settings");
    await expect(sheet.getByText("답하고 있는 봇은 내보낼 수 없어요.")).toBeVisible();
    await expect(sheet.getByRole("button", { name: "검토 봇 내보내기" })).toHaveCount(0);
    const refused = await send("PATCH", "/bots/rooms/live-group", { memberBotIds: ["bot-a"] });
    expect(refused.status()).toBe(409);
    expect((await refused.json()).error.code).toBe("room_turn_active");

    await sheet.getByRole("button", { name: "멤버 추가" }).click();
    await sheet.getByRole("button", { name: "일정 봇 넣기" }).click();
    await expect.poll(async () => (await read()).members).toEqual(["bot-a", "bot-b", "bot-c"]);
    await sheet.getByRole("combobox").click();
    await page.getByRole("option", { name: "2번" }).click();
    await expect.poll(async () => (await read()).maxHops).toBe(2);
    expect((await read()).turnOwner).toBe("bot-b");
    await page.screenshot({ path: info.outputPath("answering.png") });
    await sheet.getByRole("button", { name: "일정 봇 내보내기" }).click();
    await expect.poll(async () => (await read()).members).toEqual(["bot-a", "bot-b"]);

    writeFileSync(release, "");
    await expect(sheet.getByRole("button", { name: "검토 봇 내보내기" })).toBeVisible({
      timeout: 20_000,
    });
    await page.keyboard.press("Escape");
    await expect(page.getByText("늦게 온 답").first()).toBeVisible();
  } finally {
    await server.stop();
  }
});

for (const lead of [undefined, "bot-a"])
  test(`a group whose first bot was archived works again once that bot leaves (saved lead: ${lead ?? "none"})`, async ({
    page,
  }) => {
    const { server, call, room } = await openGroup(page, lead);
    try {
      await call("DELETE", "/bots/bot-a", {});
      await page.goto(`${server.url}/bots?room=left-group`);
      await page.getByRole("button", { name: "그룹 설정" }).click();
      const sheet = page.getByTestId("room-settings");
      await expect(sheet.getByText(/쓸 수 없는 봇이 1개/)).toBeVisible();
      await sheet.getByRole("button", { name: "쓸 수 없는 봇 내보내기" }).click();
      await expect.poll(async () => (await room()).members).toEqual(["bot-b"]);
      await expect(sheet.getByText(/쓸 수 없는 봇이/)).toBeHidden();
      await sheet.getByRole("button", { name: "멤버 추가" }).click();
      await sheet.getByRole("button", { name: "일정 봇 넣기" }).click();
      await expect.poll(async () => (await room()).members).toEqual(["bot-b", "bot-c"]);
    } finally {
      await server.stop();
    }
  });

test("a group can change again after every bot was stopped and turned back on", async ({
  page,
}) => {
  const { server, call, room } = await openGroup(page);
  try {
    await call("POST", "/bots/estop", { active: true });
    await page.goto(`${server.url}/bots?room=left-group`);
    await page.getByRole("button", { name: "그룹 설정" }).click();
    const sheet = page.getByTestId("room-settings");
    await expect(sheet.getByText(/멈춘 봇이 2개/)).toBeVisible();
    await expect(sheet.getByRole("button", { name: "쓸 수 없는 봇 내보내기" })).toHaveCount(0);
    await expect(sheet.getByRole("combobox")).toBeDisabled();
    await call("POST", "/bots/estop", { active: false });
    await expect(sheet.getByText(/멈춘 봇이/)).toBeHidden();
    await sheet.getByRole("combobox").click();
    await page.getByRole("option", { name: "2번" }).click();
    await expect.poll(async () => (await room()).maxHops).toBe(2);
    expect((await room()).members).toEqual(["bot-a", "bot-b"]);
  } finally {
    await server.stop();
  }
});

async function openGroup(page: Page, coordinatorBotId?: string) {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  const call = async (method: string, path: string, data: object) => {
    const res = await page.request.fetch(`${server.url}/api${path}`, { method, headers, data });
    expect(res.ok(), `${method} ${path} ${await res.text()}`).toBe(true);
  };
  const room = async () => {
    const res = await page.request.get(`${server.url}/api/bots/rooms/left-group`, { headers });
    const body = await res.json();
    return body.room ?? body;
  };
  await page.goto(server.launchUrl);
  await call("POST", "/setup/complete", {});
  await call("PATCH", "/settings", { appearance: { language: "ko" } });
  for (const [botId, displayName] of [
    ["bot-a", "정리 봇"],
    ["bot-b", "검토 봇"],
    ["bot-c", "일정 봇"],
  ])
    await call("POST", "/bots", { botId, slug: botId, displayName, role: "assistant" });
  await call("POST", "/bots/rooms", {
    roomId: "left-group",
    name: "모집 준비",
    memberBotIds: ["bot-a", "bot-b"],
    mode: "pipeline",
    autoRun: false,
    coordinatorBotId,
  });
  return { server, call, room };
}
