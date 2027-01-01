import type { Page } from "@playwright/test";

const MORE_ACTIONS = /^(추가 작업|More actions)$/;

export async function openSidebarActions(page: Page) {
  const drawer = page.getByTestId("mobile-nav");
  if (await drawer.isVisible()) {
    const tools = drawer.getByTestId("sidebar-tools-btn");
    if ((await tools.getAttribute("aria-expanded")) !== "true") await tools.click();
    return drawer;
  }
  await page.getByTestId("app-sidebar").getByTestId("sidebar-tools-btn").click();
  await page.getByRole("button", { name: MORE_ACTIONS }).click();
  return page.getByRole("dialog", { name: MORE_ACTIONS });
}
