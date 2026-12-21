import { expect, type Locator, type Page } from "@playwright/test";

type ComposerContextSource = "plus_extras" | "model_menu";

export type OpenedComposerContext = {
  source: ComposerContextSource;
  surface: Locator;
  hasAttachAction: boolean;
  close: () => Promise<void>;
};

const CONTEXT_NAME = /컨텍스트|대화 문맥|Context/i;
const ATTACH_NAME = /^(파일 첨부|Attach files)$/;
const INPUT_TOOLS_NAME = /^(입력 도구|Input tools)$/;

export async function assertNoStandaloneComposerContextBetweenModelAndMic(
  composer: Locator,
  label: string,
): Promise<void> {
  const tools = composer.locator(".message-tools").first();
  await expect(tools, `${label}: composer toolbar should be visible`).toBeVisible({
    timeout: 15_000,
  });
  await expect(
    tools.locator('[data-composer-picker="context"]'),
    `${label}: standalone context control must not remain in toolbar`,
  ).toHaveCount(0);

  const leftPlus = tools.locator("button.message-attach").first();
  const model = tools.locator('button[data-composer-picker="model"]').first();
  const mic = tools.locator(".message-voice button").first();
  const submitOrStop = tools
    .locator("button[data-composer-submit], button[data-composer-stop]")
    .first();

  await expect(leftPlus, `${label}: left + control should be visible`).toBeVisible();
  await expect(model, `${label}: model picker should be visible`).toBeVisible();
  await expect(mic, `${label}: microphone button should be visible`).toBeVisible();
  await expect(submitOrStop, `${label}: submit or stop button should be visible`).toBeVisible();

  const [plusBox, modelBox, micBox, submitBox] = await Promise.all([
    leftPlus.boundingBox(),
    model.boundingBox(),
    mic.boundingBox(),
    submitOrStop.boundingBox(),
  ]);
  expect(plusBox, `${label}: left + bounding box`).not.toBeNull();
  expect(modelBox, `${label}: model bounding box`).not.toBeNull();
  expect(micBox, `${label}: mic bounding box`).not.toBeNull();
  expect(submitBox, `${label}: submit/stop bounding box`).not.toBeNull();
  if (!plusBox || !modelBox || !micBox || !submitBox) return;

  expect(plusBox.x + plusBox.width, `${label}: + sits left of model`).toBeLessThanOrEqual(
    modelBox.x + 1,
  );
  expect(modelBox.x + modelBox.width, `${label}: model sits left of mic`).toBeLessThanOrEqual(
    micBox.x + 1,
  );
  expect(micBox.x + micBox.width, `${label}: mic sits left of submit/stop`).toBeLessThanOrEqual(
    submitBox.x + 1,
  );

  const controlsBetweenModelAndMic = await tools.evaluate(
    (toolbar, bounds) => {
      const modelEl = toolbar.querySelector('button[data-composer-picker="model"]');
      const micEl = toolbar.querySelector(".message-voice button");
      const found: string[] = [];
      for (const el of Array.from(toolbar.querySelectorAll('button, [role="button"], a'))) {
        if (el === modelEl || el === micEl) continue;
        const style = getComputedStyle(el);
        if (
          style.display === "none" ||
          style.visibility === "hidden" ||
          Number.parseFloat(style.opacity) === 0
        ) {
          continue;
        }
        const rect = el.getBoundingClientRect();
        if (rect.width <= 0 || rect.height <= 0) continue;
        const cx = rect.x + rect.width / 2;
        const verticallyAligned =
          rect.bottom >= bounds.rowTop - 4 && rect.top <= bounds.rowBottom + 4;
        if (verticallyAligned && cx > bounds.modelRight - 1 && cx < bounds.micLeft + 1) {
          found.push(
            el.getAttribute("data-composer-picker") ??
              el.getAttribute("aria-label") ??
              el.getAttribute("data-testid") ??
              el.tagName.toLowerCase(),
          );
        }
      }
      return found;
    },
    {
      modelRight: modelBox.x + modelBox.width,
      micLeft: micBox.x,
      rowTop: Math.min(modelBox.y, micBox.y),
      rowBottom: Math.max(modelBox.y + modelBox.height, micBox.y + micBox.height),
    },
  );
  expect(
    controlsBetweenModelAndMic,
    `${label}: no fourth visible control may sit between model and microphone`,
  ).toEqual([]);
}

