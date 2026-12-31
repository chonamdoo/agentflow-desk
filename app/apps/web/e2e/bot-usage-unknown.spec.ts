import { expect, test } from "@playwright/test";
import { startProxiedServer } from "./support/proxied-server";

test("bot usage shows a dash when the server sends none and keeps a real zero", async ({
  page,
}) => {
  test.setTimeout(60_000);
  const server = await startProxiedServer({});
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
      const answer = page.waitForResponse(
        (response) =>
          response.request().method() === "GET" &&
          new URL(response.url()).pathname === "/api/bots/usage",
      );
      await page.goto(`${server.url}/bots/usage`);
      const detail = await answer;
      expect(detail.ok()).toBe(true);
      const { usageSummary } = await detail.json();
      await page.getByTestId("ambient-actions").click();
      await page.getByTestId("toggle-inspector-btn").click();
      const panel = page.getByTestId("inspector-disclosure-usage");
      await panel.locator("summary").click();
      return { panel, usageSummary };
    };
    const unknown = await openUsage();
    expect(unknown.usageSummary).toBeUndefined();
    await expect(unknown.panel.getByText("—", { exact: true })).toHaveCount(3);
    await expect(unknown.panel).not.toContainText("0.00");

    for (const [usageSummary, cost, tokens] of [
      [{ tokens24h: 0, costUsd24h: 0 }, "$0.00", "0"],
      [{ tokens24h: 4200 }, "—", "4200"],
      [{ costUsd24h: 0.25 }, "$0.25", "—"],
      [{ tokens24h: 4200, costUsd24h: 0.25 }, "$0.25", "4200"],
    ] as const) {
      const restoreUsage = server.onPageRequest("/api/bots/usage", async (ctx) => {
        const { status, headers, json } = await ctx.forward();
        return { status, headers, json: { ...json<object>(), usageSummary } };
      });
      const known = await openUsage();
      expect(known.usageSummary).toEqual(usageSummary);
      await expect(known.panel.getByText(cost, { exact: true })).toHaveCount(2);
      await expect(known.panel.getByText(tokens, { exact: true })).toHaveCount(1);
      restoreUsage();
    }
  } finally {
    await server.stop();
  }
});
