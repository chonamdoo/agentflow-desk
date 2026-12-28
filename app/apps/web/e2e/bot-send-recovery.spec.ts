import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import type { ProxyHttpHook } from "./support/loopback-proxy";
import {
  LOST_CONNECTION,
  type PageTraffic,
  proxyPageTraffic,
  startProxiedServer,
} from "./support/proxied-server";

const MESSAGES_A = "/api/bots/bot-a/messages";

async function startWithBots(page: Page) {
  const server = await startProxiedServer({
    env: (base, env) => {
      const script = join(base, "answer.mjs");
      writeFileSync(
        script,
        `import { readFileSync } from "node:fs";
const input = process.argv.slice(2).join(" ") + readFileSync(0, "utf8");
const ask = [...input.matchAll(/MSG-([A-Z0-9-]+)/g)].at(-1)?.[1] ?? "OK";
process.stdout.write(JSON.stringify({
  type: "result",
  subtype: "success",
  session_id: "s",
  result: "REPLY-" + ask,
  usage: { input_tokens: 100, output_tokens: 20 },
}) + "\\n");
`,
      );
      const bin = join(base, "af-bin", "send-recovery-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return { ...withClaudeDiscovery(base, env), AFDESK_TEST_PROVIDER_BIN: bin };
    },
  });
  const call = async (method: string, path: string, data?: object) => {
    const response = await page.request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    expect(response.ok(), `${method} ${path} ${response.status()}`).toBe(true);
    return response.json();
  };
  const rows = async (botId: string): Promise<{ role: string; content: string }[]> =>
    (await call("GET", `/bots/${botId}/messages`)).messages;
  await page.goto(server.launchUrl);
  await call("POST", "/setup/complete", {});
  await call("PATCH", "/settings", {
    providers: {
      allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
    },
  });
  for (const botId of ["bot-a", "bot-b"]) {
    await call("POST", "/bots", {
      botId,
      slug: botId,
      displayName: botId,
      role: "assistant",
      agentHarness: "claude",
      model: discoveredModel,
    });
  }
  return {
    server,
    call,
    sentTexts: async (botId: string) =>
      (await rows(botId)).filter((row) => row.role === "user").map((row) => row.content),
    expectReply: (botId: string, text: string) =>
      expect
        .poll(async () => (await rows(botId)).at(-1)?.content ?? "", { timeout: 15_000 })
        .toContain(text),
  };
}

const composer = (page: Page) => ({
  input: page.getByTestId("bot-run-prompt-input"),
  submit: page.getByTestId("bot-run-submit-btn"),
  stop: page.getByTestId("bot-run-stop-btn"),
  error: page.getByTestId("bots-dispatch-error"),
  files: page.getByTestId("bot-run-form").getByText("note.txt"),
});

const openBot = async (page: Page, botId: string) => {
  await page.locator(`a[href="/bots/${botId}"]`).click();
  await expect(page).toHaveURL(new RegExp(`/bots/${botId}$`));
};

const sendResponse = (page: Page, botId: string) =>
  page.waitForResponse(
    (res) =>
      res.request().method() === "POST" &&
      new URL(res.url()).pathname === `/api/bots/${botId}/messages`,
  );

function holdSends(server: PageTraffic, answers: readonly ProxyHttpHook[]) {
  const holds = answers.map(() => ({
    seen: Promise.withResolvers<void>(),
    release: Promise.withResolvers<void>(),
  }));
  const clientMessageIds: string[] = [];
  const stopHolding = server.onPageRequest(MESSAGES_A, async (ctx) => {
    if (ctx.method !== "POST") return undefined;
    const { clientMessageId } = await ctx.readJson<{ clientMessageId: string }>();
    const index = clientMessageIds.length;
    clientMessageIds.push(clientMessageId);
    const answer = answers[index];
    const hold = holds[index];
    if (!answer || !hold) return undefined;
    hold.seen.resolve();
    await hold.release.promise;
    return answer(ctx);
  });
  return {
    clientMessageIds,
    seen: (index: number) => holds[index]?.seen.promise,
    release: (index: number) => holds[index]?.release.resolve(),
    releaseAll: () => {
      stopHolding();
      for (const hold of holds) hold.release.resolve();
    },
  };
}

const refuse: ProxyHttpHook = () => ({
  status: 500,
  json: { error: { code: "send_refused", message: "refused by host" } },
});

test("a refused send gives back text and attachment without a stop, and an accepted send clears them once", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const { server, sentTexts, expectReply } = await startWithBots(page);
  const accept: ProxyHttpHook = () => undefined;
  const sends = holdSends(server, [refuse, accept, accept]);
  const stops: string[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    const changesState = request.method() === "PATCH" && pathname === "/api/bots/bot-a";
    if (pathname.endsWith("/stop") || changesState) stops.push(pathname);
  });
  try {
    await page.goto(`${server.url}/bots/bot-a`);
    const { input, submit, stop, error, files } = composer(page);
    await page.getByTestId("bot-attach-input").setInputFiles({
      name: "note.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("send recovery fixture"),
    });
    await expect(files).toBeVisible();
    await input.fill("MSG-DRAFT");
    await submit.click();
    await sends.seen(0);
    await expect(input).toBeDisabled();
    await expectComposerValue(input, "");
    await stop.click();
    await expect(stop).toBeDisabled();

    await openBot(page, "bot-b");
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "");
    await expect(files).toHaveCount(0);
    await expect(error).toHaveCount(0);
    const sendB = sendResponse(page, "bot-b");
    await input.fill("MSG-BOT-B-OK");
    await submit.click();
    expect((await sendB).status()).toBe(201);
    await expectReply("bot-b", "REPLY-BOT-B-OK");

    await openBot(page, "bot-a");
    await expect(input).toBeDisabled();
    await expect(page.getByTestId("bot-chat-working-card")).toBeVisible();
    await openBot(page, "bot-b");
    await expect(input).toBeEnabled();

    const refused = sendResponse(page, "bot-a");
    sends.release(0);
    expect((await refused).status()).toBe(500);
    await expect(error).toHaveCount(0);
    await expectComposerValue(input, "");

    await openBot(page, "bot-a");
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "MSG-DRAFT");
    await expect(files).toBeVisible();
    await expect(error).toContainText("refused by host");
    expect(await sentTexts("bot-a")).toEqual([]);

    const accepted = sendResponse(page, "bot-a");
    await submit.click();
    await sends.seen(1);
    await expect(input).toBeDisabled();
    await openBot(page, "bot-b");
    sends.release(1);
    expect((await accepted).status()).toBe(201);
    await openBot(page, "bot-a");
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "");
    await expect(files).toHaveCount(0);
    await expect(error).toHaveCount(0);
    await expectReply("bot-a", "REPLY-DRAFT");
    expect(await sentTexts("bot-a")).toHaveLength(1);
    expect(sends.clientMessageIds).toHaveLength(2);
    expect(stops).toEqual([]);

    await input.fill("MSG-STOP-AFTER-RETURN");
    await submit.click();
    await sends.seen(2);
    await openBot(page, "bot-b");
    await openBot(page, "bot-a");
    await expect(stop).toBeEnabled();
    await stop.click();
    await expect(stop).toBeDisabled();
    sends.release(2);
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "");
    expect(stops).not.toContain("/api/bots/bot-a");
  } finally {
    sends.releaseAll();
    await server.stop();
  }
});

