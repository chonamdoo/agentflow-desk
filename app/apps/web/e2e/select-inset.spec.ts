import { writeFileSync } from "node:fs";
import { expect, type Locator, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

async function measure(control: Locator, touch: boolean) {
  await control.scrollIntoViewIfNeeded();
  await expect(control).toBeInViewport({ ratio: 1 });
  const box = await control.evaluate((node) => {
    const rect = node.getBoundingClientRect();
    const css = getComputedStyle(node);
    const icon = node.querySelector("svg")?.getBoundingClientRect();
    return {
      width: rect.width,
      height: rect.height,
      paddingEnd: css.paddingInlineEnd,
      position: css.backgroundPositionX,
      inset: icon ? rect.right - Number.parseFloat(css.borderRightWidth) - icon.right : null,
      iconWidth: icon?.width ?? css.backgroundSize,
      coarse: matchMedia("(pointer: coarse)").matches,
    };
  });
  expect(box.coarse).toBe(touch);
  if (touch) {
    expect(box.width).toBeGreaterThanOrEqual(44);
    expect(box.height).toBeGreaterThanOrEqual(44);
  }
  return box;
}

for (const [width, height] of [
  [360, 740],
  [360, 800],
  [390, 844],
  [1280, 800],
  [1440, 900],
] as const) {
  const touch = width < 768;
  test.describe(`single-choice controls ${width}x${height}`, () => {
    test.use({ viewport: { width, height }, hasTouch: touch });
    test("reserve the same trailing inset and support keyboard selection", async ({
      page,
    }, info) => {
      const server = await startE2eServer();
      try {
        await page.goto(server.launchUrl);
        const origin = new URL(server.launchUrl).origin;
        const setup = await page.request.post(`${origin}/api/setup/complete`, { data: {} });
        expect(setup.ok()).toBeTruthy();
        for (const theme of ["dark", "light"]) {
          const settings = await page.request.patch(`${origin}/api/settings`, {
            data: { appearance: { language: "ko", theme } },
          });
          expect(settings.ok()).toBeTruthy();
          const name = `${theme}-${width}x${height}`;
          let section = null;
          if (touch) {
            await page.goto(`${origin}/settings`);
            await page.getByTestId("settings-mobile-back-btn").tap();
            const sections = page.getByTestId("settings-section-picker");
            await sections.locator('[data-section="github"]').press("Enter");
            await expect(page.getByTestId("settings-section-heading")).toHaveText("GitHub");
            await page.getByTestId("settings-mobile-back-btn").tap();
            await sections.locator('[data-section="providers"]').tap();
            await expect(page.getByTestId("settings-section-heading")).toHaveText("모델 · 계정");
            await page.getByRole("button", { name: "계정 추가", exact: true }).tap();
            const native = page
              .getByTestId("add-account-dialog")
              .getByRole("combobox", { name: "프로바이더", exact: true });
            await expect(native).toBeVisible();
            await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
            await expect(native).toHaveCSS("background-image", /svg/);
            section = await measure(native, touch);
            expect(section.paddingEnd).toBe("38px");
            expect(section.position).toBe("calc(100% - 12px)");
            expect(section.iconWidth).toBe("16px 16px");
            await native.screenshot({ path: info.outputPath(`section-${name}.png`) });
            await native.evaluate((node) => node.setAttribute("dir", "rtl"));
            await expect(native).toHaveCSS("background-position-x", "12px");
            await native.evaluate((node) => node.removeAttribute("dir"));
            await page.emulateMedia({ forcedColors: "active" });
            await expect(native).toHaveCSS("appearance", "auto");
            await page.emulateMedia({ forcedColors: "none" });
            await native.focus();
            await expect(native).toBeFocused();
            await native.press("g");
            await expect(native).toHaveValue("gemini");
            await native.selectOption("codex");
            await expect(native).toHaveValue("codex");
            await page.keyboard.press("Escape");
          }
          await page.goto(`${origin}/health-studio`);
          await page.getByTestId("health-studio-tab-hill-climb").click();
          await expect(page.locator("html")).toHaveCSS("color-scheme", theme);
          const rounds = page.getByTestId("hill-climb-max-rounds-select");
          await expect(rounds).toBeVisible();
          const trigger = await measure(rounds, touch);
          expect(trigger.inset).toBe(12);
          expect(trigger.iconWidth).toBe(16);
          await rounds.screenshot({ path: info.outputPath(`rounds-${name}.png`) });
          await page.screenshot({ path: info.outputPath(`studio-${name}.png`) });
          await rounds.press("Enter");
          await expect(page.getByRole("listbox")).toBeVisible();
          await expect(page.getByRole("option", { selected: true })).toBeFocused();
          await page.keyboard.press("Home");
          await expect(page.getByRole("option", { name: "1라운드", exact: true })).toBeFocused();
          await page.keyboard.press("Enter");
          await expect(rounds).toHaveText("1라운드");
          await expect(rounds).toBeFocused();
          if (touch) await rounds.tap();
          else await rounds.click();
          await page.getByRole("option", { name: "2라운드", exact: true }).click();
          await expect(rounds).toHaveText("2라운드");
          writeFileSync(
            info.outputPath(`geometry-${name}.json`),
            JSON.stringify({ width, height, theme, section, trigger }, null, 2),
          );
        }
      } finally {
        await server.stop();
      }
    });
  });
}
