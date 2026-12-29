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

  const snapshotRes = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api/snapshot`, {
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
  });
  expect(snapshotRes.ok()).toBe(true);
  const snapshot = (await snapshotRes.json()) as {
    capabilities?: { items?: Record<string, { state?: string }> };
  };
  expect(snapshot.capabilities?.items?.["remote.encrypted"]?.state).not.toBe("available");

  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  const hostRow = page.getByTestId("host-location-row").first();
  await expect(hostRow).toBeVisible();
  await hostRow.click();

  const popover = page.getByTestId("host-switcher-popover");
  await expect(popover).toBeVisible();
  await expect(popover.getByTestId("host-switcher-remote-work-open")).toHaveCount(0);
  expect(remoteWorkRequests).toEqual([]);

  await popover.getByTestId("host-switcher-manage").click();
  await expect(page).toHaveURL(/\/channels/);
  expect(remoteWorkRequests).toEqual([]);
});
