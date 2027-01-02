import { expect, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import {
  addFakeSpeechRecognition,
  addSyntheticMic,
  CANCEL_LABEL,
  inspectWavBody,
  STOP_LABEL,
  setupVoiceWorkspace,
  trackMessagePosts,
  trackVoiceNetwork,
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
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);
    await page.getByTestId("voice-accept-target").click();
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

test("browser dictation preserves drafts on permission denial, cancel button, and switch with existing drafts before one explicit send", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  try {
    await addFakeSpeechRecognition(page);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    const net = trackVoiceNetwork(page, server.url);

    await page.goto(`${server.url}/bots/alpha-voice`);
    const form = page.getByTestId("bot-run-form");
    const input = page.getByTestId("bot-run-prompt-input");
    const micButton = form.locator(".message-voice button").first();
    const submitButton = page.getByTestId("bot-run-submit-btn");
    await expect(input).toBeEditable();

    await input.fill("권한 거절 기준 초안");
    await micButton.click();
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);
    await page.getByTestId("voice-accept-target").click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    const deniedRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitError("not-allowed", idx);
      window.__voice2298?.emitEnd(idx);
    }, deniedRunIndex);

    await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expect(
      page.locator("[data-sonner-toast]", { hasText: "Microphone access was blocked." }),
    ).toBeVisible();
    await expect(input).toBeEditable();
    await expectComposerValue(input, "권한 거절 기준 초안");
    await input.fill("권한 거절 기준 초안 계속 작성");
    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "거절 뒤 지연" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, deniedRunIndex);
    await expectComposerValue(input, "권한 거절 기준 초안 계속 작성");

    await input.fill("취소 버튼 기준 초안");
    await micButton.click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    const cancelBtnRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "취소될 말" }], idx);
    }, cancelBtnRunIndex);
    await expectComposerValue(input, "취소 버튼 기준 초안 취소될 말");
    await form.getByRole("button", { name: CANCEL_LABEL }).click();
    await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expect(input).toBeEditable();
    await expectComposerValue(input, "취소 버튼 기준 초안");

    await input.fill("취소 버튼 기준 초안 직접 보완");
    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "취소 뒤 지연" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, cancelBtnRunIndex);
    await expectComposerValue(input, "취소 버튼 기준 초안 직접 보완");

    await page.locator('a[href="/bots/beta-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/beta-voice$/);
    await expect(input).toHaveAttribute("data-placeholder", /^beta-voice/);
    await input.fill("베타 기존 초안");
    await expectComposerValue(input, "베타 기존 초안");

    await page.locator('a[href="/bots/alpha-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/alpha-voice$/);
    await expect(input).toHaveAttribute("data-placeholder", /^alpha-voice/);
    await expectComposerValue(input, "취소 버튼 기준 초안 직접 보완");
    await micButton.click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    const switchRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "전환 전 발화" }], idx);
    }, switchRunIndex);

    await page.locator('a[href="/bots/beta-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/beta-voice$/);
    await expect(input).toHaveAttribute("data-placeholder", /^beta-voice/);
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expectComposerValue(input, "베타 기존 초안");
    await input.fill("베타 기존 초안 수동 추가");
    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "알파 전환 지연" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, switchRunIndex);
    await expectComposerValue(input, "베타 기존 초안 수동 추가");

    await page.locator('a[href="/bots/alpha-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/alpha-voice$/);
    await expect(input).toHaveAttribute("data-placeholder", /^alpha-voice/);
    await expectComposerValue(input, "취소 버튼 기준 초안 직접 보완 전환 전 발화");

    await input.fill("초안 시작");
    await micButton.click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    const completeRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "인식 문장" }], idx);
      window.__voice2298?.emitEnd(idx);
    }, completeRunIndex);
    await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expect(input).toBeEditable();
    await expectComposerValue(input, "초안 시작 인식 문장");
    expect(net.messages).toEqual([]);

    await input.fill("초안 시작 인식 문장 수정 완료");
    await expectComposerValue(input, "초안 시작 인식 문장 수정 완료");
    expect(net.messages).toEqual([]);

    const [sendResponse] = await Promise.all([
      page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/alpha-voice/messages",
      ),
      submitButton.click(),
    ]);
    expect(sendResponse.ok(), await sendResponse.text()).toBe(true);

    expect(net.messages).toHaveLength(1);
    expect(net.messages[0]?.pathname).toBe("/api/bots/alpha-voice/messages");
    expect(net.messages[0]?.body).toMatchObject({
      content: "초안 시작 인식 문장 수정 완료",
      prompt: "초안 시작 인식 문장 수정 완료",
    });
    expect(net.messages[0]?.body?.attachments).toBeUndefined();
    expect(net.stt).toEqual([]);
    expect(net.cleanup).toEqual([]);
    expect(net.attachmentUploads).toEqual([]);
    expect(net.otherWrites).toEqual([]);
    expect(net.external).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("local segmented dictation hits real /api/stt with WAV audio, preserves drafts on denial, 503, cancel, and stop, and releases the microphone", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  try {
    const patchRes = await request.patch(`${server.url}/api/settings`, {
      headers: { authorization: `Bearer ${server.token}` },
      data: { voice: { dictation: { engine: "local" } } },
    });
    expect(patchRes.ok(), await patchRes.text()).toBe(true);

    await addSyntheticMic(page);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    const net = trackVoiceNetwork(page, server.url);

    await page.goto(`${server.url}/bots/alpha-voice`);
    const form = page.getByTestId("bot-run-form");
    const input = page.getByTestId("bot-run-prompt-input");
    const micButton = form.locator(".message-voice button").first();
    await expect(input).toBeEditable();

    await page.evaluate(() => window.__syntheticMic4751?.setMode("deny"));
    await input.fill("로컬 권한 거절 초안");
    await micButton.click();
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);
    await page.getByTestId("voice-accept-target").click();
    await expect
      .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats()))
      .toEqual({ getUserMediaCalls: 1, trackStops: 0, activeCaptures: 0 });
    await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
    await expect(
      page.locator("[data-sonner-toast]", { hasText: "Microphone access was blocked." }),
    ).toBeVisible();
    await expect(input).toBeEditable();
    await expectComposerValue(input, "로컬 권한 거절 초안");
    await input.fill("로컬 권한 거절 초안 직접 입력");
    await expectComposerValue(input, "로컬 권한 거절 초안 직접 입력");
    expect(net.stt).toHaveLength(0);
    expect(net.messages).toHaveLength(0);

    const createDeferred = () => {
      let resolve!: () => void;
      const promise = new Promise<void>((res) => {
        resolve = res;
      });
      return { promise, resolve };
    };
    const stt2Intercepted = createDeferred();
    const stt2Release = createDeferred();
    const stt2Settled = createDeferred();
    const stt3Intercepted = createDeferred();
    const stt3Release = createDeferred();
    const stt3Settled = createDeferred();
    let stt2Entered = false;
    let stt3Entered = false;
    let sttCallIndex = 0;
    const inspectedSttBodies: Array<{
      query: string;
      contentType: string;
      bodyBytes: number;
      startsWithRiffWave: boolean;
      bodyUtf8: string;
    }> = [];
    await page.route("**/api/stt*", async (route) => {
      sttCallIndex += 1;
      const req = route.request();
      const parsed = new URL(req.url());
      const inspected = inspectWavBody(req.postDataBuffer());
      inspectedSttBodies.push({
        query: parsed.search,
        contentType: req.headers()["content-type"] ?? "",
        ...inspected,
      });
      if (sttCallIndex === 1) {
        await route.continue();
        return;
      }
      if (sttCallIndex === 2) {
        stt2Entered = true;
        stt2Intercepted.resolve();
        await stt2Release.promise;
        try {
          await route.continue().catch(() => undefined);
        } finally {
          stt2Settled.resolve();
        }
        return;
      }
      if (sttCallIndex === 3) {
        stt3Entered = true;
        stt3Intercepted.resolve();
        await stt3Release.promise;
        try {
          await route.continue().catch(() => undefined);
        } finally {
          stt3Settled.resolve();
        }
        return;
      }
      await route.continue();
    });

    try {
      await page.mouse.move(16, 16);
      await expect(page.locator("[data-sonner-toast]")).toHaveCount(0, { timeout: 10000 });
      await page.evaluate(() => window.__syntheticMic4751?.setMode("allow"));
      await input.fill("실서버 STT 초안");
      await micButton.click();
      await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats().activeCaptures ?? 0))
        .toBe(1);

      const [directSttResponse] = await Promise.all([
        page.waitForResponse(
          (res) => res.request().method() === "POST" && new URL(res.url()).pathname === "/api/stt",
          { timeout: 10_000 },
        ),
        page.evaluate(() => window.__syntheticMic4751?.feedSpeech(800, 1000)),
      ]);
      expect(directSttResponse.status()).toBe(503);
      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expect(input).toBeEditable();
      await expectComposerValue(input, "실서버 STT 초안");
      await expect
        .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats()))
        .toEqual({ getUserMediaCalls: 2, trackStops: 1, activeCaptures: 0 });
      expect(net.stt).toHaveLength(1);
      expect(inspectedSttBodies).toHaveLength(1);
      expect(inspectedSttBodies[0]?.query).toBe("?engine=local");
      expect(inspectedSttBodies[0]?.contentType).toBe("audio/wav");
      expect(inspectedSttBodies[0]?.startsWithRiffWave).toBe(true);
      expect(inspectedSttBodies[0]?.bodyBytes).toBeGreaterThan(44);
      expect(inspectedSttBodies[0]?.bodyUtf8).not.toContain("실서버 STT 초안");
      expect(inspectedSttBodies[0]?.bodyUtf8).not.toContain("alpha-voice");
      expect(net.messages).toHaveLength(0);

      await page.mouse.move(16, 16);
      await expect(page.locator("[data-sonner-toast]")).toHaveCount(0, { timeout: 10000 });
      await input.fill("서버 취소 기준 초안");
      await micButton.click();
      await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats().activeCaptures ?? 0))
        .toBe(1);
      await page.evaluate(() => window.__syntheticMic4751?.feedSpeech(800, 1000));
      await stt2Intercepted.promise;
      await expect.poll(() => net.stt.length).toBe(2);

      await form.getByRole("button", { name: CANCEL_LABEL }).click();
      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expect(input).toBeEditable();
      await expectComposerValue(input, "서버 취소 기준 초안");
      await expect.poll(() => net.abortedStt.length).toBeGreaterThanOrEqual(1);
      await expect
        .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats()))
        .toEqual({ getUserMediaCalls: 3, trackStops: 2, activeCaptures: 0 });

      await input.fill("서버 취소 기준 초안 수동 추가");
      stt2Release.resolve();
      await stt2Settled.promise;
      await expectComposerValue(input, "서버 취소 기준 초안 수동 추가");
      expect(net.messages).toHaveLength(0);

      await input.fill("실서버 정지 초안");
      await micButton.click();
      await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats().activeCaptures ?? 0))
        .toBe(1);
      await page.evaluate(() => window.__syntheticMic4751?.feedSpeech(800, 1000));
      await stt3Intercepted.promise;
      await expect.poll(() => net.stt.length).toBe(3);

      await form.getByRole("button", { name: STOP_LABEL }).click();
      await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
      await expect
        .poll(() => page.evaluate(() => window.__syntheticMic4751?.stats()))
        .toEqual({ getUserMediaCalls: 4, trackStops: 3, activeCaptures: 0 });

      const [stoppedSttResponse] = await Promise.all([
        page.waitForResponse(
          (res) => res.request().method() === "POST" && new URL(res.url()).pathname === "/api/stt",
          { timeout: 10_000 },
        ),
        (async () => {
          stt3Release.resolve();
          await stt3Settled.promise;
        })(),
      ]);
      expect(stoppedSttResponse.status()).toBe(503);
      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expect(input).toBeEditable();
      await expectComposerValue(input, "실서버 정지 초안");
      expect(net.messages).toHaveLength(0);

      await input.fill("실서버 정지 초안 수동 추가");
      await expectComposerValue(input, "실서버 정지 초안 수동 추가");
      expect(net.messages).toHaveLength(0);

      expect(net.stt).toHaveLength(3);
      expect(inspectedSttBodies).toHaveLength(3);
      for (const rec of inspectedSttBodies) {
        expect(rec.query).toBe("?engine=local");
        expect(rec.contentType).toBe("audio/wav");
        expect(rec.startsWithRiffWave).toBe(true);
        expect(rec.bodyBytes).toBeGreaterThan(44);
        expect(rec.bodyUtf8).not.toContain("실서버 STT 초안");
        expect(rec.bodyUtf8).not.toContain("서버 취소 기준 초안");
        expect(rec.bodyUtf8).not.toContain("실서버 정지 초안");
        expect(rec.bodyUtf8).not.toContain("alpha-voice");
      }
      expect(net.messages).toEqual([]);
      expect(net.cleanup).toEqual([]);
      expect(net.attachmentUploads).toEqual([]);
      expect(net.otherWrites).toEqual([]);
      expect(net.external).toEqual([]);
    } finally {
      stt2Release.resolve();
      stt3Release.resolve();
      await Promise.all([
        stt2Entered ? stt2Settled.promise : Promise.resolve(),
        stt3Entered ? stt3Settled.promise : Promise.resolve(),
      ]);
      await page.unroute("**/api/stt*").catch(() => undefined);
    }
  } finally {
    await server.stop();
  }
});
