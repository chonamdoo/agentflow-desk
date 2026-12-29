import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const BOT_REPLY = "봇이 확인했어요.";

let server: E2eServer;

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      const bin = join(base, "fake-bot-cli.mjs");
      const events = [
        { type: "thread.started", thread_id: "thread-1" },
        { type: "item.completed", item: { id: "m1", type: "agent_message", text: BOT_REPLY } },
        { type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } },
      ];
      const lines = events.map((event) => `${JSON.stringify(event)}\n`).join("");
      writeFileSync(
        bin,
        `#!${process.execPath}\nif (process.argv.includes("exec")) process.stdout.write(${JSON.stringify(lines)});\n`,
        { mode: 0o755 },
      );
      return { ...env, AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
});

test.afterAll(async () => {
  await server?.stop();
});

async function api<T>(
  method: string,
  path: string,
  data?: unknown,
  token = server.token,
): Promise<T> {
  const port = /:(\d+)/.exec(server.url.replace(/^https?:/, ""))?.[1];
  const res = await fetch(`http://127.0.0.1:${port}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
    ...(data === undefined ? {} : { body: JSON.stringify(data) }),
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} ${res.status} ${text}`).toBe(true);
  return JSON.parse(text) as T;
}

type Pending = {
  deviceId: string;
  requests: { requestId: string; permissionVersion: number; scope: Record<string, unknown> }[];
};

async function pendingOnPhone(token: string): Promise<Pending> {
  let found: Pending | undefined;
  await expect(async () => {
    found = await api<Pending>("GET", "/personal-connections/device/pending", undefined, token);
    expect(found.requests).toHaveLength(1);
  }).toPass({ timeout: 10_000 });
  return found as Pending;
}

async function reply(token: string, decision: "accepted" | "denied", payload?: unknown) {
  const { deviceId, requests } = await pendingOnPhone(token);
  const [request] = requests;
  await api(
    "POST",
    "/personal-connections/device/respond",
    {
      requestId: request?.requestId,
      deviceId,
      permissionVersion: request?.permissionVersion,
      decision,
      ...(payload ? { payload } : {}),
    },
    token,
  );
  return request;
}

const presence = (token: string, supportedKinds: string[]) =>
  api(
    "PUT",
    "/personal-connections/device-presence",
    { online: true, supportedKinds, ttlSecs: 60 },
    token,
  );

async function deviceQueryFlag() {
  const snapshot = await api<{ capabilities: { items: Record<string, { state: string }> } }>(
    "GET",
    "/snapshot",
  );
  return snapshot.capabilities.items["personal_assist.device_query"]?.state;
}

async function openAsk(page: Page) {
  await page.goto(`${server.url}/channels`);
  await page.getByTestId("connections-tab-channels").click();
  await page.getByTestId("channels-personal-toggle").click();
  const ask = page.getByTestId("device-ask");
  await expect(ask).toBeVisible({ timeout: 15_000 });
  return ask;
}

