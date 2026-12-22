import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  BOT_MESSAGE_SEND_TIMEOUT_MS,
  BOT_MESSAGE_TIMEOUT_ERROR,
  BOT_MESSAGE_UPLOAD_BYTES_PER_MS,
  postBotMessage,
  postBotRoomMessage,
} from "@/components/bots/bots-api";
import { VIEW_ONLY_SEND_REASON } from "@/lib/view-only";
import { dispatchBotMessageOrFallback } from "@/routes/bots";
import { useBotConversationSendStore } from "@/stores/bot-conversation-send";
import { type BotDraftHandle, useBotDraftStore } from "@/stores/bot-drafts";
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

const isPending = (botId: string) => send().pending.some((entry) => entry.botId === botId);

function begin(botId: string): number {
  const token = send().beginSend(botId, "cmid");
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

  it("holds one send per bot until it ends and leaves other bots free", () => {
    const token = begin("bot-a");
    expect(send().pending).toMatchObject([{ botId: "bot-a", clientMessageId: "cmid" }]);
    expect(send().beginSend("bot-a", "cmid-2")).toBeNull();
    expect(isPending("bot-b")).toBe(false);
    const other = begin("bot-b");

    send().endSend(token);
    expect(isPending("bot-a")).toBe(false);
    expect(isPending("bot-b")).toBe(true);
    send().endSend(other);
    const next = begin("bot-a");
    send().endSend(token);
    expect(isPending("bot-a")).toBe(true);
    send().endSend(next);
  });

  it("refuses every draft writer while the bot is sending and restores the exact draft once", () => {
    const handle = drafts().issueHandle("bot-a");
    const otherHandle = drafts().issueHandle("bot-b");
    drafts().writeDraft(handle, "원본 초안", 2, [ATTACHMENT]);
    const submitted = drafts().beginSubmit(handle);
    const token = begin("bot-a");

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

    send().endSend(token);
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
    const token = begin("bot-a");
    expect(drafts().flushComposition(handle)).toBe(false);
    expect(drafts().readDraft(handle)).toBeUndefined();
    send().endSend(token);
    expect(drafts().beginComposition(handle, "조합", 2)).toBe(true);
    expect(drafts().flushComposition(handle)).toBe(true);
  });

  const failSend = (handle: BotDraftHandle | null, error: string) => {
    const failedSend = {
      error,
      key: "k",
      clientMessageId: "cmid-1",
      modelSelection: { provider: "unseen-provider", accountId: "acct-9", model: "unseen-1" },
    };
    drafts().writeDraft(handle, "같은 글");
    drafts().restoreFailedSubmit(drafts().beginSubmit(handle), failedSend);
    return failedSend;
  };

  it("keeps the failed send for caret and focus moves and forgets it on an edit", () => {
    const handle = drafts().issueHandle("bot-a");
    const failedSend = failSend(handle, "refused");
    drafts().writeCaret(handle, 1);
    drafts().writeFocus(handle, true);
    expect(drafts().readDraft(handle)).toMatchObject({ caret: 1, wasFocused: true, failedSend });
    drafts().writeDraft(handle, "");
    drafts().writeDraft(handle, "같은 글");
    expect(drafts().readDraft(handle)?.failedSend).toBeUndefined();
  });

  it("drops only a view-only refusal, and only when the device may send again", () => {
    const handle = drafts().issueHandle("bot-a");
    const otherHandle = drafts().issueHandle("bot-b");
    const locked = failSend(handle, VIEW_ONLY_SEND_REASON);
    const refused = failSend(otherHandle, "refused");
    useConnectionStore.setState({ viewOnly: true });
    expect(drafts().readDraft(handle)?.failedSend).toEqual(locked);
    useConnectionStore.setState({ viewOnly: false });
    expect(drafts().readDraft(handle)).toMatchObject({
      text: "같은 글",
      failedSend: { ...locked, error: null },
    });
    expect(drafts().readDraft(otherHandle)?.failedSend).toEqual(refused);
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
  ])("drops the lock and ignores the late end on %s", (_name, change) => {
    const token = begin("bot-a");
    change();
    expect(send().pending).toEqual([]);
    useConnectionStore.getState().setAuth("ok");
    begin("bot-a");
    send().endSend(token);
    expect(isPending("bot-a")).toBe(true);
  });

  it("keeps the lock while the same user is verified again and refuses to start signed out", () => {
    const token = begin("bot-a");
    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
    useConnectionStore.setState({ draftScope: SCOPE_A, checkingDrafts: false });
    expect(isPending("bot-a")).toBe(true);
    send().endSend(token);
    expect(isPending("bot-a")).toBe(false);

    useConnectionStore.getState().setAuth("unauthorized");
    expect(send().beginSend("bot-a", "cmid-2")).toBeNull();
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
    [
      "the body of a missing route never ends",
      async (_path, init) =>
        Object.assign(new Response(null, { status: 404 }), {
          json: () => hanging(init?.signal),
          text: () => hanging(init?.signal),
        }),
      ["messages"],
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

  it("waits longer than the server may take to answer one message", () => {
    const source = readFileSync(
      resolve(
        import.meta.dirname,
        "../../../../server-rs/crates/af-desk-server/src/routes_batch3/bot_genui_skills.rs",
      ),
      "utf8",
    );
    const seconds = /ONE_SHOT_TIMEOUT: Duration = Duration::from_secs\((\d+)\)/.exec(source)?.[1];
    expect(Number(seconds)).toBeGreaterThan(0);
    expect(BOT_MESSAGE_SEND_TIMEOUT_MS).toBeGreaterThan(Number(seconds) * 1000);
  });

  it.each<[string, typeof postBotMessage | typeof postBotRoomMessage]>([
    ["1:1", postBotMessage],
    ["room", postBotRoomMessage],
  ])("gives a %s send with attachments time to upload them", async (_name, post) => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockImplementation((_input, init) => hanging(init?.signal));
    const uploadMs = 10_000;
    const data = "A".repeat(uploadMs * BOT_MESSAGE_UPLOAD_BYTES_PER_MS);
    let outcome: unknown = null;
    void post("a", {
      content: "x",
      clientMessageId: "cmid-1",
      attachments: [{ type: "file", path: "big.txt", source: { type: "base64", data } }],
    }).then((value) => {
      outcome = value;
    });
    await vi.advanceTimersByTimeAsync(BOT_MESSAGE_SEND_TIMEOUT_MS + uploadMs - 1);
    expect(outcome).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(outcome).toMatchObject({ ok: false, code: "send_timeout" });
  });

  it.each<[string, (init?: RequestInit) => Promise<Response>]>([
    ["the response never starts", (init) => hanging(init?.signal)],
    [
      "the response body never ends",
      async (init) => Object.assign(new Response(), { json: () => hanging(init?.signal) }),
    ],
  ])("ends a room send at the time limit when %s", async (_name, reply) => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockImplementation((_input, init) => reply(init));
    let outcome: unknown = null;
    void postBotRoomMessage("room-a", { content: "x", clientMessageId: "cmid-1" }).then((value) => {
      outcome = value;
    });
    await vi.advanceTimersByTimeAsync(BOT_MESSAGE_SEND_TIMEOUT_MS - 1);
    expect(outcome).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(outcome).toEqual({ ok: false, error: BOT_MESSAGE_TIMEOUT_ERROR, code: "send_timeout" });

    vi.mocked(globalThis.fetch).mockResolvedValue(Response.json({ ok: true, queued: true }));
    const sent = await postBotRoomMessage("room-a", { content: "x", clientMessageId: "cmid-1" });
    expect(sent.ok).toBe(true);
    expect(vi.getTimerCount()).toBe(0);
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
