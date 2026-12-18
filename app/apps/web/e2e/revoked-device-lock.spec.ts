import { type APIRequestContext, type Browser, expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

type Server = Awaited<ReturnType<typeof startE2eServer>>;

async function pairDevice(
  browser: Browser,
  request: APIRequestContext,
  server: Server,
  deviceName: string,
) {
  const owner = { authorization: `Bearer ${server.token}` };
  const scope = "mobile:standard";
  const pairing = await request.post(`${server.url}/api/network/mobile-pair`, {
    headers: owner,
    data: { scope, allowLoopback: true },
  });
  expect(pairing.ok(), await pairing.text()).toBe(true);
  const { code, environmentId } = await pairing.json();
  const exchange = await request.post(`${server.url}/api/auth/pair/exchange`, {
    data: { code, deviceName, scope, env: environmentId },
  });
  expect(exchange.ok(), await exchange.text()).toBe(true);
  const { sessionId, sessionToken, boundHost } = await exchange.json();
  const context = await browser.newContext({
    extraHTTPHeaders: { authorization: `Bearer ${sessionToken}` },
  });
  const page = await context.newPage();
  await page.goto(`http://${boundHost}/bots/alpha`);
  await expect(page.getByTestId("bot-run-prompt-input")).toBeVisible();
  const revoke = async () => {
    const response = await request.delete(
      `${server.url}/api/network/devices/${encodeURIComponent(sessionId)}`,
      { headers: owner },
    );
    expect(await response.json()).toMatchObject({ revoked: true });
  };
  return { page, context, revoke };
}

async function startWithBots(request: APIRequestContext) {
  const server = await startE2eServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  await request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
  for (const botId of ["alpha", "beta"]) {
    const response = await request.post(`${server.url}/api/bots`, {
      headers,
      data: { botId, slug: botId, displayName: botId, role: "editor" },
    });
    expect(response.ok(), await response.text()).toBe(true);
  }
  return server;
}

const locked = (page: Page) => page.getByTestId("unauthorized");

test("a revoked device locks on its own while another device keeps working", async ({
  browser,
  request,
}) => {
  const server = await startWithBots(request);
  try {
    const lost = await pairDevice(browser, request, server, "Lost");
    const kept = await pairDevice(browser, request, server, "Kept");
    await lost.page.getByTestId("bot-run-prompt-input").fill("unsent text");
    const checks: number[] = [];
    lost.page.on("response", (response) => {
      if (response.url().endsWith("/api/host/status")) checks.push(response.status());
    });
    await lost.revoke();
    await expect(locked(lost.page)).toBeVisible({ timeout: 10_000 });
    await expect(lost.page.getByText("alpha")).toHaveCount(0);
    await expect(lost.page.getByText("unsent text")).toHaveCount(0);

    await kept.page.locator('a[href="/bots/beta"]').first().click();
    const composer = kept.page.getByTestId("bot-run-prompt-input");
    await composer.fill("still works");
    const sent = kept.page.waitForResponse((response) =>
      response.url().endsWith("/api/bots/beta/messages"),
    );
    await composer.press("Enter");
    expect((await sent).status()).toBe(201);
    await expect(locked(kept.page)).toHaveCount(0);
    expect(checks).toEqual([401]);
    await lost.context.close();
    await kept.context.close();
  } finally {
    await server.stop();
  }
});

test("a server that is down does not lock the page", async ({ browser, request }) => {
  const server = await startWithBots(request);
  let stopped = false;
  try {
    const { page, context } = await pairDevice(browser, request, server, "Phone");
    const refused: string[] = [];
    page.on("websocket", (socket) => {
      socket.on("close", () => refused.push(socket.url()));
    });
    await page.getByTestId("bot-run-prompt-input").fill("unsent text");
    await server.stop();
    stopped = true;
    await expect.poll(() => refused.length, { timeout: 15_000 }).toBeGreaterThan(2);
    await expect(locked(page)).toHaveCount(0);
    await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("unsent text");
    await context.close();
  } finally {
    if (!stopped) await server.stop();
  }
});