test("asks a paired phone once and sends an answer to the bot only when its button is pressed", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.goto(server.launchUrl);
  await api("POST", "/setup/complete", {});
  await api("PATCH", "/settings", { appearance: { language: "ko" } });
  const { bot } = await api<{ bot: { botId: string } }>("POST", "/bots", {
    displayName: "비서",
    slug: "aide",
    role: "engineer",
    agentHarness: "codex",
    writeMode: "read_only",
  });

  const asked: string[] = [];
  const allowed: Record<string, unknown>[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (pathname === "/api/personal-connections/device-permission")
      allowed.push(request.postDataJSON());
    if (pathname.startsWith("/api/personal-connections/device/")) asked.push(pathname);
  });
  const empty = await openAsk(page);
  await expect(empty.getByRole("link", { name: "휴대폰 연결하기" })).toBeVisible();

  const { code } = await api<{ code: string }>("POST", "/network/mobile-pair", {
    scope: "mobile:standard",
    allowLoopback: true,
  });
  const { sessionToken } = await api<{ sessionToken: string }>("POST", "/auth/pair/exchange", {
    code,
    deviceName: "내 휴대폰",
    scope: "mobile:standard",
  });

  const ask = await openAsk(page);
  const calendar = page.getByTestId("device-ask-calendar_busy");
  const contact = page.getByTestId("device-ask-contact_selected");
  await expect(contact.getByRole("button", { name: "켜기" })).toBeVisible();
  await expect(ask.getByRole("button", { name: "물어보기" })).toHaveCount(0);
  expect(await deviceQueryFlag()).toBe("unavailable");
  expect(asked).toEqual([]);
  await calendar.getByRole("button", { name: "켜기" }).click();
  await expect(page.getByTestId("device-ask-prepare")).toBeVisible();
  await expect(calendar.getByRole("button", { name: "물어보기" })).toHaveCount(0);
  await contact.getByRole("button", { name: "켜기" }).click();
  await expect(contact.getByRole("button", { name: "끄기" })).toBeVisible();

  await presence(sessionToken, ["contact_selected"]);
  await expect(calendar).toContainText("휴대폰 권한 필요", { timeout: 10_000 });
  await presence(sessionToken, ["calendar_busy", "contact_selected"]);
  await expect(calendar.getByRole("button", { name: "물어보기" })).toBeVisible({ timeout: 10_000 });
  expect(await deviceQueryFlag()).toBe("available");
  expect(asked).toContain("/api/personal-connections/device/discovery");
  await page.waitForRequest(/\/api\/personal-connections\/device\/discovery$/, { timeout: 7_000 });
  await calendar.getByRole("button", { name: "물어보기" }).click({ timeout: 10_000 });
  await expect(calendar).toContainText("휴대폰에서 확인 중");
  const { requests } = await pendingOnPhone(sessionToken);
  const start = String(requests[0]?.scope.start);
  const at = (hours: number) =>
    new Date(new Date(start).getTime() + hours * 3_600_000).toISOString();
  await reply(sessionToken, "accepted", { busy: [{ start: at(10), end: at(11) }] });
  const answer = page.getByTestId("device-ask-answer-calendar_busy");
  await expect(answer).toContainText("10:00");

  await contact.getByRole("button", { name: "물어보기" }).click();
  await reply(sessionToken, "denied");
  await expect(contact.getByRole("alert")).toHaveText("휴대폰에서 거절했어요.");
  await contact.getByRole("button", { name: "물어보기" }).click();
  await expect(contact.getByRole("alert")).toHaveCount(0);
  await reply(sessionToken, "accepted", {
    contact: { displayName: "김하늘", phone: "010-0000-0000" },
  });
  await expect(page.getByTestId("device-ask-answer-contact_selected")).toContainText("김하늘");

  const chat = async (botId = bot.botId) =>
    JSON.stringify(
      (
        await api<{ items: unknown[] }>(
          "GET",
          `/bots/${encodeURIComponent(botId)}/messages?limit=50`,
        )
      ).items,
    );
  expect(await chat()).not.toContain("휴대폰에서 받은");
  await expect(answer).toContainText("AI 회사로 전달되고 대화 기록에 남아요.");
  await answer.getByRole("button", { name: "이 대화에 넣기" }).click();
  await expect(answer).toContainText("대화에 넣었어요.");
  await expect(answer.getByRole("button", { name: "이 대화에 넣기" })).toHaveCount(0);
  const sent = await chat();
  expect(sent.split("휴대폰에서 받은 일정이에요.")).toHaveLength(2);
  expect(sent).toContain("10:00");
  expect(sent).not.toContain("김하늘");
  expect(sent).not.toContain("010-0000-0000");
  await expect(async () => expect((await chat()).split(BOT_REPLY)).toHaveLength(2)).toPass({
    timeout: 20_000,
  });

  await page.setViewportSize({ width: 390, height: 844 });
  expect(await ask.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await page.setViewportSize({ width: 1440, height: 900 });

  const late = page.getByTestId("device-ask-answer-contact_selected");
  await expect(late.getByRole("button", { name: "이 대화에 넣기" })).toBeVisible();
  expect(allowed).toHaveLength(2);
  await Promise.all(
    allowed.map((permission) =>
      api("PUT", "/personal-connections/device-permission", { ...permission, allow: false }),
    ),
  );
  await late.getByRole("button", { name: "이 대화에 넣기" }).click();
  await expect(contact).toContainText("이 답은 더 넣을 수 없어서 지웠어요.");
  await expect(late).toHaveCount(0);
  expect(await chat()).not.toContain("김하늘");
  await calendar.getByRole("button", { name: "켜기" }).click({ timeout: 10_000 });
  await contact.getByRole("button", { name: "켜기" }).click({ timeout: 10_000 });
  await presence(sessionToken, ["calendar_busy", "contact_selected"]);

  await contact.getByRole("button", { name: "물어보기" }).click({ timeout: 10_000 });
  await pendingOnPhone(sessionToken);
  await contact.getByRole("button", { name: "그만 물어보기" }).click();
  await expect(async () => {
    const left = await api<Pending>(
      "GET",
      "/personal-connections/device/pending",
      undefined,
      sessionToken,
    );
    expect(left.requests).toHaveLength(0);
  }).toPass({ timeout: 10_000 });

  await page.goto(`${server.url}/settings/network`);
  await expect(page.getByTestId("device-discovery-check")).toBeVisible();
  await openAsk(page);
  await expect(calendar.getByRole("button", { name: "물어보기" })).toBeVisible();
  await expect(answer).toHaveCount(0);
  await calendar.getByRole("button", { name: "끄기" }).click();
  await expect(calendar.getByRole("button", { name: "켜기" })).toBeVisible();
  await contact.getByRole("button", { name: "끄기" }).click();
  await expect(contact.getByRole("button", { name: "켜기" })).toBeVisible();
  await expect(page.getByTestId("device-ask-prepare")).toHaveCount(0);
  await expect(ask.getByRole("button", { name: "물어보기" })).toHaveCount(0);
  expect(await deviceQueryFlag()).toBe("unavailable");
  await expect(
    page.waitForRequest(/\/api\/personal-connections\/device\/(discovery|query)$/, {
      timeout: 7_000,
    }),
  ).rejects.toThrow();

  const { bot: unknown } = await api<{ bot: { botId: string } }>("POST", "/bots", {
    displayName: "기억 모름",
    slug: "unknown-memory",
    role: "engineer",
    agentHarness: "agy",
    model: "offline-model",
    writeMode: "workspace_write",
  });
  await openAsk(page);
  await page.getByTestId("device-ask-bot").click();
  await page.getByRole("option", { name: "기억 모름" }).click();
  await calendar.getByRole("button", { name: "켜기" }).click();
  await presence(sessionToken, ["calendar_busy", "contact_selected"]);
  await calendar.getByRole("button", { name: "물어보기" }).click({ timeout: 10_000 });
  await reply(sessionToken, "accepted", { busy: [{ start: at(10), end: at(11) }] });
  await answer.getByRole("button", { name: "이 대화에 넣기" }).click();
  await expect(answer.getByRole("alert")).toContainText("따로 기억하지 않게 막을 수 있는지");
  expect(await chat(unknown.botId)).not.toContain("휴대폰에서 받은");
});
