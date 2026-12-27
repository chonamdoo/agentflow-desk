import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("real server keeps /api/health paused while WS is open and bounds boot snapshot fetches", async ({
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

    let bootSnapshotCalls = 0;
    let idleHealthCalls = 0;
    let idleSnapshotCalls = 0;
    let measuring = false;
    page.on("request", (req) => {
      const pathname = new URL(req.url()).pathname;
      if (!measuring) {
        if (pathname === "/api/snapshot") bootSnapshotCalls += 1;
        return;
      }
      if (pathname === "/api/health") idleHealthCalls += 1;
      if (pathname === "/api/snapshot") idleSnapshotCalls += 1;
    });

    await page.goto(server.launchUrl);
    await expect.poll(() => wsHelloReceived).toBe(true);
    expect(bootSnapshotCalls).toBeGreaterThanOrEqual(1);
    expect(bootSnapshotCalls).toBeLessThanOrEqual(2);

    measuring = true;
    await page.waitForTimeout(6_000);
    measuring = false;

    expect(idleHealthCalls).toBe(0);
    expect(idleSnapshotCalls).toBe(0);
  } finally {
    await server.stop();
  }
});
