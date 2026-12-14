import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

for (const width of [390, 1440]) {
  test(`Stored page previews with and without columns, zero polling, and revocation at ${width}`, async ({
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
        {
          sourceKind: "html_subset",
          title: "Hidden content",
          content: "<section> </section><a><script>hidden()</script></a>",
          expected: empty,
        },
      ];
      const records = [];
      for (const { expected, ...body } of samples) {
        const { pageId } = await api(pages, body);
        records.push({ pageId, expected, ...body });
      }
      const errors: string[] = [];
      let bundleGetCount = 0;
      page.on("pageerror", (err) => errors.push(err.message));
      page.context().on("request", (req) => {
        if (
          req.url().includes("/pages/") &&
          req.url().endsWith("/bundle") &&
          req.method() === "GET"
        ) {
          bundleGetCount += 1;
        }
        if (
          req.url().includes("/unwanted") ||
          (req.url().includes("/api/bots/") && req.method() !== "GET")
        ) {
          errors.push(`${req.method()} unexpected activity`);
        }
      });
      await page.setViewportSize({ width, height: 900 });
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/bots`);
      const viewer = page.getByTestId("bot-pages-viewer");
      const close = page.getByTestId("close-page-viewer-btn");
      const first = records[0];
      if (!first) throw new Error("No stored page available for the offline retry");
      const openFirst = () =>
        page.getByTestId(`library-row-${first.pageId}`).getByText(first.title).click();
      await expect(page.getByTestId(`library-row-${first.pageId}`)).toBeVisible();
      await page.context().setOffline(true);
      try {
        await openFirst();
        await expect(
          page.getByText("Failed to reach AgentFlow server", { exact: true }).first(),
        ).toBeVisible();
        await expect(viewer).toHaveCount(0);
      } finally {
        await page.context().setOffline(false);
      }
      for (const pass of [0, 1]) {
        if (pass) {
          await page.goto("about:blank");
          await server.restart();
          await page.goto(server.launchUrl);
          await page.goto(`${server.url}/bots`);
        }
        for (const item of records) {
          await page.getByTestId(`library-row-${item.pageId}`).getByText(item.title).click();
          await expect(viewer).toContainText(item.expected);
          if (item.blocks?.length) await expect(viewer).toContainText("Total orders");
          if (item.content && item.expected !== empty) {
            await expect(viewer).toContainText("Reference");
            await expect(viewer.locator("script,a,img,iframe")).toHaveCount(0);
          }
          await expect(viewer).not.toContainText("hidden()");
          if (!pass && item.expected !== empty) {
            await viewer.screenshot({
              path: testInfo.outputPath(`${item.sourceKind}.png`),
              animations: "disabled",
            });
          }
          await close.click();
          await expect(viewer).toHaveCount(0);
        }
      }

      await openFirst();
      await expect(viewer).toContainText(first.expected);
      const countAfterOpen = bundleGetCount;
      await page.waitForTimeout(1_500);
      expect(bundleGetCount).toBe(countAfterOpen);
      await close.click();
      await expect(viewer).toHaveCount(0);

      const { code } = await api("network/mobile-pair", {
        scope: "mobile:readonly",
        allowLoopback: true,
      });
      const { boundHost, sessionToken } = await api("auth/pair/exchange", {
        code,
        deviceName: "Reader",
        scope: "mobile:readonly",
      });
      expect(boundHost).toBe(`127.0.0.1:${new URL(server.url).port}`);
      const base = `http://${boundHost}/api/${pages}/${first.pageId}`;
      const headers = { authorization: `Bearer ${sessionToken}` };
      expect((await fetch(`${base}/bundle`, { headers })).status).toBe(200);
      expect((await fetch(`${base}/revoke`, { method: "POST", headers })).status).toBe(403);

      const other = await page.context().newPage();
      other.on("pageerror", (err) => errors.push(`other: ${err.message}`));
      await other.goto(`${server.url}/bots`);
      await Promise.all([
        openFirst(),
        other.getByTestId(`library-row-${first.pageId}`).getByText(first.title).click(),
      ]);
      await expect(other.getByTestId("bot-pages-viewer")).toContainText(first.expected);
      await expect(viewer).toContainText(first.expected);
      await other.close();
      await close.click();

      for (const item of records.slice(0, 2)) {
        const row = page.getByTestId(`library-row-${item.pageId}`);
        await row.getByText(item.title).click();
        await expect(viewer).toContainText(item.expected);
        await api(`${pages}/${item.pageId}/revoke`, {});
        const response = await page.request.get(
          `${server.url}/api/${pages}/${item.pageId}/bundle`,
          { headers: { authorization: `Bearer ${server.token}` } },
        );
        expect(response.status()).toBe(410);
        const denied = page.waitForResponse((r) => r.url() === response.url());
        await row.getByText(item.title).click();
        expect((await denied).status()).toBe(410);
        await expect(viewer).toHaveCount(0);
      }
      expect(errors).toEqual([]);
    } finally {
      await server.stop();
    }
  });
}
