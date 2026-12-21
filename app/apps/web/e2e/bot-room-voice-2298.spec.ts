import {
  type APIRequestContext,
  type Browser,
  type BrowserContext,
  expect,
  type Locator,
  type Page,
  test,
} from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

type FakeSegment = {
  isFinal: boolean;
  transcript: string;
};

type FakeRecognitionSnapshot = {
  started: boolean;
  stopped: boolean;
  aborted: boolean;
  hasLiveOnResult: boolean;
  hasLiveOnEnd: boolean;
};

type FakeVoiceHarness = {
  count(): number;
  state(index?: number): FakeRecognitionSnapshot | null;
  emitResult(segments: FakeSegment[], index?: number): void;
  emitEnd(index?: number): void;
  emitLateResult(segments: FakeSegment[], index: number): void;
  emitLateEnd(index: number): void;
};

declare global {
  interface Window {
    __voice2298?: FakeVoiceHarness;
  }
}

const CANCEL_LABEL = /받아쓰기 취소|Cancel dictation/;
const STOP_LABEL = /녹음 정지 후 초안에 넣기|Stop dictation/;
const TRANSCRIBING_TEXT = /글자로 바꾸는 중|Transcribing/;

function installFakeSpeechRecognition() {
  try {
    window.localStorage.removeItem("codeden.voice.browserSttUnavailable");
  } catch {
    undefined;
  }

  type ResultEvent = {
    resultIndex: number;
    results: Record<number, { isFinal: boolean; 0: { transcript: string } }> & { length: number };
  };

  type InstanceRecord = {
    instance: FakeSpeechRecognition;
    started: boolean;
    stopped: boolean;
    aborted: boolean;
    savedOnResult: ((event: ResultEvent) => void) | null;
    savedOnEnd: (() => void) | null;
  };

  const records: InstanceRecord[] = [];

  class FakeSpeechRecognition {
    lang = "";
    continuous = false;
    interimResults = false;
    onresult: ((event: ResultEvent) => void) | null = null;
    onerror: ((event: { error: string }) => void) | null = null;
    onend: (() => void) | null = null;
    private readonly record: InstanceRecord;

    constructor() {
      this.record = {
        instance: this,
        started: false,
        stopped: false,
        aborted: false,
        savedOnResult: null,
        savedOnEnd: null,
      };
      records.push(this.record);
    }

    start() {
      this.record.started = true;
      this.record.savedOnResult = this.onresult;
      this.record.savedOnEnd = this.onend;
    }

    stop() {
      this.record.stopped = true;
    }

    abort() {
      this.record.aborted = true;
    }
  }

  const toResultEvent = (segments: FakeSegment[]): ResultEvent => {
    const results: Record<number, { isFinal: boolean; 0: { transcript: string } }> & {
      length: number;
    } = { length: segments.length };
    segments.forEach((segment, idx) => {
      results[idx] = { isFinal: segment.isFinal, 0: { transcript: segment.transcript } };
    });
    return { resultIndex: 0, results };
  };

  const resolveRecord = (index?: number) => (index === undefined ? records.at(-1) : records[index]);

  window.__voice2298 = {
    count() {
      return records.length;
    },
    state(index?: number) {
      const rec = resolveRecord(index);
      if (!rec) return null;
      return {
        started: rec.started,
        stopped: rec.stopped,
        aborted: rec.aborted,
        hasLiveOnResult: rec.instance.onresult !== null,
        hasLiveOnEnd: rec.instance.onend !== null,
      };
    },
    emitResult(segments: FakeSegment[], index?: number) {
      const rec = resolveRecord(index);
      rec?.instance.onresult?.(toResultEvent(segments));
    },
    emitEnd(index?: number) {
      const rec = resolveRecord(index);
      rec?.instance.onend?.();
    },
    emitLateResult(segments: FakeSegment[], index: number) {
      const rec = records[index];
      rec?.savedOnResult?.(toResultEvent(segments));
    },
    emitLateEnd(index: number) {
      const rec = records[index];
      rec?.savedOnEnd?.();
    },
  };

  const target = window as unknown as {
    SpeechRecognition?: typeof FakeSpeechRecognition;
    webkitSpeechRecognition?: typeof FakeSpeechRecognition;
  };
  target.SpeechRecognition = FakeSpeechRecognition;
  target.webkitSpeechRecognition = FakeSpeechRecognition;
}