test("a send with no answer gives the text back at the time limit and its retry is not stored twice", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const { server, sentTexts } = await startWithBots(page);
  const stored = Promise.withResolvers<void>();
  const never = Promise.withResolvers<void>();
  const sends = holdSends(server, [
    async (ctx) => {
      expect((await ctx.forward()).status).toBe(201);
      stored.resolve();
      await never.promise;
      return LOST_CONNECTION;
    },
  ]);
  try {
    await page.clock.install();
    await page.goto(`${server.url}/bots/bot-a`);
    const { input, submit, error } = composer(page);
    await input.fill("MSG-TIMEOUT-DRAFT");
    await submit.click();
    sends.release(0);
    await stored.promise;
    await expect(input).toBeDisabled();
    await openBot(page, "bot-b");
    await expect(input).toBeEnabled();

    await page.clock.fastForward(61_000);
    await expect(error).toHaveCount(0);
    await openBot(page, "bot-a");
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "MSG-TIMEOUT-DRAFT");
    await expect(error).toContainText("Send bot message timed out");

    const retry = sendResponse(page, "bot-a");
    await submit.click();
    const response = await retry;
    expect(response.status()).toBe(200);
    expect(await response.json()).toMatchObject({ duplicate: true });
    expect(sends.clientMessageIds).toHaveLength(2);
    expect(sends.clientMessageIds[1]).toBe(sends.clientMessageIds[0]);
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "");
    await expect(error).toHaveCount(0);
    expect(await sentTexts("bot-a")).toEqual(["MSG-TIMEOUT-DRAFT"]);
  } finally {
    never.resolve();
    sends.releaseAll();
    await server.stop();
  }
});

