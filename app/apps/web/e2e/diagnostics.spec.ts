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

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/providers`);

    await expect(page.getByTestId("settings-diagnostics-active-env")).toBeVisible();
    await expect(page.getByTestId("diagnostics-redacted-notice")).toBeVisible();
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
    const runnerRes = await page.request.get(`${server.url}/runner/status`, { headers });
    expect(runnerRes.ok()).toBe(true);
    const runnerPayload = (await runnerRes.json()) as { runners: unknown[] };
    expect(Array.isArray(runnerPayload.runners)).toBe(true);
  } finally {
    await server.stop();
  }
});