async function setupVoiceWorkspace(request: APIRequestContext) {
  const server = await startE2eServer({
    env: (base, env) => withClaudeDiscovery(base, env),
  });
  const api = async <T = unknown>(method: string, path: string, data?: object): Promise<T> => {
    const response = await request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const text = await response.text();
    expect(response.ok(), `${method} ${path} ${response.status()}: ${text}`).toBe(true);
    return (text ? JSON.parse(text) : null) as T;
  };

  await api("POST", "/setup/complete", {});
  await api("PATCH", "/settings", {
    providers: {
      allowlist: [{ provider: "claude", account: "default", model: discoveredModel }],
    },
    voice: {
      dictation: {
        engine: "browser",
      },
    },
  });

  for (const botId of ["alpha-voice", "beta-voice"]) {
    await api("POST", "/bots", {
      botId,
      slug: botId,
      displayName: botId,
      role: "writer",
      agentHarness: "claude",
      model: discoveredModel,
      instructionsMd: "Answer briefly.",
    });
  }

  await api("POST", "/bots/rooms", {
    roomId: "voice-room",
    name: "음성 검증 방",
    mode: "coordinator",
    coordinatorBotId: "alpha-voice",
    members: ["alpha-voice", "beta-voice"],
  });

  return server;
}

function trackMessagePosts(page: Page) {
  const posts: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    const pathname = new URL(req.url()).pathname;
    if (/\/api\/bots\/.+\/messages$/.test(pathname)) {
      posts.push(pathname);
    }
  });
  return posts;
}

