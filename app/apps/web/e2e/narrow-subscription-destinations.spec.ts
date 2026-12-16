import { expect, type Locator, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

async function inside(item: Locator, box: Locator) {
  await expect(item).toBeVisible();
  const bounds = await box.boundingBox();
  const rect = await item.boundingBox();
  if (!bounds || !rect) throw new Error("Missing layout bounds");
  expect.soft(rect.x).toBeGreaterThanOrEqual(bounds.x);
  expect.soft(rect.x + rect.width).toBeLessThanOrEqual(bounds.x + bounds.width);
}

test.use({ hasTouch: true, locale: "ko-KR", reducedMotion: "reduce" });

test("custom range, subscription badge and provider actions fit their cards on narrow screens", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: (_, env) => ({ ...env, PATH: "/usr/bin:/bin", AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1" }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok()).toBeTruthy();
    const account = await page.request.post(`${server.url}/api/provider-accounts`, {
      headers,
      data: {
        id: "narrow-account",
        label: "검토팀",
        providerKind: "codex",
        authMode: "subscription_cli",
        profileIsolation: "isolated_dir",
        profileDir: "profiles/narrow-account",
        enabled: true,
      },
    });
    expect(account.ok()).toBeTruthy();
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/reports`);
    const report = page.getByTestId("reports-page");
    const range = report.getByRole("button", { name: "Custom", exact: true });
    const tile = report.locator(".stat").filter({ has: page.getByTestId("usage-total") });
    const badge = tile.getByText("subscription", { exact: true });
    await expect(badge).toBeVisible();
    await page.evaluate(() => document.fonts.ready);
    for (const width of [320, 360]) {
      await page.setViewportSize({ width, height: 740 });
      await inside(range, report);
      await inside(badge, tile);
    }
    await range.tap();
    const from = page.locator("#usage-from");
    const to = page.locator("#usage-to");
    await expect(from).toBeInViewport({ ratio: 1 });
    await expect(to).toBeInViewport({ ratio: 1 });
    await from.fill(await to.inputValue());
    await page.getByRole("button", { name: "Apply range" }).tap();
    await expect(range).toBeHidden();
    await page.goto(`${server.url}/settings/providers`);
    const row = page
      .getByTestId("provider-accounts-list")
      .getByRole("listitem")
      .filter({ hasText: "검토팀" });
    await expect(row.getByRole("switch")).toBeVisible();
    for (const width of [320, 360]) {
      await page.setViewportSize({ width, height: 740 });
      await inside(row.getByRole("switch"), row);
      await inside(row.getByRole("button", { name: /계정 삭제/ }), row);
    }
  } finally {
    await server.stop();
  }
});