export async function assertDirectPlusAttachPreserved(
  composer: Locator,
  label: string,
): Promise<void> {
  const tools = composer.locator(".message-tools").first();
  const plusTrigger = tools.locator("button.message-attach").first();
  await expect(plusTrigger, `${label}: direct + attach button should be visible`).toBeVisible();
  await expect(
    plusTrigger,
    `${label}: direct + button should preserve attach aria-label`,
  ).toHaveAttribute("aria-label", ATTACH_NAME);
  await expect(
    plusTrigger,
    `${label}: direct + button should stay a direct attach trigger`,
  ).not.toHaveAttribute("aria-haspopup", /.+/);
  await expect(
    plusTrigger,
    `${label}: direct + button should not expose aria-expanded`,
  ).not.toHaveAttribute("aria-expanded", /.+/);
}

export async function assertStablePlusInputToolsMenu(
  composer: Locator,
  label: string,
): Promise<void> {
  const tools = composer.locator(".message-tools").first();
  const plusTrigger = tools.locator("button.message-attach").first();
  await expect(plusTrigger, `${label}: + Input tools button should be visible`).toBeVisible();
  await expect(
    plusTrigger,
    `${label}: + trigger should expose Input tools aria-label`,
  ).toHaveAttribute("aria-label", INPUT_TOOLS_NAME);
  await expect(
    plusTrigger,
    `${label}: + trigger should expose aria-haspopup="menu"`,
  ).toHaveAttribute("aria-haspopup", "menu");
  await expect(
    plusTrigger,
    `${label}: closed + trigger should expose aria-expanded="false"`,
  ).toHaveAttribute("aria-expanded", "false");
}

export async function assertNoStandaloneBotComposerContext(
  form: Locator,
  label: string,
): Promise<void> {
  const tools = form.locator(".message-tools").first();
  await expect(tools, `${label}: bot composer toolbar should be visible`).toBeVisible({
    timeout: 15_000,
  });
  await expect(
    tools.locator('[data-composer-picker="context"]'),
    `${label}: bot standalone context control must not remain in toolbar`,
  ).toHaveCount(0);

  const exposedContextButtons = await tools.evaluate((toolbar) => {
    const pattern = /컨텍스트|대화 문맥|context/i;
    const found: string[] = [];
    for (const el of Array.from(toolbar.querySelectorAll('button, [role="button"]'))) {
      const style = getComputedStyle(el);
      if (
        style.display === "none" ||
        style.visibility === "hidden" ||
        Number.parseFloat(style.opacity) === 0
      ) {
        continue;
      }
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) continue;
      const aria = el.getAttribute("aria-label") ?? "";
      const title = el.getAttribute("title") ?? "";
      const text = el.textContent?.trim() ?? "";
      if (pattern.test(aria) || pattern.test(title) || pattern.test(text)) {
        found.push(aria || title || text);
      }
    }
    return found;
  });
  expect(
    exposedContextButtons,
    `${label}: no standalone context button may stay directly in bot toolbar`,
  ).toEqual([]);
}

async function activateControl(locator: Locator, isTouch: boolean): Promise<void> {
  if (isTouch) {
    await locator.tap();
    return;
  }
  await locator.click();
}

