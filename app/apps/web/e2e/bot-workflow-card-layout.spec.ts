import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const VIEWPORTS = [
  { name: "desktop-1440", width: 1440, height: 900 },
  { name: "mobile-390", width: 390, height: 844 },
  { name: "mobile-360", width: 360, height: 740 },
] as const;

const THEMES = ["light", "dark"] as const;

test("bot panel workflow card keeps workflow names visible without 0px collapse across viewports and themes (#1894)", async ({
  page,
}) => {
  const server = await startE2eServer({ useAfStub: true });
  const pageErrors: string[] = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api`;
    expect((await page.request.post(`${api}/setup/complete`, { headers, data: {} })).ok()).toBe(
      true,
    );

    const botRes = await page.request.post(`${api}/bots`, {
      headers,
      data: { slug: "workflow-card-bot", displayName: "워크플로우 봇", role: "editor" },
    });
    expect(botRes.status()).toBe(201);
    const { bot } = (await botRes.json()) as { bot: { botId: string } };

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${bot.botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();

    await page.getByTestId("toggle-inspector-btn").click();
    const disclosure = page.getByTestId("inspector-disclosure-workflows");
    await disclosure.locator("summary").click();

    const shortName = "매일 아침 요약";
    const longName = "매우 긴 워크플로우 이름 가로 넘침 방지 검증용 테스트 제목입니다";

    for (const wfName of [shortName, longName]) {
      await page.getByTestId("workflow-create-btn").click();
      await page.getByTestId("workflow-name-input").fill(wfName);
      await page.getByTestId("workflow-save-btn").click();
      await expect(disclosure).toContainText(wfName);
    }

    const cards = disclosure.locator('[data-testid^="workflow-card-"]');
    await expect(cards).toHaveCount(2);

    for (const theme of THEMES) {
      await page.evaluate((mode) => {
        document.documentElement.dataset.theme = mode;
        document.documentElement.classList.toggle("dark", mode === "dark");
      }, theme);

      for (const vp of VIEWPORTS) {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        if (!(await disclosure.isVisible())) {
          await page.getByTestId("toggle-inspector-btn").click();
        }
        await expect(disclosure).toBeVisible();
        await expect(cards).toHaveCount(2);

        const metrics = await page.evaluate(() => {
          const cardEls = Array.from(
            document.querySelectorAll<HTMLElement>('[data-testid^="workflow-card-"]'),
          );
          const results = cardEls.map((card) => {
            const cardRect = card.getBoundingClientRect();
            const nameEl = card.querySelector<HTMLElement>('[data-testid^="workflow-name-"]');
            const badgeEl = Array.from(card.querySelectorAll<HTMLElement>("span")).find(
              (el) => el !== nameEl && (el.textContent === "활성" || el.textContent === "멈춤"),
            );
            const buttons = Array.from(card.querySelectorAll<HTMLButtonElement>("button")).map(
              (btn) => {
                const r = btn.getBoundingClientRect();
                return {
                  label: btn.textContent?.trim() ?? "",
                  width: r.width,
                  height: r.height,
                  top: r.top,
                  right: r.right,
                };
              },
            );
            const nameRect = nameEl?.getBoundingClientRect();
            const badgeRect = badgeEl?.getBoundingClientRect();
            return {
              title: nameEl?.textContent ?? "",
              cardWidth: cardRect.width,
              cardRight: cardRect.right,
              cardScrollWidth: card.scrollWidth,
              cardClientWidth: card.clientWidth,
              nameWidth: nameRect?.width ?? -1,
              nameHeight: nameRect?.height ?? -1,
              nameRight: nameRect?.right ?? -1,
              nameBottom: nameRect?.bottom ?? -1,
              nameScrollWidth: nameEl?.scrollWidth ?? -1,
              nameClientWidth: nameEl?.clientWidth ?? -1,
              badgeWidth: badgeRect?.width ?? -1,
              badgeLeft: badgeRect?.left ?? -1,
              buttons,
            };
          });
          return {
            docScrollWidth: document.documentElement.scrollWidth,
            docClientWidth: document.documentElement.clientWidth,
            results,
          };
        });

        expect(
          metrics.docScrollWidth,
          `${theme} ${vp.name} page horizontal overflow`,
        ).toBeLessThanOrEqual(metrics.docClientWidth + 1);

        const shortMetrics = metrics.results.find((r) => r.title === shortName);
        const longMetrics = metrics.results.find((r) => r.title === longName);
        expect(shortMetrics, `${theme} ${vp.name} short workflow card`).toBeDefined();
        expect(longMetrics, `${theme} ${vp.name} long workflow card`).toBeDefined();

        if (!shortMetrics || !longMetrics) {
          throw new Error("Missing workflow card metrics");
        }

        expect(
          shortMetrics.nameWidth,
          `${theme} ${vp.name} short workflow name width`,
        ).toBeGreaterThanOrEqual(60);
        expect(
          shortMetrics.nameScrollWidth,
          `${theme} ${vp.name} short workflow name should not truncate`,
        ).toBeLessThanOrEqual(shortMetrics.nameClientWidth + 1);
        expect(shortMetrics.badgeWidth, `${theme} ${vp.name} badge width`).toBeGreaterThan(0);
        expect(
          shortMetrics.nameRight,
          `${theme} ${vp.name} name must not overlap badge`,
        ).toBeLessThanOrEqual(shortMetrics.badgeLeft + 1);
        expect(
          shortMetrics.cardScrollWidth,
          `${theme} ${vp.name} short card horizontal overflow`,
        ).toBeLessThanOrEqual(shortMetrics.cardClientWidth + 1);

        expect(
          longMetrics.nameWidth,
          `${theme} ${vp.name} long workflow name width`,
        ).toBeGreaterThanOrEqual(100);
        expect(
          longMetrics.cardScrollWidth,
          `${theme} ${vp.name} long card horizontal overflow`,
        ).toBeLessThanOrEqual(longMetrics.cardClientWidth + 1);

        for (const cardMetrics of [shortMetrics, longMetrics]) {
          expect(cardMetrics.buttons.length).toBe(4);
          for (const btn of cardMetrics.buttons) {
            expect(btn.width, `${theme} ${vp.name} button ${btn.label}`).toBeGreaterThan(0);
            expect(
              btn.right,
              `${theme} ${vp.name} button ${btn.label} stays inside card`,
            ).toBeLessThanOrEqual(cardMetrics.cardRight + 1);
            expect(
              btn.top,
              `${theme} ${vp.name} button ${btn.label} does not overlap name row`,
            ).toBeGreaterThanOrEqual(cardMetrics.nameBottom - 1);
          }
        }
      }
    }

    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
