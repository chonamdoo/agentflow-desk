import { expect, type Locator, type Page, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import {
  assertNoStandaloneComposerContextBetweenModelAndMic,
  assertStablePlusInputToolsMenu,
} from "./support/composer-context-check";
import { type E2eServer, startE2eServer } from "./support/server";

type Box = { x: number; y: number; width: number; height: number };
type ContentMetrics = Box & { overflowed: string[] };

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function requireBox(locator: Locator, label: string): Promise<Box> {
  await expect(locator, `${label} should be visible`).toBeVisible();
  const box = await locator.boundingBox();
  if (!box) throw new Error(`${label} missing boundingBox`);
  return box;
}

async function isSameElement(a: Locator, b: Locator): Promise<boolean> {
  const handle = await a.elementHandle();
  if (!handle) return false;
  try {
    return await b.evaluate((el, other) => el === other, handle);
  } finally {
    await handle.dispose();
  }
}

async function visibleContentBox(locator: Locator, label: string): Promise<ContentMetrics> {
  await expect(locator, `${label} should be visible`).toBeVisible();
  const metrics = await locator.evaluate((el) => {
    const rects: { left: number; top: number; right: number; bottom: number }[] = [];
    const overflowed: string[] = [];
    const isClippedAxis = (value: string) =>
      value === "hidden" || value === "clip" || value === "scroll" || value === "auto";
    const checkHorizontalOverflow = (element: Element) => {
      const style = getComputedStyle(element);
      if (isClippedAxis(style.overflowX) && element.scrollWidth > element.clientWidth + 1) {
        overflowed.push(
          `${element.tagName.toLowerCase()}(${Math.round(element.scrollWidth)}>${Math.round(element.clientWidth)})`,
        );
      }
    };
    checkHorizontalOverflow(el);
    const visit = (parent: Element) => {
      for (const node of Array.from(parent.childNodes)) {
        if (node.nodeType === Node.TEXT_NODE) {
          if (!node.textContent?.trim()) continue;
          const range = document.createRange();
          range.selectNodeContents(node);
          for (const rect of Array.from(range.getClientRects())) {
            if (rect.width > 0 && rect.height > 0) {
              rects.push({
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
              });
            }
          }
          continue;
        }
        if (node.nodeType !== Node.ELEMENT_NODE) continue;
        const child = node as Element;
        const style = getComputedStyle(child);
        if (style.display === "none" || style.visibility === "hidden") continue;
        const rect = child.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) {
          rects.push({
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
          });
        }
        if (child.tagName.toLowerCase() === "svg") continue;
        checkHorizontalOverflow(child);
        visit(child);
      }
    };
    visit(el);
    if (rects.length === 0) return null;
    const left = Math.min(...rects.map((r) => r.left));
    const top = Math.min(...rects.map((r) => r.top));
    const right = Math.max(...rects.map((r) => r.right));
    const bottom = Math.max(...rects.map((r) => r.bottom));
    return { x: left, y: top, width: right - left, height: bottom - top, overflowed };
  });
  if (!metrics) throw new Error(`${label} missing visible content bounds`);
  return metrics;
}

