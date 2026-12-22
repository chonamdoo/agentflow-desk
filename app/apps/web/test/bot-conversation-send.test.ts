import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  BOT_MESSAGE_SEND_TIMEOUT_MS,
  BOT_MESSAGE_TIMEOUT_ERROR,
  postBotMessage,
} from "@/components/bots/bots-api";
import { dispatchBotMessageOrFallback } from "@/routes/bots";
import { useBotConversationSendStore } from "@/stores/bot-conversation-send";
import { useBotDraftStore } from "@/stores/bot-drafts";
import type { ComposerAttachment } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";

const ATTACHMENT: ComposerAttachment = {
  type: "file",
  id: "file-spec",
  name: "spec.md",
  path: "/tmp/spec.md",
  mediaType: "text/plain",
  data: "ZGF0YQ==",
};

const SCOPE_A: DraftScope = {
  origin: "http://127.0.0.1:4317",
  hostEnvironmentId: "host-1",
  accountScope: "user-1",
  deviceId: "dev-1",
};

const send = () => useBotConversationSendStore.getState();
const drafts = () => useBotDraftStore.getState();

function begin(botId: string, conversationId: string | null, clientMessageId = "cmid"): number {
  const token = send().beginSend(botId, conversationId, clientMessageId);
  if (token === null) throw new Error("expected the send to start");
  return token;
}

function resetStores(): void {
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-1",
    accountScope: "user-1",
    draftScope: SCOPE_A,
    checkingDrafts: false,
    viewOnly: false,
  });
  send().purgeAll();
  drafts().purgeAll();
}

