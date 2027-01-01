import { expect, type Page } from "@playwright/test";

const MORE_ACTIONS = /^(추가 작업|More actions)$/;

export async function openSidebarActions(page: Page) {
  const drawer = page.getByTestId("mobile-nav");
  const inDrawer = await drawer.isVisible();
  const tools = (inDrawer ? drawer : page.getByTestId("app-sidebar")).getByTestId(
    "sidebar-tools-btn",
  );
  if ((await tools.getAttribute("aria-expanded")) !== "true") await tools.click();
  if (inDrawer) return drawer;
  await page.getByRole("button", { name: MORE_ACTIONS }).click();
  return page.getByRole("dialog", { name: MORE_ACTIONS });
}

export async function closeSidebarActions(page: Page) {
  if (await page.getByTestId("mobile-nav").isVisible()) return;
  const tools = page.getByTestId("app-sidebar").getByTestId("sidebar-tools-btn");
  await expect(async () => {
    if ((await tools.getAttribute("aria-expanded")) === "true") await page.keyboard.press("Escape");
    await expect(tools).toHaveAttribute("aria-expanded", "false", { timeout: 500 });
    await expect(page.getByRole("dialog", { name: MORE_ACTIONS })).toBeHidden({ timeout: 500 });
  }).toPass({ timeout: 10_000 });
}