test("a reload during a send leaves no lock and no second copy of the text", async ({ page }) => {
  test.setTimeout(90_000);
  const { server, sentTexts, expectReply } = await startWithBots(page);
  const stored = Promise.withResolvers<void>();
  const never = Promise.withResolvers<void>();
  const sends = holdSends(server, [
    async (ctx) => {
      expect((await ctx.forward()).status).toBe(201);
      stored.resolve();
      await never.promise;
      return LOST_CONNECTION;
    },
  ]);
  try {
    await page.goto(`${server.url}/bots/bot-a`);
    const { input, submit, error } = composer(page);
    await input.fill("MSG-RELOAD");
    await submit.click();
    sends.release(0);
    await stored.promise;
    await expect(input).toBeDisabled();

    await page.reload();
    await expect(input).toBeEnabled();
    await expectComposerValue(input, "");
    await expect(error).toHaveCount(0);
    await expectReply("bot-a", "REPLY-RELOAD");
    expect(await sentTexts("bot-a")).toEqual(["MSG-RELOAD"]);

    const next = sendResponse(page, "bot-a");
    await input.fill("MSG-AFTER-RELOAD");
    await submit.click();
    expect((await next).status()).toBe(201);
    await expectReply("bot-a", "REPLY-AFTER-RELOAD");
    expect(await sentTexts("bot-a")).toEqual(["MSG-RELOAD", "MSG-AFTER-RELOAD"]);
  } finally {
    never.resolve();
    sends.releaseAll();
    await server.stop();
  }
});

test("a send refused after its device was signed out reaches no other user", async ({
  page,
  browser,
}) => {
  test.setTimeout(90_000);
  const { server, call } = await startWithBots(page);
  const contexts: BrowserContext[] = [];
  const devices = await proxyPageTraffic(`http://127.0.0.1:${new URL(server.directUrl).port}`);
  const pair = async (deviceName: string) => {
    const scope = "mobile:standard";
    const { code, environmentId } = await call("POST", "/network/mobile-pair", {
      scope,
      allowLoopback: true,
    });
    const exchange = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: { code, deviceName, scope, env: environmentId },
    });
    expect(exchange.ok(), await exchange.text()).toBe(true);
    const session = await exchange.json();
    const context = await browser.newContext({
      extraHTTPHeaders: { authorization: `Bearer ${session.sessionToken}` },
    });
    contexts.push(context);
    const devicePage = await context.newPage();
    expect(session.boundHost).toBe(`127.0.0.1:${new URL(server.directUrl).port}`);
    await devicePage.goto(`${devices.proxy.url}/bots/bot-a`);
    return { devicePage, sessionId: String(session.sessionId) };
  };
  try {
    const lost = await pair("Lost");
    const kept = await pair("Kept");
    const sends = holdSends(devices, [refuse]);
    const before = composer(lost.devicePage);
    await before.input.fill("MSG-PRIVATE");
    await before.submit.click();
    await sends.seen(0);
    await expect(before.input).toBeDisabled();

    const other = composer(kept.devicePage);
    await expect(other.input).toBeEnabled();
    await expectComposerValue(other.input, "");
    await other.input.fill("MSG-KEPT");

    await call("DELETE", `/network/devices/${encodeURIComponent(lost.sessionId)}`);
    await expect(lost.devicePage.getByTestId("unauthorized")).toBeVisible({ timeout: 15_000 });
    const refused = sendResponse(lost.devicePage, "bot-a");
    sends.release(0);
    expect((await refused).status()).toBe(500);
    await expect(before.input).toHaveCount(0);
    await expect(lost.devicePage.getByText("MSG-PRIVATE")).toHaveCount(0);
    await expect(lost.devicePage.getByText("refused by host")).toHaveCount(0);

    await expectComposerValue(other.input, "MSG-KEPT");
    await expect(other.error).toHaveCount(0);
    const keptSend = sendResponse(kept.devicePage, "bot-a");
    await other.submit.click();
    expect((await keptSend).status()).toBe(201);
    sends.releaseAll();
  } finally {
    for (const context of contexts) await context.close();
    await devices.proxy.close();
    await server.stop();
  }
});
