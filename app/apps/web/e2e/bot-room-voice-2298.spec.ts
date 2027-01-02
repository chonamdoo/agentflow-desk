import {
  type APIRequestContext,
  type Browser,
  type BrowserContext,
  expect,
  type Locator,
  test,
} from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import {
  addFakeSpeechRecognition,
  setupVoiceWorkspace,
  trackMessagePosts,
} from "./support/voice-2298";

async function pairScopedDevice(
  browser: Browser,
  request: APIRequestContext,
  serverUrl: string,
  ownerToken: string,
  scope: "mobile:standard" | "mobile:readonly",
  deviceName: string,
  contexts: BrowserContext[],
) {
  const ownerHeaders = { authorization: `Bearer ${ownerToken}` };
  const pairRes = await request.post(`${serverUrl}/api/network/mobile-pair`, {
    headers: ownerHeaders,
    data: { scope, allowLoopback: true },
  });
  expect(pairRes.ok(), await pairRes.text()).toBe(true);
  const pair = (await pairRes.json()) as { code: string; environmentId: string };

  const exchangeRes = await request.post(`${serverUrl}/api/auth/pair/exchange`, {
    data: { code: pair.code, deviceName, scope, env: pair.environmentId },
  });
  expect(exchangeRes.ok(), await exchangeRes.text()).toBe(true);
  const device = (await exchangeRes.json()) as {
    sessionId: string;
    sessionToken: string;
    scope: string;
    boundHost: string;
  };
  expect(device.scope).toBe(scope);

  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    extraHTTPHeaders: { authorization: `Bearer ${device.sessionToken}` },
  });
  contexts.push(context);
  await addFakeSpeechRecognition(context);
  const page = await context.newPage();
  const hellos: Array<Record<string, unknown>> = [];
  page.on("websocket", (socket) => {
    if (new URL(socket.url()).pathname !== "/ws") return;
    socket.on("framereceived", ({ payload }) => {
      try {
        const parsed = JSON.parse(String(payload)) as Record<string, unknown>;
        if (parsed.type === "hello") hellos.push(parsed);
      } catch {
        undefined;
      }
    });
  });
  const revoke = async () => {
    const response = await request.delete(
      `${serverUrl}/api/network/devices/${encodeURIComponent(device.sessionId)}`,
      { headers: ownerHeaders },
    );
    expect(response.ok(), await response.text()).toBe(true);
    expect(await response.json()).toMatchObject({ revoked: true });
  };
  return {
    page,
    sessionId: device.sessionId,
    scope: device.scope,
    boundHost: device.boundHost,
    hellos,
    revoke,
  };
}

