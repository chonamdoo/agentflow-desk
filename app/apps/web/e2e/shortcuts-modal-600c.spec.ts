import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

async function assertUnlocked(page: Page) {
  const status = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(status).toBe(200);
  const txt = await page.evaluate(() => document.body?.textContent ?? "");
  expect(txt).not.toContain("AgentFlow is locked");
}

async function switchProductTheme(
  page: Page,
  serverUrl: string,
  headers: Record<string, string>,
  target: "dark" | "light",
) {
  const isDark = await page.evaluate(() => document.documentElement.classList.contains("dark"));
  if ((target === "dark" && !isDark) || (target === "light" && isDark)) {
    const toggleBtn = (await openSidebarActions(page))
      .getByRole("button", { name: /^(라이트 테마|다크 테마|Light theme|Dark theme)$/i })
      .first();
    await expect(toggleBtn).toBeVisible({ timeout: 10_000 });
    await toggleBtn.click();
  }
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")), {
      timeout: 10_000,
    })
    .toBe(target === "dark");
  await expect
    .poll(
      async () => {
        const res = await fetch(`${serverUrl}/api/settings`, { headers });
        if (!res.ok) return "";
        const j = (await res.json()) as { appearance?: { theme?: string } };
        return j.appearance?.theme ?? "";
      },
      { timeout: 10_000 },
    )
    .toBe(target);
}

test("600C ShortcutsDialog close button >=44x44px at 16px and 20px large font in Dark/Light", async ({
  browser,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({ useAfStub: true });
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    expect(
      (
        await fetch(`${server.url}/api/setup/complete`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({}),
        })
      ).status,
    ).toBeLessThan(300);

    expect(
      (
        await fetch(`${server.url}/api/settings`, {
          method: "PATCH",
          headers: authHeaders,
          body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
        })
      ).status,
    ).toBeLessThan(300);

    const ctx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      hasTouch: true,
    });
    const page = await ctx.newPage();
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    const measureModal = async (theme: "dark" | "light", fontPx: number, shotName: string) => {
      await switchProductTheme(page, server.url, authHeaders, theme);
      await page.evaluate((px) => {
        document.documentElement.style.fontSize = `${px}px`;
      }, fontPx);
      await page.waitForTimeout(80);
      const shortcutsBtn = (await openSidebarActions(page))
        .getByRole("button", { name: /^(키보드 단축키|Keyboard shortcuts)$/i })
        .first();
      await expect(shortcutsBtn).toBeVisible({ timeout: 10_000 });
      await shortcutsBtn.click();

      const closeBtn = page.getByTestId("shortcuts-dialog-close-btn");
      await expect(closeBtn).toBeVisible({ timeout: 10_000 });
      await page.evaluate(async () => {
        await Promise.all(
          document
            .getAnimations()
            .filter((a) => a.playState === "running")
            .map((a) => a.finished.catch(() => undefined)),
        );
        await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      });

      const metrics = await page.evaluate(() => {
        const btn = document.querySelector('[data-testid="shortcuts-dialog-close-btn"]');
        const title = document.querySelector('[data-slot="dialog-title"]');
        const r = btn?.getBoundingClientRect();
        const tr = title?.getBoundingClientRect();
        const overlapWithTitle =
          r !== undefined &&
          tr !== undefined &&
          r.left < tr.right &&
          r.right > tr.left &&
          r.top < tr.bottom &&
          r.bottom > tr.top;
        const hitEl =
          r !== undefined
            ? document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)
            : null;
        const hitCloseBtn = Boolean(btn && hitEl && (hitEl === btn || btn.contains(hitEl)));
        const cs = btn ? getComputedStyle(btn) : null;
        return {
          width: r ? Math.round(r.width * 10) / 10 : 0,
          height: r ? Math.round(r.height * 10) / 10 : 0,
          computedWidth: cs ? Math.round(Number.parseFloat(cs.width) * 10) / 10 : 0,
          computedHeight: cs ? Math.round(Number.parseFloat(cs.height) * 10) / 10 : 0,
          overlapWithTitle,
          hitCloseBtn,
          overflowX: Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        };
      });
      expect(metrics.width).toBeGreaterThanOrEqual(44);
      expect(metrics.height).toBeGreaterThanOrEqual(44);
      expect(metrics.computedWidth).toBeGreaterThanOrEqual(44);
      expect(metrics.computedHeight).toBeGreaterThanOrEqual(44);
      expect(metrics.overlapWithTitle).toBe(false);
      expect(metrics.hitCloseBtn).toBe(true);
      expect(metrics.overflowX).toBe(0);

      if (evidDir) {
        await page.screenshot({ path: join(evidDir, shotName) });
      }
      await closeBtn.tap();
      await expect(closeBtn).toHaveCount(0, { timeout: 10_000 });
      return metrics;
    };

    const dark20 = await measureModal("dark", 20, "600c-shortcuts-20px-dark.png");
    const light20 = await measureModal("light", 20, "600c-shortcuts-20px-light.png");
    const dark16 = await measureModal("dark", 16, "600c-shortcuts-16px-dark.png");
    const light16 = await measureModal("light", 16, "600c-shortcuts-16px-light.png");

    await page.setViewportSize({ width: 390, height: 844 });
    await page.evaluate(() => {
      document.documentElement.style.fontSize = "20px";
    });
    const openMenu = page.getByTestId("mobile-nav-button");
    await expect(openMenu).toBeVisible({ timeout: 10_000 });
    await openMenu.tap();
    const touchLight20 = await measureModal("light", 20, "600c-shortcuts-390-20px-light.png");

    if (evidDir) {
      writeFileSync(
        join(evidDir, "600c-evidence.json"),
        `${JSON.stringify(
          {
            dark20,
            light20,
            dark16,
            light16,
            touchLight20,
            realProductThemeToggleUsed: true,
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await ctx.close();
  } finally {
    await server.stop();
  }
});
