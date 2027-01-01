import type {
  CapabilityState,
  OwnerItemSource,
  OwnerTranscriptSearchHit,
  RecallMemory,
  StartSessionResponse,
} from "@codeden/contracts";
import { onlineManager, QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { recallGate, sendableExcludes, verifyRecallForSend } from "@/lib/recall";
import { snapshotKey } from "@/lib/snapshot-inbox";
import { NewSessionPage } from "@/routes/new-session";
import { SearchPage } from "@/routes/search";
import { SettingsPage } from "@/routes/settings";
import { newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";
import { setComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

const PROJECT = "p-storefront";
const SHA_A = "a".repeat(64);
const SHA_B = "b".repeat(64);
const TEXT = "항상 테스트를 먼저 쓰고 main에 직접 푸시하지 마세요.\n두 번째 줄 ✓";

const hit: OwnerTranscriptSearchHit = {
  sessionId: "s-checkout",
  threadId: "t-checkout",
  itemId: "ck-u1",
  anchorItemId: "ck-u1",
  kind: "user_message",
  speakerOrigin: "owner",
  projectId: PROJECT,
  visibilityScope: "private_session",
  snippet: "항상 [테스트]를 먼저",
  createdAt: "2026-11-01T09:00:00.000Z",
};

const source: OwnerItemSource = {
  sessionId: hit.sessionId,
  threadId: hit.threadId,
  itemId: hit.itemId,
  kind: "user_message",
  speakerOrigin: "owner",
  projectId: PROJECT,
  visibilityScope: "private_session",
  contentRevision: 1,
  contentSha256: SHA_A,
  text: TEXT,
  createdAt: hit.createdAt,
  updatedAt: hit.createdAt,
};

const ref = {
  sessionId: source.sessionId,
  itemId: source.itemId,
  contentRevision: 1,
  contentSha256: SHA_A,
};

function memory(id: string, status: RecallMemory["status"] = "active"): RecallMemory {
  return {
    memoryId: id,
    approvedBy: "owner",
    sourceSessionId: hit.sessionId,
    sourceItemId: hit.itemId,
    contentRevision: 1,
    contentSha256: SHA_A,
    projectId: PROJECT,
    targetKind: "new_session",
    visibilityScope: "private_session",
    pinned: false,
    approvedAt: "2026-11-02T09:00:00.000Z",
    status,
    supersedesId: null,
    statusReason: null,
    updatedAt: "2026-11-02T09:00:00.000Z",
  };
}

type Recall = NonNullable<CodeDenClient["recall"]>;

function recallFake(overrides: Partial<Recall> = {}): Recall {
  return {
    searchOwner: vi.fn<Recall["searchOwner"]>(async (req) => ({
      query: req.q,
      hits: [hit],
      nextCursor: null,
    })),
    source: vi.fn<Recall["source"]>(async () => source),
    listMemories: vi.fn<Recall["listMemories"]>(async () => ({
      items: [memory("mem-1"), memory("mem-2")],
      nextSession: { memoryIds: ["mem-1", "mem-2"], skipped: [], totalBytes: 120 },
    })),
    approveMemory: vi.fn<Recall["approveMemory"]>(async () => ({
      memory: memory("mem-new"),
      duplicate: false,
      supersededId: null,
    })),
    revokeMemory: vi.fn<Recall["revokeMemory"]>(async (id) => ({
      memory: memory(id, "revoked"),
      alreadyRevoked: false,
    })),
    ...overrides,
  };
}

const ON: CapabilityState = { state: "available" };
const OFF: CapabilityState = { state: "unavailable", reason: "disabled" };

function clientWith(
  caps: { quote?: CapabilityState; memory?: CapabilityState } | null,
  recall: Recall = recallFake(),
  extra: Partial<CodeDenClient> = {},
): CodeDenClient {
  const client = createMockClient();
  const original = client.getSnapshot.bind(client);
  return {
    ...client,
    recall,
    ...extra,
    getSnapshot: async () => {
      const snap = await original();
      if (caps === null) {
        const { capabilities: _gone, ...rest } = snap;
        return rest as typeof snap;
      }
      return {
        ...snap,
        capabilities: {
          schema: 1,
          items: {
            ...(snap.capabilities?.items ?? {}),
            "sessions.conversation_quote": caps.quote ?? OFF,
            "sessions.approved_recall": caps.memory ?? OFF,
          },
        },
      };
    },
  };
}

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  useConnectionStore.setState({ auth: "unknown", disconnected: false });
});

describe("recall gate and reasons", () => {
  it("fails closed for an older server, offline, sign-in and disabled flags", () => {
    const caps = {
      schema: 1,
      items: { "sessions.conversation_quote": ON, "sessions.approved_recall": OFF },
    };
    const live = { offline: false, unauthorized: false };
    expect(recallGate(caps, "sessions.conversation_quote", live)).toEqual({
      ok: true,
      capability: "sessions.conversation_quote",
    });
    expect(recallGate(caps, "sessions.approved_recall", live)).toEqual({
      ok: false,
      reason: "disabled",
    });
    expect(recallGate(undefined, "sessions.conversation_quote", live)).toEqual({
      ok: false,
      reason: "old_server",
    });
    expect(
      recallGate(caps, "sessions.conversation_quote", { offline: true, unauthorized: false }),
    ).toEqual({ ok: false, reason: "offline" });
    expect(
      recallGate(caps, "sessions.conversation_quote", { offline: false, unauthorized: true }),
    ).toEqual({ ok: false, reason: "unauthorized" });
  });

  it("only leaves out memory the server planned for this chat", () => {
    expect(sendableExcludes(["mem-9", "mem-2", "mem-2"], ["mem-1", "mem-2"])).toEqual(["mem-2"]);
    expect(sendableExcludes(["mem-2"], undefined)).toEqual([]);
  });
});

describe("finding a past instruction", () => {
  it("quotes this time only into the new chat draft without approving memory", async () => {
    const recall = recallFake();
    renderWithClient(
      <SearchPage q="테스트" filters={{ speaker: "owner" }} />,
      clientWith({ quote: ON, memory: ON }, recall),
      { withRouter: true },
    );
    const row = await screen.findByTestId("recall-owner-hit-ck-u1");
    fireEvent.click(within(row).getByRole("button", { name: "Check original" }));
    await screen.findByTestId("recall-source-text");
    fireEvent.click(screen.getByRole("button", { name: "Quote this time only" }));
    const draft = getNewSessionDraft(useNewSessionStore.getState(), PROJECT);
    expect(draft.quoteRefs).toEqual([ref]);
    expect(recall.approveMemory).not.toHaveBeenCalled();
  });

  it("approves memory only after confirming the exact sentence", async () => {
    const recall = recallFake();
    renderWithClient(
      <SearchPage q="테스트" filters={{ speaker: "owner" }} />,
      clientWith({ quote: ON, memory: ON }, recall),
      { withRouter: true },
    );
    const row = await screen.findByTestId("recall-owner-hit-ck-u1");
    fireEvent.click(within(row).getByRole("button", { name: "Check original" }));
    await screen.findByTestId("recall-source-text");
    fireEvent.click(screen.getByRole("button", { name: "Use in next chats too" }));
    const confirm = await screen.findByTestId("recall-remember-confirm");
    expect(within(confirm).getByTestId("recall-remember-exact").textContent).toBe(TEXT);
    expect(recall.approveMemory).not.toHaveBeenCalled();
    fireEvent.click(within(confirm).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(recall.approveMemory).toHaveBeenCalledWith({ ...ref, targetKind: "new_session" }),
    );
    expect(getNewSessionDraft(useNewSessionStore.getState(), PROJECT).quoteRefs).toBeUndefined();
  });
});

type Start = CodeDenClient["startSession"];

async function openDraft(client: CodeDenClient) {
  renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
  await screen.findByTestId("new-session");
  return screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
}

describe("the new chat with a quote and memory", () => {
  it("sends only the quote reference and the memory left out this time", async () => {
    const start = vi.fn<Start>(
      async (): Promise<StartSessionResponse> => ({ status: "started", sessionId: "s-new" }),
    );
    const recall = recallFake();
    useNewSessionStore.getState().addQuoteRef(PROJECT, ref);
    const box = await openDraft(
      clientWith({ quote: ON, memory: ON }, recall, { startSession: start }),
    );
    const banner = await screen.findByTestId("recall-quote-ck-u1");
    expect((await within(banner).findByTestId("recall-quote-text")).textContent).toBe(TEXT);
    const planned = await screen.findByTestId("recall-memory-mem-2");
    fireEvent.click(within(planned).getByRole("button", { name: "Leave out this time" }));
    setComposerText(box, "릴리스 노트를 정리해줘");
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    const request = start.mock.calls[0]?.[0];
    expect(request?.quoteRefs).toEqual([ref]);
    expect(request?.excludeMemoryIds).toEqual(["mem-2"]);
    expect(JSON.stringify(request)).not.toContain("main에 직접");
  });

  it("says why the send is held and recovers when the left-out memory can't be checked", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const recall = recallFake();
    let fail = (_error: Error) => {};
    vi.mocked(recall.listMemories).mockReturnValueOnce(
      new Promise((_resolve, reject) => {
        fail = reject;
      }),
    );
    useNewSessionStore.getState().setExcludedMemoryIds(PROJECT, ["mem-2"]);
    const box = await openDraft(
      clientWith({ quote: ON, memory: ON }, recall, { startSession: start }),
    );
    const banner = within(await screen.findByTestId("composer-pinned-banner"));
    expect(banner.getByRole("status").textContent).toContain("Checking the memory you left out");
    setComposerText(box, "보내기");
    fireEvent.keyDown(box, { key: "Enter" });
    fail(new Error("down"));
    expect((await banner.findByRole("alert")).textContent).toContain("Sending is paused");
    fireEvent.keyDown(box, { key: "Enter" });
    expect(start).not.toHaveBeenCalled();
    fireEvent.click(banner.getByRole("button", { name: "Try again" }));
    await screen.findByTestId("recall-memory-mem-2");
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0].excludeMemoryIds).toEqual(["mem-2"]);
  });

  it("blocks the send when the original changed after it was picked", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const recall = recallFake({
      source: vi.fn<Recall["source"]>(async () => ({
        ...source,
        contentRevision: 2,
        contentSha256: SHA_B,
      })),
    });
    useNewSessionStore.getState().addQuoteRef(PROJECT, ref);
    const box = await openDraft(
      clientWith({ quote: ON, memory: ON }, recall, { startSession: start }),
    );
    const banner = await screen.findByTestId("recall-quote-ck-u1");
    expect((await within(banner).findByTestId("recall-quote-reason")).textContent).toContain(
      "The original changed",
    );
    expect(within(banner).queryByTestId("recall-quote-text")).toBeNull();
    setComposerText(box, "보내기");
    fireEvent.keyDown(box, { key: "Enter" });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 50));
    });
    expect(start).not.toHaveBeenCalled();
  });

  it("shows the server's refusal instead of sending again", async () => {
    const start = vi.fn<Start>(async () => {
      throw new ApiRequestError(403, "cross_scope_recall_forbidden", "no");
    });
    useNewSessionStore.getState().addQuoteRef(PROJECT, ref);
    const box = await openDraft(
      clientWith({ quote: ON, memory: ON }, recallFake(), { startSession: start }),
    );
    await screen.findByTestId("recall-quote-text");
    setComposerText(box, "보내기");
    fireEvent.keyDown(box, { key: "Enter" });
    const blocked = await screen.findByTestId("recall-send-blocked");
    expect(blocked.textContent).toContain("another project");
    expect(start).toHaveBeenCalledTimes(1);
  });

  it("drops the quote with its remove button", async () => {
    useNewSessionStore.getState().addQuoteRef(PROJECT, ref);
    await openDraft(clientWith({ quote: ON, memory: ON }));
    const banner = await screen.findByTestId("recall-quote-ck-u1");
    fireEvent.click(within(banner).getByRole("button", { name: "Remove quote" }));
    expect(getNewSessionDraft(useNewSessionStore.getState(), PROJECT).quoteRefs).toBeUndefined();
    expect(newSessionDraftKey(PROJECT)).toBeTruthy();
  });
});

