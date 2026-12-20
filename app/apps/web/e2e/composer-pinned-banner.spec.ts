import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

const phase = process.env.MATCHED_PHASE === "before" ? "before" : "after";
const outDir = process.env.MATCHED_OUT_DIR;

const BLOCKED_DEFAULT = "gpt-6.3-astra";
const ALLOWED_MODELS = [
  "gpt-5.1-alpha",
  "gpt-5.2-beta",
  "gpt-5.3-gamma",
  "gpt-5.4-delta",
  "gpt-5.5-epsilon",
  "gpt-5.6-zeta",
  "gpt-5.7-eta",
  "gpt-5.8-theta",
  "gpt-5.9-iota",
  "gpt-5.10-kappa",
] as const;

for (const theme of ["dark", "light"] as const) {
  test(`Composer pinnedBanner frames draft-policy cleanly after scroll-then-expand (${theme})`, async ({
    page,
  }) => {
    const modelEntries = [
      `{"model":"${BLOCKED_DEFAULT}","isDefault":true}`,
      ...ALLOWED_MODELS.map((model) => `{"model":"${model}"}`),
    ].join(",");

    const server = await startE2eServer({
      pinPath: true,
      env: (base, env) => {
        const bin = join(base, "pinned-banner-probe");
        writeFileSync(
          bin,
          `#!/bin/sh
if [ "$1" = app-server ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*) echo '{"id":1,"result":{}}' ;;
      *'"method":"account/read"'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}' ;;
      *'"method":"model/list"'*) echo '{"id":2,"result":{"data":[${modelEntries}]}}'; exit 0 ;;
      *) echo '{"id":3,"result":{}}' ;;
    esac
  done
  exit 0
fi
exit 0
`,
          { mode: 0o755 },
        );
        return {
          ...env,
          AFDESK_TEST_PROVIDER_BIN: bin,
          AFDESK_TEST_DISCOVERY_BIN_CODEX: bin,
          AFDESK_TEST_DISCOVERY_BIN_CLAUDE: join(base, "unavailable"),
          AFDESK_TEST_DISCOVERY_BIN_AGY: join(base, "unavailable"),
        };
      },
    });
    const pageErrors: string[] = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    try {
      const api = async (method: string, path: string, data: unknown) => {
        const res = await page.request.fetch(`${server.url}/api${path}`, {
          method,
          headers: {
            Authorization: `Bearer ${server.token}`,
            "Content-Type": "application/json",
          },
          data,
        });
        expect(res.ok(), `${method} ${path} ${res.status()}`).toBe(true);
        return res.json();
      };

      await api("POST", "/setup/complete", {});
      await api("PATCH", "/settings", {
        appearance: { language: "ko", theme: "dark" },
        providers: {
          allowlist: ALLOWED_MODELS.map((model) => ({
            provider: "codex",
            account: "default",
            model,
          })),
        },
      });
      const projJson = await api("POST", "/projects", {
        name: "ID53 Matched Repo",
        path: server.repo,
      });
      const projectId = projJson.project?.id ?? projJson.id;

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(server.launchUrl, { waitUntil: "networkidle" });
      await expect(page.locator("html")).toHaveClass(/\bdark\b/);
      if (theme === "light") {
        const lightBtn = (await openSidebarActions(page)).getByRole("button", {
          name: /라이트 테마|Light theme/i,
        });
        await expect(lightBtn).toBeVisible({ timeout: 10000 });
        await lightBtn.click();
        await expect(page.locator("html")).not.toHaveClass(/\bdark\b/);
      }

      const measure = async () =>
        page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const vh = document.documentElement.clientHeight;
          const overflowX = document.documentElement.scrollWidth - vw;
          const bodyBg = getComputedStyle(document.body).backgroundColor;
          const projectTitle =
            document
              .querySelector("[data-testid='new-session-canvas-project']")
              ?.textContent?.trim() ?? "";
          const scroller = document.querySelector<HTMLElement>(
            "[data-testid='new-session'] > div.overflow-y-auto",
          );
          const scrollerRect = scroller ? scroller.getBoundingClientRect() : null;
          const startCard =
            document.querySelector<HTMLElement>("[data-testid='new-session-starters'] button") ??
            document.querySelector<HTMLElement>("[data-testid='new-session'] button.text-left") ??
            document.querySelector<HTMLElement>("[data-testid='new-session'] .card");
          const startCardRect = startCard ? startCard.getBoundingClientRect() : null;
          const policy = document.querySelector<HTMLElement>("[data-testid='draft-policy']");
          const policyRect = policy ? policy.getBoundingClientRect() : null;
          const policyStyle = policy ? getComputedStyle(policy) : null;
          const chips = policy
            ? Array.from(policy.querySelectorAll<HTMLButtonElement>("button.chip"))
            : [];
          const retryBtn = chips.find((b) => b.textContent?.includes("다시 확인")) ?? null;
          const modelChips = chips.filter((b) => b !== retryBtn);
          const lastModelChip = modelChips.length > 0 ? modelChips[modelChips.length - 1] : null;
          const lastModelRect = lastModelChip ? lastModelChip.getBoundingClientRect() : null;
          const retryRect = retryBtn ? retryBtn.getBoundingClientRect() : null;

          const frame = document.querySelector<HTMLElement>(
            "[data-testid='composer-pinned-banner']",
          );
          const frameStyle = frame ? getComputedStyle(frame) : null;
          const frameRect = frame ? frame.getBoundingClientRect() : null;
          const fieldset = document.querySelector<HTMLElement>(
            "[data-testid='new-session'] fieldset:has(textarea)",
          );
          const fieldsetStyle = fieldset ? getComputedStyle(fieldset) : null;
          const fieldsetRect = fieldset ? fieldset.getBoundingClientRect() : null;
          const ta = fieldset?.querySelector<HTMLElement>("textarea");
          const taRect = ta ? ta.getBoundingClientRect() : null;
          const wrapper = fieldset?.parentElement?.parentElement ?? null;
          const wrapperStyle = wrapper ? getComputedStyle(wrapper) : null;

          const overlapArea = (a: DOMRect | null, b: DOMRect | null) => {
            if (!a || !b) return 0;
            const ox = Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left));
            const oy = Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
            return Math.round(ox * oy * 10) / 10;
          };

          const preflightModel =
            document.querySelector("[data-preflight='model']")?.textContent?.trim() ?? null;

          return {
            vw,
            vh,
            overflowX,
            bodyBg,
            projectTitle,
            activeElementTag: document.activeElement?.tagName ?? null,
            outerScrollTop: scroller ? Math.round(scroller.scrollTop) : 0,
            outerMaxScroll: scroller
              ? Math.round(scroller.scrollHeight - scroller.clientHeight)
              : 0,
            startCardY: startCardRect ? Math.round(startCardRect.top * 10) / 10 : null,
            policyPresent: Boolean(policy),
            innerScrollTop: policy ? Math.round(policy.scrollTop) : null,
            innerScrollHeight: policy ? Math.round(policy.scrollHeight) : null,
            innerClientHeight: policy ? Math.round(policy.clientHeight) : null,
            innerMaxScroll: policy ? Math.round(policy.scrollHeight - policy.clientHeight) : null,
            chipCount: chips.length,
            firstChipText: modelChips[0]?.textContent?.trim() ?? null,
            lastChipText: lastModelChip?.textContent?.trim() ?? null,
            lastModelVisibleInPolicy:
              policyRect && lastModelRect
                ? lastModelRect.top >= policyRect.top - 1 &&
                  lastModelRect.bottom <= policyRect.bottom + 1
                : false,
            retryVisibleInPolicy:
              policyRect && retryRect
                ? retryRect.top >= policyRect.top - 1 && retryRect.bottom <= policyRect.bottom + 1
                : false,
            framePresent: Boolean(frame),
            frameBg: frameStyle?.backgroundColor ?? null,
            frameBorderTopWidth: frameStyle ? Number.parseFloat(frameStyle.borderTopWidth) || 0 : 0,
            frameBorderLeftWidth: frameStyle
              ? Number.parseFloat(frameStyle.borderLeftWidth) || 0
              : 0,
            frameBorderRightWidth: frameStyle
              ? Number.parseFloat(frameStyle.borderRightWidth) || 0
              : 0,
            frameRadiusTopLeft: frameStyle
              ? Number.parseFloat(frameStyle.borderTopLeftRadius) || 0
              : 0,
            fieldsetBorderTopWidth: fieldsetStyle
              ? Number.parseFloat(fieldsetStyle.borderTopWidth) || 0
              : null,
            frameToFieldsetGapPx:
              frameRect && fieldsetRect
                ? Math.round(Math.abs(fieldsetRect.top - frameRect.bottom) * 10) / 10
                : null,
            scrollerToFrameGapPx:
              scrollerRect && (frameRect ?? policyRect)
                ? Math.round(((frameRect ?? policyRect)?.top ?? 0) - scrollerRect.bottom)
                : null,
            taInsideRight: taRect ? taRect.right <= vw + 0.5 : false,
            policyPadDiffX: policyStyle
              ? Math.abs(
                  (Number.parseFloat(policyStyle.paddingLeft) || 0) -
                    (Number.parseFloat(policyStyle.paddingRight) || 0),
                )
              : null,
            policyPadDiffY: policyStyle
              ? Math.abs(
                  (Number.parseFloat(policyStyle.paddingTop) || 0) -
                    (Number.parseFloat(policyStyle.paddingBottom) || 0),
                )
              : null,
            wrapperPadDiffX: wrapperStyle
              ? Math.abs(
                  (Number.parseFloat(wrapperStyle.paddingLeft) || 0) -
                    (Number.parseFloat(wrapperStyle.paddingRight) || 0),
                )
              : null,
            composerOverlapPx2: overlapArea(policyRect, fieldsetRect),
            policyToTaOverlapPx2: overlapArea(policyRect, taRect),
            preflightModel,
          };
        });

      const report: Record<string, unknown> = { phase, theme, viewports: {}, interactive360: null };
      const lastAllowedModel = "gpt-5.10-kappa";

      for (const vp of [
        { name: "1280", width: 1280, height: 800, expectExpand: false },
        { name: "390", width: 390, height: 844, expectExpand: true },
        { name: "360", width: 360, height: 740, expectExpand: true },
      ]) {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto(`${server.url}/projects/${projectId}/new`, { waitUntil: "networkidle" });
        await expect(page.locator("textarea").first()).toBeVisible({ timeout: 10000 });
        await expect(page.getByTestId("draft-policy")).toBeVisible({ timeout: 10000 });
        if (phase === "after") {
          await expect(page.getByTestId("composer-pinned-banner")).toBeVisible({ timeout: 10000 });
        }

        const expandBtn = page.getByTestId("starter-expand-mobile");
        let hadExpand = false;
        if (vp.expectExpand) {
          await expect(expandBtn).toBeVisible({ timeout: 10000 });
          await expect(expandBtn).toHaveAttribute("aria-expanded", "false");
          await expandBtn.click();
          await expect(expandBtn).toHaveAttribute("aria-expanded", "true");
          hadExpand = true;
        }
        expect(hadExpand).toBe(vp.expectExpand);

        const targetOuter = await page.evaluate(() => {
          (document.activeElement as HTMLElement | null)?.blur?.();
          const scroller = document.querySelector<HTMLElement>(
            "[data-testid='new-session'] > div.overflow-y-auto",
          );
          const nextOuter = scroller
            ? Math.min(200, Math.max(0, scroller.scrollHeight - scroller.clientHeight))
            : 0;
          if (scroller) scroller.scrollTop = nextOuter;
          const policy = document.querySelector<HTMLElement>("[data-testid='draft-policy']");
          if (policy) policy.scrollTop = 0;
          return Math.round(nextOuter);
        });

        await expect
          .poll(async () => {
            const m = await measure();
            return (
              m.outerScrollTop === targetOuter &&
              m.innerScrollTop === 0 &&
              m.activeElementTag === "BODY"
            );
          })
          .toBe(true);

        const topMetrics = await measure();
        expect(topMetrics.overflowX).toBeLessThanOrEqual(0);
        expect(topMetrics.taInsideRight).toBe(true);
        expect(topMetrics.policyPresent).toBe(true);
        expect(topMetrics.policyPadDiffX).not.toBeNull();
        expect(topMetrics.policyPadDiffY).not.toBeNull();
        expect(topMetrics.wrapperPadDiffX).not.toBeNull();
        expect(topMetrics.policyPadDiffX ?? 999).toBeLessThanOrEqual(1.5);
        expect(topMetrics.policyPadDiffY ?? 999).toBeLessThanOrEqual(1.5);
        expect(topMetrics.wrapperPadDiffX ?? 999).toBeLessThanOrEqual(1.5);
        expect(topMetrics.composerOverlapPx2).toBe(0);
        expect(topMetrics.policyToTaOverlapPx2).toBe(0);
        if (phase === "after") {
          expect(topMetrics.framePresent).toBe(true);
          expect(topMetrics.frameBg).not.toBe("rgba(0, 0, 0, 0)");
          expect(topMetrics.frameBg).not.toBe("transparent");
          expect(topMetrics.frameBorderTopWidth).toBeGreaterThanOrEqual(1);
          expect(topMetrics.frameBorderLeftWidth).toBeGreaterThanOrEqual(1);
          expect(topMetrics.frameBorderRightWidth).toBeGreaterThanOrEqual(1);
          expect(topMetrics.frameRadiusTopLeft).toBeGreaterThanOrEqual(12);
          expect(topMetrics.frameToFieldsetGapPx).not.toBeNull();
          expect(topMetrics.frameToFieldsetGapPx ?? 999).toBeLessThanOrEqual(1);
          expect(topMetrics.scrollerToFrameGapPx).not.toBeNull();
          expect(topMetrics.scrollerToFrameGapPx ?? 0).toBeGreaterThanOrEqual(6);
        }
        if (outDir) {
          await page.screenshot({ path: join(outDir, `${theme}-top-${vp.name}.png`) });
        }

        await page.evaluate(() => {
          const policy = document.querySelector<HTMLElement>("[data-testid='draft-policy']");
          if (policy) {
            policy.scrollTop = policy.scrollHeight - policy.clientHeight;
          }
        });
        await expect
          .poll(async () => {
            const m = await measure();
            if (m.innerMaxScroll === null || m.innerScrollTop === null) return false;
            return m.innerScrollTop >= m.innerMaxScroll - 1;
          })
          .toBe(true);

        const bottomMetrics = await measure();
        expect(bottomMetrics.overflowX).toBeLessThanOrEqual(0);
        expect(bottomMetrics.taInsideRight).toBe(true);
        expect(bottomMetrics.policyPresent).toBe(true);
        expect(bottomMetrics.policyPadDiffX ?? 999).toBeLessThanOrEqual(1.5);
        expect(bottomMetrics.policyPadDiffY ?? 999).toBeLessThanOrEqual(1.5);
        expect(bottomMetrics.wrapperPadDiffX ?? 999).toBeLessThanOrEqual(1.5);
        expect(bottomMetrics.composerOverlapPx2).toBe(0);
        expect(bottomMetrics.policyToTaOverlapPx2).toBe(0);
        if (vp.name === "360") {
          expect(bottomMetrics.innerMaxScroll ?? 0).toBeGreaterThan(0);
        }
        expect(bottomMetrics.lastModelVisibleInPolicy).toBe(true);
        expect(bottomMetrics.retryVisibleInPolicy).toBe(true);
        if (outDir) {
          await page.screenshot({ path: join(outDir, `${theme}-bottom-${vp.name}.png`) });
        }

        (report.viewports as Record<string, unknown>)[vp.name] = {
          hadExpand,
          top: topMetrics,
          bottom: bottomMetrics,
        };

        if (vp.name === "360") {
          const retryButton = page
            .getByTestId("draft-policy")
            .getByRole("button", { name: "다시 확인" });
          await expect(retryButton).toBeVisible();
          const [policyEvalResp] = await Promise.all([
            page.waitForResponse(
              (resp) =>
                resp.url().includes("/api/policy/evaluate") && resp.request().method() === "POST",
            ),
            retryButton.click(),
          ]);
          expect(policyEvalResp.status()).toBeLessThan(400);
          await expect(retryButton).toBeEnabled();

          const afterRetryMetrics = await measure();
          expect(afterRetryMetrics.overflowX).toBeLessThanOrEqual(0);
          expect(afterRetryMetrics.taInsideRight).toBe(true);
          expect(afterRetryMetrics.composerOverlapPx2).toBe(0);
          expect(afterRetryMetrics.policyToTaOverlapPx2).toBe(0);

          await page.evaluate(() => {
            const policy = document.querySelector<HTMLElement>("[data-testid='draft-policy']");
            if (policy) {
              policy.scrollTop = policy.scrollHeight - policy.clientHeight;
            }
          });
          await expect
            .poll(async () => {
              const m = await measure();
              return m.lastModelVisibleInPolicy;
            })
            .toBe(true);

          const preflightBeforeSelect = afterRetryMetrics.preflightModel;
          const bottomModelBtn = page
            .getByTestId("draft-policy")
            .getByRole("button", { name: `codex · ${lastAllowedModel} · default` });
          await expect(bottomModelBtn).toBeVisible();
          await bottomModelBtn.click();
          await expect(page.locator("[data-preflight='model']")).toContainText(lastAllowedModel);
          await expect(page.getByTestId("draft-policy")).toBeHidden();

          const afterSelectMetrics = await measure();
          expect(afterSelectMetrics.overflowX).toBeLessThanOrEqual(0);
          expect(afterSelectMetrics.taInsideRight).toBe(true);
          expect(afterSelectMetrics.policyPresent).toBe(false);
          if (outDir) {
            await page.screenshot({ path: join(outDir, `${theme}-after-select-360.png`) });
          }

          report.interactive360 = {
            retryResponseStatus: policyEvalResp.status(),
            afterRetryOverflowX: afterRetryMetrics.overflowX,
            afterRetryPolicyPresent: afterRetryMetrics.policyPresent,
            clickedBottomModelLabel: `codex · ${lastAllowedModel} · default`,
            preflightBeforeSelect,
            preflightAfterSelect: afterSelectMetrics.preflightModel,
            policyClearedAfterSelect: !afterSelectMetrics.policyPresent,
            afterSelectOverflowX: afterSelectMetrics.overflowX,
            afterSelectTaInsideRight: afterSelectMetrics.taInsideRight,
          };
        }
      }

      expect(pageErrors).toEqual([]);
      if (outDir) {
        writeFileSync(
          join(outDir, `${theme}-metrics.json`),
          JSON.stringify({ ...report, pageErrors }, null, 2),
        );
      }
      console.log(
        JSON.stringify({ phase, theme, interactive360: report.interactive360, pageErrors }),
      );
    } finally {
      await server.stop();
    }
  });
}
