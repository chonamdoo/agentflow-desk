import {
  type APIRequestContext,
  type Browser,
  type BrowserContext,
  expect,
  type Page,
  test,
} from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { startE2eServer } from "./support/server";

type Server = Awaited<ReturnType<typeof startE2eServer>>;

const composer = (page: Page) => page.getByTestId("bot-run-prompt-input");
const botLinks = (page: Page) => page.locator('a[href^="/bots/"]');

async function pairDevice(
  browser: Browser,
  request: APIRequestContext,
  server: Server,
  deviceName: string,
  contexts: BrowserContext[],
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
  contexts.push(context);
  const page = await context.newPage();
  await page.goto(`http://${boundHost}/bots/alpha`);
  await expect(composer(page)).toBeVisible();
  const revoke = async () => {
    const response = await request.delete(
      `${server.url}/api/network/devices/${encodeURIComponent(sessionId)}`,
      { headers: owner },
    );
    expect(await response.json()).toMatchObject({ revoked: true });
  };
  return { page, revoke };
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
  const contexts: BrowserContext[] = [];
  try {
    const lost = await pairDevice(browser, request, server, "Lost", contexts);
    const kept = await pairDevice(browser, request, server, "Kept", contexts);
    await expect(botLinks(lost.page)).not.toHaveCount(0);
    await composer(lost.page).fill("unsent text");
    const checks: number[] = [];
    let handshakes = 0;
    lost.page.on("response", (response) => {
      if (response.url().endsWith("/api/host/status")) checks.push(response.status());
    });
    lost.page.on("websocket", () => {
      handshakes += 1;
    });
    await lost.revoke();
    await expect(locked(lost.page)).toBeVisible({ timeout: 10_000 });
    await expect(composer(lost.page)).toHaveCount(0);
    await expect(botLinks(lost.page)).toHaveCount(0);
    const handshakesAtLock = handshakes;
    expect(handshakesAtLock).toBeGreaterThan(0);
    await lost.page.waitForTimeout(5_000);
    expect(checks).toEqual([401]);
    expect(handshakes).toBe(handshakesAtLock);

    await kept.page.locator('a[href="/bots/beta"]').first().click();
    await expect(kept.page).toHaveURL(/\/bots\/beta$/);
    await expect(composer(kept.page)).toHaveAttribute("data-placeholder", /^beta/);
    await composer(kept.page).fill("still works");
    const sent = kept.page.waitForResponse(
      (response) =>
        response.request().method() === "POST" &&
        response.url().endsWith("/api/bots/beta/messages"),
    );
    await composer(kept.page).press("Enter");
    expect((await sent).status()).toBe(201);
    await expect(locked(kept.page)).toHaveCount(0);
  } finally {
    for (const context of contexts) await context.close();
    await server.stop();
  }
});

test("a server that is down does not lock the page", async ({ browser, request }) => {
  const server = await startWithBots(request);
  const contexts: BrowserContext[] = [];
  let stopped = false;
  try {
    const { page } = await pairDevice(browser, request, server, "Phone", contexts);
    const refused: string[] = [];
    page.on("websocket", (socket) => {
      socket.on("close", () => refused.push(socket.url()));
    });
    await composer(page).fill("unsent text");
    await server.stop();
    stopped = true;
    await expect.poll(() => refused.length, { timeout: 15_000 }).toBeGreaterThan(2);
    await expect(locked(page)).toHaveCount(0);
    await expectComposerValue(composer(page), "unsent text");
  } finally {
    for (const context of contexts) await context.close();
    if (!stopped) await server.stop();
  }
});
