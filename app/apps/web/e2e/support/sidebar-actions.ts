import type { Page } from "@playwright/test";

export async function openSidebarActions(page: Page) {
  const drawer = page.getByTestId("mobile-nav");
  if (await drawer.isVisible()) return drawer;
  await page
    .getByTestId("app-sidebar")
    .getByRole("button", { name: /^(추가 작업|More actions)$/ })
    .click();
  return page.getByRole("dialog", { name: /^(추가 작업|More actions)$/ });
}
