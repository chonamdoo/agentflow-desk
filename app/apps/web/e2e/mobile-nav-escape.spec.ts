import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

test.use({ hasTouch: true, colorScheme: "dark" });

test("closes mobile-nav on a single Escape press after toggling theme inside the drawer", async ({
  page,
}) => {
  const server = await startE2eServer({ pinPath: true });
  const pageErrors: string[] = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));
  try {
    const headers = {
      Authorization: `Bearer ${server.token}`,
      "Content-Type": "application/json",
    };
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(server.launchUrl, { waitUntil: "networkidle" });
    await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });

    const menuBtn = page.getByTestId("mobile-nav-button");
    await expect(menuBtn).toBeVisible({ timeout: 10000 });
    await menuBtn.tap();

    const drawer = page.getByTestId("mobile-nav");
    await expect(drawer).toBeVisible({ timeout: 10000 });
    await expect(drawer).toHaveAttribute("data-state", "open");

    const lightBtn = drawer.getByRole("button", { name: /라이트 테마|Light theme/i });
    await expect(lightBtn).toBeVisible({ timeout: 10000 });
    await lightBtn.tap();
    await expect(page.locator("html")).not.toHaveClass(/\bdark\b/);
    await expect(page.locator('[data-slot="tooltip-content"]')).toHaveCount(0);

    await page.keyboard.press("Escape");
    await expect(drawer).toBeHidden({ timeout: 5000 });
    await expect(menuBtn).toBeVisible();

    await page.setViewportSize({ width: 1280, height: 800 });
    const desktopThemeBtn = (await openSidebarActions(page)).getByRole("button", {
      name: /다크 테마|Dark theme/i,
    });
    await expect(desktopThemeBtn).toBeVisible({ timeout: 10000 });
    await desktopThemeBtn.focus();
    await expect(page.locator('[data-slot="tooltip-content"]')).toBeVisible({ timeout: 5000 });

    expect(pageErrors).toEqual([]);
  } finally {
    await server.stop();
  }
});
