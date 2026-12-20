import { expect, type Locator, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

async function expectPresetImage(container: Locator, index: number, theme: "light" | "dark") {
  const visibleImage = container.locator("image:visible");
  await expect(visibleImage).toHaveCount(1);
  const href = await visibleImage.getAttribute("href");
  expect(href).toContain(`/preset-${index}${theme === "dark" ? "-dark" : ""}-`);
  if (theme === "light") expect(href).not.toContain(`/preset-${index}-dark-`);
  expect(
    await visibleImage.evaluate(async (el) => {
      const image = new Image();
      image.src = el.getAttribute("href") ?? "";
      await image.decode();
      return image.naturalWidth;
    }),
  ).toBe(100);
}

test("all 16 bot presets persist across real server reads, theme changes and compact navigation", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  try {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(server.launchUrl, { waitUntil: "networkidle" });

    for (const [theme, start] of [
      ["light", 8],
      ["dark", 0],
    ] as const) {
      await page.goto(`${server.url}/settings/general`);
      const toggle = page.getByRole("button", {
        name: theme === "light" ? /^(라이트|Light)$/i : /^(다크|Dark)$/i,
      });
      await toggle.click();
      await expect
        .poll(async () => {
          const response = await page.request.get(`${server.url}/api/settings`, {
            headers: { authorization: `Bearer ${server.token}` },
          });
          return (await response.json()).appearance?.theme;
        })
        .toBe(theme);
      await page.goto(`${server.url}/bots`);
      await page.getByTestId("open-create-bot-btn").click();
      const modal = page.getByTestId("bot-create-modal");
      const options = modal.locator('button[aria-label^="아바타 "]');
      await expect(options).toHaveCount(16);
      for (const width of [320, 360, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        const rects = await options.evaluateAll((buttons) =>
          buttons.map((button) => {
            const r = button.getBoundingClientRect();
            return { x: r.x, y: r.y, w: r.width, h: r.height };
          }),
        );
        expect(new Set(rects.map((r) => r.x)).size).toBe(width === 1280 ? 8 : 4);
        for (const r of rects) {
          expect(r.w).toBeGreaterThanOrEqual(44);
          expect(r.h).toBeGreaterThanOrEqual(44);
          expect(r.x).toBeGreaterThanOrEqual(0);
          expect(r.x + r.w).toBeLessThanOrEqual(width);
        }
        await options.nth(start + 7).click();
        await modal.getByRole("group", { name: "기본 아바타" }).screenshot({
          path: info.outputPath(`profiles-${width}-${theme}.png`),
          animations: "disabled",
        });
      }
      for (let n = 0; n < 16; n++) {
        const item = options.nth(n);
        await item.click();
        await expect(item).toHaveAttribute("aria-pressed", "true");
        await expectPresetImage(item, n, theme);
      }
      for (let index = start; index < start + 8; index++) {
        if (index > start) await page.getByTestId("open-create-bot-btn").click();
        const seed = `preset:${index}`;
        await options.nth(index).click();
        await modal.getByLabel("Bot display name").fill(`보존 확인 ${index}`);
        await modal.getByLabel("Bot role").fill("초안을 확인합니다");
        await expect(modal.locator('[data-slot="bot-character"]').first()).toHaveAttribute(
          "data-preset",
          seed,
        );
        const response = page.waitForResponse(
          (r) => new URL(r.url()).pathname === "/api/bots" && r.request().method() === "POST",
        );
        await modal.getByRole("button", { name: "Create Bot", exact: true }).click();
        const res = await response;
        expect(res.ok()).toBe(true);
        expect(res.request().postDataJSON().avatarSeed).toBe(seed);
        const { bot } = await res.json();
        expect(bot.avatarSeed).toBe(seed);
        await expect(modal).toBeHidden();
        await page.goto(`${server.url}/bots/${bot.botId}`);
        const responseList = await page.request.get(`${server.url}/api/bots`, {
          headers: { authorization: `Bearer ${server.token}` },
        });
        expect((await responseList.json()).bots).toContainEqual(
          expect.objectContaining({ botId: bot.botId, avatarSeed: seed }),
        );
        const header = page.getByTestId(`bot-header-avatar-${bot.botId}`);
        await expect(header).toHaveAttribute("data-preset", seed);
        await expectPresetImage(header, index, theme);
        const sidebar = page.getByTestId("sidebar-bots-section").locator(`[data-preset="${seed}"]`);
        await expect(sidebar).toBeVisible();
        await expectPresetImage(sidebar, index, theme);
        await page.setViewportSize({ width: 360, height: 740 });
        await page.goto(`${server.url}/bots`);
        const row = page.getByTestId(`mobile-bot-row-${bot.botId}`);
        await expect(row.locator('[data-slot="bot-character"]')).toHaveAttribute(
          "data-preset",
          seed,
        );
        await expectPresetImage(row.locator('[data-slot="bot-character"]'), index, theme);
        await page.setViewportSize({ width: 1280, height: 800 });
      }
    }
  } finally {
    await server.stop();
  }
});
