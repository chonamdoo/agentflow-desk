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
    const longLabel = `${"고객지원사업본부".repeat(7)}가나다라`;
    for (const [id, label] of [
      ["narrow-account", "검토팀"],
      ["long-account", longLabel],
    ] as const) {
      const account = await page.request.post(`${server.url}/api/provider-accounts`, {
        headers,
        data: {
          id,
          label,
          providerKind: "codex",
          authMode: "subscription_cli",
          profileIsolation: "isolated_dir",
          profileDir: `profiles/${id}`,
          enabled: true,
        },
      });
      expect(account.ok()).toBeTruthy();
    }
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
      await expect(page.getByTestId("mobile-bottom-nav")).toBeVisible();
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
    for (const width of [320, 360, 390, 1280]) {
      await page.setViewportSize({ width, height: 740 });
      await row.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));
      await expect(row).toBeInViewport({ ratio: 1 });
      await inside(row.getByRole("switch"), row);
      const details = row.getByTestId("provider-account-detail-btn-narrow-account");
      await inside(details, row);
      const label = details.getByText("검토팀", { exact: true });
      await inside(label, details);
      const size = await label.evaluate((el) => ({ shown: el.clientWidth, full: el.scrollWidth }));
      console.log({ width, ...size });
      expect.soft(size.shown).toBeGreaterThan(0);
      expect.soft(size.shown).toBe(size.full);
      const login = row.getByTestId("provider-account-login-btn-narrow-account");
      await inside(login, row);
      if (width === 1280) {
        const positions = await row
          .getByRole("button")
          .evaluateAll((buttons) =>
            buttons.map(
              (b) => b.getBoundingClientRect().top + b.getBoundingClientRect().height / 2,
            ),
          );
        expect(Math.max(...positions) - Math.min(...positions)).toBeLessThan(1);
      }
      await inside(row.getByRole("button", { name: "상태 확인: 검토팀" }), row);
      await page.screenshot({
        animations: "disabled",
        path: test.info().outputPath(`actions-${width}.png`),
      });
      await details.tap();
      const dialog = page.getByTestId("account-detail-dialog");
      const disconnect = dialog.getByRole("button", { name: "이 앱에서 연결 해제" });
      await expect(disconnect).toBeEnabled();
      await disconnect.scrollIntoViewIfNeeded();
      await expect(disconnect).toBeInViewport({ ratio: 1 });
      await inside(disconnect, dialog);
      await page.screenshot({
        animations: "disabled",
        path: test.info().outputPath(`detail-${width}.png`),
      });
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
      const longRow = page.getByTestId("provider-account-row-long-account");
      const longDetails = longRow.getByTestId("provider-account-detail-btn-long-account");
      await longRow.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));
      await expect(longDetails).toHaveAccessibleName(new RegExp(longLabel));
      await inside(longDetails, longRow);
      await inside(longRow.getByRole("switch"), longRow);
      await inside(longRow.getByTestId("provider-account-login-btn-long-account"), longRow);
      await inside(longRow.getByRole("button", { name: `상태 확인: ${longLabel}` }), longRow);
      await longDetails.tap();
      const title = dialog.getByRole("heading", { name: new RegExp(longLabel) });
      await expect(title).toBeVisible();
      await expect(dialog).toHaveCSS("opacity", "1");
      const overflow = await dialog.evaluate((el) => el.scrollWidth - el.clientWidth);
      console.log({ width, overflow });
      expect.soft(overflow).toBe(0);
      const close = dialog.getByRole("button", { name: "Close", exact: true });
      const header = await title.boundingBox();
      const button = await close.boundingBox();
      if (!header || !button) throw new Error("Missing detail title or close button");
      expect.soft(header.x + header.width).toBeLessThanOrEqual(button.x);
      await page.screenshot({
        animations: "disabled",
        path: test.info().outputPath(`long-${width}.png`),
      });
      await close.tap();
      await expect(dialog).toBeHidden();
    }
  } finally {
    await server.stop();
  }
});
