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
      const botRes = await page.request.post(`${server.url}/api/bots`, {
        headers,
        data: {
          displayName: "토큰 점검 봇",
          slug: `token-check-bot-${theme}`,
          role: "engineer",
          agentHarness: "claude",
          model: "offline-model",
          writeMode: "read_only",
        },
      });
      expect(botRes.status()).toBe(201);
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(server.launchUrl, { waitUntil: "networkidle" });
      await page.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
      const themeBtn = page.getByRole("button", {
        name: theme === "light" ? /^(라이트|Light)$/i : /^(다크|Dark)$/i,
      });
      await expect(themeBtn).toBeVisible({ timeout: 10000 });
      await themeBtn.click();
      await expect(themeBtn).toHaveAttribute("aria-pressed", "true");
      await expect
        .poll(async () => {
          const settingsRes = await page.request.get(`${server.url}/api/settings`, { headers });
          const body = (await settingsRes.json()) as { appearance?: { theme?: string } };
          return body.appearance?.theme ?? null;
        })
        .toBe(theme);
      if (theme === "light") {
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
          const autoBtn = document.querySelector<HTMLElement>(
            '[data-testid="autonomy-cards"] [data-autonomy-level="auto"]',
          );
          const autoRect = autoBtn ? autoBtn.getBoundingClientRect() : null;
          const autoCs = autoBtn ? getComputedStyle(autoBtn) : null;
          const autoSvg = autoBtn?.querySelector<SVGElement>("svg");
          const autoSvgColor = autoSvg ? getComputedStyle(autoSvg).color : null;
          return {
            overflowX,
            bodyBg,
            emberToken: root.getPropertyValue("--ember").trim(),
            controlSmToken: root.getPropertyValue("--sz-control-sm").trim(),
            autoSvgColor,
            autoBtnHeight: autoRect ? Math.round(autoRect.height * 10) / 10 : null,
            pickBorderRadius: autoCs ? Number.parseFloat(autoCs.borderTopLeftRadius) : null,
            pickBorderTopWidth: autoCs ? Number.parseFloat(autoCs.borderTopWidth) : null,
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
        const smBtn = page.locator('[data-testid="add-provider-account-btn"]').first();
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
            '[data-testid="add-provider-account-btn"]',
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

      const readGeneral = async () => {
        await page.goto(`${server.url}/settings/general`, { waitUntil: "networkidle" });
        const segBtns = page.locator(".seg > button");
        await expect(segBtns.first()).toBeVisible({ timeout: 10000 });
        await expect(page.getByTestId("af-state-root")).toBeVisible({ timeout: 10000 });
        return page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const overflowX = document.documentElement.scrollWidth - vw;
          const segButtons = Array.from(
            document.querySelectorAll<HTMLButtonElement>(".seg > button"),
          );
          const unselected = segButtons.find((btn) => btn.getAttribute("aria-pressed") === "false");
          const selected = segButtons.find((btn) => btn.getAttribute("aria-pressed") === "true");
          const unselCs = unselected ? getComputedStyle(unselected) : null;
          const selCs = selected ? getComputedStyle(selected) : null;
          const stateRoot = document.querySelector<HTMLInputElement>(
            '[data-testid="af-state-root"]',
          );
          const stateRootCs = stateRoot ? getComputedStyle(stateRoot) : null;
          return {
            overflowX,
            segCount: segButtons.length,
            unselectedBorderRadius: unselCs ? Number.parseFloat(unselCs.borderTopLeftRadius) : null,
            unselectedFontWeight: unselCs ? Number.parseInt(unselCs.fontWeight, 10) : null,
            selectedBorderRadius: selCs ? Number.parseFloat(selCs.borderTopLeftRadius) : null,
            stateRootHasLegacyInClass: stateRoot ? stateRoot.classList.contains("in") : null,
            stateRootBorderTopWidth: stateRootCs
              ? Number.parseFloat(stateRootCs.borderTopWidth)
              : null,
            stateRootBoxShadow: stateRootCs?.boxShadow ?? null,
          };
        });
      };

      const readBots = async () => {
        await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });
        const badge = page.locator('[data-testid="m4-guarantee-grade"] [data-slot="badge"]');
        await expect(badge).toBeVisible({ timeout: 10000 });
        return page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const overflowX = document.documentElement.scrollWidth - vw;
          const badgeEl = document.querySelector<HTMLElement>(
            '[data-testid="m4-guarantee-grade"] [data-slot="badge"]',
          );
          const svg = badgeEl?.querySelector<SVGElement>(":scope > svg") ?? null;
          const span = badgeEl?.querySelector<HTMLElement>(":scope > span") ?? null;
          const nestedSvg = span?.querySelector("svg") ?? null;
          const badgeRect = badgeEl?.getBoundingClientRect() ?? null;
          const svgRect = svg?.getBoundingClientRect() ?? null;
          const spanRect = span?.getBoundingClientRect() ?? null;
          const iconCenterY = svgRect ? svgRect.top + svgRect.height / 2 : null;
          const textCenterY = spanRect ? spanRect.top + spanRect.height / 2 : null;
          const actionBtn = document.querySelector<HTMLButtonElement>(
            '[data-testid="bot-quick-enable-draft-btn"]',
          );
          const actionCs = actionBtn ? getComputedStyle(actionBtn) : null;
          return {
            overflowX,
            directSvgPresent: Boolean(svg),
            nestedSvgInSpan: Boolean(nestedSvg),
            badgeHeight: badgeRect ? Math.round(badgeRect.height * 10) / 10 : null,
            iconTextCenterDeltaY:
              iconCenterY !== null && textCenterY !== null
                ? Math.round(Math.abs(iconCenterY - textCenterY) * 10) / 10
                : null,
            iconLeftOfText:
              svgRect !== null && spanRect !== null ? svgRect.right <= spanRect.left + 1 : null,
            actionBtnColor: actionCs?.color ?? null,
            actionBtnBg: actionCs?.backgroundColor ?? null,
            actionBtnFontSize: actionCs?.fontSize ?? null,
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
      const general = await readGeneral();
      if (outDir) {
        await page.screenshot({ path: join(outDir, `${proofMode}-${theme}-general-1280.png`) });
      }
      const bots = await readBots();
      if (outDir) {
        await page.screenshot({ path: join(outDir, `${proofMode}-${theme}-bots-1280.png`) });
      }

      expect(autonomy.overflowX).toBeLessThanOrEqual(0);
      expect(providers.overflowX).toBeLessThanOrEqual(0);
      expect(general.overflowX).toBeLessThanOrEqual(0);
      expect(bots.overflowX).toBeLessThanOrEqual(0);
      expect(autonomy.cardPadDiffX).not.toBeNull();
      expect(autonomy.cardPadDiffX ?? 999).toBeLessThanOrEqual(1.5);
      expect(autonomy.autoSvgColor).not.toBeNull();
      expect(autonomy.pickBorderRadius).toBe(12);
      expect(autonomy.pickBorderTopWidth).toBe(0);
      expect(providers.smBtnHeight).not.toBeNull();
      expect(general.segCount).toBeGreaterThanOrEqual(2);
      expect(general.unselectedBorderRadius ?? 0).toBeGreaterThanOrEqual(999);
      expect(general.selectedBorderRadius ?? 0).toBeGreaterThanOrEqual(999);
      expect(general.unselectedFontWeight ?? 900).toBeLessThanOrEqual(550);
      expect(general.stateRootHasLegacyInClass).toBe(false);
      expect(general.stateRootBorderTopWidth).toBe(1);
      expect(general.stateRootBoxShadow).toBe("none");
      expect(bots.directSvgPresent).toBe(true);
      expect(bots.nestedSvgInSpan).toBe(false);
      expect(bots.badgeHeight ?? 999).toBeLessThanOrEqual(28);
      expect(bots.iconTextCenterDeltaY ?? 999).toBeLessThanOrEqual(2.5);
      expect(bots.iconLeftOfText).toBe(true);
      expect(bots.actionBtnColor).not.toBeNull();
      expect(bots.actionBtnBg).not.toBeNull();
      expect(bots.actionBtnColor).not.toBe(bots.actionBtnBg);
      expect(bots.actionBtnFontSize).toBe("12.5px");

      if (proofMode === "live") {
        expect(providers.smBtnHeight).toBe(36);
        await page.goto(`${server.url}/settings/autonomy`, { waitUntil: "networkidle" });
        await expect(page.getByTestId("autonomy-cards")).toBeVisible({ timeout: 10000 });
        const colorCheck = await page.evaluate(() => {
          const autoSvg = document.querySelector<SVGElement>(
            '[data-testid="autonomy-cards"] [data-autonomy-level="auto"] svg',
          );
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
        const smBtn = page.locator('[data-testid="add-provider-account-btn"]').first();
        await expect(smBtn).toBeVisible({ timeout: 10000 });
        const sizeCheck = await page.evaluate(() => {
          const btn = document.querySelector<HTMLElement>(
            '[data-testid="add-provider-account-btn"]',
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
        expect(sizeCheck.beforeBtnH).toBe(36);
        expect(sizeCheck.afterBtnH).toBe(44);
        expect(sizeCheck.afterCardBg).toBe(sizeCheck.beforeCardBg);
      }

      if (outDir) {
        writeFileSync(
          join(outDir, `${proofMode}-${theme}-metrics.json`),
          JSON.stringify(
            { proofMode, theme, autonomy, providers, general, bots, pageErrors },
            null,
            2,
          ),
        );
      }
      expect(pageErrors).toEqual([]);
    } finally {
      await server.stop();
    }
  });
}
