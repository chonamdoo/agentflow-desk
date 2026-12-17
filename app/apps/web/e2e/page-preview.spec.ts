import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";
import { captureLayout, layoutSizes } from "./support/web-layout";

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
          items: [
            { id: "pass", label: "통과율", value: 98.4, unit: "%" },
            { id: "orders", label: "주문 수", value: 12, unit: "건" },
            { id: "latency", label: "평균 응답", value: 142, unit: "ms" },
          ],
        },
        {
          kind: "Callout",
          tone: "info",
          title: "배포 전 확인 메모",
          body: "세션 만료 검사 기준 변경",
        },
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
      const dashboardColumns = [
        { key: "page", label: "페이지 ID", dataType: "string" },
        { key: "format", label: "형식", dataType: "string" },
        { key: "state", label: "검증 상태", dataType: "string" },
        { key: "expiry", label: "만료 정책", dataType: "string" },
      ];
      const dashboardTitle = "주간 릴리즈 현황 대시보드";
      const empty = "아직 표시할 내용이 없습니다.";
      const samples = [
        {
          sourceKind: "page_blocks_v1",
          title: "주문 현황",
          blocks,
          dataSnapshot,
          expected: "세션 만료 검사 기준 변경",
        },
        {
          sourceKind: "html_subset",
          title: "HTML report",
          content: html,
          expected: "Seven completed",
        },
        {
          sourceKind: "page_blocks_v1",
          title: dashboardTitle,
          blocks: [
            {
              kind: "KpiGrid",
              title: "핵심 지표 요약",
              items: [
                { id: "pass", label: "통과율", value: 98.4, unit: "%" },
                { id: "failed", label: "실패 건", value: 2, unit: "건" },
                { id: "response", label: "평균 응답", value: 142, unit: "ms" },
              ],
            },
            {
              kind: "Callout",
              tone: "info",
              title: "배포 전 확인 메모",
              body: "세션 만료 검사 기준 변경\nHTTP Date 헤더와 단조 시계(performance.now) 중 큰 경과값을 사용해 절전 복귀 즉시 만료 페이지를 숨깁니다.",
            },
            {
              kind: "SlideDeck",
              title: "주요 변경 슬라이드",
              slides: [
                {
                  id: "clock",
                  heading: "이중 시계 로컬 만료 판정",
                  body: "10초 네트워크 폴링을 제거하고 표시 중일 때만 최대 15초 로컬 재평가 타이머를 실행합니다.",
                  caption: "캡션 · hidden 시 타이머·리스너 0건",
                },
              ],
            },
            {
              kind: "SvgChart",
              title: "일별 회귀 통과 추이",
              chartType: "bar",
              points: ["월", "화", "수", "목", "금"].map((label, i) => ({
                label,
                value: [84, 89, 93, 96, 98][i],
              })),
            },
            { kind: "DataTable", title: "저장 번들 형식 대조표", columns: dashboardColumns },
          ],
          dataSnapshot: {
            columns: dashboardColumns,
            rows: [
              {
                page: "page-release-01",
                format: "page_blocks_v1",
                state: "SHA-256 일치",
                expiry: "HTTP Date + 단조 시계",
              },
              {
                page: "page-summary-02",
                format: "html_subset",
                state: "무속성 불활성 투영",
                expiry: "철회 시 410 즉시 차단",
              },
            ],
          },
          expected: "일별 회귀 통과 추이",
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
            await viewer.getByRole("button", { name: "검색 및 정렬" }).click();
            await expect(full.getByRole("cell")).toHaveText(["부산", "0", "서울", "12"]);
            await viewer.getByLabel("표에서 검색").fill("서울");
            await expect(preview.getByRole("cell")).toHaveText(["서울", "12"]);
            await expect(full).toHaveCount(0);
          } else if (item.title === dashboardTitle) {
            const stored = viewer.getByTestId("stored-page-content");
            const chart = stored.getByRole("img", { name: "일별 회귀 통과 추이" });
            await expect(chart).toBeVisible();
            const baseline = Number(await chart.locator("line").getAttribute("y1"));
            const bars = await chart.locator("rect").evaluateAll((nodes) =>
              nodes.map((n) => ({
                height: Number(n.getAttribute("height")),
                y: Number(n.getAttribute("y")),
              })),
            );
            expect(bars).toHaveLength(5);
            let previous = 0;
            for (const bar of bars) {
              expect(bar.y + bar.height).toBeCloseTo(baseline);
              expect(bar.height).toBeGreaterThan(previous);
              previous = bar.height;
            }
            await expect(stored.getByRole("listitem")).toHaveText([
              "월: 84",
              "화: 89",
              "수: 93",
              "목: 96",
              "금: 98",
            ]);
            if (!pass) {
              for (const [screenWidth, height] of layoutSizes(width)) {
                for (const theme of ["light", "dark"] as const) {
                  await page.setViewportSize({ width: screenWidth, height });
                  await page.emulateMedia({ colorScheme: theme });
                  await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
                  await viewer.evaluate((el) =>
                    el.scrollIntoView({ block: "start", behavior: "instant" }),
                  );
                  await captureLayout(viewer, testInfo, `viewer-${screenWidth}-${theme}`);
                  const responseTime = stored.getByText("142ms", { exact: true });
                  expect(
                    await responseTime.evaluate((el) => {
                      const range = document.createRange();
                      range.selectNodeContents(el);
                      return new Set(Array.from(range.getClientRects(), (rect) => rect.top)).size;
                    }),
                  ).toBe(1);
                  const [firstCard, nextCard] = await stored
                    .locator("section")
                    .evaluateAll((nodes) =>
                      nodes.map((node) => node.getBoundingClientRect().toJSON()),
                    );
                  if (screenWidth >= 1280) {
                    expect(nextCard.top).toBe(firstCard.top);
                    expect(nextCard.left - firstCard.right).toBeCloseTo(12);
                  } else {
                    expect(nextCard.left).toBe(firstCard.left);
                    expect(nextCard.top - firstCard.bottom).toBeCloseTo(12);
                  }
                  await chart.evaluate((el) =>
                    el.scrollIntoView({ block: "center", behavior: "instant" }),
                  );
                  await expect(chart).toBeInViewport({ ratio: 1 });
                  expect(await stored.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
                  await page.screenshot({
                    path: testInfo.outputPath(`viewport-${screenWidth}-${theme}.png`),
                    animations: "disabled",
                  });
                  await page.setViewportSize({ width: screenWidth, height: 1600 });
                  await viewer.evaluate((el) =>
                    el.scrollIntoView({ block: "center", behavior: "instant" }),
                  );
                  await viewer.screenshot({
                    path: testInfo.outputPath(`blocks-${screenWidth}-${theme}.png`),
                    animations: "disabled",
                  });
                }
                await page.setViewportSize({ width, height: 900 });
              }
            }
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
            const signedBars = await chart
              .locator("rect")
              .evaluateAll((bars) => bars.map((b) => b.getBoundingClientRect()));
            expect(signedBars[3]?.y).toBeCloseTo(signedBars[2]?.y ?? 0, 1);
            expect(signedBars[3]?.bottom).toBeGreaterThan(signedBars[2]?.y ?? 0);
            await expect(chart.locator("rect")).toHaveCount(5);
            await expect(viewer.getByRole("table")).toHaveCount(1);
            await expect(table.getByRole("cell")).toHaveText(["부산", "0", "서울", "12"]);
            const toggle = viewer.getByRole("button", { name: "검색 및 정렬" });
            await expect(toggle).toHaveAttribute("aria-expanded", "false");
            await toggle.press("Enter");
            await expect(viewer.getByText("2건 중 2건 표시")).toBeVisible();
            await viewer.getByRole("button", { name: "오름차순" }).click();
            await expect(table.getByRole("cell")).toHaveText(["서울", "12", "부산", "0"]);
            await viewer.getByLabel("표에서 검색").fill("서울");
            await expect(table.getByRole("cell")).toHaveText(["서울", "12"]);
            await viewer.getByLabel("표에서 검색").clear();
            expect(await stored.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
          }
          if (item.content && item.expected !== empty) {
            await expect(viewer).toContainText("Reference");
            await expect(viewer.locator("script,a,img,iframe")).toHaveCount(0);
          }
          await expect(viewer).not.toContainText("hidden()");
          if (
            !pass &&
            item.expected !== empty &&
            item.title !== "Limited report" &&
            item.title !== dashboardTitle
          ) {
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
