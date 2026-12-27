import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("real server keeps /api/health paused while WS is open and avoids duplicate idle snapshot fetches", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    let wsHelloReceived = false;
    page.on("websocket", (ws) => {
      const url = new URL(ws.url());
      if (url.pathname !== "/ws" || url.searchParams.has("ticket")) return;
      ws.on("framereceived", (frame) => {
        if (typeof frame.payload === "string" && frame.payload.includes('"type":"hello"')) {
          wsHelloReceived = true;
        }
      });
    });

    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    let healthCalls = 0;
    let snapshotCalls = 0;
    let measuring = false;
    page.on("request", (req) => {
      if (!measuring) return;
      const pathname = new URL(req.url()).pathname;
      if (pathname === "/api/health") healthCalls += 1;
      if (pathname === "/api/snapshot") snapshotCalls += 1;
    });

    await page.goto(server.launchUrl);
    await expect.poll(() => wsHelloReceived).toBe(true);

    measuring = true;
    await page.waitForTimeout(12_000);
    measuring = false;

    expect(healthCalls).toBe(0);
    expect(snapshotCalls).toBe(0);
  } finally {
    await server.stop();
  }
});
