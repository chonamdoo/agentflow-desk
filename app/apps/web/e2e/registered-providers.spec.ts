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
    await page.getByTestId("sidebar-tools-btn").click();
    await expect(page.getByRole("link", { name: "연결·채널" })).toBeVisible();
    await page.goto(`${server.url}/setup`);
    const list = page.getByTestId("setup-checklist");
    await expect(list.locator('[data-status="checking"]')).toHaveCount(0, { timeout: 60_000 });
    for (const id of ids) {
      await expect(list.locator(`[data-check="${id}"]`)).toBeVisible();
    }
    const rows = await list
      .locator("[data-check]")
      .evaluateAll((els) => els.map((el) => [el.dataset.check ?? "", el.dataset.status ?? ""]));
    const providerRows = rows.filter(([id]) => id && ids.includes(id));
    const statusOrder = [
      "ready",
      "deferred",
      "login",
      "check",
      "failed",
      "broken",
      "missing",
      "unknown",
    ];
    const order = statusOrder.flatMap((status) =>
      ids.filter((id) => providerRows.some(([key, state]) => id === key && state === status)),
    );
    expect(providerRows.map(([id]) => id)).toEqual(order);
    await shot(page, "1-setup");

    const openCatalog = async () => {
      await page.goto(`${server.url}/channels`);
      await page.getByTestId("channels-advanced-toggle").click();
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

test("uses D25-P2 provider descriptors from a real server for SSE MCP and setup SDK checks", async ({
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
    const providers: Array<{
      id: string;
      botBindingHarness?: string;
      capabilities?: { mcpSse?: boolean };
    }> = snapshot.providers;
    expect(providers.length).toBeGreaterThan(0);
    for (const provider of providers) {
      expect(typeof provider.botBindingHarness).toBe("string");
      expect(typeof provider.capabilities?.mcpSse).toBe("boolean");
    }
    const sseIds = providers
      .filter((provider) => provider.capabilities?.mcpSse === true)
      .map((provider) => provider.id);

    const setupStatus = await (
      await page.request.get(`${server.url}/api/setup/status`, { headers })
    ).json();
    const checks: Array<{ id: string; sdkRequired?: boolean }> = setupStatus.checks;
    for (const provider of providers) {
      const check = checks.find((entry) => entry.id === provider.id);
      expect(typeof check?.sdkRequired).toBe("boolean");
    }

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/setup`);
    await expect(page.getByTestId("setup-checklist")).toBeVisible();
    for (const provider of providers) {
      await expect(
        page.getByTestId("setup-checklist").locator(`[data-check="${provider.id}"]`),
      ).toBeVisible();
    }

    await page.goto(`${server.url}/channels`);
    await page.getByTestId("channels-advanced-toggle").click();
    await page.getByTestId("channels-tab-catalog").click();
    await page.getByTestId("catalog-mcp-preset-btn-remote-sse").click();
    const sseSelect = page.getByTestId("catalog-mcp-provider-select");
    await expect(sseSelect.locator("option")).toHaveText(sseIds);
  } finally {
    await server.stop();
  }
});
