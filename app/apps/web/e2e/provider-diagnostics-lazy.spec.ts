import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("provider diagnostics ask the server only after a person opens them", async ({ page }) => {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    const asked: string[] = [];
    page.on("request", (request) => {
      const { pathname } = new URL(request.url());
      if (/\/(provider-accounts\/active-env|providers\/contracts)$/.test(pathname))
        asked.push(pathname);
    });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);
    const open = page.getByTestId("provider-diagnostics-expand");
    await expect(open).toBeVisible();
    await page.waitForLoadState("networkidle");
    expect(asked).toEqual([]);

    await open.click();
    await expect(page.getByTestId("settings-diagnostics-active-env")).toBeVisible();
    await expect.poll(() => new Set(asked).size).toBe(2);
    await expect(open).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