test("route changes between bot and room abort dictation and block late events without spilling or sending", async ({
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

    await page.goto(`${server.url}/bots/alpha-voice`);
    const botForm = page.getByTestId("bot-run-form");
    const botInput = page.getByTestId("bot-run-prompt-input");
    await expect(botInput).toBeEditable();

    await page.setViewportSize({ width: 667, height: 200 });
    await botForm.locator(".message-voice button").first().click();
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);
    await page.getByTestId("voice-accept-target").click();
    await expect(botForm.getByTestId("dictation-toolbar")).toBeInViewport({ ratio: 0.98 });
    await page.setViewportSize({ width: 1440, height: 900 });
    const alphaRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "알파 초안" }], idx);
    }, alphaRunIndex);
    await expectComposerValue(botInput, "알파 초안");

    await page.locator('a[href="/bots/beta-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/beta-voice$/);
    await expect(botInput).toHaveAttribute("data-placeholder", /^beta-voice/);
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);

    const alphaState = await page.evaluate(
      (idx) => window.__voice2298?.state(idx) ?? null,
      alphaRunIndex,
    );
    expect(alphaState).toEqual({
      started: true,
      stopped: false,
      aborted: true,
      hasLiveOnResult: false,
      hasLiveOnEnd: false,
    });

    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "알파 지연 누출" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, alphaRunIndex);
    await expectComposerValue(botInput, "");
    expect(messagePosts).toEqual([]);

    await botForm.locator(".message-voice button").first().click();
    await expect(botForm.getByTestId("dictation-toolbar")).toBeVisible();
    const betaRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "베타 음성" }], idx);
    }, betaRunIndex);

    await page.locator('a[href="/bots?room=voice-room"]').first().click();
    const roomForm = page.getByTestId("room-composer-form");
    const roomInput = page.getByTestId("room-composer-input");
    await expect(roomInput).toBeEditable();
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);

    const betaState = await page.evaluate(
      (idx) => window.__voice2298?.state(idx) ?? null,
      betaRunIndex,
    );
    expect(betaState?.aborted).toBe(true);

    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "방으로 누출" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, betaRunIndex);
    await expectComposerValue(roomInput, "");
    expect(messagePosts).toEqual([]);

    await page.setViewportSize({ width: 667, height: 200 });
    await roomForm.locator(".message-voice button").first().click();
    await expect(roomForm.getByTestId("dictation-toolbar")).toBeInViewport({ ratio: 0.98 });
    await page.setViewportSize({ width: 1440, height: 900 });
    const roomRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "방 음성" }], idx);
    }, roomRunIndex);

    await page.locator('a[href="/bots/alpha-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/alpha-voice$/);
    await expect(botInput).toHaveAttribute("data-placeholder", /^alpha-voice/);
    await expect(page.getByTestId("dictation-toolbar")).toHaveCount(0);

    const roomState = await page.evaluate(
      (idx) => window.__voice2298?.state(idx) ?? null,
      roomRunIndex,
    );
    expect(roomState?.aborted).toBe(true);

    await page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "봇으로 누출" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, roomRunIndex);
    await expectComposerValue(botInput, "알파 초안");
    expect(messagePosts).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("account revocation aborts active dictation and blocks late events without sending", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  const contexts: BrowserContext[] = [];
  try {
    const device = await pairScopedDevice(
      browser,
      request,
      server.url,
      server.token,
      "mobile:standard",
      "voice-revoked-device",
      contexts,
    );
    const messagePosts = trackMessagePosts(device.page);

    await device.page.goto(`http://${device.boundHost}/bots/alpha-voice`);
    const form = device.page.getByTestId("bot-run-form");
    const input = device.page.getByTestId("bot-run-prompt-input");
    await expect(input).toBeEditable();

    await form.locator(".message-voice button").first().click();
    await expect(device.page.getByTestId("dictation-toolbar")).toHaveCount(0);
    await device.page.getByTestId("voice-accept-target").click();
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    const runIndex = (await device.page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await device.page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "해지 전 음성" }], idx);
    }, runIndex);
    await expectComposerValue(input, "해지 전 음성");

    await device.revoke();
    await expect(device.page.getByTestId("unauthorized")).toBeVisible({ timeout: 10_000 });
    await expect(device.page.getByTestId("bot-run-prompt-input")).toHaveCount(0);
    await expect(device.page.getByTestId("dictation-toolbar")).toHaveCount(0);

    const stateAfterRevoke = await device.page.evaluate(
      (idx) => window.__voice2298?.state(idx) ?? null,
      runIndex,
    );
    expect(stateAfterRevoke).toEqual({
      started: true,
      stopped: false,
      aborted: true,
      hasLiveOnResult: false,
      hasLiveOnEnd: false,
    });

    await device.page.evaluate((idx) => {
      window.__voice2298?.emitLateResult([{ isFinal: true, transcript: "해지 후 지연" }], idx);
      window.__voice2298?.emitLateEnd(idx);
    }, runIndex);
    await expect(device.page.getByTestId("unauthorized")).toBeVisible();
    await expect(device.page.getByTestId("dictation-toolbar")).toHaveCount(0);
    expect(messagePosts).toEqual([]);
  } finally {
    for (const context of contexts) await context.close();
    await server.stop();
  }
});