describe("managing approved memory in settings", () => {
  it("lists memory with status and revokes after confirming", async () => {
    const recall = recallFake({
      listMemories: vi.fn<Recall["listMemories"]>(async () => ({
        items: [memory("mem-1"), memory("mem-old", "superseded")],
        nextSession: null,
      })),
    });
    renderWithClient(
      <SettingsPage section="memory" />,
      clientWith({ quote: ON, memory: ON }, recall),
      { withRouter: true },
    );
    const row = await screen.findByTestId("recall-settings-memory-mem-1");
    expect(row.textContent).toContain("Active");
    expect((await screen.findByTestId("recall-settings-memory-mem-old")).textContent).toContain(
      "Superseded",
    );
    fireEvent.click(within(row).getByRole("button", { name: "Revoke" }));
    expect(recall.revokeMemory).not.toHaveBeenCalled();
    fireEvent.click(within(row).getByRole("button", { name: "Confirm revoke" }));
    await waitFor(() => expect(recall.revokeMemory).toHaveBeenCalledWith("mem-1"));
    await waitFor(() => expect(row.textContent).toContain("Revoked"));
  });

  it("hides previously loaded memory and source when only memory access is withdrawn", async () => {
    const recall = recallFake();
    const { queryClient } = renderWithClient(
      <SettingsPage section="memory" />,
      clientWith({ quote: ON, memory: ON }, recall),
      { withRouter: true },
    );
    const row = await screen.findByTestId("recall-settings-memory-mem-1");
    fireEvent.click(within(row).getByRole("button", { name: "Check original" }));
    await within(row).findByTestId("recall-memory-text");
    fireEvent.click(within(row).getByRole("button", { name: "Revoke" }));
    const disabled = await clientWith({ quote: ON, memory: OFF }, recall).getSnapshot();
    act(() => {
      queryClient.setQueryData(snapshotKey, disabled);
    });
    await screen.findByTestId("recall-settings-unavailable");
    expect(screen.queryByTestId("recall-settings-memory-mem-1")).toBeNull();
    expect(screen.queryByTestId("recall-memory-text")).toBeNull();
    expect(recall.revokeMemory).not.toHaveBeenCalled();
    expect(recall.source).toHaveBeenCalledTimes(1);
    expect(recall.listMemories).toHaveBeenCalledTimes(1);
  });
});