describe("bot send store", () => {
  beforeEach(resetStores);
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    resetStores();
  });

  it("holds one send per bot until it completes and leaves other bots free", () => {
    const token = begin("bot-a", "conv-1");
    expect(send().hasPendingSendForBot("bot-a")).toBe(true);
    expect(send().beginSend("bot-a", "conv-1", "cmid-2")).toBeNull();
    expect(send().hasPendingSendForBot("bot-b")).toBe(false);
    const other = begin("bot-b", "conv-1");

    send().completeSend(token);
    expect(send().hasPendingSendForBot("bot-a")).toBe(false);
    expect(send().getEntry("bot-a", "conv-1")).toBeNull();
    expect(send().hasPendingSendForBot("bot-b")).toBe(true);
    send().completeSend(other);
    expect(send().beginSend("bot-a", "conv-1", "cmid-3")).not.toBeNull();
  });

  it("shows a refusal in its own conversation, before and after the conversation id is known", () => {
    expect(send().failSend(begin("bot-a", "conv-1"), "refused")).toBe(true);
    expect(send().getEntry("bot-a", "conv-1")?.error).toBe("refused");
    expect(send().getEntry("bot-a", null)?.error).toBe("refused");
    expect(send().getEntry("bot-a", "conv-2")).toBeNull();
    expect(send().getEntry("bot-b", "conv-1")).toBeNull();

    expect(send().failSend(begin("bot-c", null), "first refused")).toBe(true);
    expect(send().getEntry("bot-c", "conv-new")?.error).toBe("first refused");
    begin("bot-c", "conv-new");
    expect(send().getEntry("bot-c", "conv-new")?.error).toBeNull();
    expect(send().entries.filter((entry) => entry.botId === "bot-c")).toHaveLength(1);
  });

  it("refuses every draft writer while the bot is sending and restores the exact draft once", () => {
    const handle = drafts().issueHandle("bot-a");
    const otherHandle = drafts().issueHandle("bot-b");
    drafts().writeDraft(handle, "원본 초안", 2, [ATTACHMENT]);
    const submitted = drafts().beginSubmit(handle);
    const token = begin("bot-a", "conv-1");

    expect(drafts().writeDraft(handle, "덮어쓰기")).toBe(0);
    drafts().writeAttachments(handle, [{ ...ATTACHMENT, id: "other" }]);
    expect(drafts().clearDraftWithHandle(handle)).toBe(0);
    expect(drafts().beginComposition(handle, "조합", 2)).toBe(false);
    expect(drafts().updateComposition(handle, "조합중", 3)).toBe(false);
    expect(drafts().endComposition(handle, "조합끝", 3)).toBe(false);
    expect(drafts().beginSubmit(handle)).toBeNull();
    expect(drafts().restoreFailedSubmit(submitted)).toBe(false);
    expect(drafts().prefillIfEmpty(otherHandle, "bot-a", "프리필")).toEqual({
      applied: false,
      existingNonEmpty: false,
    });
    expect(drafts().readDraft(handle)).toMatchObject({ text: "", attachments: [] });
    expect(drafts().writeDraft(otherHandle, "다른 봇 초안")).toBeGreaterThan(0);

    send().failSend(token, "refused");
    expect(drafts().restoreFailedSubmit(submitted)).toBe(true);
    expect(drafts().restoreFailedSubmit(submitted)).toBe(false);
    expect(drafts().readDraft(handle)).toMatchObject({
      text: "원본 초안",
      caret: 2,
      attachments: [ATTACHMENT],
    });
    expect(drafts().readDraft(otherHandle)?.text).toBe("다른 봇 초안");
    expect(drafts().writeDraft(handle, "이어 쓴 글")).toBeGreaterThan(0);
  });

  it("refuses a composition that is flushed after the send began", () => {
    const handle = drafts().issueHandle("bot-a");
    expect(drafts().beginComposition(handle, "조합", 2)).toBe(true);
    const token = begin("bot-a", "conv-1");
    expect(drafts().flushComposition(handle)).toBe(false);
    expect(drafts().readDraft(handle)).toBeUndefined();
    send().completeSend(token);
    expect(drafts().beginComposition(handle, "조합", 2)).toBe(true);
    expect(drafts().flushComposition(handle)).toBe(true);
  });

  it("keeps the retry id for caret and focus moves and forgets it on an edit", () => {
    const handle = drafts().issueHandle("bot-a");
    const retry = { key: "k", clientMessageId: "cmid-1" };
    drafts().writeDraft(handle, "같은 글");
    drafts().restoreFailedSubmit(drafts().beginSubmit(handle), retry);
    drafts().writeCaret(handle, 1);
    drafts().writeFocus(handle, true);
    expect(drafts().readDraft(handle)).toMatchObject({ caret: 1, wasFocused: true, retry });
    drafts().writeDraft(handle, "");
    drafts().writeDraft(handle, "같은 글");
    expect(drafts().readDraft(handle)?.retry).toBeUndefined();
  });

  it.each<[string, () => void]>([
    ["account switch", () => useConnectionStore.getState().setAccountScope("user-2")],
    ["host switch", () => useConnectionStore.getState().setHostMode("normal", "host-2")],
    ["sign out", () => useConnectionStore.getState().setAuth("unauthorized")],
    ["auth epoch change", () => useComposerDraftAuthEpoch.setState((epoch) => epoch + 1)],
    [
      "a different verified user",
      () => {
        useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
        useConnectionStore.setState({
          draftScope: { ...SCOPE_A, accountScope: "user-2" },
          checkingDrafts: false,
        });
      },
    ],
  ])("drops the lock and the late refusal on %s", (_name, change) => {
    const token = begin("bot-a", "conv-1");
    change();
    expect(send().hasPendingSendForBot("bot-a")).toBe(false);
    expect(send().failSend(token, "late")).toBe(false);
    expect(send().entries).toEqual([]);
  });

  it("keeps the lock while the same user is verified again and refuses to start signed out", () => {
    const token = begin("bot-a", "conv-1");
    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    useConnectionStore.setState({ draftScope: SCOPE_A, checkingDrafts: false });
    expect(send().hasPendingSendForBot("bot-a")).toBe(true);
    expect(send().failSend(token, "refused")).toBe(true);

    useConnectionStore.getState().setAuth("unauthorized");
    expect(send().beginSend("bot-a", "conv-1", "cmid-2")).toBeNull();
  });

  const hanging = (signal: AbortSignal | null | undefined) =>
    new Promise<never>((_, reject) => {
      signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
    });

  it.each<[string, (path: string, init?: RequestInit) => Promise<Response>, string[]]>([
    ["the response never starts", (_path, init) => hanging(init?.signal), ["messages"]],
    [
      "the response body never ends",
      async (_path, init) =>
        Object.assign(new Response(null, { status: 201 }), { json: () => hanging(init?.signal) }),
      ["messages"],
    ],
    [
      "the fallback run never answers",
      async (path, init) =>
        path.endsWith("/messages") ? new Response("{}", { status: 404 }) : hanging(init?.signal),
      ["messages", "runs"],
    ],
  ])("ends the send at the time limit when %s", async (_name, reply, posts) => {
    vi.useFakeTimers();
    const paths: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      paths.push(String(input).split("/").at(-1) ?? "");
      return reply(String(input), init);
    });
    let outcome: unknown = null;
    void dispatchBotMessageOrFallback("bot-a", "hello", { clientMessageId: "cmid-1" }).then(
      (value) => {
        outcome = value;
      },
    );
    await vi.advanceTimersByTimeAsync(BOT_MESSAGE_SEND_TIMEOUT_MS - 1);
    expect(outcome).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(outcome).toMatchObject({ kind: "error", error: BOT_MESSAGE_TIMEOUT_ERROR });
    expect(paths).toEqual(posts);
  });

  it("clears the time limit after a normal answer", async () => {
    vi.useFakeTimers();
    const row = { conversationId: "conv-1", botId: "bot-a", content: "x", seq: 1, createdAt: 1 };
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      Response.json(
        {
          ok: true,
          conversationId: "conv-1",
          userMessage: { ...row, messageId: "u1", role: "user" },
          assistantMessage: { ...row, messageId: "a1", role: "assistant" },
        },
        { status: 201 },
      ),
    );
    const result = await postBotMessage("bot-a", { content: "x", clientMessageId: "cmid-1" });
    expect(result.ok).toBe(true);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(vi.getTimerCount()).toBe(0);
  });
});
