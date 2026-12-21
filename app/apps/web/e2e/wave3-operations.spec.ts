import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("real server CL-27l probe-all, sync-cli, local QA sessions/devices, and personal actions", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);

    await page.goto(server.launchUrl);

    await page.goto(`${server.url}/settings/providers`);
    const probeResponse = page.waitForResponse(
      (r) =>
        r.url().includes("/api/provider-accounts/probe-all") && r.request().method() === "POST",
    );
    await page.getByTestId("probe-all-provider-accounts-btn").click();
    const probeRes = await probeResponse;
    expect(probeRes.ok(), await probeRes.text()).toBe(true);
    await expect(page.getByTestId("probe-all-provider-accounts-summary")).toBeVisible();

    await page.goto(`${server.url}/agents`);
    const syncResponse = page.waitForResponse(
      (r) => r.url().includes("/api/agent-config/sync-cli") && r.request().method() === "POST",
    );
    await page.getByTestId("agent-config-sync-cli-btn").click();
    await page.getByTestId("agent-config-sync-cli-confirm-btn").click();
    const syncRes = await syncResponse;
    expect([200, 400]).toContain(syncRes.status());

    const qaSessions = await page.request.get(`${server.url}/api/qa/browser/sessions`, { headers });
    expect(qaSessions.ok(), await qaSessions.text()).toBe(true);
    const qaSessionsBody = (await qaSessions.json()) as {
      browserAvailable: boolean;
      sessions: unknown[];
    };
    expect(typeof qaSessionsBody.browserAvailable).toBe("boolean");
    expect(Array.isArray(qaSessionsBody.sessions)).toBe(true);

    const qaDevices = await page.request.get(`${server.url}/api/qa/mobile/devices`, { headers });
    expect(qaDevices.ok(), await qaDevices.text()).toBe(true);
    const qaDevicesBody = (await qaDevices.json()) as { devices: unknown[] };
    expect(Array.isArray(qaDevicesBody.devices)).toBe(true);

    await page.goto(`${server.url}/channels`);
    await expect(page.getByTestId("personal-manager")).toBeVisible();
    await expect(
      page
        .getByTestId("personal-actions-panel")
        .or(page.getByTestId("personal-actions-unavailable")),
    ).toBeVisible();
  } finally {
    await server.stop();
  }
});
