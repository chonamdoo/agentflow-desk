import {
  type APIRequestContext,
  type Browser,
  type BrowserContext,
  expect,
  type Locator,
  type Page,
  test,
} from "@playwright/test";
import {
  CANCEL_LABEL,
  installFakeSpeechRecognition,
  setupVoiceWorkspace,
  trackMessagePosts,
} from "./support/voice-2298";

const STOP_LABEL = /녹음 정지 후 초안에 넣기|Stop dictation/;
const TRANSCRIBING_TEXT = /글자로 바꾸는 중|Transcribing/;

type BoxRect = {
  x: number;
  y: number;
  width: number;
  height: number;
};

type ComposerBottomBaseline = {
  form: BoxRect;
  tools: BoxRect;
  mic: BoxRect;
};

async function readComposerBottomBaseline(
  form: Locator,
  label: string,
): Promise<ComposerBottomBaseline> {
  const [formBox, toolsBox, micBox] = await Promise.all([
    form.boundingBox(),
    form.locator(".message-tools").first().boundingBox(),
    form.locator(".message-voice button").first().boundingBox(),
  ]);
  for (const [name, box] of [
    ["form", formBox],
    ["standard tools", toolsBox],
    ["mic button", micBox],
  ] as const) {
    expect(box, `${label}: ${name} bounding box`).not.toBeNull();
  }
  if (!formBox || !toolsBox || !micBox) {
    throw new Error(`${label}: missing baseline composer bottom geometry`);
  }
  expect(toolsBox.width, `${label}: standard tools width`).toBeGreaterThan(0);
  expect(toolsBox.height, `${label}: standard tools height`).toBeGreaterThan(0);
  const viewport = form.page().viewportSize();
  if (viewport) {
    for (const [name, box] of [
      ["form", formBox],
      ["standard tools", toolsBox],
      ["mic", micBox],
    ] as const) {
      expect(box.y, `${label}: ${name} top in viewport`).toBeGreaterThanOrEqual(0);
      expect(box.y + box.height, `${label}: ${name} bottom in viewport`).toBeLessThanOrEqual(
        viewport.height + 1,
      );
    }
  }
  return { form: formBox, tools: toolsBox, mic: micBox };
}

async function assertRestoredComposerBottom(
  form: Locator,
  baseline: ComposerBottomBaseline,
  label: string,
) {
  const restored = await readComposerBottomBaseline(form, label);
  const checks: Array<[keyof ComposerBottomBaseline, ReadonlyArray<keyof BoxRect>, string]> = [
    ["form", ["width", "height", "y"], "form"],
    ["tools", ["width", "height", "x", "y"], "bottom tools"],
    ["mic", ["x", "y", "height"], "mic"],
  ];
  for (const [part, props, name] of checks) {
    for (const prop of props) {
      expect(
        Math.abs(restored[part][prop] - baseline[part][prop]),
        `${label}: restored ${name} ${prop}`,
      ).toBeLessThanOrEqual(2);
    }
  }
}

