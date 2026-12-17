import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

for (const width of [320, 390, 1440]) {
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
          appearance: { theme: "system" },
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
      const columns = [
        { key: "region", label: "지역", dataType: "string" },
        { key: "count", label: "Total orders", dataType: "number" },
      ];
      const dataSnapshot = {
        columns,
        rows: [
          { region: "서울", count: 12 },
          { region: "부산", count: 0 },
        ],
      };
      const blocks = [
        {
          kind: "KpiGrid",
          title: "핵심 지표 요약",
          items: [{ id: "orders", label: "주문 수", value: 12, unit: "건" }],
        },
        { kind: "Callout", tone: "info", title: "Delivery", body: "Five confirmed" },
        {
          kind: "SlideDeck",
          title: "주요 변경",
          slides: [{ id: "change", heading: "배포 일정", body: "금요일 점검" }],
        },
        {
          kind: "SvgChart",
          title: "일별 주문 추이",
          chartType: "bar",
          points: [
            { label: "월", value: 2 },
            { label: "화", value: 8 },
            { label: "수", value: 0 },
            { label: "목", value: -4 },
            { label: "금", value: 6 },
          ],
        },
        { kind: "DataTable", title: "지역별 주문", columns },
        {
          kind: "TabsCssOnly",
          tabs: [{ id: "summary", label: "집계 기준", body: "확정 주문만 포함" }],
        },
      ];
      const empty = "아직 표시할 내용이 없습니다.";
      const samples = [
        {
          sourceKind: "page_blocks_v1",
          title: "Block report",
          blocks,
          dataSnapshot,
          expected: "Five confirmed",
        },
        {
          sourceKind: "html_subset",
          title: "HTML report",
          content: html,
          expected: "Seven completed",
        },
        {
          sourceKind: "page_blocks_v1",
          title: "Limited report",
          blocks: [{ kind: "DataTable", title: "일부 주문", columns, maxPreviewRows: 1 }],
          dataSnapshot,
          expected: "일부 주문",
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
          if (item.title === "Limited report") {
            const preview = viewer.getByRole("table", { name: "일부 주문" });
            const full = viewer.getByRole("table", { name: item.title });
            await expect(preview.getByRole("cell")).toHaveText(["부산", "0"]);
            await expect(full.getByRole("cell")).toHaveText(["부산", "0", "서울", "12"]);
            await viewer.getByLabel("Filter rows").fill("서울");
            await expect(preview.getByRole("cell")).toHaveText(["서울", "12"]);
            await expect(full).toHaveCount(0);
          } else if (item.blocks?.length) {
            const stored = viewer.getByTestId("stored-page-content");
            await expect(stored).toContainText("Total orders");
            await expect(stored).toContainText("금요일 점검");
            await expect(stored).toContainText("주문 수");
            await stored.getByText("집계 기준").click();
            await expect(stored.getByText("확정 주문만 포함")).toBeVisible();
            const chart = stored.getByRole("img", { name: "일별 주문 추이" });
            const table = stored.getByRole("table", { name: "지역별 주문" });
            await expect(chart).toBeVisible();
            await expect(table).toBeVisible();
            if (!pass) {
              for (const theme of ["light", "dark"] as const) {
                await page.emulateMedia({ colorScheme: theme });
                await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
                await chart.evaluate((el) =>
                  el.scrollIntoView({ block: "center", behavior: "instant" }),
                );
                await expect(chart).toBeInViewport({ ratio: 1 });
                expect(await stored.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
                await page.screenshot({
                  path: testInfo.outputPath(`viewport-${width}-${theme}.png`),
                  animations: "disabled",
                });
                await page.setViewportSize({ width, height: 1600 });
                await viewer.evaluate((el) =>
                  el.scrollIntoView({ block: "center", behavior: "instant" }),
                );
                await viewer.screenshot({
                  path: testInfo.outputPath(`blocks-${width}-${theme}.png`),
                  animations: "disabled",
                });
                await page.setViewportSize({ width, height: 900 });
              }
            }
            await expect(chart.locator("rect")).toHaveCount(5);
            await expect(viewer.getByRole("table")).toHaveCount(1);
            await expect(table.getByRole("cell")).toHaveText(["부산", "0", "서울", "12"]);
            await viewer.getByRole("button", { name: "Sort: ASC" }).click();
            await expect(table.getByRole("cell")).toHaveText(["서울", "12", "부산", "0"]);
            await viewer.getByLabel("Filter rows").fill("서울");
            await expect(table.getByRole("cell")).toHaveText(["서울", "12"]);
            await viewer.getByLabel("Filter rows").clear();
            expect(await stored.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
          }
          if (item.content && item.expected !== empty) {
            await expect(viewer).toContainText("Reference");
            await expect(viewer.locator("script,a,img,iframe")).toHaveCount(0);
          }
          await expect(viewer).not.toContainText("hidden()");
          if (!pass && item.expected !== empty && item.title !== "Limited report") {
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
