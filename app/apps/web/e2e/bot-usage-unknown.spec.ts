import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("bot usage shows a dash when the server sends none and keeps a real zero", async ({
  page,
}) => {
  test.setTimeout(60_000);
  const server = await startE2eServer({});
  try {
    const post = async (path: string, data: object) => {
      const response = await page.request.post(`${server.url}/api${path}`, {
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path} ${response.status()}`).toBe(true);
    };
    await page.goto(server.launchUrl);
    await post("/setup/complete", {});
    await post("/bots", { botId: "usage", slug: "usage", displayName: "usage", role: "assistant" });
    const openUsage = async () => {
      await page.goto(`${server.url}/bots/usage`);
      await page.getByTestId("toggle-inspector-btn").click();
      const panel = page.getByTestId("inspector-disclosure-usage");
      await panel.locator("summary").click();
      return panel;
    };
    const summaries: unknown[] = [];
    page.on("response", async (response) => {
      if (!response.url().endsWith("/api/bots/usage")) return;
      summaries.push((await response.json()).usageSummary);
    });
    const unknown = await openUsage();
    await expect.poll(() => summaries.length).toBeGreaterThan(0);
    expect(summaries.every((summary) => summary === undefined)).toBe(true);
    await expect(unknown.getByText("—", { exact: true })).toHaveCount(3);
    await expect(unknown).not.toContainText("0.00");

    for (const [usageSummary, cost, tokens] of [
      [{ tokens24h: 0, costUsd24h: 0 }, "$0.00", "0"],
      [{ tokens24h: 4200 }, "—", "4200"],
      [{ tokens24h: 4200, costUsd24h: 0.25 }, "$0.25", "4200"],
    ] as const) {
      await page.route("**/api/bots/usage", async (route) => {
        const response = await route.fetch();
        const body = await response.json();
        await route.fulfill({ response, json: { ...body, usageSummary } });
      });
      const known = await openUsage();
      await expect(known.getByText(cost, { exact: true })).toHaveCount(2);
      await expect(known.getByText(tokens, { exact: true })).toHaveCount(1);
      await page.unroute("**/api/bots/usage");
    }
  } finally {
    await server.stop();
  }
});