async function assertToolbarRow(
  frame: Locator,
  add: Locator,
  model: Locator,
  voice: Locator,
  submit: Locator,
  label: string,
  inputTools?: Locator,
) {
  const bounds = await requireBox(frame, `${label} composer`);
  const [addBox, modelBox, voiceBox, submitBox] = await Promise.all([
    requireBox(add, `${label} attachment`),
    requireBox(model, `${label} model`),
    requireBox(voice, `${label} voice`),
    requireBox(submit, `${label} submit`),
  ]);
  const controls: Box[] = [addBox];
  let leftAnchorRight = addBox.x + addBox.width;
  if (inputTools) {
    const inputToolsBox = await requireBox(inputTools, `${label} input tools`);
    const sameAsAdd = await isSameElement(add, inputTools);
    if (sameAsAdd) {
      controls[0] = inputToolsBox;
    } else {
      controls.push(inputToolsBox);
    }
    leftAnchorRight = inputToolsBox.x + inputToolsBox.width;
  }
  controls.push(modelBox, voiceBox, submitBox);
  let right = bounds.x;
  for (const control of controls) {
    expect(control.width).toBeGreaterThan(0);
    expect(control.height).toBeGreaterThan(0);
    expect(control.x).toBeGreaterThanOrEqual(right);
    expect(control.y).toBeGreaterThanOrEqual(bounds.y);
    expect(control.y + control.height).toBeLessThanOrEqual(bounds.y + bounds.height);
    expect(control.y + control.height / 2).toBeCloseTo(addBox.y + addBox.height / 2, 0);
    right = control.x + control.width;
  }
  expect(right).toBeLessThanOrEqual(bounds.x + bounds.width);
  expect(submitBox.x - (voiceBox.x + voiceBox.width)).toBeLessThanOrEqual(12);

  const modelContent = await visibleContentBox(model, `${label} model content`);
  expect(modelContent.overflowed, `${label} model content should not clip`).toEqual([]);
  expect(modelContent.x).toBeGreaterThanOrEqual(modelBox.x - 1);
  expect(modelContent.x + modelContent.width).toBeLessThanOrEqual(modelBox.x + modelBox.width + 1);
  expect(modelContent.y).toBeGreaterThanOrEqual(modelBox.y - 1);
  expect(modelContent.y + modelContent.height).toBeLessThanOrEqual(
    modelBox.y + modelBox.height + 1,
  );
  expect(
    Math.abs(modelContent.y + modelContent.height / 2 - (addBox.y + addBox.height / 2)),
  ).toBeLessThanOrEqual(2);
  const leftGap = modelContent.x - leftAnchorRight;
  const rightGap = voiceBox.x - (modelContent.x + modelContent.width);
  const slack = voiceBox.x - leftAnchorRight - modelContent.width;
  expect(rightGap).toBeGreaterThanOrEqual(0);
  expect(rightGap).toBeLessThanOrEqual(24);
  if (slack > 40) {
    expect(rightGap).toBeLessThan(leftGap);
  }
}

async function assertMobileHomeClosed(page: Page, textarea: Locator, expectedDraft: string) {
  await expect(textarea).toHaveRole("textbox");
  await expect(textarea).not.toHaveAttribute("aria-expanded");
  await expect(textarea).not.toHaveAttribute("aria-controls");
  await expect(textarea).not.toHaveAttribute("aria-activedescendant");
  await expect(textarea).toBeFocused();
  await expect(textarea).toHaveValue(expectedDraft);
  await expect(page.getByRole("listbox")).toBeHidden();
}

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function authenticateAndSetup(page: Page): Promise<string> {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => {
    localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
    localStorage.removeItem("codeden.layout");
  });
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const found = snap.projects.find((p) => p.path.toLowerCase() === repo.toLowerCase());
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

async function createBot(page: Page, displayName: string, role: string): Promise<string> {
  const created = await api<{ bot?: { botId?: string }; botId?: string }>(page, "POST", "/bots", {
    displayName,
    role,
    kind: "assistant",
    autonomyLevel: 1,
  });
  const botId = created.bot?.botId ?? created.botId;
  if (!botId) throw new Error(`missing botId for ${displayName}`);
  return botId;
}

