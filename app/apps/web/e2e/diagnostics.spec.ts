import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("diagnostics panels load active-env summary, provider contracts, and /runner/status without leaking raw env", async ({
  page,
}) => {
  const secretMarker = "E2E_SECRET_AGY_HOME_MARKER_99182";
  const server = await startE2eServer({
    env: (_base, env) => ({
      ...env,
      AGY_HOME: `/tmp/${secretMarker}`,
    }),
  });
  try {
    const consoleMessages: string[] = [];
    page.on("console", (msg) => consoleMessages.push(msg.text()));

    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBe(true);

    const rawActiveEnvRes = await page.request.get(
      `${server.url}/api/provider-accounts/active-env?provider=agy`,
      { headers },
    );
    expect(rawActiveEnvRes.ok()).toBe(true);
    const rawActiveEnv = (await rawActiveEnvRes.json()) as { agyHome: string | null };
    expect(rawActiveEnv.agyHome).toContain(secretMarker);

    await page.goto(server.launchUrl);
    const asked: string[] = [];
    page.on("request", (request) => {
      const { pathname } = new URL(request.url());
      if (/\/(provider-accounts\/active-env|providers\/contracts)$/.test(pathname))
        asked.push(pathname);
    });
    await page.goto(`${server.url}/settings/providers`);
    const open = page.getByTestId("provider-diagnostics-expand");
    await expect(open).toBeVisible();
    await page.waitForLoadState("networkidle");
    expect(asked).toEqual([]);
    await open.click();

    await expect(page.getByTestId("settings-diagnostics-active-env")).toBeVisible();
    await expect(page.getByTestId("diagnostics-redacted-notice")).toBeVisible();
    await expect(page.getByTestId("active-env-home")).toBeVisible();
    await expect(page.getByTestId("settings-diagnostics-contracts")).toBeVisible();
    await expect(page.getByTestId("diagnostics-default-skill-transport")).toContainText("host");

    const bodyText = (await page.locator("body").textContent()) ?? "";
    expect(bodyText).not.toContain(secretMarker);

    const storageDump = await page.evaluate(() =>
      JSON.stringify({
        local: Object.entries(localStorage),
        session: Object.entries(sessionStorage),
      }),
    );
    expect(storageDump).not.toContain(secretMarker);
    expect(consoleMessages.join("\n")).not.toContain(secretMarker);

    await page.goto(`${server.url}/settings/updates`);
    await expect(page.getByTestId("settings-diagnostics-runners")).toBeVisible();
    await expect(page.getByTestId("runner-live-status")).toBeVisible();
    await expect(page.getByTestId("diagnostics-runners-error")).toHaveCount(0);
    const runnerUiRendered = page
      .getByTestId("diagnostics-runners-list")
      .or(page.getByTestId("diagnostics-runners-empty"));
    await expect(runnerUiRendered).toBeVisible();
  } finally {
    await server.stop();
  }
});
