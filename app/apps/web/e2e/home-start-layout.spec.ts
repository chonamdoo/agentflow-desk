import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("home navigation and starter controls retain their size in the shipped stylesheet", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  try {
    for (const hasTouch of [false, true]) {
      const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, hasTouch });
      try {
        if (!hasTouch) {
          const setup = await page.request.post(`${server.url}/api/setup/complete`, {
            headers: { authorization: `Bearer ${server.token}` },
            data: {},
          });
          expect(setup.ok()).toBeTruthy();
        }
        await page.goto(server.launchUrl);
        const home = page.getByTestId("sidebar-home").first().locator("xpath=ancestor::a[1]");
        await expect(home).toBeVisible();
        await expect(home).toHaveCSS("min-height", hasTouch ? "44px" : "38px");
        const arrows = page.getByTestId("home-d-guide").locator(".request-example-arrow");
        await expect(arrows).toHaveCount(3);
        for (const arrow of await arrows.all()) {
          await expect(arrow).toHaveCSS("width", "20px");
          await expect(arrow).toHaveCSS("height", "20px");
        }
        await page.setViewportSize({ width: 320, height: 740 });
        await expect(arrows.first()).toBeVisible();
        expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
          320,
        );
      } finally {
        await page.close();
      }
    }
  } finally {
    await server.stop();
  }
});