test("web #1042 visual parity: desktop bar/statusbar/starter/session metrics and mobile composer CSS cascade", async ({
  page,
}, info) => {
  const projectId = await authenticateAndSetup(page);
  const created = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "codex",
    purpose: "Visual parity check",
    workKey: `task:visual-parity-${Date.now()}`,
  });
  expect(created.status).toBe("started");

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/home`, {
    waitUntil: "networkidle",
  });
  await expect(page.locator(".request-example").first()).toBeVisible();

  const desktopMetrics = await page.evaluate(() => {
    const bar = document.querySelector('[data-testid="ambient-bar"]');
    const footer = document.querySelector('[data-testid="ambient-footer"]');
    const starterBtn = document.querySelector(".request-example");
    const textarea = document.querySelector(".message-body");
    return {
      bodyFont: getComputedStyle(document.body).fontFamily,
      barPaddingLeft: bar ? getComputedStyle(bar).paddingLeft : null,
      barGap: bar ? getComputedStyle(bar).gap : null,
      barFontSize: bar ? getComputedStyle(bar).fontSize : null,
      footerGap: footer ? getComputedStyle(footer).gap : null,
      starterJustify: starterBtn ? getComputedStyle(starterBtn).justifyContent : null,
      starterTextareaHeight: textarea ? Math.round(textarea.getBoundingClientRect().height) : null,
    };
  });

  expect(desktopMetrics.barPaddingLeft).toBe("16px");
  expect(desktopMetrics.barGap).toBe("8px");
  expect(desktopMetrics.barFontSize).toBe("14px");
  expect(desktopMetrics.footerGap).toBe("8px");
  expect(desktopMetrics.starterJustify).toBe("flex-start");
  expect(desktopMetrics.starterTextareaHeight).toBe(65);
  const frame = page.locator(".message-box").first();
  const tools = frame.locator(".message-tools");
  const add = frame.locator("button.message-attach");
  const inputTools = tools.getByRole("button", { name: /^(입력 도구|Input tools)$/ });
  const more = frame.locator(".message-more");
  const permission = frame.locator('[data-composer-picker="permissions"]');
  const model = frame.locator('[data-composer-picker="model"]');
  const voice = frame.locator(".message-voice button");
  const submit = frame.locator("button[data-composer-submit]");
  await expect(frame).toHaveCSS("width", "810px");
  await expect(frame).toHaveCSS("min-height", "108px");
  await expect(frame).toHaveCSS("height", "155px");
  await expect(frame).toHaveCSS("border-radius", "24px");
  for (const control of [add, voice, submit]) {
    await expect(control).toHaveCSS("width", "44px");
    await expect(control).toHaveCSS("height", "44px");
  }
  const homeBox = await requireBox(frame, "home composer");
  const homeAttachButton = await requireBox(add, "home attachment");
  const homeSubmitButton = await requireBox(submit, "home submit");
  expect(homeAttachButton.y).toBe(homeSubmitButton.y);
  await expect(model).toHaveCount(1);
  await expect(model).toBeVisible();
  await expect(voice).toBeVisible();
  await assertToolbarRow(frame, add, model, voice, submit, "home");
  await expect(frame.locator(".message-shortcuts")).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^@ / })).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^\/ / })).toHaveCount(0);
  await expect(permission).toHaveCount(0);
  await expect(more).toHaveCount(0);
  await frame.screenshot({ path: info.outputPath("desktop-initial.png"), animations: "disabled" });

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`, {
    waitUntil: "networkidle",
  });
  const sessionTextareaBox = await requireBox(
    page.locator(".message-body").first(),
    "session textarea",
  );
  const panelWidth = await page
    .locator(".message-box")
    .first()
    .evaluate((box) => box.getBoundingClientRect().width);
  expect(panelWidth).toBe(626.828125);
  const attachButton = await requireBox(add, "session attachment");
  const submitButton = await requireBox(submit, "session submit");
  expect(attachButton.y).toBe(submitButton.y);
  await expect(frame).toHaveCSS("height", "155px");
  const sessionBox = await requireBox(frame, "session composer");
  const sessionBottom = 521 + 193;
  expect(sessionBox.height).toBeCloseTo(homeBox.height, 1);
  expect(sessionBox.y + sessionBox.height).toBeCloseTo(sessionBottom, 1);
  expect(sessionBox.y).toBeCloseTo(sessionBottom - homeBox.height, 1);
  await expect(frame.locator(".message-shortcuts")).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^@ / })).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^\/ / })).toHaveCount(0);
  await expect(more).toHaveCount(0);
  await expect(inputTools).toHaveCount(1);
  await expect(inputTools).toBeVisible();
  await expect(inputTools).toHaveAttribute("aria-haspopup", "menu");
  expect(await isSameElement(add, inputTools)).toBe(true);
  await inputTools.click();
  const wideMenu = page.getByRole("menu");
  await expect(wideMenu).toBeVisible();
  const wideAttachItem = wideMenu.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ });
  await expect(wideAttachItem).toBeVisible();
  await expect(wideAttachItem).toBeEnabled();
  await expect(wideMenu.locator('[data-composer-picker="context"]')).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(wideMenu).toBeHidden();
  await expect(inputTools).toBeFocused();
  await expect(tools).toHaveAttribute("data-expanded", "false");
  await expect(model).toHaveCount(1);
  await expect(model).toBeVisible();
  await expect(voice).toBeVisible();
  await expect(submit).toBeVisible();
  const sessionInput = frame.locator(".message-body");
  await sessionInput.click();
  await page.keyboard.type("/", { delay: 10 });
  await expect(sessionInput).toHaveValue("/");
  await expect(sessionInput).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("listbox")).toBeVisible();
  await sessionInput.press("Escape");
  await expect(sessionInput).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("listbox")).toBeHidden();
  await page.keyboard.type(" 초안 @", { delay: 10 });
  await expect(sessionInput).toHaveValue("/ 초안 @");
  await expect(sessionInput).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("listbox")).toBeVisible();
  await sessionInput.press("Escape");
  await expect(sessionInput).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("listbox")).toBeHidden();
  const panelGrip = page.getByRole("separator", { name: "Resize panel" });
  await expect(panelGrip).toHaveAttribute("aria-valuenow", "394");
  await page.setViewportSize({ width: 1440, height: 800 });
  await expect(panelGrip).toHaveAttribute("aria-valuenow", "444");
  await expect.poll(async () => (await requireBox(frame, "wide composer")).width).toBe(708.171875);
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(panelGrip).toHaveAttribute("aria-valuenow", "394");
  expect(Math.round(sessionTextareaBox.height)).toBe(desktopMetrics.starterTextareaHeight);

  const grip = await requireBox(panelGrip, "panel resize grip");
  const pointerX = grip.x + grip.width / 2;
  const pointerY = grip.y + grip.height / 2;
  await expect(permission).toBeVisible();
  await page.mouse.move(pointerX, pointerY);
  await page.mouse.down();
  for (const distance of [100, 195, 350]) {
    await page.mouse.move(pointerX - distance, pointerY, { steps: 8 });
    await expect(more).toHaveCount(0);
    await expect(inputTools).toBeVisible();
    await expect(tools).toHaveAttribute("data-expanded", "false");
    await expect(permission).toBeHidden();
    await expect(voice).toBeVisible();
    await expect(model).toHaveCount(1);
    await assertToolbarRow(frame, add, model, voice, submit, `compressed ${distance}`, inputTools);
  }
  await page.mouse.up();
  await inputTools.click();
  await expect(page.getByRole("menuitem", { name: /^(파일 첨부|Attach files)$/ })).toBeVisible();
  await page.getByRole("menuitemcheckbox", { name: /^(더보기|More)$/, checked: false }).click();
  await expect(tools).toHaveAttribute("data-expanded", "true");
  await expect(permission).toBeVisible();
  await expect(voice).toBeVisible();
  await expect(frame.locator(".message-shortcuts")).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^@ / })).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^\/ / })).toHaveCount(0);
  await expect(sessionInput).toHaveValue("/ 초안 @");
  const narrowGrip = await requireBox(panelGrip, "compressed resize grip");
  await page.mouse.move(narrowGrip.x + narrowGrip.width / 2, pointerY);
  await page.mouse.down();
  await page.mouse.move(pointerX, pointerY, { steps: 8 });
  await page.mouse.up();
  await expect(more).toHaveCount(0);
  await expect(inputTools).toHaveCount(1);
  await expect(inputTools).toBeVisible();
  await expect(inputTools).toHaveAttribute("aria-haspopup", "menu");
  expect(await isSameElement(add, inputTools)).toBe(true);
  await expect(tools).toHaveAttribute("data-expanded", "false");
  await expect(permission).toBeVisible();
  await expect(voice).toBeVisible();
  await expect(model).toHaveCount(1);
  await expect(model).toBeVisible();
  await expect(sessionInput).toHaveValue("/ 초안 @");

  await page.setViewportSize({ width: 1024, height: 800 });
  await expect(more).toHaveCount(0);
  await expect(inputTools).toBeVisible();
  await expect(inputTools).toHaveAttribute("aria-expanded", "false");
  await expect(tools).toHaveAttribute("data-expanded", "false");
  await expect(permission).toBeHidden();
  await expect(voice).toBeVisible();
  await expect(model).toHaveCount(1);
  await expect(model).toBeVisible();
  await expect(submit).toBeVisible();
  await assertToolbarRow(frame, add, model, voice, submit, "1024 session", inputTools);
  await expect(sessionInput).toHaveValue("/ 초안 @");
  await page.setViewportSize({ width: 360, height: 740 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/home`, { waitUntil: "networkidle" });
  const mobileTextarea = page.locator(".message-body").first();
  const mobileBox = await requireBox(mobileTextarea, "mobile home textarea");
  for (const control of [add, voice, submit]) {
    await expect(control).toHaveCSS("width", "44px");
    await expect(control).toHaveCSS("height", "44px");
  }
  await expect(model).toHaveCount(1);
  await expect(model).toBeVisible();
  await expect(voice).toBeVisible();
  await expect(permission).toHaveCount(0);
  await expect(more).toHaveCount(0);
  await expect(frame.locator(".message-shortcuts")).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^@ / })).toHaveCount(0);
  await expect(frame.getByRole("button", { name: /^\/ / })).toHaveCount(0);
  await assertToolbarRow(frame, add, model, voice, submit, "mobile home");
  await frame.screenshot({ path: info.outputPath("narrow-initial.png"), animations: "disabled" });
  expect(mobileBox.height).toBeGreaterThanOrEqual(44);
  const mobileComposerStyle = await page.evaluate(() => {
    const dock = document.querySelector(".message-dock");
    const box = document.querySelector(".message-box");
    const body = document.querySelector(".message-body");
    return {
      dockPaddingLeft: dock ? getComputedStyle(dock).paddingLeft : null,
      boxPaddingTop: box ? getComputedStyle(box).paddingTop : null,
      boxPaddingLeft: box ? getComputedStyle(box).paddingLeft : null,
      boxRowGap: box ? getComputedStyle(box).rowGap : null,
      boxBorderRadius: box ? getComputedStyle(box).borderTopLeftRadius : null,
      bodyMinHeight: body ? getComputedStyle(body).minHeight : null,
      bodyMarginBottom: body ? getComputedStyle(body).marginBottom : null,
      bodyPaddingTop: body ? getComputedStyle(body).paddingTop : null,
    };
  });
  expect(mobileComposerStyle.dockPaddingLeft).toBe("8px");
  expect(mobileComposerStyle.boxPaddingTop).toBe("9px");
  expect(mobileComposerStyle.boxPaddingLeft).toBe("9px");
  expect(mobileComposerStyle.boxRowGap).toBe("0px");
  expect(mobileComposerStyle.boxBorderRadius).toBe("24px");
  expect(mobileComposerStyle.bodyMinHeight).toBe("65px");
  expect(mobileComposerStyle.bodyMarginBottom).toBe("10px");
  expect(mobileComposerStyle.bodyPaddingTop).toBe("0px");
  await mobileTextarea.click();
  await page.keyboard.type("/", { delay: 10 });
  await expect(mobileTextarea).toHaveValue("/");
  await expect(mobileTextarea).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("listbox")).toBeVisible();
  await mobileTextarea.press("Escape");
  await assertMobileHomeClosed(page, mobileTextarea, "/");
  await page.keyboard.type(" @", { delay: 10 });
  await expect(mobileTextarea).toHaveValue("/ @");
  await expect(mobileTextarea).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("listbox")).toBeVisible();
  await mobileTextarea.press("Escape");
  await assertMobileHomeClosed(page, mobileTextarea, "/ @");
  await mobileTextarea.fill("모바일 초안 보존");
  await page.setViewportSize({ width: 768, height: 800 });
  await expect(page.getByTestId("ambient-footer")).toHaveCount(1);
  expect(await page.locator(".message-body").first().inputValue()).toBe("모바일 초안 보존");
});

test("Option A handle-owned 1:1 bot draft survives 768->767->768 resize, /bots->/bots/:botId navigation, IME flush, prevents DOM reuse cross-contamination, and purges on real cookie logout->relogin", async ({
  page,
  context,
}) => {
  await authenticateAndSetup(page);
  const botA = await createBot(page, "딥 드릴", "이슈 분석 · 읽기 전용");
  const botB = await createBot(page, "UI 디자인", "화면 구성과 사용성 검토");

  let botPostCount = 0;
  page.on("request", (req) => {
    if (req.method() === "POST" && /\/api\/bots\/[^/]+\/(messages|runs)/.test(req.url())) {
      botPostCount++;
    }
  });

  await page.setViewportSize({ width: 768, height: 844 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`, { waitUntil: "networkidle" });
  const botPrompt = page.getByTestId("bot-run-prompt-input");
  await expect(botPrompt).toBeVisible();
  const initialSelectedBotId = await page.evaluate(() => {
    const avatar = document.querySelector('[data-testid^="bot-header-avatar-"]');
    const tid = avatar?.getAttribute("data-testid") ?? "";
    return tid.replace("bot-header-avatar-", "") || null;
  });
  const activeBotId = initialSelectedBotId ?? botA;
  const otherBotId = activeBotId === botA ? botB : botA;

  await botPrompt.click();
  await botPrompt.fill("초안 @src/app.tsx ");
  await botPrompt.evaluate((el) => {
    const textarea = el as HTMLTextAreaElement;
    textarea.dispatchEvent(new CompositionEvent("compositionstart", { data: "" }));
    const nextValue = `${textarea.value}한글조합`;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(textarea, nextValue);
    textarea.setSelectionRange(nextValue.length, nextValue.length);
    textarea.dispatchEvent(new CompositionEvent("compositionupdate", { data: "한글조합" }));
    textarea.dispatchEvent(new CompositionEvent("compositionend", { data: "한글조합" }));
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await expect(botPrompt).toHaveValue("초안 @src/app.tsx 한글조합");

  await page.setViewportSize({ width: 767, height: 844 });
  await expect(page.getByTestId("mobile-bots-list")).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveCount(0);

  await page.setViewportSize({ width: 768, height: 844 });
  await expect(page.getByTestId("bot-run-prompt-input")).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("초안 @src/app.tsx 한글조합");
  const focusedAfterResize = await page.evaluate(
    () => document.activeElement?.getAttribute("data-testid") ?? null,
  );
  expect(focusedAfterResize).toBe("bot-run-prompt-input");
  expect(botPostCount).toBe(0);

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByTestId("mobile-bots-list")).toBeVisible();
  const botARow = page.getByTestId(`mobile-bot-row-${activeBotId}`);
  const botARowBox = await requireBox(botARow, "mobile bot A row");
  expect(botARowBox.height).toBeGreaterThanOrEqual(44);
  await botARow.click();

  await expect(page).toHaveURL(new RegExp(`/bots/${activeBotId}$`));
  await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("초안 @src/app.tsx 한글조합");
  const focusedInDetail = await page.evaluate(
    () => document.activeElement?.getAttribute("data-testid") ?? null,
  );
  expect(focusedInDetail).toBe("bot-run-prompt-input");
  expect(botPostCount).toBe(0);

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId("bot-run-prompt-input").evaluate((el) => {
    const textarea = el as HTMLTextAreaElement & { __botDomMarker?: string };
    textarea.__botDomMarker = "botA";
    (window as unknown as { __staleBotATextarea?: HTMLTextAreaElement }).__staleBotATextarea =
      textarea;
    textarea.dispatchEvent(
      new CompositionEvent("compositionstart", { bubbles: true, cancelable: true, data: "" }),
    );
    const nextValue = `${textarea.value}미확정IME`;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(textarea, nextValue);
    textarea.setSelectionRange(nextValue.length, nextValue.length);
    textarea.dispatchEvent(
      new CompositionEvent("compositionupdate", {
        bubbles: true,
        cancelable: true,
        data: "미확정IME",
      }),
    );
  });

  const otherBotLink = page.locator(`a[href="/bots/${otherBotId}"]`).first();
  await expect(otherBotLink).toBeVisible();
  await otherBotLink.click();
  await expect(page).toHaveURL(new RegExp(`/bots/${otherBotId}$`));
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");

  const domReuseMarker = await page.getByTestId("bot-run-prompt-input").evaluate((el) => {
    const stale = (window as unknown as { __staleBotATextarea?: HTMLTextAreaElement })
      .__staleBotATextarea;
    if (stale) {
      stale.dispatchEvent(
        new CompositionEvent("compositionend", {
          bubbles: true,
          cancelable: true,
          data: "늦은종료",
        }),
      );
      stale.dispatchEvent(new Event("input", { bubbles: true }));
    }
    return (el as HTMLTextAreaElement & { __botDomMarker?: string }).__botDomMarker ?? null;
  });
  expect(domReuseMarker).toBeNull();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");

  const activeBotLink = page.locator(`a[href="/bots/${activeBotId}"]`).first();
  await expect(activeBotLink).toBeVisible();
  await activeBotLink.click();
  await expect(page).toHaveURL(new RegExp(`/bots/${activeBotId}$`));
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue(
    "초안 @src/app.tsx 한글조합미확정IME",
  );
  expect(botPostCount).toBe(0);

  const storageLeak = await page.evaluate(() => {
    const dump = [...Object.values(localStorage), ...Object.values(sessionStorage)].join("\n");
    return dump.includes("한글조합") || dump.includes("미확정IME");
  });
  expect(storageLeak).toBe(false);

  await page.getByTestId("bot-run-prompt-input").evaluate((el) => {
    const textarea = el as HTMLTextAreaElement;
    (window as unknown as { __preLogoutTextarea?: HTMLTextAreaElement }).__preLogoutTextarea =
      textarea;
    textarea.dispatchEvent(
      new CompositionEvent("compositionstart", { bubbles: true, cancelable: true, data: "" }),
    );
    const nextValue = `${textarea.value}로그아웃직전조합`;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(textarea, nextValue);
    textarea.dispatchEvent(
      new CompositionEvent("compositionupdate", {
        bubbles: true,
        cancelable: true,
        data: "로그아웃직전조합",
      }),
    );
  });

  await context.clearCookies();
  await page.getByTestId("sidebar-settings-link").click();
  await expect(
    page.getByTestId("unauthorized").or(page.getByRole("heading", { name: "AgentFlow is locked" })),
  ).toBeVisible();

  await page.evaluate(() => {
    const stale = (window as unknown as { __preLogoutTextarea?: HTMLTextAreaElement })
      .__preLogoutTextarea;
    if (stale) {
      stale.dispatchEvent(
        new CompositionEvent("compositionend", {
          bubbles: true,
          cancelable: true,
          data: "로그아웃후늦은조합",
        }),
      );
      stale.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });

  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"), { waitUntil: "networkidle" });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${activeBotId}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");
  expect(botPostCount).toBe(0);
});

