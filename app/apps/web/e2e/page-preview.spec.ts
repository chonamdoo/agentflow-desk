import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

for (const width of [390, 1440]) {
  test(`Stored page previews with and without columns and revocation at ${width}`, async ({
    page,
  }, testInfo) => {
    const server = await startE2eServer({ env: withClaudeDiscovery });
    try {
      const api = async (path: string, data: object, method = "POST") => {
        const res = await page.request.fetch(`${server.url}/api/${path}`, {
          method,
          data,
          headers: { authorization: `Bearer ${server.token}` },
        });
        expect(res.ok(), `${path}: ${res.status()}`).toBe(true);
        return res.json();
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
      const id = "preview-bot";
      await api("bots", {
        botId: id,
        slug: id,
        displayName: id,
        role: "writer",
        agentHarness: "claude",
        model: discoveredModel,
        instructionsMd: "Brief replies.",
      });
      const pages = `bots/${id}/pages`;
      const html =
        "<section><h2>Live metrics</h2><p>Seven completed</p><a href='/unwanted'>Reference</a><img src='/unwanted'><script>fetch('/unwanted')</script></section>";
      const blocks = [
        { kind: "Callout", tone: "info", title: "Delivery", body: "Five confirmed" },
        {
          kind: "DataTable",
          columns: [{ key: "count", label: "Total orders", dataType: "number" }],
        },
      ];
      const empty = "아직 표시할 내용이 없습니다.";
      const samples = [
        { sourceKind: "page_blocks_v1", title: "Block report", blocks, expected: "Five confirmed" },
        {
          sourceKind: "html_subset",
          title: "HTML report",
          content: html,
          expected: "Seven completed",
        },
        { sourceKind: "page_blocks_v1", title: "No blocks", blocks: [], expected: empty },
        { sourceKind: "html_subset", title: "No HTML", content: "", expected: empty },
      ];
      const records = [];
      for (const { expected, ...body } of samples) {
        const { pageId } = await api(pages, body);
        records.push({ pageId, expected, ...body });
      }
      const errors: string[] = [];
      page.on("pageerror", (err) => errors.push(err.message));
      page.on("request", (req) => {
        if (
          req.url().includes("/unwanted") ||
          (req.url().includes("/api/bots/") && req.method() !== "GET")
        )
          errors.push(`${req.method()} unexpected activity`);
      });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/bots`);
      const viewer = page.getByTestId("bot-pages-viewer");
      const close = page.getByTestId("close-page-viewer-btn");
      for (const pass of [0, 1]) {
        if (pass) await page.reload();
        for (const item of records) {
          await page.getByTestId(`library-row-${item.pageId}`).getByText(item.title).click();
          await expect(viewer).toContainText(item.expected);
          if (item.blocks?.length) await expect(viewer).toContainText("Total orders");
          if (item.content) {
            await expect(viewer).toContainText("Reference");
            await expect(viewer.locator("script,a,img,iframe")).toHaveCount(0);
          }
          if (!pass && item.expected !== empty)
            await viewer.screenshot({
              path: testInfo.outputPath(`${item.sourceKind}.png`),
              animations: "disabled",
            });
          await close.click();
          await expect(viewer).toHaveCount(0);
        }
      }
      for (const item of records.slice(0, 2)) {
        const row = page.getByTestId(`library-row-${item.pageId}`);
        await row.getByText(item.title).click();
        await expect(viewer).toContainText(item.expected);
        await api(`${pages}/${item.pageId}/revoke`, {});
        await expect(viewer).toHaveCount(0);
        const response = await page.request.get(
          `${server.url}/api/${pages}/${item.pageId}/bundle`,
          { headers: { authorization: `Bearer ${server.token}` } },
        );
        expect(response.status()).toBe(410);
      }
      expect(errors).toEqual([]);
    } finally {
      await server.stop();
    }
  });
}