async function assertPaintedVoiceWaveBars(wave: Locator, label: string) {
  const snapshot = await wave.evaluate((waveEl) => {
    const toOpacity = (raw: string): number => {
      const value = Number.parseFloat(raw);
      return Number.isFinite(value) ? value : 0;
    };

    const parseColorAlpha = (raw: string): number => {
      const value = raw.trim().toLowerCase();
      if (!value || value === "transparent" || value === "none") return 0;
      const parseChannel = (token: string): number => {
        const trimmed = token.trim();
        const num = Number.parseFloat(trimmed);
        if (!Number.isFinite(num)) return 0;
        return trimmed.endsWith("%") ? num / 100 : num;
      };
      const slashMatch = /\/\s*([^)]+)\)$/.exec(value);
      if (slashMatch) {
        const alphaToken = slashMatch[1];
        return alphaToken !== undefined ? parseChannel(alphaToken) : 0;
      }
      const commaFunc = /^(?:rgba|hsla)\(([^)]+)\)$/.exec(value);
      if (commaFunc) {
        const args = commaFunc[1];
        if (args === undefined) return 0;
        const parts = args.split(",");
        if (parts.length === 3) return 1;
        const alphaToken = parts[3];
        if (parts.length !== 4 || alphaToken === undefined) return 0;
        return parseChannel(alphaToken);
      }
      return /^(?:rgb|hsl|hwb|lab|lch|oklab|oklch|color)\(/.test(value) ? 1 : 0;
    };

    const computeEffectiveOpacity = (el: Element): number => {
      let product = 1;
      for (let current: Element | null = el; current; current = current.parentElement) {
        const op = Number.parseFloat(window.getComputedStyle(current).opacity);
        if (!Number.isFinite(op)) return 0;
        product *= op;
      }
      return product;
    };

    const waveRect = waveEl.getBoundingClientRect();
    const waveStyle = window.getComputedStyle(waveEl);
    const allBars = Array.from(waveEl.querySelectorAll(".voice-wave-bar"));
    const centerLeft = waveRect.left + waveRect.width * 0.15;
    const centerRight = waveRect.right - waveRect.width * 0.15;
    const isInsideWave = (rect: DOMRect) =>
      rect.left >= waveRect.left - 0.5 &&
      rect.right <= waveRect.right + 0.5 &&
      rect.top >= waveRect.top - 0.5 &&
      rect.bottom <= waveRect.bottom + 0.5;

    const centerBars = allBars
      .map((el, index) => ({ el, index, rect: el.getBoundingClientRect() }))
      .filter(
        ({ rect }) => rect.left >= centerLeft && rect.right <= centerRight && isInsideWave(rect),
      );

    const sampleCount = Math.min(8, centerBars.length);
    const startIdx = Math.max(0, Math.floor((centerBars.length - sampleCount) / 2));
    const selected = centerBars.slice(startIdx, startIdx + sampleCount);

    const sampledBars = selected.map(({ el, index, rect }) => {
      const style = window.getComputedStyle(el);
      const cx = rect.left + rect.width / 2;
      const cy = rect.top + rect.height / 2;
      const inViewport = cx >= 0 && cx <= window.innerWidth && cy >= 0 && cy <= window.innerHeight;
      const hit = inViewport ? document.elementFromPoint(cx, cy) : null;
      const hitMatchesBar = hit !== null && (hit === el || el.contains(hit));
      return {
        index,
        width: rect.width,
        height: rect.height,
        backgroundColor: style.backgroundColor,
        alpha: parseColorAlpha(style.backgroundColor),
        opacity: toOpacity(style.opacity),
        effectiveOpacity: computeEffectiveOpacity(el),
        visibility: style.visibility,
        display: style.display,
        insideWave: isInsideWave(rect),
        inViewport,
        hitMatchesBar,
        hitMatchesBarOrWave: hitMatchesBar || hit === waveEl,
        hitTag: hit ? `${hit.tagName.toLowerCase()}.${String(hit.className)}` : null,
      };
    });

    const adjacentGaps: number[] = [];
    let prevBar: (typeof selected)[number] | undefined;
    for (const bar of selected) {
      if (prevBar) {
        adjacentGaps.push(bar.rect.left - prevBar.rect.right);
      }
      prevBar = bar;
    }

    return {
      waveWidth: waveRect.width,
      waveHeight: waveRect.height,
      waveVisibility: waveStyle.visibility,
      waveDisplay: waveStyle.display,
      waveOpacity: toOpacity(waveStyle.opacity),
      totalBars: allBars.length,
      centerBarCount: centerBars.length,
      sampledBars,
      adjacentGaps,
    };
  });

  expect(snapshot.waveWidth, `${label}: voice wave width`).toBeGreaterThan(40);
  expect(snapshot.waveHeight, `${label}: voice wave height`).toBeGreaterThanOrEqual(16);
  expect(snapshot.waveVisibility, `${label}: voice wave visibility`).toBe("visible");
  expect(snapshot.waveDisplay, `${label}: voice wave display`).not.toBe("none");
  expect(snapshot.waveOpacity, `${label}: voice wave opacity`).toBeGreaterThan(0);
  expect(snapshot.totalBars, `${label}: voice wave bar count`).toBeGreaterThanOrEqual(8);
  expect(snapshot.centerBarCount, `${label}: non-clipped center bars`).toBeGreaterThanOrEqual(5);
  expect(snapshot.sampledBars.length, `${label}: sampled center bars`).toBeGreaterThanOrEqual(5);

  for (const bar of snapshot.sampledBars) {
    expect(bar.visibility, `${label}: bar[${bar.index}] visibility`).toBe("visible");
    expect(bar.display, `${label}: bar[${bar.index}] display`).not.toBe("none");
    for (const [metric, value] of [
      [`computed backgroundColor (${bar.backgroundColor})`, bar.alpha],
      ["opacity", bar.opacity],
      ["effective opacity", bar.effectiveOpacity],
      ["painted alpha * opacity", bar.alpha * bar.effectiveOpacity],
    ] as const) {
      expect(value, `${label}: bar[${bar.index}] ${metric}`).toBeGreaterThan(0.05);
    }
    expect(bar.width, `${label}: bar[${bar.index}] width`).toBeGreaterThanOrEqual(2);
    expect(bar.height, `${label}: bar[${bar.index}] height`).toBeGreaterThanOrEqual(1);
    expect(bar.height, `${label}: bar[${bar.index}] height within wave`).toBeLessThanOrEqual(
      snapshot.waveHeight + 0.5,
    );
    expect(bar.insideWave, `${label}: bar[${bar.index}] inside wave bounds`).toBe(true);
    expect(bar.inViewport, `${label}: bar[${bar.index}] in viewport`).toBe(true);
    expect(
      bar.hitMatchesBarOrWave,
      `${label}: bar[${bar.index}] hit test obscured by ${bar.hitTag}`,
    ).toBe(true);
  }

  expect(
    Math.max(...snapshot.sampledBars.map((bar) => bar.height)),
    `${label}: sampled center bars vertical height`,
  ).toBeGreaterThanOrEqual(3);
  expect(
    snapshot.sampledBars.filter((bar) => bar.hitMatchesBar).length,
    `${label}: sampled center bars directly hit without obscuring layer`,
  ).toBeGreaterThanOrEqual(Math.min(3, snapshot.sampledBars.length));
  for (const gap of snapshot.adjacentGaps) {
    expect(gap, `${label}: horizontal gap between adjacent center bars`).toBeGreaterThan(0.5);
  }
}

