import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

async function api<T>(server: E2eServer, page: Page, method: string, path: string, body?: unknown) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const json = (await res.json().catch(() => null)) as T;
  expect(res.status(), `${method} ${path}: ${JSON.stringify(json)}`).toBeLessThan(300);
  return json;
}

test("Settings Network access renders live GET /api/network status on real af-desk-server", async ({
  page,
}) => {
  const server: E2eServer = await startE2eServer({ useAfStub: true });
  try {
    await page.goto(server.launchUrl);
    await api(server, page, "POST", "/setup/complete", {});

    const rawNetwork = await api<{
      enabled: boolean;
      hasPassword?: boolean;
      listening: string;
      remote: boolean;
    }>(server, page, "GET", "/network");
    expect(rawNetwork.enabled).toBe(false);
    expect(rawNetwork.hasPassword).toBe(false);
    expect(rawNetwork.listening).toBe("loopback");
    expect(rawNetwork.remote).toBe(false);

    await page.goto(`${server.url}/settings/network`);
    await expect(page.getByTestId("network-settings")).toBeVisible();
    await expect(page.getByTestId("network-toggle")).toBeVisible();
    await expect(page.getByTestId("network-toggle")).toBeDisabled();
    await expect(page.getByTestId("network-address").first()).toBeVisible();
  } finally {
    await server.stop();
  }
});