function changingSource() {
  let revision = 1;
  const source = vi.fn<Recall["source"]>(async () =>
    revision === 1
      ? baseSource
      : { ...baseSource, contentRevision: 2, contentSha256: SHA_B, text: "바뀐 원문" },
  );
  return { source, change: () => (revision = 2) };
}

const baseSource = source;

async function sendText(box: HTMLElement, text: string) {
  setComposerText(box, text);
  fireEvent.keyDown(box, { key: "Enter" });
}

describe("round 1 review: the new chat re-checks right before sending", () => {
  it("re-reads the original at send time and blocks when it changed after the banner loaded", async () => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    const changing = changingSource();
    useNewSessionStore.getState().addQuoteRef(PROJECT, ref);
    const box = await openDraft(
      clientWith({ quote: ON, memory: ON }, recallFake({ source: changing.source }), {
        startSession: start,
      }),
    );
    expect((await screen.findByTestId("recall-quote-text")).textContent).toBe(TEXT);
    changing.change();
    await sendText(box, "보내기");
    const blocked = await screen.findByTestId("recall-send-blocked");
    expect(blocked.textContent).toContain("The original changed");
    expect(start).not.toHaveBeenCalled();
    await waitFor(() =>
      expect(screen.getByTestId("recall-quote-ck-u1").getAttribute("data-state")).toBe("blocked"),
    );
    expect(screen.queryByText("바뀐 원문")).toBeNull();
  });

  it("re-checks on the conflict card path too", async () => {
    const changing = changingSource();
    const start = vi.fn<Start>(async (req) =>
      req.conflict ? { status: "started", sessionId: "s-new" } : conflictResult,
    );
    useNewSessionStore.getState().setWorkKey(PROJECT, "issue:9");
    useNewSessionStore.getState().addQuoteRef(PROJECT, ref);
    const box = await openDraft(
      clientWith({ quote: ON, memory: ON }, recallFake({ source: changing.source }), {
        startSession: start,
      }),
    );
    await screen.findByTestId("recall-quote-text");
    await sendText(box, "충돌 확인");
    const card = await screen.findByTestId("conflict-card");
    expect(start).toHaveBeenCalledTimes(1);
    changing.change();
    fireEvent.click(within(card).getByRole("button", { name: "Wait" }));
    await screen.findByTestId("recall-send-blocked");
    expect(start).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["still loading", () => new Promise<never>(() => undefined)],
    ["failing", () => Promise.reject(new ApiRequestError(500, "database_error", "x"))],
  ])("blocks a send with memory left out while the memory list is %s", async (_label, list) => {
    const start = vi.fn<Start>(async () => ({ status: "started", sessionId: "s-new" }));
    useNewSessionStore.getState().setExcludedMemoryIds(PROJECT, ["mem-2"]);
    vi.useFakeTimers({ shouldAdvanceTime: true });
    onTestFinished(() => {
      vi.useRealTimers();
    });
    const box = await openDraft(
      clientWith(
        { quote: ON, memory: ON },
        recallFake({ listMemories: vi.fn<Recall["listMemories"]>(list) }),
        { startSession: start },
      ),
    );
    await sendText(box, "보내기");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(start).not.toHaveBeenCalled();
  });
});

