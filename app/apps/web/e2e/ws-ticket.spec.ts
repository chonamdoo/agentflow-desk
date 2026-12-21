import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("ws-ticket probe succeeds once, rejects reuse, and keeps local owner cookie WS intact", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    let primaryWsHellos = 0;
    let primaryWsClosed = false;
    await page.routeWebSocket(
      (url) => url.pathname === "/ws" && !url.searchParams.has("ticket"),
      (socket) => {
        const upstream = socket.connectToServer();
        upstream.onMessage((message) => {
          if (JSON.parse(String(message)).type === "hello") primaryWsHellos += 1;
          socket.send(message);
        });
        socket.onClose(() => {
          primaryWsClosed = true;
        });
      },
    );

    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/updates`);
    await expect(page.getByTestId("settings-diagnostics-ws")).toBeVisible();
    await expect.poll(() => primaryWsHellos).toBeGreaterThan(0);

    await page.getByTestId("diagnostics-ws-probe-btn").click();
    await expect(page.getByTestId("diagnostics-ws-probe-result")).toBeVisible();
    expect(primaryWsClosed).toBe(false);

    const ticketRes = await page.request.post(`${server.url}/api/auth/ws-ticket`, {
      headers,
      data: {},
    });
    expect(ticketRes.ok()).toBe(true);
    const issued = (await ticketRes.json()) as {
      ticket: string;
      expiresInSec: number;
      expiresAt: string;
    };
    expect(issued.expiresInSec).toBe(60);
    expect(issued.ticket.length).toBeGreaterThan(0);

    const probeText = (await page.getByTestId("settings-diagnostics-ws").textContent()) ?? "";
    expect(probeText).not.toContain(issued.ticket);

    const wsReuseOutcome = await page.evaluate(async (ticket) => {
      const wsBase = window.location.origin.replace(/^http/, "ws");
      const connect = () =>
        new Promise<boolean>((resolve) => {
          const ws = new WebSocket(`${wsBase}/ws?ticket=${encodeURIComponent(ticket)}`);
          let opened = false;
          ws.onopen = () => {
            opened = true;
            ws.close();
          };
          ws.onclose = () => resolve(opened);
          ws.onerror = () => resolve(false);
        });
      const first = await connect();
      const second = await connect();
      return { first, second };
    }, issued.ticket);

    expect(wsReuseOutcome.first).toBe(true);
    expect(wsReuseOutcome.second).toBe(false);
    expect(primaryWsClosed).toBe(false);
  } finally {
    await server.stop();
  }
});
