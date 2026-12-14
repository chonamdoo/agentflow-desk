import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const outDir = process.env.VERIFY_1080_OUT_DIR;

for (const theme of ["dark", "light"] as const) {
  test(`Composer pinnedBanner frames draft-policy cleanly after scroll-then-expand (${theme})`, async ({
    page,
  }) => {
    const server = await startE2eServer({ pinPath: true });
    const pageErrors: string[] = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    try {
      const authHeaders = {
        Authorization: `Bearer ${server.token}`,
        "Content-Type": "application/json",
      };
      await page.request.post(`${server.url}/api/setup/complete`, {
        headers: authHeaders,
        data: {},
      });
      const projRes = await page.request.post(`${server.url}/api/projects`, {
        headers: authHeaders,
        data: { name: "ID53 Demo Repo", path: server.repo },
      });
      expect(projRes.status()).toBeLessThan(300);
      const projJson = await projRes.json();
      const projectId = projJson.project?.id ?? projJson.id;

      await page.setViewportSize({ width: 1280, height: 800 });
      await page.goto(server.launchUrl, { waitUntil: "networkidle" });
      if (theme === "light") {
        const lightBtn = page.getByRole("button", { name: /라이트 테마|Light theme/i });
        await expect(lightBtn).toBeVisible({ timeout: 10000 });
        await lightBtn.click();
        await page.waitForTimeout(200);
      }

      const results: Record<string, unknown> = {};
      for (const vp of [
        { name: "360", width: 360, height: 740 },
        { name: "390", width: 390, height: 844 },
        { name: "1280", width: 1280, height: 800 },
      ]) {
        await page.setViewportSize({ width: vp.width, height: vp.height });
        await page.goto(`${server.url}/projects/${projectId}/new`, { waitUntil: "networkidle" });
        const textarea = page.locator("textarea").first();
        await expect(textarea).toBeVisible({ timeout: 10000 });

        await page.evaluate(() => {
          const scroller = document.querySelector(
            "[data-testid='new-session'] > div.overflow-y-auto",
          );
          if (scroller && scroller.scrollHeight > scroller.clientHeight) {
            scroller.scrollTop = scroller.scrollHeight;
          }
          window.scrollTo(0, document.body.scrollHeight);
        });
        await page.waitForTimeout(150);

        const expandBtn = page
          .getByRole("button", { name: /더 보기|펼치기|Show more|More/i })
          .first();
        const hadExpand = await expandBtn.isVisible().catch(() => false);
        if (hadExpand) {
          await expandBtn.click();
          await page.waitForTimeout(200);
        }

        const metrics = await page.evaluate(() => {
          const vw = document.documentElement.clientWidth;
          const vh = document.documentElement.clientHeight;
          const overflowX = document.documentElement.scrollWidth - vw;
          const bodyBg = getComputedStyle(document.body).backgroundColor;
          const ta = document.querySelector("textarea");
          const taRect = ta ? ta.getBoundingClientRect() : null;
          const frame = document.querySelector("[data-testid='composer-pinned-banner']");
          const frameStyle = frame ? getComputedStyle(frame) : null;
          const frameRect = frame ? frame.getBoundingClientRect() : null;
          const fieldset = document.querySelector("fieldset");
          const fieldsetRect = fieldset ? fieldset.getBoundingClientRect() : null;
          const policy = document.querySelector("[data-testid='draft-policy']");
          const policyStyle = policy ? getComputedStyle(policy) : null;
          const policyPadDiff = policyStyle
            ? Math.abs(
                (Number.parseFloat(policyStyle.paddingLeft) || 0) -
                  (Number.parseFloat(policyStyle.paddingRight) || 0),
              )
            : 0;
          const wrapper = fieldset?.parentElement?.parentElement ?? null;
          const wrapperStyle = wrapper ? getComputedStyle(wrapper) : null;
          const wrapperPadDiff = wrapperStyle
            ? Math.abs(
                (Number.parseFloat(wrapperStyle.paddingLeft) || 0) -
                  (Number.parseFloat(wrapperStyle.paddingRight) || 0),
              )
            : 0;
          const scroller = document.querySelector(
            "[data-testid='new-session'] > div.overflow-y-auto",
          );
          const scrollerRect = scroller ? scroller.getBoundingClientRect() : null;

          return {
            vw,
            vh,
            overflowX,
            bodyBg,
            taInsideRight: taRect ? taRect.right <= vw + 0.5 : false,
            framePresent: Boolean(frame),
            frameBg: frameStyle?.backgroundColor ?? null,
            frameBorderTopWidth: frameStyle ? Number.parseFloat(frameStyle.borderTopWidth) || 0 : 0,
            frameBorderLeftWidth: frameStyle
              ? Number.parseFloat(frameStyle.borderLeftWidth) || 0
              : 0,
            frameBorderRightWidth: frameStyle
              ? Number.parseFloat(frameStyle.borderRightWidth) || 0
              : 0,
            frameBorderBottomWidth: frameStyle
              ? Number.parseFloat(frameStyle.borderBottomWidth) || 0
              : 0,
            frameRadiusTopLeft: frameStyle
              ? Number.parseFloat(frameStyle.borderTopLeftRadius) || 0
              : 0,
            frameToFieldsetGapPx:
              frameRect && fieldsetRect
                ? Math.round(Math.abs(fieldsetRect.top - frameRect.bottom) * 10) / 10
                : null,
            scrollerToFrameGapPx:
              scrollerRect && frameRect
                ? Math.round((frameRect.top - scrollerRect.bottom) * 10) / 10
                : null,
            policyPadDiff,
            wrapperPadDiff,
          };
        });

        expect(metrics.overflowX).toBeLessThanOrEqual(0);
        expect(metrics.taInsideRight).toBe(true);
        expect(metrics.framePresent).toBe(true);
        expect(metrics.frameBg).not.toBe("rgba(0, 0, 0, 0)");
        expect(metrics.frameBg).not.toBe("transparent");
        expect(metrics.frameBorderTopWidth).toBeGreaterThanOrEqual(1);
        expect(metrics.frameBorderLeftWidth).toBeGreaterThanOrEqual(1);
        expect(metrics.frameBorderRightWidth).toBeGreaterThanOrEqual(1);
        expect(metrics.frameRadiusTopLeft).toBeGreaterThanOrEqual(12);
        expect(metrics.frameToFieldsetGapPx).toBeLessThanOrEqual(1);
        expect(metrics.scrollerToFrameGapPx).toBeGreaterThanOrEqual(6);
        expect(metrics.policyPadDiff).toBeLessThanOrEqual(1.5);
        expect(metrics.wrapperPadDiff).toBeLessThanOrEqual(1.5);

        if (outDir) {
          await page.screenshot({ path: join(outDir, `${theme}-id53-new-${vp.name}.png`) });
        }
        results[vp.name] = { hadExpand, ...metrics };
      }

      console.log(JSON.stringify({ theme, results, pageErrors }));
      expect(pageErrors).toEqual([]);
    } finally {
      await server.stop();
    }
  });
}
