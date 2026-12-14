import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const proofMode = process.env.DS6_PROOF_MODE ?? "live";
const outDir = process.env.DS6_OUT_DIR;

for (const theme of ["dark", "light"] as const) {
  test(`DS6 common tokens propagate independently on affected screens without affecting unrelated screens (${theme})`, async ({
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
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(server.launchUrl, { waitUntil: "networkidle" });
      if (theme === "light") {
        const lightBtn = page.getByRole("button", { name: /라이트 테마|Light theme/i });
        await expect(lightBtn).toBeVisible({ timeout: 10000 });
        await lightBtn.click();
        await expect(page.locator("html")).not.toHaveClass(/\bdark\b/);
      } else {
        await expect(page.locator("html")).toHaveClass(/\bdark\b/);
      }

      const readAutonomy = async () => {
        await page.goto(`${server.url}/settings/autonomy`, { waitUntil: "networkidle" });
        await expect(page.getByTestId("autonomy-cards")).toBeVisible({ timeout: 10000 });
        return page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const overflowX = document.documentElement.scrollWidth - vw;
          const root = getComputedStyle(document.documentElement);
          const bodyBg = getComputedStyle(document.body).backgroundColor;
          const card = document.querySelector<HTMLElement>(".card");
          const cardCs = card ? getComputedStyle(card) : null;
          const autoBtn = document.querySelector<HTMLElement>('[data-autonomy-level="auto"]');
          const autoRect = autoBtn ? autoBtn.getBoundingClientRect() : null;
          const autoSvg = autoBtn?.querySelector<SVGElement>("svg");
          const autoSvgColor = autoSvg ? getComputedStyle(autoSvg).color : null;
          return {
            overflowX,
            bodyBg,
            emberToken: root.getPropertyValue("--ember").trim(),
            controlSmToken: root.getPropertyValue("--sz-control-sm").trim(),
            autoSvgColor,
            autoBtnHeight: autoRect ? Math.round(autoRect.height * 10) / 10 : null,
            cardBg: cardCs?.backgroundColor ?? null,
            cardPadDiffX: cardCs
              ? Math.abs(
                  (Number.parseFloat(cardCs.paddingLeft) || 0) -
                    (Number.parseFloat(cardCs.paddingRight) || 0),
                )
              : null,
          };
        });
      };

      const readProviders = async () => {
        await page.goto(`${server.url}/settings/providers`, { waitUntil: "networkidle" });
        const smBtn = page.locator('main [data-slot="button"][data-size="sm"]').first();
        await expect(smBtn).toBeVisible({ timeout: 10000 });
        return page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const overflowX = document.documentElement.scrollWidth - vw;
          const root = getComputedStyle(document.documentElement);
          const bodyBg = getComputedStyle(document.body).backgroundColor;
          const card = document.querySelector<HTMLElement>("main .card");
          const cardCs = card ? getComputedStyle(card) : null;
          const heading = document.querySelector<HTMLElement>("main h2, main h1");
          const headingColor = heading ? getComputedStyle(heading).color : null;
          const smBtnEl = document.querySelector<HTMLElement>(
            'main [data-slot="button"][data-size="sm"]',
          );
          const smBtnRect = smBtnEl ? smBtnEl.getBoundingClientRect() : null;
          return {
            overflowX,
            bodyBg,
            emberToken: root.getPropertyValue("--ember").trim(),
            controlSmToken: root.getPropertyValue("--sz-control-sm").trim(),
            cardBg: cardCs?.backgroundColor ?? null,
            headingColor,
            smBtnHeight: smBtnRect ? Math.round(smBtnRect.height * 10) / 10 : null,
          };
        });
      };

      const autonomy = await readAutonomy();
      if (outDir) {
        await page.screenshot({ path: join(outDir, `${proofMode}-${theme}-autonomy-1280.png`) });
      }
      const providers = await readProviders();
      if (outDir) {
        await page.screenshot({ path: join(outDir, `${proofMode}-${theme}-providers-1280.png`) });
      }

      expect(autonomy.overflowX).toBeLessThanOrEqual(0);
      expect(providers.overflowX).toBeLessThanOrEqual(0);
      expect(autonomy.cardPadDiffX).not.toBeNull();
      expect(autonomy.cardPadDiffX ?? 999).toBeLessThanOrEqual(1.5);
      expect(autonomy.autoSvgColor).not.toBeNull();
      expect(providers.smBtnHeight).not.toBeNull();

      if (proofMode === "live") {
        expect(providers.smBtnHeight).toBe(28);
        await page.goto(`${server.url}/settings/autonomy`, { waitUntil: "networkidle" });
        await expect(page.getByTestId("autonomy-cards")).toBeVisible({ timeout: 10000 });
        const colorCheck = await page.evaluate(() => {
          const autoSvg = document.querySelector<SVGElement>('[data-autonomy-level="auto"] svg');
          const before = autoSvg ? getComputedStyle(autoSvg).color : null;
          const beforeBg = getComputedStyle(document.body).backgroundColor;
          document.documentElement.style.setProperty("--ember", "oklch(0.62 0.24 310)");
          const after = autoSvg ? getComputedStyle(autoSvg).color : null;
          const afterBg = getComputedStyle(document.body).backgroundColor;
          document.documentElement.style.removeProperty("--ember");
          return { before, after, beforeBg, afterBg };
        });
        expect(colorCheck.after).not.toBe(colorCheck.before);
        expect(colorCheck.afterBg).toBe(colorCheck.beforeBg);

        await page.goto(`${server.url}/settings/providers`, { waitUntil: "networkidle" });
        const smBtn = page.locator('main [data-slot="button"][data-size="sm"]').first();
        await expect(smBtn).toBeVisible({ timeout: 10000 });
        const sizeCheck = await page.evaluate(() => {
          const btn = document.querySelector<HTMLElement>(
            'main [data-slot="button"][data-size="sm"]',
          );
          const card = document.querySelector<HTMLElement>("main .card");
          const beforeBtnH = btn ? Math.round(btn.getBoundingClientRect().height * 10) / 10 : null;
          const beforeCardBg = card ? getComputedStyle(card).backgroundColor : null;
          document.documentElement.style.setProperty("--sz-control-sm", "36px");
          const afterBtnH = btn ? Math.round(btn.getBoundingClientRect().height * 10) / 10 : null;
          const afterCardBg = card ? getComputedStyle(card).backgroundColor : null;
          document.documentElement.style.removeProperty("--sz-control-sm");
          return { beforeBtnH, afterBtnH, beforeCardBg, afterCardBg };
        });
        expect(sizeCheck.beforeBtnH).toBe(28);
        expect(sizeCheck.afterBtnH).toBe(36);
        expect(sizeCheck.afterCardBg).toBe(sizeCheck.beforeCardBg);
      }

      if (outDir) {
        writeFileSync(
          join(outDir, `${proofMode}-${theme}-metrics.json`),
          JSON.stringify({ proofMode, theme, autonomy, providers, pageErrors }, null, 2),
        );
      }
      expect(pageErrors).toEqual([]);
    } finally {
      await server.stop();
    }
  });
}