export async function openPlusContextDialog(
  page: Page,
  composer: Locator,
  options?: { isTouch?: boolean; label?: string },
): Promise<OpenedComposerContext> {
  const isTouch = options?.isTouch ?? false;
  const label = options?.label ?? "plus-context";
  const tools = composer.locator(".message-tools").first();
  const plusTrigger = tools.locator("button.message-attach").first();
  await assertStablePlusInputToolsMenu(composer, label);

  await activateControl(plusTrigger, isTouch);
  const menu = page.getByRole("menu").last();
  await expect(menu, `${label}: + Input tools menu should open`).toBeVisible({ timeout: 5_000 });
  await expect(menu, `${label}: + Input tools menu should stay in viewport`).toBeInViewport({
    ratio: 1,
  });
  const attachItem = menu.getByRole("menuitem", { name: ATTACH_NAME });
  await expect(attachItem, `${label}: + menu should include attach item`).toBeVisible();
  const contextItem = menu.locator('[data-composer-picker="context"]');
  await expect(contextItem, `${label}: + menu should include context item`).toHaveCount(1);
  await expect(contextItem, `${label}: + menu context item should be visible`).toBeVisible();

  await activateControl(contextItem, isTouch);
  await expect(menu, `${label}: + menu should close after selecting context`).toBeHidden();
  const contextDialog = page.getByRole("dialog", { name: CONTEXT_NAME }).last();
  await expect(contextDialog, `${label}: context dialog should open`).toBeVisible({
    timeout: 5_000,
  });
  await expect(contextDialog, `${label}: context dialog should stay in viewport`).toBeInViewport({
    ratio: 1,
  });
  await expect(
    contextDialog.getByTestId("context-window-reading"),
    `${label}: context dialog should show reading`,
  ).toBeVisible();

  return {
    source: "plus_extras",
    surface: contextDialog,
    hasAttachAction: true,
    close: async () => {
      await page.keyboard.press("Escape");
      await expect(contextDialog, `${label}: context dialog should close on Escape`).toBeHidden();
      await expect(
        plusTrigger,
        `${label}: Escape from context dialog should restore focus to +`,
      ).toBeFocused();
    },
  };
}

export async function openModelMenuContext(
  page: Page,
  composer: Locator,
  options?: { isTouch?: boolean; label?: string },
): Promise<OpenedComposerContext> {
  const isTouch = options?.isTouch ?? false;
  const label = options?.label ?? "model-menu-context";
  const tools = composer.locator(".message-tools").first();
  const modelTrigger = tools.locator('button[data-composer-picker="model"]').first();
  await expect(modelTrigger, `${label}: model picker trigger should be visible`).toBeVisible();

  await activateControl(modelTrigger, isTouch);
  const modelPicker = page.getByTestId("model-picker");
  await expect(modelPicker, `${label}: model picker should open`).toBeVisible({ timeout: 5_000 });
  await expect(modelPicker, `${label}: model picker should stay in viewport`).toBeInViewport({
    ratio: 1,
  });
  await expect(
    modelPicker.locator('[data-composer-picker="context"]'),
    `${label}: model picker should not render duplicate context trigger`,
  ).toHaveCount(0);
  const modelReading = modelPicker.getByTestId("context-window-reading").first();
  await modelReading.scrollIntoViewIfNeeded();
  await expect(
    modelReading,
    `${label}: model picker footer should show context reading`,
  ).toBeVisible();

  return {
    source: "model_menu",
    surface: modelPicker,
    hasAttachAction: false,
    close: async () => {
      await page.keyboard.press("Escape");
      await expect(modelPicker, `${label}: model picker should close on Escape`).toBeHidden();
      await expect(
        modelTrigger,
        `${label}: Escape from role model picker should restore focus to model button`,
      ).toBeFocused();
    },
  };
}

export async function assertModelMenuHasNoContext(
  page: Page,
  composer: Locator,
  options?: { isTouch?: boolean; label?: string },
): Promise<void> {
  const isTouch = options?.isTouch ?? false;
  const label = options?.label ?? "model-menu-no-context";
  const tools = composer.locator(".message-tools").first();
  const modelTrigger = tools.locator('button[data-composer-picker="model"]').first();
  await expect(modelTrigger, `${label}: model picker trigger should be visible`).toBeVisible();

  await activateControl(modelTrigger, isTouch);
  const modelPicker = page.getByTestId("model-picker");
  await expect(modelPicker, `${label}: model picker should open`).toBeVisible({ timeout: 5_000 });
  await expect(
    modelPicker.getByTestId("context-window-reading"),
    `${label}: model picker must not render context reading`,
  ).toHaveCount(0);
  await expect(
    modelPicker.locator('[data-composer-picker="context"]'),
    `${label}: model picker must not render context item`,
  ).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(modelPicker, `${label}: model picker should close on Escape`).toBeHidden();
  await expect(
    modelTrigger,
    `${label}: Escape from model picker should restore focus to model button`,
  ).toBeFocused();
}
