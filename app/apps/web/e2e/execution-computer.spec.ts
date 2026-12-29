import { expect, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

test("keeps remote.encrypted hidden by default and preserves /channels navigation", async ({
  page,
}) => {
  const remoteWorkRequests: string[] = [];
  page.on("request", (req) => {
    if (req.url().includes("/api/remote-work")) {
      remoteWorkRequests.push(`${req.method()} ${req.url()}`);
    }
  });

  const authHeaders = { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` };
  const setupRes = await page.request.post(`${env("CODEDEN_E2E_URL")}/api/setup/complete`, {
    headers: authHeaders,
    data: {},
  });
  expect(setupRes.ok()).toBe(true);

  const snapshotRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/snapshot`, {
    headers: authHeaders,
  });
  expect(snapshotRes.ok()).toBe(true);
  const snapshot = (await snapshotRes.json()) as {
    capabilities?: { items?: Record<string, { state?: string }> };
  };
  expect(snapshot.capabilities?.items?.["remote.encrypted"]?.state).not.toBe("available");

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  const startNewChat = page.getByTestId("first-project-new-chat");
  await expect(startNewChat).toBeVisible();
  await startNewChat.click();
  await expect(page.getByTestId("new-session-projectless-page")).toBeVisible();

  const hostRow = page.getByTestId("host-location-row").first();
  await expect(hostRow).toBeVisible();
  await hostRow.click();

  const popover = page.getByTestId("host-switcher-popover");
  await expect(popover).toBeVisible();
  await expect(popover.getByTestId("host-switcher-remote-work-open")).toHaveCount(0);
  expect(remoteWorkRequests).toEqual([]);

  await popover.getByTestId("host-switcher-manage").click();
  await expect(page).toHaveURL(/\/settings\/connections\?tab=channels/);
  expect(remoteWorkRequests).toEqual([]);
});
