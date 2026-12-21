import { expect, test } from "@playwright/test";
import {
  CANCEL_LABEL,
  installFakeSpeechRecognition,
  setupVoiceWorkspace,
  trackMessagePosts,
} from "./support/voice-2298";

test("room composer preserves synchronous same-tick onresult, onend interim flush, and cancel rollback under React batching", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  try {
    await page.addInitScript(installFakeSpeechRecognition);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    const messagePosts = trackMessagePosts(page);

    await page.goto(`${server.url}/bots?room=voice-room`);
    const form = page.getByTestId("room-composer-form");
    const input = page.getByTestId("room-composer-input");
    const micButton = form.locator(".message-voice button").first();

    await expect(input).toBeEditable();
    await expect(micButton).toBeVisible();
    await expect(micButton).toBeEnabled();

    await input.fill("초안 시작");
    await micButton.click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    await expect(input).toHaveAttribute("readonly", "");

    const batchRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    expect(batchRunIndex).toBeGreaterThanOrEqual(0);

    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "첫 문장" }], idx);
      window.__voice2298?.emitResult(
        [
          { isFinal: true, transcript: " 둘째 문장" },
          { isFinal: false, transcript: " 마지막 단어" },
        ],
        idx,
      );
      window.__voice2298?.emitEnd(idx);
    }, batchRunIndex);

    await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expect(form.locator(".message-tools").first()).toBeVisible();
    await expect(input).toBeEditable();
    await expect(input).toHaveValue("초안 시작 첫 문장 둘째 문장 마지막 단어");
    expect(messagePosts).toEqual([]);

    await input.fill("취소 기준 초안");
    await micButton.click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    await expect(input).toHaveAttribute("readonly", "");

    const cancelRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    expect(cancelRunIndex).toBeGreaterThan(batchRunIndex);

    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "같은 틱 취소 문장" }], idx);
      window.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Escape", cancelable: true, bubbles: true }),
      );
    }, cancelRunIndex);

    await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expect(form.locator(".message-tools").first()).toBeVisible();
    await expect(input).toBeEditable();
    await expect(input).toHaveValue("취소 기준 초안");

    const cancelledState = await page.evaluate(
      (idx) => window.__voice2298?.state(idx) ?? null,
      cancelRunIndex,
    );
    expect(cancelledState).toEqual({
      started: true,
      stopped: false,
      aborted: true,
      hasLiveOnResult: false,
      hasLiveOnEnd: false,
    });

    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "취소 후 지연" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, cancelRunIndex);
    await expect(input).toHaveValue("취소 기준 초안");
    expect(messagePosts).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("starting dictation via keyboard shortcut closes open input tools menu and context popover in bot and room composers", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  try {
    await page.addInitScript(installFakeSpeechRecognition);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    const messagePosts = trackMessagePosts(page);

    const isMac = await page.evaluate(() => {
      const nav = navigator as {
        userAgentData?: { platform?: string };
        platform?: string;
        userAgent?: string;
      };
      return /Mac|iPhone|iPad|iPod/i.test(
        nav.userAgentData?.platform || nav.platform || nav.userAgent || "",
      );
    });
    const dictateShortcut = isMac ? "Meta+Shift+M" : "Control+Shift+M";

    const targets = [
      {
        label: "bot",
        url: `${server.url}/bots/alpha-voice`,
        usageSessionId: "bot:alpha-voice",
        formTestId: "bot-run-form",
        inputTestId: "bot-run-prompt-input",
        attachTestId: "bot-attach-btn",
      },
      {
        label: "room",
        url: `${server.url}/bots?room=voice-room`,
        usageSessionId: "room:voice-room",
        formTestId: "room-composer-form",
        inputTestId: "room-composer-input",
        attachTestId: "room-attach-btn",
      },
    ] as const;

    for (const target of targets) {
      const usageReady = page.waitForResponse((res) => {
        const pathname = new URL(res.url()).pathname;
        return (
          pathname === `/api/usage/sessions/${target.usageSessionId}` ||
          pathname === `/api/usage/sessions/${encodeURIComponent(target.usageSessionId)}`
        );
      });
      await page.goto(target.url);
      await usageReady;

      const form = page.getByTestId(target.formTestId);
      const input = page.getByTestId(target.inputTestId);
      const micButton = form.locator(".message-voice button").first();
      const toolsTrigger = form.getByTestId(target.attachTestId);
      const standardTools = form.locator(".message-tools").first();
      const dictationToolbar = form.getByTestId("dictation-toolbar");
      const menu = page.getByRole("menu");
      const contextDialog = page.getByRole("dialog", { name: /컨텍스트|Context/ });

      await expect(input).toBeEditable();
      await expect(micButton).toBeVisible();
      await expect(micButton).toBeEnabled();
      await expect(toolsTrigger).toBeVisible();
      await expect(toolsTrigger).toHaveAttribute("aria-haspopup", "menu");

      await toolsTrigger.click();
      await expect(menu, `${target.label}: input tools menu should open`).toBeVisible();
      await expect(menu.locator('[data-composer-picker="context"]')).toBeVisible();

      await page.keyboard.press(dictateShortcut);
      await expect(
        dictationToolbar,
        `${target.label}: keyboard shortcut should start dictation while menu is open`,
      ).toBeVisible();
      await expect(
        standardTools,
        `${target.label}: standard toolbar should hide during dictation`,
      ).toBeHidden();
      await expect(
        menu,
        `${target.label}: input tools menu portal must close when dictation starts`,
      ).toBeHidden();
      await expect(
        contextDialog,
        `${target.label}: context popover must remain closed`,
      ).toBeHidden();

      await dictationToolbar.getByRole("button", { name: CANCEL_LABEL }).click();
      await expect(dictationToolbar).toHaveCount(0);
      await expect(standardTools).toBeVisible();
      await expect(micButton).toBeEnabled();
      await expect(menu).toBeHidden();
      await expect(contextDialog).toBeHidden();

      await toolsTrigger.click();
      await expect(menu).toBeVisible();
      await menu.locator('[data-composer-picker="context"]').click();
      await expect(menu).toBeHidden();
      await expect(
        contextDialog,
        `${target.label}: context popover should open from input tools menu`,
      ).toBeVisible();
      await expect(contextDialog.getByTestId("context-window-reading")).toBeVisible();

      await page.keyboard.press(dictateShortcut);
      await expect(
        dictationToolbar,
        `${target.label}: keyboard shortcut should start dictation while context popover is open`,
      ).toBeVisible();
      await expect(
        standardTools,
        `${target.label}: standard toolbar should hide during dictation`,
      ).toBeHidden();
      await expect(
        contextDialog,
        `${target.label}: context popover portal must close when dictation starts`,
      ).toBeHidden();
      await expect(menu, `${target.label}: input tools menu must stay closed`).toBeHidden();

      await dictationToolbar.getByRole("button", { name: CANCEL_LABEL }).click();
      await expect(dictationToolbar).toHaveCount(0);
      await expect(standardTools).toBeVisible();
      await expect(contextDialog).toBeHidden();
      await expect(menu).toBeHidden();
      expect(messagePosts).toEqual([]);
    }
  } finally {
    await server.stop();
  }
});