async function assertSharedDictationRowNoBanner(
  page: Page,
  form: Locator,
  input: Locator,
  label: string,
) {
  const toolbar = form.getByTestId("dictation-toolbar");
  const standardTools = form.locator(".message-tools").first();
  const cancelButton = toolbar.getByRole("button", { name: CANCEL_LABEL });
  const stopButton = toolbar.getByRole("button", { name: STOP_LABEL });
  const sendButton = toolbar.locator("[data-voice-send]");
  const wave = toolbar.locator(".voice-wave");

  await expect(toolbar, `${label}: shared dictation toolbar should be visible`).toBeVisible();
  await expect(
    toolbar,
    `${label}: dictation toolbar should use shared voice-toolbar class`,
  ).toHaveClass(/\bvoice-toolbar\b/);
  await expect(
    standardTools,
    `${label}: standard toolbar should hide during dictation`,
  ).toBeHidden();
  await expect(
    page.getByTestId("composer-pinned-banner"),
    `${label}: no composer pinned banner should appear during dictation`,
  ).toHaveCount(0);
  await expect(
    form.locator('[role="alert"]'),
    `${label}: no alert banner should appear inside composer during dictation`,
  ).toHaveCount(0);
  await expect(input, `${label}: input should be readonly while dictating`).toHaveAttribute(
    "readonly",
    "",
  );

  await expect(cancelButton).toBeVisible();
  await expect(wave).toBeVisible();
  await expect(stopButton).toBeVisible();
  await expect(stopButton).toHaveAttribute("aria-pressed", "true");
  await expect(sendButton).toBeVisible();
  await expect(sendButton).toBeEnabled();

  const [inputBox, toolbarBox, cancelBox, waveBox, stopBox, sendBox] = await Promise.all([
    input.boundingBox(),
    toolbar.boundingBox(),
    cancelButton.boundingBox(),
    wave.boundingBox(),
    stopButton.boundingBox(),
    sendButton.boundingBox(),
  ]);
  expect(inputBox, `${label}: input bounding box`).not.toBeNull();
  expect(toolbarBox, `${label}: toolbar bounding box`).not.toBeNull();
  expect(cancelBox, `${label}: cancel bounding box`).not.toBeNull();
  expect(waveBox, `${label}: wave bounding box`).not.toBeNull();
  expect(stopBox, `${label}: stop bounding box`).not.toBeNull();
  expect(sendBox, `${label}: send bounding box`).not.toBeNull();
  if (!inputBox || !toolbarBox || !cancelBox || !waveBox || !stopBox || !sendBox) return;

  expect(
    toolbarBox.y,
    `${label}: dictation row should sit below textarea, not as a top banner`,
  ).toBeGreaterThanOrEqual(inputBox.y + inputBox.height - 2);
  expect(cancelBox.x + cancelBox.width).toBeLessThanOrEqual(waveBox.x + 2);
  expect(waveBox.x + waveBox.width).toBeLessThanOrEqual(stopBox.x + 2);
  expect(stopBox.x + stopBox.width).toBeLessThanOrEqual(sendBox.x + 2);

  const centerY = (box: { y: number; height: number }) => box.y + box.height / 2;
  expect(Math.abs(centerY(cancelBox) - centerY(stopBox))).toBeLessThanOrEqual(6);
  expect(Math.abs(centerY(stopBox) - centerY(sendBox))).toBeLessThanOrEqual(6);
}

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
  await context.addInitScript(installFakeSpeechRecognition);
  const page = await context.newPage();
  const hellos: Array<Record<string, unknown>> = [];
  await page.routeWebSocket(/\/ws(\?|$)/, (socket) => {
    const upstream = socket.connectToServer();
    upstream.onMessage((message) => {
      try {
        const parsed = JSON.parse(String(message)) as Record<string, unknown>;
        if (parsed.type === "hello") hellos.push(parsed);
      } catch {
        undefined;
      }
      socket.send(message);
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

test("bot and room share dictation common row with no banners across active, cancel, and stopped copy-to-input paths", async ({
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

    const targets = [
      {
        label: "bot",
        url: `${server.url}/bots/alpha-voice`,
        formTestId: "bot-run-form",
        inputTestId: "bot-run-prompt-input",
      },
      {
        label: "room",
        url: `${server.url}/bots?room=voice-room`,
        formTestId: "room-composer-form",
        inputTestId: "room-composer-input",
      },
    ] as const;

    for (const target of targets) {
      await page.goto(target.url);
      const form = page.getByTestId(target.formTestId);
      const input = page.getByTestId(target.inputTestId);
      const micButton = form.locator(".message-voice button").first();

      await expect(input).toBeEditable();
      await expect(micButton).toBeVisible();
      await expect(micButton).toBeEnabled();
      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expect(page.getByTestId("composer-pinned-banner")).toHaveCount(0);

      await input.fill("초안 시작");
      await micButton.click();
      await assertSharedDictationRowNoBanner(page, form, input, `${target.label}-cancel`);

      const cancelRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
      expect(cancelRunIndex).toBeGreaterThanOrEqual(0);

      await input.press("Enter");
      expect(messagePosts).toEqual([]);

      await page.evaluate((idx) => {
        window.__voice2298?.emitResult(
          [
            { isFinal: true, transcript: "취소될 음성" },
            { isFinal: false, transcript: "임시 단어" },
          ],
          idx,
        );
      }, cancelRunIndex);

      await expect(input).toHaveValue("초안 시작 취소될 음성");
      await expect(form.getByTestId("dictation-draft")).toHaveText("임시 단어");

      await form
        .getByTestId("dictation-toolbar")
        .getByRole("button", { name: CANCEL_LABEL })
        .click();
      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expect(form.locator(".message-tools").first()).toBeVisible();
      await expect(input).toHaveValue("초안 시작");
      await expect(input).toBeEditable();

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
      await expect(input).toHaveValue("초안 시작");
      expect(messagePosts).toEqual([]);

      await micButton.click();
      await assertSharedDictationRowNoBanner(page, form, input, `${target.label}-stop`);
      const stopRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
      expect(stopRunIndex).toBeGreaterThan(cancelRunIndex);

      await page.evaluate((idx) => {
        window.__voice2298?.emitResult(
          [
            { isFinal: true, transcript: "복사될 문장" },
            { isFinal: false, transcript: " 마무리" },
          ],
          idx,
        );
      }, stopRunIndex);
      await expect(input).toHaveValue("초안 시작 복사될 문장");

      await form.getByTestId("dictation-toolbar").getByRole("button", { name: STOP_LABEL }).click();
      const finishingToolbar = form.getByTestId("dictation-toolbar");
      await expect(finishingToolbar).toBeVisible();
      await expect(finishingToolbar.getByRole("status")).toContainText(TRANSCRIBING_TEXT);
      await expect(finishingToolbar.getByRole("button", { name: STOP_LABEL })).toHaveCount(0);
      await expect(finishingToolbar.locator("[data-voice-send]")).toHaveCount(0);

      const stoppedState = await page.evaluate(
        (idx) => window.__voice2298?.state(idx) ?? null,
        stopRunIndex,
      );
      expect(stoppedState?.stopped).toBe(true);

      await page.evaluate((idx) => {
        window.__voice2298?.emitEnd(idx);
      }, stopRunIndex);

      await expect(form.getByTestId("dictation-toolbar")).toHaveCount(0);
      await expect(form.locator(".message-tools").first()).toBeVisible();
      await expect(input).toBeEditable();
      await expect(input).toHaveValue("초안 시작 복사될 문장 마무리");
      expect(messagePosts).toEqual([]);
    }
  } finally {
    await server.stop();
  }
});

test("route changes between bot and room abort dictation and block late events without spilling or sending", async ({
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

    await page.goto(`${server.url}/bots/alpha-voice`);
    const botForm = page.getByTestId("bot-run-form");
    const botInput = page.getByTestId("bot-run-prompt-input");
    await expect(botInput).toBeEditable();

    await botForm.locator(".message-voice button").first().click();
    await expect(botForm.getByTestId("dictation-toolbar")).toBeVisible();
    const alphaRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "알파 초안" }], idx);
    }, alphaRunIndex);
    await expect(botInput).toHaveValue("알파 초안");

    await page.locator('a[href="/bots/beta-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/beta-voice$/);
    await expect(botInput).toHaveAttribute("placeholder", /^beta-voice/);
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
    await expect(botInput).toHaveValue("");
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
    await expect(roomInput).toHaveValue("");
    expect(messagePosts).toEqual([]);

    await roomForm.locator(".message-voice button").first().click();
    await expect(roomForm.getByTestId("dictation-toolbar")).toBeVisible();
    const roomRunIndex = (await page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "방 음성" }], idx);
    }, roomRunIndex);

    await page.locator('a[href="/bots/alpha-voice"]').first().click();
    await expect(page).toHaveURL(/\/bots\/alpha-voice$/);
    await expect(botInput).toHaveAttribute("placeholder", /^alpha-voice/);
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
    await expect(botInput).toHaveValue("알파 초안");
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
    await expect(form.getByTestId("dictation-toolbar")).toBeVisible();
    const runIndex = (await device.page.evaluate(() => window.__voice2298?.count() ?? 0)) - 1;
    await device.page.evaluate((idx) => {
      window.__voice2298?.emitResult([{ isFinal: true, transcript: "해지 전 음성" }], idx);
    }, runIndex);
    await expect(input).toHaveValue("해지 전 음성");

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
      await expect(input).toHaveValue(expectedValue);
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
    await expect(botInput).toHaveValue("읽기 전용 초안");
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
    await expect(roomInput).toHaveValue("방 읽기 전용 초안");
    writes.length = 0;

    await assertBlockedVoiceControls(roomForm, roomInput, "방 읽기 전용 초안");
  } finally {
    for (const context of contexts) await context.close();
    await server.stop();
  }
});
