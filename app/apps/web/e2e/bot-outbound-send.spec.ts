import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { type Browser, expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

type Reply = "ok" | "refused" | "timeout";

const REPLIES: Record<Reply, string> = {
  ok: String.raw`printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{"ok":true,"ts":"1.1"}\n200'`,
  refused: String.raw`printf 'HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{"ok":false,"error":"channel_not_found"}\n200'`,
  timeout: "exit 28",
};

async function startMessenger(page: Page, harness = "acme-local") {
  let folder = "";
  const server = await startE2eServer({
    pinPath: true,
    env: (base, env) => {
      folder = join(base, "fake-messenger");
      mkdirSync(folder);
      return { ...env, PATH: `${folder}${delimiter}${env.PATH}` };
    },
  });
  const log = join(folder, "sent.log");
  const reply = (kind: Reply) =>
    writeFileSync(
      join(folder, "curl"),
      `#!/bin/sh\n{ cat; echo "== end"; } >> '${log}'\n${REPLIES[kind]}\n`,
      { mode: 0o755 },
    );
  reply("ok");
  const headers = { authorization: `Bearer ${server.token}` };
  const api = async (method: string, path: string, data: object) => {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers,
      data,
    });
    expect(response.ok(), `${path} ${await response.text()}`).toBe(true);
    return response.json();
  };
  await api("POST", "/setup/complete", {});
  const connector = {
    id: "team-slack",
    kind: "slack",
    label: "Team Slack",
    accountLabel: "Team",
    apiBaseUrl: "https://192.88.99.1/api",
    secrets: { botToken: "synthetic-e2e-token" },
    persistenceMode: "memory_only",
  };
  const signIn = () => api("POST", "/connectors", connector);
  await signIn();
  const { bot } = (await api("POST", "/bots", {
    slug: "replier",
    displayName: "Replier",
    role: "Answers messages",
    agentHarness: harness,
  })) as { bot: { botId: string } };
  const bind = (mode: string) =>
    api("PUT", `/connectors/bots/${bot.botId}/bindings/team-slack`, {
      mode,
      ownerOnlyChat: true,
      allowedChannels: ["C_TEAM"],
    });
  await bind("send_with_approval");
  return {
    server,
    botId: bot.botId,
    bind,
    reply,
    signIn,
    sent: () =>
      existsSync(log)
        ? readFileSync(log, "utf8")
            .split("== end\n")
            .filter((request) => request.includes("/chat.postMessage"))
        : [],
    ask: (text: string) =>
      api("POST", "/connectors/team-slack/send-request", {
        botId: bot.botId,
        runId: `run-${text}`,
        preview: {
          connectorId: "team-slack",
          kind: "slack",
          accountLabel: "Team",
          recipientsOrTarget: ["C_TEAM"],
          bodyPreview: text,
        },
      }) as Promise<{ approvalId: string }>,
  };
}

