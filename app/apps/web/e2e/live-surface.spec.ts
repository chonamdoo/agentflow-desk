import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("live-surface REST, ticket scope isolation, and mobile:readonly 403 enforcement against real server", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const projRes = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(projRes.ok(), await projRes.text()).toBe(true);
    const { project } = await projRes.json();

    const sessRes = await page.request.post(`${server.url}/api/sessions`, {
      headers,
      data: {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "Live surface E2E",
      },
    });
    expect(sessRes.ok(), await sessRes.text()).toBe(true);
    const sessJson = (await sessRes.json()) as { sessionId?: string; session?: { id: string } };
    const sessionId = sessJson.sessionId ?? sessJson.session?.id ?? "";
    expect(sessionId).toBeTruthy();

    const initialList = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(initialList.status()).toBe(200);
    expect((await initialList.json()).surfaces).toEqual([]);

    const createdRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      {
        headers,
        data: { kind: "android", targetId: "avd-pixel-e2e", viewerMode: "expanded", maxFps: 15 },
      },
    );
    expect(createdRes.status(), await createdRes.text()).toBe(201);
    const surface = (await createdRes.json()) as { surfaceId: string; canControl: boolean };
    expect(surface.surfaceId).toBeTruthy();
    expect(surface.canControl).toBe(true);

    const ticketRes = await page.request.post(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers },
    );
    expect(ticketRes.status(), await ticketRes.text()).toBe(200);
    const ticket = (await ticketRes.json()) as { ticketScope: string; canControl: boolean };
    expect(ticket.ticketScope).toBe("live_surface");
    expect(ticket.canControl).toBe(true);

    const pairRes = await page.request.post(`${server.url}/api/network/mobile-pair`, {
      headers,
      data: { scope: "mobile:readonly", allowLoopback: true },
    });
    expect(pairRes.status(), await pairRes.text()).toBe(200);
    const pair = (await pairRes.json()) as { code: string; environmentId: string };
    const exRes = await page.request.post(`${server.url}/api/auth/pair/exchange`, {
      data: {
        code: pair.code,
        deviceName: "RO Live Surface",
        platform: "ios",
        env: pair.environmentId,
      },
    });
    expect(exRes.status(), await exRes.text()).toBe(200);
    const ex = (await exRes.json()) as { sessionToken: string; boundHost: string };
    const roHeaders = { authorization: `Bearer ${ex.sessionToken}` };
    const roBase = `http://${ex.boundHost}`;

    const roCreate = await page.request.post(
      `${roBase}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers: roHeaders, data: { kind: "chrome" } },
    );
    expect(roCreate.status()).toBe(403);

    const roDelete = await page.request.delete(
      `${roBase}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}`,
      { headers: roHeaders },
    );
    expect(roDelete.status()).toBe(403);

    const roTicket = await page.request.post(
      `${roBase}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers: roHeaders },
    );
    expect(roTicket.status()).toBe(200);
    expect((await roTicket.json()).canControl).toBe(false);

    const secondControllerTicket = await page.request.post(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers },
    );
    expect(secondControllerTicket.status()).toBe(200);
    expect((await secondControllerTicket.json()).canControl).toBe(true);

    const delRes = await page.request.delete(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}`,
      { headers },
    );
    expect(delRes.status()).toBe(200);

    await page.waitForTimeout(3000);
    const afterCloseList = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/live-surfaces`,
      { headers },
    );
    expect(afterCloseList.status()).toBe(200);
    expect((await afterCloseList.json()).surfaces).toEqual([]);

    const staleTicket = await page.request.post(
      `${server.url}/api/live-surfaces/${encodeURIComponent(surface.surfaceId)}/ticket`,
      { headers },
    );
    expect(staleTicket.status()).toBe(404);
  } finally {
    await server.stop();
  }
});