async function assertSharedDictationRowNoBanner(
  page: Page,
  form: Locator,
  input: Locator,
  label: string,
  baseline?: ComposerBottomBaseline,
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

  if (baseline) {
    expect(
      Math.abs(toolbarBox.width - baseline.tools.width),
      `${label}: dictation toolbar width should match standard bottom width`,
    ).toBeLessThanOrEqual(2);
    expect(
      Math.abs(toolbarBox.x - baseline.tools.x),
      `${label}: dictation toolbar x should align with standard bottom x`,
    ).toBeLessThanOrEqual(2);
  }

  await assertPaintedVoiceWaveBars(wave, label);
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
      await form.scrollIntoViewIfNeeded();
      await micButton.scrollIntoViewIfNeeded();
      const bottomBaseline = await readComposerBottomBaseline(form, `${target.label}-baseline`);
      await micButton.click();
      await assertSharedDictationRowNoBanner(
        page,
        form,
        input,
        `${target.label}-cancel`,
        bottomBaseline,
      );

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
      await assertRestoredComposerBottom(form, bottomBaseline, `${target.label}-after-cancel`);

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
      await assertSharedDictationRowNoBanner(
        page,
        form,
        input,
        `${target.label}-stop`,
        bottomBaseline,
      );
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
      await assertRestoredComposerBottom(form, bottomBaseline, `${target.label}-after-stop`);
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
