import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import {
  addFakeSpeechRecognition,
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
    await addFakeSpeechRecognition(page);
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
    await expect(input).toHaveAttribute("aria-readonly", "true");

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
    await expectComposerValue(input, "초안 시작 첫 문장 둘째 문장 마지막 단어");
    expect(messagePosts).toEqual([]);

    await input.fill("취소 기준 초안");
    await micButton.click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    await expect(input).toHaveAttribute("aria-readonly", "true");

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
    await expectComposerValue(input, "취소 기준 초안");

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
    await expectComposerValue(input, "취소 기준 초안");
    expect(messagePosts).toEqual([]);
  } finally {
    await server.stop();
  }
});
