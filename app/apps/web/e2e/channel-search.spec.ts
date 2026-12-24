import { expect, test } from "@playwright/test";
import { LOST_CONNECTION, startProxiedServer } from "./support/proxied-server";

test.use({
  launchOptions: { args: ["--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1"] },
});

test("Slack channel search opens existing management without installing or modifying a connector", async ({
  page,
}, info) => {
  const server = await startProxiedServer({ pinPath: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    expect(
      (await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} })).ok(),
    ).toBe(true);
    const writes: string[] = [];
    server.onPageRequest(/^\/api\/.*(connectors|channels|mcp|marketplace)/, (ctx) => {
      if (ctx.method === "GET") return undefined;
      writes.push(`${ctx.method} ${ctx.pathname}`);
      return LOST_CONNECTION;
    });
    await page.goto(server.launchUrl);
    for (const [theme, width, height] of [
      ["light", 1280, 800],
      ["dark", 360, 740],
    ] as const) {
      expect(
        (
          await page.request.patch(`${server.url}/api/settings`, {
            headers,
            data: { appearance: { language: "ko", theme } },
          })
        ).ok(),
      ).toBe(true);
      await page.setViewportSize({ width, height });
      for (const entry of ["agents", "channels"]) {
        await page.goto(`${server.url}/${entry}${entry === "agents" ? "?tab=mcp" : ""}`);
        if (entry === "channels") await page.getByTestId("channels-tab-catalog").click();
        const input = page.getByTestId("mcp-marketplace-search");
        await input.fill(entry === "agents" ? "Slack" : "슬랙".normalize("NFD"));
        const manage = page.getByRole("button", { name: "연결 관리 열기" });
        await expect(manage).toBeVisible();
        await expect(page.getByTestId("mcp-card-slack")).toBeVisible();
        await page.getByTestId("mcp-catalog-grid").scrollIntoViewIfNeeded();
        await page.screenshot({
          path: info.outputPath(`${entry}-${theme}-search.png`),
          animations: "disabled",
        });
        await manage.click();
        await expect(page).toHaveURL(`${server.url}/channels`);
        await expect(page.getByTestId("channels-tab-connectors")).toHaveAttribute(
          "aria-current",
          "page",
        );
        const target = page.getByTestId("connector-card-slack");
        await expect(target).toBeVisible();
        await target.scrollIntoViewIfNeeded();
        await page.screenshot({
          path: info.outputPath(`${entry}-${theme}-management.png`),
          animations: "disabled",
        });
        expect(writes).toEqual([]);
      }
    }
    expect(
      (
        await page.request.patch(`${server.url}/api/settings`, {
          headers,
          data: { appearance: { language: "en" } },
        })
      ).ok(),
    ).toBe(true);
    server.onPageRequest("/api/mcp-marketplace/catalog", () => ({
      status: 503,
      json: { error: "Unavailable" },
    }));
    await page.goto(`${server.url}/agents?tab=mcp`);
    await page.getByTestId("mcp-marketplace-search").fill("Slack");
    await expect(page.getByTestId("mcp-marketplace-catalog-error")).toBeVisible();
    await expect(page.getByRole("heading", { name: "Slack channel", exact: true })).toBeVisible();
    await expect(page.getByText("Check connection status and settings in Channels.")).toBeVisible();
    await expect(page.getByTestId("mcp-card-slack")).toHaveCount(0);
    await page.getByRole("button", { name: "Manage channels", exact: true }).click();
    await expect(page.getByTestId("connector-card-slack")).toBeVisible();
    expect(writes).toEqual([]);
  } finally {
    await server.stop();
  }
});
