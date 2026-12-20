import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("opens one image preview at a time in reverse and forward order", async ({ page }) => {
  const server = await startE2eServer({ legacyFixture: true });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.request.post(`${server.url}/api/setup/complete`, { headers, data: {} });
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { source: { type: "local", path: server.repo } },
    });
    expect(created.ok()).toBe(true);
    const { project } = await created.json();
    await page.goto(`${server.url}/projects/${project.id}/new`);
    const composer = page.locator("fieldset.message-box").first();
    const buffer = await composer.locator("textarea").screenshot();
    const names = ["first.png", "second.png"];
    await composer
      .locator('input[type="file"]')
      .setInputFiles(names.map((name) => ({ name, mimeType: "image/png", buffer })));
    await composer.getByText("second.png", { exact: true }).click();
    await expect(composer.getByAltText("second.png")).toBeVisible();
    await composer.locator("summary").filter({ hasText: "first.png" }).press("Enter");
    await expect(composer.getByAltText("first.png")).toBeVisible();
    await expect(composer.getByAltText("second.png")).toBeHidden();
    await composer.getByText("second.png", { exact: true }).click();
    await expect(composer.getByAltText("second.png")).toBeVisible();
    await expect(composer.getByAltText("first.png")).toBeHidden();
    await composer.getByText("second.png", { exact: true }).click();
    await expect(composer.locator("details[open]")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});
