import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BOT_MESSAGE_TIMEOUT_ERROR, postBotMessage } from "@/components/bots/bots-api";
import { buildBotSendSignature, useBotConversationSendStore } from "@/stores/bot-conversation-send";
import { useBotDraftStore } from "@/stores/bot-drafts";
import type { ComposerAttachment } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";

function fileAttachment(name: string): ComposerAttachment {
  return {
    type: "file",
    id: `file-${name}`,
    name,
    path: `/tmp/${name}`,
    mediaType: "text/plain",
    data: "ZGF0YQ==",
  };
}

const SCOPE_A: DraftScope = {
  origin: "http://127.0.0.1:4317",
  hostEnvironmentId: "host-1",
  accountScope: "user-1",
  deviceId: "dev-1",
};

const SCOPE_B: DraftScope = {
  origin: "http://127.0.0.1:4317",
  hostEnvironmentId: "host-1",
  accountScope: "user-2",
  deviceId: "dev-1",
};

function resetStores(): void {
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-1",
    accountScope: "user-1",
    draftScope: null,
    checkingDrafts: false,
    viewOnly: false,
  });
  useBotConversationSendStore.getState().purgeAll();
  useBotDraftStore.getState().purgeAll();
}

describe("bot-conversation-send shared store and draft writer guards", () => {
  beforeEach(() => {
    resetStores();
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    resetStores();
  });

  it("locks per bot and conversation, refuses duplicate pending sends, unlocks on success without restoring, and preserves other bot/conversation", () => {
    const sendStore = useBotConversationSendStore.getState();
    const sigA = buildBotSendSignature({
      botId: "bot-a",
      conversationId: "conv-1",
      text: "hello",
    });
    const hA = sendStore.beginSend("bot-a", "conv-1", "cmid-1", sigA);
    expect(hA).not.toBeNull();
    expect(sendStore.isLocked("bot-a", "conv-1")).toBe(true);
    expect(sendStore.isLocked("bot-a", "conv-2")).toBe(false);
    expect(sendStore.isLocked("bot-b", "conv-1")).toBe(false);
    expect(sendStore.beginSend("bot-a", "conv-1", "cmid-2", sigA)).toBeNull();

    if (!hA) throw new Error("expected handle");
    expect(sendStore.completeSend(hA)).toBe(true);
    expect(sendStore.isLocked("bot-a", "conv-1")).toBe(false);
    expect(sendStore.getEntry("bot-a", "conv-1")).toBeNull();
    expect(sendStore.resolveRetryClientMessageId("bot-a", "conv-1", sigA)).toBeNull();
  });

  it("records error and reuses clientMessageId only for identical retry after failure", () => {
    const sendStore = useBotConversationSendStore.getState();
    const sigOriginal = buildBotSendSignature({
      botId: "bot-a",
      conversationId: "conv-1",
      text: "same message",
    });
    const sigChanged = buildBotSendSignature({
      botId: "bot-a",
      conversationId: "conv-1",
      text: "different message",
    });

    const handle = sendStore.beginSend("bot-a", "conv-1", "cmid-retry-1", sigOriginal);
    expect(handle).not.toBeNull();
    if (!handle) throw new Error("expected handle");

    expect(sendStore.failSend(handle, "upstream refused")).toBe(true);
    expect(sendStore.isLocked("bot-a", "conv-1")).toBe(false);
    expect(sendStore.getEntry("bot-a", "conv-1")?.error).toBe("upstream refused");
    expect(sendStore.getEntry("bot-b", "conv-1")).toBeNull();
    expect(sendStore.getEntry("bot-a", "conv-2")).toBeNull();

    expect(sendStore.resolveRetryClientMessageId("bot-a", "conv-1", sigOriginal)).toBe(
      "cmid-retry-1",
    );
    expect(sendStore.resolveRetryClientMessageId("bot-a", "conv-1", sigChanged)).toBeNull();

    const retryHandle = sendStore.beginSend("bot-a", "conv-1", "cmid-retry-1", sigOriginal);
    expect(retryHandle).not.toBeNull();
    expect(sendStore.getEntry("bot-a", "conv-1")?.error).toBeNull();
    if (!retryHandle) throw new Error("expected retry handle");
    expect(sendStore.completeSend(retryHandle)).toBe(true);
    expect(sendStore.resolveRetryClientMessageId("bot-a", "conv-1", sigOriginal)).toBeNull();
  });

  it("blocks every bot-draft writer on a locked conversation, allows unlocked scopes, and restores exact text and attachments after unlock", () => {
    const draftStore = useBotDraftStore.getState();
    const sendStore = useBotConversationSendStore.getState();
    const att = fileAttachment("spec.md");

    const hA1 = draftStore.issueHandle("bot-a");
    const hB = draftStore.issueHandle("bot-b");
    const hCaller = draftStore.issueHandle("bot-c");
    draftStore.writeDraft(hA1, "원본 초안", 2, [att]);

    const submitToken = draftStore.beginSubmit(hA1);
    expect(submitToken).not.toBeNull();
    const sendHandle = sendStore.beginSend(
      "bot-a",
      "conv-1",
      "cmid-lock-1",
      buildBotSendSignature({
        botId: "bot-a",
        conversationId: "conv-1",
        text: "원본 초안",
        attachments: [att],
      }),
    );
    expect(sendHandle).not.toBeNull();
    expect(sendStore.isLocked("bot-a", "conv-1")).toBe(true);
    expect(sendStore.isLocked("bot-a", "conv-2")).toBe(false);

    expect(draftStore.writeDraft(hA1, "덮어쓰기 금지")).toBe(0);
    draftStore.writeAttachments(hA1, [fileAttachment("other.md")]);
    expect(draftStore.clearDraftWithHandle(hA1)).toBe(0);
    expect(draftStore.beginComposition(hA1, "조합", 2)).toBe(false);
    expect(draftStore.updateComposition(hA1, "조합중", 3)).toBe(false);
    expect(draftStore.endComposition(hA1, "조합끝", 3)).toBe(false);
    expect(draftStore.flushComposition(hA1)).toBe(false);
    expect(draftStore.beginSubmit(hA1)).toBeNull();
    expect(draftStore.restoreFailedSubmit(submitToken)).toBe(false);
    expect(draftStore.prefillIfEmpty(hCaller, "bot-a", "프리필 금지")).toEqual({
      applied: false,
      existingNonEmpty: false,
    });
    expect(draftStore.readDraft(hA1)).toMatchObject({
      text: "",
      attachments: [],
    });

    expect(draftStore.writeDraft(hB, "다른 봇은 정상 작성")).toBeGreaterThan(0);
    expect(draftStore.readDraft(hB)?.text).toBe("다른 봇은 정상 작성");
    expect(draftStore.prefillIfEmpty(hCaller, "bot-d", "다른 봇 프리필")).toEqual({
      applied: true,
      existingNonEmpty: false,
    });

    if (!sendHandle) throw new Error("expected sendHandle");
    expect(sendStore.failSend(sendHandle, "server denied")).toBe(true);
    expect(draftStore.restoreFailedSubmit(submitToken)).toBe(true);
    expect(draftStore.readDraft(hA1)).toMatchObject({
      text: "원본 초안",
      caret: 2,
      attachments: [att],
    });
  });

  it("survives cold-boot host discovery and rekeys default conversation without losing the active lock", () => {
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: null,
      accountScope: "user-1",
    });
    const sendStore = useBotConversationSendStore.getState();
    const epochBefore = sendStore.authEpoch;
    const handle = sendStore.beginSend("bot-a", null, "cmid-boot", "sig-boot");
    expect(handle).not.toBeNull();
    expect(sendStore.isLocked("bot-a", null)).toBe(true);

    useConnectionStore.getState().setHostMode("normal", "host-boot-1");
    expect(sendStore.authEpoch).toBe(epochBefore);
    expect(sendStore.isLocked("bot-a", null)).toBe(true);

    sendStore.rekeyDefaultConversation("bot-a", "conv-discovered");
    expect(sendStore.isLocked("bot-a", "conv-discovered")).toBe(true);
    expect(sendStore.isLocked("bot-a", null)).toBe(false);

    if (!handle) throw new Error("expected handle");
    expect(sendStore.failSend(handle, "late refusal")).toBe(true);
    expect(sendStore.getEntry("bot-a", "conv-discovered")?.error).toBe("late refusal");
  });

  it("holds across temporary null draftScope for the same account, and purges on account switch, logout, host switch, auth-epoch bump, failed recheck, and scopeA -> null -> scopeB", () => {
    const scenarios: { name: string; run: () => void }[] = [
      {
        name: "account-switch",
        run: () => useConnectionStore.getState().setAccountScope("user-2"),
      },
      {
        name: "host-switch",
        run: () => useConnectionStore.getState().setHostMode("normal", "host-2"),
      },
      {
        name: "logout",
        run: () => useConnectionStore.getState().setAuth("unauthorized"),
      },
      {
        name: "auth-epoch-bump",
        run: () => useComposerDraftAuthEpoch.setState((n) => n + 1),
      },
      {
        name: "recheck-ended-null",
        run: () => {
          useConnectionStore.setState({ draftScope: SCOPE_A });
          useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
          useConnectionStore.setState({ draftScope: null, checkingDrafts: false });
        },
      },
      {
        name: "scope-change-through-null",
        run: () => {
          useConnectionStore.setState({ draftScope: SCOPE_A });
          useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
          useConnectionStore.setState({ draftScope: SCOPE_B, checkingDrafts: false });
        },
      },
    ];

    for (const scenario of scenarios) {
      resetStores();
      useConnectionStore.setState({ draftScope: SCOPE_A });
      const sendStore = useBotConversationSendStore.getState();
      const handle = sendStore.beginSend("bot-a", "conv-1", "cmid-sec", "sig-sec");
      expect(handle, scenario.name).not.toBeNull();
      scenario.run();
      if (!handle) throw new Error("expected handle");
      expect(useBotConversationSendStore.getState().failSend(handle, "late"), scenario.name).toBe(
        false,
      );
      expect(useBotConversationSendStore.getState().entries, scenario.name).toEqual({});
      expect(
        useBotConversationSendStore.getState().isLocked("bot-a", "conv-1"),
        scenario.name,
      ).toBe(false);
    }

    resetStores();
    useConnectionStore.setState({ draftScope: SCOPE_A });
    const heldHandle = useBotConversationSendStore
      .getState()
      .beginSend("bot-a", "conv-1", "cmid-hold", "sig-hold");
    expect(heldHandle).not.toBeNull();
    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    if (!heldHandle) throw new Error("expected heldHandle");
    expect(useBotConversationSendStore.getState().failSend(heldHandle, "held error")).toBe(true);
    useConnectionStore.setState({ draftScope: SCOPE_A, checkingDrafts: false });
    expect(useBotConversationSendStore.getState().getEntry("bot-a", "conv-1")?.error).toBe(
      "held error",
    );
  });

  it("times out a hanging text-only postBotMessage even if fetch ignores AbortSignal, while normal send succeeds once", async () => {
    vi.useFakeTimers();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementationOnce(
      () =>
        new Promise<Response>(() => {
          return;
        }),
    );

    const pending = postBotMessage("bot-a", {
      content: "text only",
      clientMessageId: "cmid-timeout-1",
      timeoutMs: 1_000,
    });
    await vi.advanceTimersByTimeAsync(1_000);
    const timeoutResult = await pending;
    expect(timeoutResult).toEqual({
      ok: false,
      error: BOT_MESSAGE_TIMEOUT_ERROR,
      code: "send_timeout",
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    fetchSpy.mockImplementationOnce(async () => {
      return new Response(
        JSON.stringify({
          ok: true,
          conversationId: "conv-1",
          duplicate: false,
          userMessage: {
            messageId: "u1",
            conversationId: "conv-1",
            botId: "bot-a",
            role: "user",
            content: "text only",
            seq: 1,
            createdAt: 1,
          },
          assistantMessage: {
            messageId: "a1",
            conversationId: "conv-1",
            botId: "bot-a",
            role: "assistant",
            content: "done",
            seq: 2,
            createdAt: 2,
          },
        }),
        { status: 201, headers: { "content-type": "application/json" } },
      );
    });
    const okResult = await postBotMessage("bot-a", {
      content: "text only",
      clientMessageId: "cmid-timeout-1",
      timeoutMs: 1_000,
    });
    expect(okResult.ok).toBe(true);
    expect(fetchSpy).toHaveBeenCalledTimes(2);
  });
});
