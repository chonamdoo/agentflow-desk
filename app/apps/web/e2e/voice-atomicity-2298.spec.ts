import {
  type APIRequestContext,
  expect,
  type Locator,
  type Page,
  type Request,
  test,
} from "@playwright/test";
import { discoveredModel } from "./support/claude-discovery";
import {
  CANCEL_LABEL,
  installFakeSpeechRecognition,
  setupVoiceWorkspace,
  trackMessagePosts,
} from "./support/voice-2298";

function isUsageSessionGet(method: string, url: string, sessionId: string) {
  if (method !== "GET") return false;
  const pathname = new URL(url).pathname;
  return (
    pathname === `/api/usage/sessions/${sessionId}` ||
    pathname === `/api/usage/sessions/${encodeURIComponent(sessionId)}`
  );
}

function trackUsageSessionGets(page: Page, sessionId: string) {
  let count = 0;
  const onRequest = (req: Request) => {
    if (isUsageSessionGet(req.method(), req.url(), sessionId)) {
      count += 1;
    }
  };
  page.on("request", onRequest);
  return {
    count: () => count,
    stop: () => page.off("request", onRequest),
  };
}

async function createOrdinaryAgentSession(
  request: APIRequestContext,
  server: { url: string; token: string; repo: string },
) {
  const call = async <T>(method: string, path: string, data?: object): Promise<T> => {
    const response = await request.fetch(`${server.url}/api${path}`, {
      method,
      headers: { authorization: `Bearer ${server.token}` },
      data,
    });
    const text = await response.text();
    expect(response.ok(), `${method} ${path} ${response.status()}: ${text}`).toBe(true);
    return JSON.parse(text) as T;
  };

  const { project } = await call<{ project: { id: string } }>("POST", "/projects", {
    name: "Voice Portal Session",
    path: server.repo,
    defaultBranch: "main",
  });
  const { session } = await call<{ session: { id: string } }>("POST", "/sessions", {
    projectId: project.id,
    provider: "claude",
    model: discoveredModel,
    purpose: "Verify dictation closes composer portals",
    role: "agent",
    workKey: "issue:2298",
    autonomy: "supervised",
    cwd: server.repo,
  });
  return session;
}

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

test("starting dictation via keyboard shortcut closes open input tools menu and context popover in bot, room, and ordinary session composers", async ({
  page,
  request,
}) => {
  test.setTimeout(90_000);
  const server = await setupVoiceWorkspace(request);
  try {
    const ordinarySession = await createOrdinaryAgentSession(request, server);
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

    const botForm = page.getByTestId("bot-run-form");
    const roomForm = page.getByTestId("room-composer-form");
    const sessionForm = page.locator(".message-box").first();

    const targets: Array<{
      label: string;
      url: string;
      usageSessionId: string;
      form: Locator;
      input: Locator;
      toolsTrigger: Locator;
      refetchesUsageOnContextOpen: boolean;
      expectSessionCompactionControls?: boolean;
    }> = [
      {
        label: "bot",
        url: `${server.url}/bots/alpha-voice`,
        usageSessionId: "bot:alpha-voice",
        form: botForm,
        input: page.getByTestId("bot-run-prompt-input"),
        toolsTrigger: botForm.getByTestId("bot-attach-btn"),
        refetchesUsageOnContextOpen: true,
      },
      {
        label: "room",
        url: `${server.url}/bots?room=voice-room`,
        usageSessionId: "room:voice-room",
        form: roomForm,
        input: page.getByTestId("room-composer-input"),
        toolsTrigger: roomForm.getByTestId("room-attach-btn"),
        refetchesUsageOnContextOpen: true,
      },
      {
        label: "session",
        url: `${server.url}/sessions/${encodeURIComponent(ordinarySession.id)}`,
        usageSessionId: ordinarySession.id,
        form: sessionForm,
        input: sessionForm.locator(".message-body").first(),
        toolsTrigger: sessionForm.locator(".message-tools button.message-attach").first(),
        refetchesUsageOnContextOpen: false,
        expectSessionCompactionControls: true,
      },
    ];

    for (const target of targets) {
      const usageGets = trackUsageSessionGets(page, target.usageSessionId);
      try {
        const usageReady = page.waitForResponse((res) =>
          isUsageSessionGet(res.request().method(), res.url(), target.usageSessionId),
        );
        await page.goto(target.url);
        await usageReady;

        const { form, input, toolsTrigger } = target;
        const micButton = form.locator(".message-voice button").first();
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

        const usageGetsBeforeMenuDictation = usageGets.count();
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
        expect(
          usageGets.count(),
          `${target.label}: dictation start and cancel from input tools menu must not trigger spurious usage reads`,
        ).toBe(usageGetsBeforeMenuDictation);

        await toolsTrigger.click();
        await expect(menu).toBeVisible();
        const contextUsageReady = target.refetchesUsageOnContextOpen
          ? page.waitForResponse((res) =>
              isUsageSessionGet(res.request().method(), res.url(), target.usageSessionId),
            )
          : null;
        await menu.locator('[data-composer-picker="context"]').click();
        if (contextUsageReady) await contextUsageReady;
        await expect(menu).toBeHidden();
        await expect(
          contextDialog,
          `${target.label}: context popover should open from input tools menu`,
        ).toBeVisible();
        await expect(contextDialog.getByTestId("context-window-reading")).toBeVisible();
        if (target.expectSessionCompactionControls) {
          await contextDialog.getByTestId("session-compaction-override").click();
          await expect(contextDialog.getByTestId("session-compaction-controls")).toBeVisible();
        }

        const usageGetsBeforeContextDictation = usageGets.count();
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
        await expect(micButton).toBeEnabled();
        await expect(contextDialog).toBeHidden();
        await expect(menu).toBeHidden();
        expect(
          usageGets.count(),
          `${target.label}: dictation start and cancel from context popover must not trigger spurious usage reads`,
        ).toBe(usageGetsBeforeContextDictation);
        expect(messagePosts).toEqual([]);
      } finally {
        usageGets.stop();
      }
    }
  } finally {
    await server.stop();
  }
});
