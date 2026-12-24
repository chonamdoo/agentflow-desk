import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

interface Registered {
  id: string;
  displayName: string;
  setupLabel: string;
  loginCommand: string;
}

const shot = async (page: Page, name: string) => {
  if (!process.env.SHOTS) return;
  await page.evaluate(() => Promise.allSettled(document.getAnimations().map((a) => a.finished)));
  await page.screenshot({ path: join(process.env.SHOTS, `${name}.png`) });
};

test("setup and the connector catalog follow the provider list of a real server", async ({
  page,
}) => {
  const server = await startE2eServer();
  const headers = { authorization: `Bearer ${server.token}` };
  try {
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.request.patch(`${server.url}/api/settings`, {
      headers,
      data: { appearance: { language: "ko" } },
    });
    const snapshot = await (
      await page.request.get(`${server.url}/api/snapshot`, { headers })
    ).json();
    const registry: Registered[] = snapshot.providers;
    const ids = registry.map(({ id }) => id);
    expect(ids.length).toBeGreaterThan(0);

    await page.goto(server.launchUrl);
    await expect(page.getByText("연결·채널", { exact: true }).first()).toBeVisible();
    await page.goto(`${server.url}/setup`);
    const list = page.getByTestId("setup-checklist");
    for (const { id, loginCommand } of registry) {
      const row = list.locator(`[data-check="${id}"]`);
      await expect(row).toBeVisible();
      await expect(row.getByText("구독 CLI", { exact: true })).toHaveCount(loginCommand ? 1 : 0);
    }
    const order = await list
      .locator("[data-check]")
      .evaluateAll((rows) => rows.map((row) => row.getAttribute("data-check")));
    expect(order.filter((id) => id && ids.includes(id))).toEqual(ids);
    await shot(page, "1-setup");

    const openCatalog = async () => {
      await page.goto(`${server.url}/channels`);
      await page.getByTestId("channels-tab-catalog").click();
    };
    await openCatalog();
    for (const id of ids) {
      await page.getByTestId("catalog-mcp-preset-btn-remote-https").click();
      const select = page.getByTestId("catalog-mcp-provider-select");
      await expect(select.locator("option")).toHaveText(ids);
      await select.selectOption(id);
      await page.getByTestId("catalog-mcp-name-input").fill(`slot-${id}`);
      await page.getByTestId("catalog-mcp-url-input").fill("https://mcp.example.com/mcp");
      await shot(page, `2-catalog-${id}`);
      await page.getByTestId("catalog-mcp-save-btn").click();
      await expect(page.getByTestId(`catalog-mcp-row-slot-${id}`)).toBeVisible();
    }
    await openCatalog();
    for (const id of ids) {
      await expect(page.getByTestId(`catalog-mcp-row-slot-${id}`)).toBeVisible();
    }
    const saved = await (
      await page.request.get(`${server.url}/api/agent-config/mcp`, { headers })
    ).json();
    const entries: { provider: string; name: string }[] = saved.servers ?? saved;
    for (const id of ids) {
      expect(entries.find((entry) => entry.name === `slot-${id}`)?.provider).toBe(id);
    }
    await page.getByTestId(`catalog-mcp-row-slot-${ids.at(-1)}`).scrollIntoViewIfNeeded();
    await shot(page, "3-catalog-saved");
  } finally {
    await server.stop();
  }
});
