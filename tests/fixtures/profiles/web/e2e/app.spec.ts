import { test, expect } from "@playwright/test"

test("adds item via user flow", async ({ page }) => {
  await page.goto("/")
  await expect(page.getByRole("heading", { name: "Item List" })).toBeVisible()
  await page.getByLabel("item-input").fill("Playwright Item")
  await page.getByRole("button", { name: "Add Item" }).click()
  await expect(page.getByRole("listitem").filter({ hasText: "Playwright Item" })).toBeVisible()
})
