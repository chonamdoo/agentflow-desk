import { expect, type Locator, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

function luminance(rgb: string) {
  const channels = rgb.match(/\d+/g)?.map((value) => {
    const c = Number(value) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  if (channels?.length !== 3) throw new Error(`Expected opaque sRGB color ${rgb}`);
  return channels.reduce(
    (sum, channel, i) => sum + channel * (i === 0 ? 0.2126 : i === 1 ? 0.7152 : 0.0722),
    0,
  );
}

function contrast(ink: string, background: string) {
  const a = luminance(ink);
  const b = luminance(background);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

async function checkActive(active: Locator, inactive: Locator) {
  await expect(active).toHaveAttribute("aria-pressed", "true");
  await expect(inactive).toHaveAttribute("aria-pressed", "false");
  const readBorder = (button: Locator) =>
    button.evaluate((el) => getComputedStyle(el).borderTopColor);
  const accent = await active.evaluate((el) => {
    const probe = document.createElement("span");
    probe.style.color = "var(--brand-accent)";
    el.appendChild(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  });
  await expect.poll(() => readBorder(active)).toBe(accent);
  await expect.poll(() => readBorder(inactive)).not.toBe(accent);
  const surface = await active.evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(contrast(accent, surface)).toBeGreaterThanOrEqual(3);
}

for (const theme of ["light", "dark"]) {
  test(`bot filter selection follows the active control in ${theme}`, async ({ page }) => {
    const server = await startE2eServer({ useAfStub: true });
    try {
      await page.goto(server.launchUrl, { waitUntil: "networkidle" });
      await page.goto(`${server.url}/settings/general`);
      const switchTheme = page.getByRole("button", {
        name: theme === "light" ? /^(라이트|Light)$/i : /^(다크|Dark)$/i,
      });
      await switchTheme.click();
      await expect(switchTheme).toHaveAttribute("aria-pressed", "true");
      await expect
        .poll(async () => {
          const response = await page.request.get(`${server.url}/api/settings`, {
            headers: { authorization: `Bearer ${server.token}` },
          });
          return (await response.json()).appearance?.theme;
        })
        .toBe(theme);
      await page.goto(`${server.url}/bots`);
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(theme === "dark");
      await page.getByTestId("open-create-bot-btn").click();
      const host = page.getByTestId("add-exec-host-toggle");
      await expect(host).toBeVisible();
      const ink = await host.evaluate((el) => getComputedStyle(el).color);
      const background = await page
        .getByTestId("bot-create-modal")
        .evaluate((el) => getComputedStyle(el).backgroundColor);
      expect(contrast(ink, background)).toBeGreaterThanOrEqual(4.5);
      await page.getByTestId("create-bot-from-templates-btn").click();
      const all = page.getByTestId("template-category-all");
      const mine = page.getByTestId("template-category-my_bots");
      await checkActive(all, mine);
      await mine.click();
      await checkActive(mine, all);
      await page.getByTestId("templates-from-link-toggle").click();
      const link = page.getByTestId("import-source-link-tab");
      const bundle = page.getByTestId("import-source-bundle-tab");
      await checkActive(link, bundle);
      await bundle.click();
      await checkActive(bundle, link);
    } finally {
      await server.stop();
    }
  });
}
