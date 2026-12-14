import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("Stored page viewer renders loading status with cancel control while real server bundle fetch is in flight and settles cleanly", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ env: withClaudeDiscovery });
  const errors: string[] = [];
  page.on("pageerror", (err) => errors.push(err.message));

  try {
    const api = async <T>(path: string, data: object, method = "POST"): Promise<T> => {
      const res = await page.request.fetch(`${server.url}/api/${path}`, {
        method,
        data,
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(res.ok(), `${path}: ${res.status()}`).toBe(true);
      return (await res.json()) as T;
    };

    await api("setup/complete", {});
    await api(
      "settings",
      {
        providers: {
          allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
        },
      },
      "PATCH",
    );

    const botId = "loading-preview-bot";
    await api("bots", {
      botId,
      slug: botId,
      displayName: botId,
      role: "writer",
      agentHarness: "claude",
      model: discoveredModel,
      instructionsMd: "Brief replies.",
    });

    const created = await api<{ pageId: string }>(`bots/${botId}/pages`, {
      sourceKind: "page_blocks_v1",
      title: "Loading check report",
      blocks: [{ kind: "Callout", tone: "info", title: "Delivery", body: "Five confirmed" }],
    });
    const pageId = created.pageId;
    expect(pageId).toBeTruthy();

    const pendingReleases: Array<() => void> = [];
    await page.route(`**/api/bots/${botId}/pages/${pageId}/bundle`, async (route) => {
      await new Promise<void>((resolve) => {
        pendingReleases.push(resolve);
      });
      await route.continue();
    });

    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });

    const row = page.getByTestId(`library-row-${pageId}`);
    const loadingCard = page.getByTestId("stored-page-loading");
    const closeBtn = page.getByTestId("close-page-viewer-btn");
    const viewer = page.getByTestId("bot-pages-viewer");
    await expect(row).toBeVisible();

    await row.getByText("Loading check report").click();
    await expect(loadingCard).toBeVisible();
    await expect(loadingCard).toHaveAttribute("role", "status");
    await expect(loadingCard).toContainText("페이지를 불러오는 중...");
    await expect(closeBtn).toBeVisible();
    await expect(viewer).toHaveCount(0);

    await closeBtn.click();
    await expect(loadingCard).toHaveCount(0);
    await expect(viewer).toHaveCount(0);
    expect(pendingReleases.length).toBeGreaterThanOrEqual(1);
    pendingReleases.shift()?.();
    await page.waitForTimeout(400);
    await expect(loadingCard).toHaveCount(0);
    await expect(viewer).toHaveCount(0);

    await row.getByText("Loading check report").click();
    await expect(loadingCard).toBeVisible();
    await expect(viewer).toHaveCount(0);
    expect(pendingReleases.length).toBeGreaterThanOrEqual(1);
    pendingReleases.shift()?.();

    await expect(viewer).toBeVisible();
    await expect(viewer).toContainText("Five confirmed");
    await expect(loadingCard).toHaveCount(0);
    await closeBtn.click();
    await expect(viewer).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await server.stop();
  }
});
