import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { type E2eServer, startE2eServer } from "./support/server";

async function setTheme(page: Page, theme: "light" | "dark") {
  await page.evaluate((next) => {
    const raw = localStorage.getItem("codeden.theme");
    const parsed = raw ? (JSON.parse(raw) as Record<string, unknown>) : {};
    const state =
      parsed && typeof parsed.state === "object" && parsed.state !== null
        ? { ...(parsed.state as Record<string, unknown>), mode: next, theme: next }
        : { mode: next, theme: next };
    localStorage.setItem("codeden.theme", JSON.stringify({ state, version: 0 }));
    document.documentElement.classList.toggle("dark", next === "dark");
    document.documentElement.dataset.theme = next;
  }, theme);
  await page.waitForTimeout(350);
}

test("bot mention popup inserts selected bot and diagnostics drawer exposes live bot metadata", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const evidDir = process.env.AF_EVIDENCE_DIR;
  if (evidDir) mkdirSync(evidDir, { recursive: true });
  const server: E2eServer = await startE2eServer({ pinPath: true });

  try {
    const auth = { authorization: `Bearer ${server.token}` };
    const setupRes = await fetch(`${server.url}/api/setup/complete`, {
      method: "POST",
      headers: auth,
    });
    expect(setupRes.ok).toBe(true);
    await fetch(`${server.url}/api/settings`, {
      method: "PATCH",
      headers: { ...auth, "content-type": "application/json" },
      body: JSON.stringify({ appearance: { language: "ko" } }),
    });
    const stamp = Date.now();
    const botRes = await fetch(`${server.url}/api/bots`, {
      method: "POST",
      headers: { ...auth, "content-type": "application/json" },
      body: JSON.stringify({
        displayName: "토큰 점검 봇",
        slug: `token-check-1-${stamp}`,
        role: "helper",
        autonomyLevel: 0,
      }),
    });
    expect(botRes.ok).toBe(true);
    const botId = ((await botRes.json()) as { bot: { botId: string } }).bot.botId;

    const peerRes = await fetch(`${server.url}/api/bots`, {
      method: "POST",
      headers: { ...auth, "content-type": "application/json" },
      body: JSON.stringify({
        displayName: "리뷰 도우미",
        slug: `token-check-2-${stamp}`,
        role: "helper",
        autonomyLevel: 0,
      }),
    });
    expect(peerRes.ok).toBe(true);

    for (const width of [320, 1440] as const) {
      const ctx = await browser.newContext({ viewport: { width, height: 844 } });
      const page = await ctx.newPage();
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/bots/${encodeURIComponent(botId)}`);
      await expect(page.getByTestId("bot-thread-view")).toBeVisible({ timeout: 15_000 });

      const composer = page.getByLabel("봇 실행 프롬프트");
      await composer.click();
      await composer.fill("@");
      const popup = page.getByTestId("bot-mention-popup");
      await expect(popup).toBeVisible({ timeout: 10_000 });
      await expect(popup).toContainText("리뷰 도우미");
      const overflowMention = await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      );
      expect(overflowMention, `mention popup overflowX at ${width}px`).toBeLessThanOrEqual(1);

      if (evidDir) {
        await setTheme(page, "light");
        await page.screenshot({ path: join(evidDir, `mention-popup-light-${width}.png`) });
        await setTheme(page, "dark");
        await page.screenshot({ path: join(evidDir, `mention-popup-dark-${width}.png`) });
      }

      await popup.getByText("리뷰 도우미").click();
      await expect(popup).toHaveCount(0);
      await expectComposerValue(composer, /@리뷰 도우미\s?$/);
      await composer.fill("");

      const toggleInspector = page.getByTestId("toggle-inspector-btn");
      if (!(await toggleInspector.isVisible())) {
        await page.getByLabel("운영 상태 더보기").click();
      }
      await toggleInspector.click();

      const drawer = page.getByTestId("diagnostics-drawer").first();
      await expect(drawer).toBeVisible({ timeout: 10_000 });
      await drawer.locator("summary").click();
      await expect(drawer).toContainText(botId);
      await expect(drawer).toContainText("policyEpoch:");
      await drawer.scrollIntoViewIfNeeded();
      const overflowDrawer = await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      );
      expect(overflowDrawer, `diagnostics drawer overflowX at ${width}px`).toBeLessThanOrEqual(1);

      if (evidDir) {
        await setTheme(page, "light");
        await page.screenshot({ path: join(evidDir, `diagnostics-drawer-light-${width}.png`) });
        await setTheme(page, "dark");
        await page.screenshot({ path: join(evidDir, `diagnostics-drawer-dark-${width}.png`) });
      }
      await ctx.close();
    }
  } finally {
    await server.stop();
  }
});