async function openBot(page: Page, server: E2eServer, botId: string) {
  await page.goto(server.launchUrl);
  await page.waitForURL((url) => !url.searchParams.has("token"));
  await page.goto(`${server.url}/bots/${botId}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
}

const cardOf = (page: Page, text: string) =>
  page.getByTestId("bot-inline-approvals").getByRole("article").filter({ hasText: text });

for (const harness of ["claude", "codex", "agy", "acme-local"]) {
  test(`one approval sends one message for a ${harness} bot`, async ({ page }) => {
    const { server, botId, ask, sent } = await startMessenger(page, harness);
    try {
      await ask("hello-team");
      await openBot(page, server, botId);
      expect(sent()).toHaveLength(0);
      await cardOf(page, "hello-team").getByRole("button", { name: "Approve" }).click();
      await expect(
        page.getByText(/Slack의 C_TEAM에 보냈어요|Sent to C_TEAM on Slack/),
      ).toBeVisible();
      await expect(cardOf(page, "hello-team")).toHaveCount(0);
      expect(sent()).toHaveLength(1);
      expect(sent()[0]).toContain("hello-team");
      await page.reload();
      await expect(page.getByTestId("bot-thread-view")).toBeVisible();
      await expect(cardOf(page, "hello-team")).toHaveCount(0);
      expect(sent()).toHaveLength(1);
    } finally {
      await server.stop();
    }
  });
}

test("a double click sends once and a rejection sends nothing", async ({ page }) => {
  const { server, botId, ask, sent } = await startMessenger(page);
  try {
    await ask("pressed-twice");
    await ask("turned-down");
    await openBot(page, server, botId);
    await cardOf(page, "pressed-twice").getByRole("button", { name: "Approve" }).dblclick();
    await expect(cardOf(page, "pressed-twice")).toHaveCount(0);
    await expect(page.getByTestId("bots-dispatch-error")).toHaveCount(0);
    await cardOf(page, "turned-down").getByRole("button", { name: "Deny" }).click();
    await expect(cardOf(page, "turned-down")).toHaveCount(0);
    await page.reload();
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();
    await expect(cardOf(page, "turned-down")).toHaveCount(0);
    expect(sent()).toHaveLength(1);
    expect(sent()[0]).toContain("pressed-twice");
  } finally {
    await server.stop();
  }
});

test("a message that did not go out is never shown as sent", async ({ page }) => {
  const { server, botId, ask, bind, reply, sent } = await startMessenger(page);
  const alert = page.getByTestId("bots-dispatch-error");
  try {
    await ask("refused-by-slack");
    await ask("lost-on-the-way");
    await ask("no-longer-allowed");
    await openBot(page, server, botId);
    const approve = (text: string) =>
      cardOf(page, text).getByRole("button", { name: "Approve" }).click();

    reply("refused");
    await approve("refused-by-slack");
    await expect(alert).toContainText(/메시지를 보내지 못했고|was not sent/);
    await expect(cardOf(page, "refused-by-slack")).toHaveCount(0);

    reply("timeout");
    await approve("lost-on-the-way");
    await expect(alert).toContainText(/나갔는지 확인하지 못했어요|Could not confirm/);
    await expect(cardOf(page, "lost-on-the-way")).toHaveCount(0);
    expect(sent()).toHaveLength(2);

    await bind("read_only");
    await approve("no-longer-allowed");
    await expect(alert).toContainText(/메시지를 보내지 못했고|was not sent/);
    await expect(cardOf(page, "no-longer-allowed")).toHaveCount(0);
    expect(sent()).toHaveLength(2);
  } finally {
    await server.stop();
  }
});

test("a message held back by a missing sign-in goes out after the sign-in is back", async ({
  page,
}) => {
  const { server, botId, ask, signIn, sent } = await startMessenger(page);
  const alert = page.getByTestId("bots-dispatch-error");
  try {
    await ask("fixed-later");
    await ask("dropped-later");
    await server.restart();
    await openBot(page, server, botId);
    for (const text of ["fixed-later", "dropped-later"]) {
      await cardOf(page, text).getByRole("button", { name: "Approve" }).click();
      await expect(alert).toContainText(/아직 보내지 않았어요|Not sent yet/);
    }
    await page.reload();
    await expect(cardOf(page, "fixed-later")).toHaveCount(1);
    expect(sent()).toHaveLength(0);

    await signIn();
    await cardOf(page, "fixed-later").getByRole("button", { name: "Approve" }).click();
    await expect(cardOf(page, "fixed-later")).toHaveCount(0);
    await cardOf(page, "dropped-later").getByRole("button", { name: "Deny" }).click();
    await expect(cardOf(page, "dropped-later")).toHaveCount(0);
    await expect(alert).toHaveCount(0);
    expect(sent()).toHaveLength(1);
    expect(sent()[0]).toContain("fixed-later");
  } finally {
    await server.stop();
  }
});

async function openAsReader(browser: Browser, page: Page, server: E2eServer) {
  const headers = { authorization: `Bearer ${server.token}` };
  const pair = await page.request.post(`${server.url}/api/network/mobile-pair`, {
    headers,
    data: { scope: "mobile:readonly", allowLoopback: true },
  });
  const { code } = (await pair.json()) as { code: string };
  const exchange = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
    headers,
    data: { code, deviceName: "Reader", scope: "mobile:readonly" },
  });
  const { boundHost, sessionToken } = (await exchange.json()) as {
    boundHost: string;
    sessionToken: string;
  };
  const context = await browser.newContext({
    extraHTTPHeaders: { authorization: `Bearer ${sessionToken}` },
  });
  return { context, origin: `http://${boundHost}` };
}

test("a view-only device cannot send", async ({ page, browser }) => {
  const { server, botId, ask, sent } = await startMessenger(page);
  try {
    await ask("look-only");
    const { context, origin } = await openAsReader(browser, page, server);
    try {
      const reader = await context.newPage();
      await reader.goto(`${origin}/bots/${botId}`);
      const approve = cardOf(reader, "look-only").getByRole("button", { name: "Approve" });
      await approve.click();
      await expect(reader.getByTestId("bots-dispatch-error")).toContainText("보기만 권한");
      await expect(approve).toBeDisabled();
      await expect(cardOf(reader, "look-only")).toHaveCount(1);
      expect(sent()).toHaveLength(0);
    } finally {
      await context.close();
    }
  } finally {
    await server.stop();
  }
});