test("bot draft boundary: server revoke-all is not a browser sign-out, cookie loss locks and purges, and an in-document relogin does not reopen the stale draft", async ({
  page,
  context,
}) => {
  await authenticateAndSetup(page);
  const botId = await createBot(page, "경계 봇", "계정 경계 검증");
  let botPostCount = 0;
  page.on("request", (req) => {
    if (req.method() === "POST" && /\/api\/bots\/[^/]+\/(messages|runs)/.test(req.url())) {
      botPostCount++;
    }
  });
  const locked = page
    .getByTestId("unauthorized")
    .or(page.getByRole("heading", { name: "AgentFlow is locked" }));

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${botId}`, { waitUntil: "networkidle" });
  const prompt = page.getByTestId("bot-run-prompt-input");
  await prompt.click();
  await prompt.fill("경계 초안 보존");

  await api(page, "DELETE", "/network/devices");
  await page.getByTestId("sidebar-settings-link").click();
  await expect(locked).toHaveCount(0);
  await page.goBack();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("경계 초안 보존");

  await context.clearCookies();
  await page.locator('a[href="/channels"]').first().click();
  await expect(locked).toBeVisible();

  const relogin = await page.evaluate(async (launchUrl) => {
    const res = await fetch(launchUrl, { credentials: "include", redirect: "follow" });
    return res.status;
  }, env("CODEDEN_E2E_LAUNCH_URL"));
  expect(relogin).toBeLessThan(400);
  expect((await context.cookies()).length).toBeGreaterThan(0);
  await expect(locked).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveCount(0);

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${botId}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");
  expect(botPostCount).toBe(0);
});

async function serverApi<T>(
  server: E2eServer,
  page: Page,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  const text = await res.text();
  expect(res.ok(), `${method} ${path}: ${res.status()} ${text}`).toBe(true);
  return (text ? JSON.parse(text) : null) as T;
}

async function assertDiscoveredClaudeSessionToolbar(frame: Locator, label: string) {
  const tools = frame.locator(".message-tools").first();
  const add = tools.locator("button.message-attach");
  const model = tools.locator('button[data-composer-picker="model"]');
  const voice = tools.locator(".message-voice button");
  const submit = tools.locator("button[data-composer-submit]");

  await expect(add).toHaveCount(1);
  await expect(model).toHaveCount(1);
  await expect(voice).toHaveCount(1);
  await expect(submit).toHaveCount(1);
  await expect(model).toContainText("Discovered Claude");
  await expect(model).toHaveAccessibleName(/Discovered Claude/);
  await expect(model.locator(".model-compact-icon")).toBeHidden();
  await expect(model.locator(".truncate")).toBeVisible();

  await assertStablePlusInputToolsMenu(frame, label);
  await assertNoStandaloneComposerContextBetweenModelAndMic(frame, label);
  await assertToolbarRow(frame, add, model, voice, submit, label);
}

test("ordinary worker session aligns Discovered Claude beside mic and send without clipping at 1280 and 1024", async ({
  page,
}) => {
  const server = await startE2eServer({
    pinPath: true,
    env: withClaudeDiscovery,
  });
  try {
    await serverApi(server, page, "POST", "/setup/complete", {});
    await serverApi(server, page, "PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
      },
    });
    const { project } = await serverApi<{ project: { id: string } }>(
      server,
      page,
      "POST",
      "/projects",
      {
        source: { type: "local", path: server.repo },
      },
    );
    const created = await serverApi<{ status: string; sessionId: string }>(
      server,
      page,
      "POST",
      "/sessions",
      {
        projectId: project.id,
        role: "worker",
        provider: "claude",
        purpose: "Ordinary worker session model alignment",
        workKey: `task:session-model-alignment-${Date.now()}`,
      },
    );
    expect(created.status).toBe("started");
    await serverApi(server, page, "PATCH", `/sessions/${created.sessionId}`, {
      model: discoveredModel,
    });

    await page.goto(server.launchUrl, { waitUntil: "networkidle" });
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${server.url}/sessions/${created.sessionId}`, { waitUntil: "networkidle" });
    await page.evaluate(() => document.fonts.ready);

    const frame = page.locator(".message-box").first();
    await expect(frame).toBeVisible();

    for (const width of [1280, 1024] as const) {
      await page.setViewportSize({ width, height: 800 });
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      await assertDiscoveredClaudeSessionToolbar(frame, `${width} ordinary session`);
    }
  } finally {
    await server.stop();
  }
});