test("view-only role guard blocks dictation capture on both bot and room", async ({
  browser,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  const contexts: BrowserContext[] = [];
  try {
    const readonly = await pairScopedDevice(
      browser,
      request,
      server.url,
      server.token,
      "mobile:readonly",
      "voice-readonly-device",
      contexts,
    );
    const writes: string[] = [];
    readonly.page.on("request", (req) => {
      const method = req.method();
      if (method === "GET" || method === "HEAD") return;
      writes.push(`${method} ${new URL(req.url()).pathname}`);
    });

    const assertReadonlyScopeAndHello = async (minHellos: number) => {
      await expect.poll(() => readonly.hellos.length).toBeGreaterThanOrEqual(minHellos);
      const latestHello = readonly.hellos.at(-1);
      expect(latestHello).toBeDefined();
      if (latestHello && "scope" in latestHello) {
        expect(latestHello.scope).toBe("mobile:readonly");
      }
      const deviceNetworkStatus = await readonly.page.evaluate(async () => {
        const res = await fetch("/api/network");
        return res.status;
      });
      expect(deviceNetworkStatus).toBe(403);

      const ownerNetworkRes = await request.get(`${server.url}/api/network`, {
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(ownerNetworkRes.status()).toBe(200);
      const ownerNetworkBody = (await ownerNetworkRes.json()) as {
        devices?: Array<{ id?: string; scope?: string }>;
      };
      const matchingDevices =
        ownerNetworkBody.devices?.filter((d) => d.id === readonly.sessionId) ?? [];
      expect(matchingDevices).toHaveLength(1);
      expect(matchingDevices[0]).toMatchObject({
        id: readonly.sessionId,
        scope: "mobile:readonly",
      });
    };

    const assertBlockedVoiceControls = async (
      form: Locator,
      input: Locator,
      expectedValue: string,
    ) => {
      expect(await readonly.page.evaluate(() => typeof window.__voice2298?.count)).toBe("function");
      const voiceButton = form.locator(".message-voice button").first();
      await expect(voiceButton).toBeVisible();
      await expect(voiceButton).toBeDisabled();
      const voiceBox = await voiceButton.boundingBox();
      expect(voiceBox).not.toBeNull();
      if (voiceBox) {
        await readonly.page.mouse.click(
          voiceBox.x + voiceBox.width / 2,
          voiceBox.y + voiceBox.height / 2,
        );
      }
      await readonly.page.keyboard.press("Control+Shift+M");
      await readonly.page.keyboard.press("Meta+Shift+M");
      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expectComposerValue(input, expectedValue);
      await expect(input).toBeDisabled();
      await expect(voiceButton).toBeDisabled();
      expect(await readonly.page.evaluate(() => window.__voice2298?.count())).toBe(0);
      expect(writes).toEqual([]);
    };

    await readonly.page.goto(`http://${readonly.boundHost}/bots/alpha-voice`);
    const botForm = readonly.page.getByTestId("bot-run-form");
    const botInput = readonly.page.getByTestId("bot-run-prompt-input");
    await expect(botInput).toBeEditable();
    await assertReadonlyScopeAndHello(1);
    expect(writes).toEqual([]);

    await botInput.fill("읽기 전용 초안");
    const [botRefusal] = await Promise.all([
      readonly.page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/alpha-voice/messages",
      ),
      readonly.page.getByTestId("bot-run-submit-btn").click(),
    ]);
    expect(botRefusal.status()).toBe(403);
    expect(writes).toEqual(["POST /api/bots/alpha-voice/messages"]);
    await expect(readonly.page.getByTestId("bot-view-only-notice")).toBeVisible();
    await expect(botInput).toBeDisabled();
    await expectComposerValue(botInput, "읽기 전용 초안");
    writes.length = 0;

    await assertBlockedVoiceControls(botForm, botInput, "읽기 전용 초안");

    const hellosBeforeRoom = readonly.hellos.length;
    await readonly.page.goto(`http://${readonly.boundHost}/bots?room=voice-room`);
    const roomForm = readonly.page.getByTestId("room-composer-form");
    const roomInput = readonly.page.getByTestId("room-composer-input");
    await expect(roomInput).toBeEditable();
    await assertReadonlyScopeAndHello(hellosBeforeRoom + 1);
    expect(writes).toEqual([]);

    await roomInput.fill("방 읽기 전용 초안");
    const [roomRefusal] = await Promise.all([
      readonly.page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          new URL(res.url()).pathname === "/api/bots/rooms/voice-room/messages",
      ),
      readonly.page.getByTestId("room-composer-submit-btn").click(),
    ]);
    expect(roomRefusal.status()).toBe(403);
    expect(writes).toEqual(["POST /api/bots/rooms/voice-room/messages"]);
    await expect(readonly.page.getByTestId("room-view-only-notice")).toBeVisible();
    await expect(roomInput).toBeDisabled();
    await expectComposerValue(roomInput, "방 읽기 전용 초안");
    writes.length = 0;

    await assertBlockedVoiceControls(roomForm, roomInput, "방 읽기 전용 초안");
  } finally {
    for (const context of contexts) await context.close();
    await server.stop();
  }
});