const conflictResult: StartSessionResponse = {
  status: "conflict",
  existing: [
    {
      kind: "session",
      id: "s-old",
      sessionId: "s-old",
      projectId: PROJECT,
      startedBy: { kind: "user" },
      purpose: "Hold the work key",
      workKey: "issue:9",
      scope: { projectId: PROJECT },
      progress: null,
      status: "running",
      startedAt: "2026-11-12T10:00:00.000Z",
    },
  ],
};

describe("send-time recall checks", () => {
  const check = {
    refs: [ref, { ...ref, itemId: "second" }],
    excludes: [],
    quoteGate: { ok: true, capability: "sessions.conversation_quote" },
    memoryGate: { ok: true, capability: "sessions.approved_recall" },
    memoryState: "ready",
  } as const;
  it("returns offline before starting any network lookup when the connection drops", async () => {
    const recall = recallFake();
    const previous = onlineManager.isOnline();
    try {
      onlineManager.setOnline(false);
      const denied = await verifyRecallForSend(clientWith(null, recall), new QueryClient(), check);
      expect(denied).toBe("offline");
      expect(
        await verifyRecallForSend(clientWith(null, recall), new QueryClient(), {
          ...check,
          refs: [],
        }),
      ).toBeNull();
      expect(recall.source).not.toHaveBeenCalled();
    } finally {
      onlineManager.setOnline(previous);
    }
  });

  it("checks all quotes together and reports the first failure in draft order", async () => {
    const first = Promise.withResolvers<OwnerItemSource>();
    const lookup = vi
      .fn<Recall["source"]>()
      .mockReturnValueOnce(first.promise)
      .mockRejectedValueOnce(new ApiRequestError(500, "database_error", "server"));
    const result = verifyRecallForSend(
      clientWith(null, recallFake({ source: lookup })),
      new QueryClient(),
      check,
    );
    expect(lookup).toHaveBeenCalledTimes(2);
    first.resolve({ ...source, contentRevision: 99 });
    expect(await result).toBe("revision_changed");
  });

  it("checks new revisions on immediate retry while an earlier source is pending", async () => {
    const late = Promise.withResolvers<OwnerItemSource>();
    const lookup = vi
      .fn<Recall["source"]>()
      .mockResolvedValueOnce({ ...source, contentRevision: 99 })
      .mockReturnValueOnce(late.promise)
      .mockResolvedValueOnce(source)
      .mockResolvedValueOnce({ ...source, itemId: "second", contentRevision: 99 });
    const client = clientWith(null, recallFake({ source: lookup }));
    const cache = new QueryClient();
    expect(await verifyRecallForSend(client, cache, check)).toBe("revision_changed");
    const retry = verifyRecallForSend(client, cache, check);
    late.resolve({ ...source, itemId: "second" });
    expect(await retry).toBe("revision_changed");
    expect(lookup).toHaveBeenCalledTimes(4);
  });
});
