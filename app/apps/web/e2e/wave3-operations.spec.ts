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

    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = (await created.json()) as { project: { id: string } };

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

    await page.goto(`${server.url}/projects/${project.id}`);
    const qaTab = page.getByRole("tab", { name: /QA/i }).first();
    if (await qaTab.isVisible()) {
      await qaTab.click();
      await expect(page.getByTestId("qa-local-sessions-panel")).toBeVisible();
    }

    const qaSessions = await page.request.get(`${server.url}/api/qa/browser/sessions`, { headers });
    expect(qaSessions.ok(), await qaSessions.text()).toBe(true);
    const qaDevices = await page.request.get(`${server.url}/api/qa/mobile/devices`, { headers });
    expect(qaDevices.ok(), await qaDevices.text()).toBe(true);

    await page.goto(`${server.url}/channels`);
    await expect(page.getByTestId("personal-manager")).toBeVisible();
  } finally {
    await server.stop();
  }
});
