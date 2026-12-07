import type { UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  applyLatestBotMessagesPage,
  applyOlderBotMessagesPage,
  type BotChatStreamState,
  beginOlderBotMessagesRequest,
  createEmptyBotTranscript,
  failOlderBotMessagesRequest,
  filterBotMessagesByConversation,
  hasOlderBotMessages,
  isBotMessageFinal,
  isBotMessageInProgress,
  isLoadingOlderBotMessages,
  mergeBotChatMessages,
  pickBotChatMessage,
  resetBotTranscriptOnReconnect,
  resolveBotMessagePhase,
  resolveBotMessagesTarget,
  shouldReleaseBotStream,
  switchBotTranscript,
  upsertLocalBotMessages,
} from "@/components/bots/bot-chat-state";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { createMockClient } from "@/lib/api/mock";
import { dispatchBotEvent, startRealtime } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeMessage(overrides: Partial<BotChatMessageRow> = {}): BotChatMessageRow {
  return {
    messageId: "msg-1",
    conversationId: "conv-1",
    botId: "bot-1",
    seq: 1,
    pageSeq: "100",
    role: "assistant",
    content: "hello",
    contentRevision: 1,
    phase: "done",
    isFinal: true,
    createdAt: 1000,
    ...overrides,
  };
}

function makeBot(botId: string, name: string): BotRosterItem {
  return {
    botId,
    name,
    role: "리서치",
    originTemplateId: null,
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "a".repeat(64),
    modelLabel: "claude-sonnet-4-6",
    harnessLabel: "claude",
    currentRunId: null,
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useConnectionStore.setState({ socket: "connecting", auth: "unknown" });
});

describe("Web Bot Chat 5-step pipeline and cursor state machine (A-09..A-17)", () => {
  it("A-09: treats done phase ending with 실행 중… as final and completed without suffix heuristic", () => {
    const doneRow = makeMessage({
      messageId: "m-a09",
      content: "배포 점검 실행 중…",
      phase: "done",
      isFinal: true,
      contentRevision: 2,
    });
    expect(resolveBotMessagePhase(doneRow)).toBe("done");
    expect(isBotMessageFinal(doneRow)).toBe(true);
    expect(isBotMessageInProgress(doneRow)).toBe(false);

    const stream: BotChatStreamState = {
      messageId: "m-a09",
      conversationId: "conv-1",
      content: "배포 점검 실행 중…",
      seq: 3,
      startedAt: 1000,
    };
    expect(shouldReleaseBotStream(stream, [doneRow], null)).toBe(true);

    renderWithClient(
      <BotWorkspace
        bots={[makeBot("bot-1", "Ops Bot")]}
        selectedBotId="bot-1"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        botMessages={[doneRow]}
      />,
    );

    const rowEl = screen.getByTestId("bot-chat-msg-m-a09");
    expect(rowEl.getAttribute("data-message-phase")).toBe("done");
    expect(rowEl.getAttribute("data-message-final")).toBe("true");
    expect(rowEl.textContent).toContain("배포 점검 실행 중…");
    expect(rowEl.textContent).not.toContain("진행 중");
  });

  it("A-10: keeps pass1/pass2 with high contentRevision non-final and shows in-progress state", () => {
    const pass2Row = makeMessage({
      messageId: "m-a10",
      content: "2단계 검증 결과 정리",
      phase: "pass2",
      isFinal: false,
      contentRevision: 3,
    });
    expect(resolveBotMessagePhase(pass2Row)).toBe("pass2");
    expect(isBotMessageFinal(pass2Row)).toBe(false);
    expect(isBotMessageInProgress(pass2Row)).toBe(true);

    const stream: BotChatStreamState = {
      messageId: "m-a10",
      conversationId: "conv-1",
      content: "초안",
      seq: 2,
      startedAt: 1000,
    };
    expect(shouldReleaseBotStream(stream, [pass2Row], null)).toBe(false);
    expect(
      shouldReleaseBotStream(stream, [pass2Row], {
        messageId: "m-a10",
        conversationId: "conv-1",
        phase: "pass2",
      }),
    ).toBe(false);

    renderWithClient(
      <BotWorkspace
        bots={[makeBot("bot-1", "Ops Bot")]}
        selectedBotId="bot-1"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        botMessages={[pass2Row]}
      />,
    );

    const rowEl = screen.getByTestId("bot-chat-msg-m-a10");
    expect(rowEl.getAttribute("data-message-phase")).toBe("pass2");
    expect(rowEl.getAttribute("data-message-final")).toBe("false");
    expect(rowEl.textContent).toContain("진행 중");
  });

  it("A-11: picks higher contentRevision even when content is shorter and preserves toolEvents", () => {
    const olderLong = makeMessage({
      messageId: "m-a11",
      content: "매우 긴 중간 초안 내용 ".repeat(20),
      contentRevision: 1,
      phase: "pass1",
      isFinal: false,
      toolEvents: [{ tool: "web_search", status: "allowed", summary: "checked" }],
    });
    const newerShort = makeMessage({
      messageId: "m-a11",
      content: "완료",
      contentRevision: 2,
      phase: "done",
      isFinal: true,
      toolEvents: [],
    });

    const pickedForward = pickBotChatMessage(olderLong, newerShort);
    expect(pickedForward.content).toBe("완료");
    expect(pickedForward.contentRevision).toBe(2);
    expect(pickedForward.phase).toBe("done");
    expect(pickedForward.toolEvents).toEqual(olderLong.toolEvents);

    const pickedReverse = pickBotChatMessage(newerShort, olderLong);
    expect(pickedReverse.content).toBe("완료");
    expect(pickedReverse.contentRevision).toBe(2);
    expect(pickedReverse.phase).toBe("done");

    const equalRevFinal = makeMessage({
      messageId: "m-tie",
      content: "final",
      contentRevision: 0,
      phase: "done",
    });
    const equalRevNonFinal = makeMessage({
      messageId: "m-tie",
      content: "stale",
      contentRevision: 0,
      phase: "pass1",
    });
    expect(pickBotChatMessage(equalRevFinal, equalRevNonFinal).content).toBe("final");
  });

  it("A-12: drops empty and mismatched conversationId rows before merge and finality checks", () => {
    const rows = [
      makeMessage({ messageId: "m-empty", conversationId: "", content: "drop empty" }),
      makeMessage({ messageId: "m-other", conversationId: "conv-other", content: "drop other" }),
      makeMessage({ messageId: "m-valid", conversationId: "conv-1", content: "keep valid" }),
    ];
    expect(filterBotMessagesByConversation(rows, "conv-1").map((r) => r.messageId)).toEqual([
      "m-valid",
    ]);
    expect(filterBotMessagesByConversation(rows, "")).toEqual([]);

    const initial = createEmptyBotTranscript("bot-1", 1);
    const applied = applyLatestBotMessagesPage(
      initial,
      { botId: "bot-1", conversationId: null, generation: 1 },
      {
        conversationId: "conv-1",
        messages: rows,
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(applied.applied).toBe(true);
    expect(applied.state.rows.map((r) => r.messageId)).toEqual(["m-valid"]);
  });

  it("A-13: rejects late responses from another conversation or missing effective conversationId without re-inferring", () => {
    const initial = createEmptyBotTranscript("bot-1", 1);
    const missingConvIdResp = applyLatestBotMessagesPage(
      initial,
      { botId: "bot-1", conversationId: null, generation: 1 },
      {
        conversationId: null,
        messages: [makeMessage({ messageId: "m-1", conversationId: "conv-inferred" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(missingConvIdResp.applied).toBe(false);
    expect(missingConvIdResp.state.conversationId).toBeNull();
    expect(missingConvIdResp.state.rows).toHaveLength(0);

    const active = applyLatestBotMessagesPage(
      initial,
      { botId: "bot-1", conversationId: null, generation: 1 },
      {
        conversationId: "conv-active",
        messages: [makeMessage({ messageId: "m-active", conversationId: "conv-active" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    ).state;
    expect(active.conversationId).toBe("conv-active");

    expect(
      resolveBotMessagesTarget(
        active,
        { botId: "bot-1", conversationId: "conv-old", generation: 1 },
        { conversationId: "conv-old" },
      ),
    ).toBeNull();

    const lateOtherConv = applyLatestBotMessagesPage(
      active,
      { botId: "bot-1", conversationId: "conv-active", generation: 1 },
      {
        conversationId: "conv-other",
        messages: [makeMessage({ messageId: "m-other", conversationId: "conv-other" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(lateOtherConv.applied).toBe(false);
    expect(lateOtherConv.state.conversationId).toBe("conv-active");
    expect(lateOtherConv.state.rows.map((r) => r.messageId)).toEqual(["m-active"]);
  });

  it("A-14: keeps streaming active on pending placeholder and releases only on terminal phase", () => {
    const stream: BotChatStreamState = {
      messageId: "m-turn-2",
      conversationId: "conv-1",
      content: "실시간 조각",
      seq: 1,
      startedAt: 1000,
    };
    const pendingPlaceholder = makeMessage({
      messageId: "m-turn-2",
      conversationId: "conv-1",
      seq: 99,
      phase: "pending",
      isFinal: false,
      content: "생각 중…",
      contentRevision: 0,
    });
    expect(shouldReleaseBotStream(stream, [pendingPlaceholder], null)).toBe(false);

    const failedRow = makeMessage({
      messageId: "m-turn-2",
      conversationId: "conv-1",
      seq: 99,
      phase: "failed",
      isFinal: true,
      content: "실행 실패",
      contentRevision: 1,
    });
    expect(shouldReleaseBotStream(stream, [failedRow], null)).toBe(true);
  });

  it("A-15: resets single contiguous segment on BigInt pageSeq gap and walks older pages to start without exhausted flag", () => {
    const base = createEmptyBotTranscript("bot-1", 0);
    const first = applyLatestBotMessagesPage(
      base,
      { botId: "bot-1", conversationId: null, generation: 0 },
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({
            messageId: "m-10",
            seq: 10,
            pageSeq: "90071992547409930",
            content: "msg 10",
          }),
          makeMessage({
            messageId: "m-20",
            seq: 20,
            pageSeq: "90071992547409940",
            content: "msg 20",
          }),
        ],
        hasMore: true,
        nextBeforeSeq: "90071992547409930",
      },
    );
    expect(first.applied).toBe(true);
    expect(first.resetGap).toBe(false);
    expect(hasOlderBotMessages(first.state)).toBe(true);
    expect(first.state.olderCursor).toBe("90071992547409930");

    const continuous = applyLatestBotMessagesPage(
      first.state,
      { botId: "bot-1", conversationId: "conv-1", generation: 0 },
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({
            messageId: "m-20",
            seq: 20,
            pageSeq: "90071992547409940",
            content: "msg 20 updated",
            contentRevision: 2,
          }),
          makeMessage({
            messageId: "m-25",
            seq: 25,
            pageSeq: "90071992547409945",
            content: "msg 25",
          }),
        ],
        hasMore: true,
        nextBeforeSeq: "90071992547409940",
      },
    );
    expect(continuous.resetGap).toBe(false);
    expect(continuous.state.rows.map((r) => r.messageId)).toEqual(["m-10", "m-20", "m-25"]);
    expect(continuous.state.olderCursor).toBe("90071992547409930");

    const startedBeforeGap = beginOlderBotMessagesRequest(continuous.state);
    expect(startedBeforeGap.request).toEqual({
      conversationId: "conv-1",
      generation: 0,
      beforeSeq: "90071992547409930",
    });

    const gapped = applyLatestBotMessagesPage(
      startedBeforeGap.state,
      { botId: "bot-1", conversationId: "conv-1", generation: 0 },
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({
            messageId: "m-100",
            seq: 100,
            pageSeq: "90071992547410100",
            content: "msg 100",
          }),
          makeMessage({
            messageId: "m-110",
            seq: 110,
            pageSeq: "90071992547410110",
            content: "msg 110",
          }),
        ],
        hasMore: true,
        nextBeforeSeq: "90071992547410100",
      },
    );
    expect(gapped.resetGap).toBe(true);
    expect(gapped.state.rows.map((r) => r.messageId)).toEqual(["m-100", "m-110"]);
    expect(gapped.state.olderCursor).toBe("90071992547410100");
    expect(gapped.state.olderLoadGeneration).toBe(1);
    expect(isLoadingOlderBotMessages(gapped.state)).toBe(false);

    const staleAfterGap = applyOlderBotMessagesPage(
      gapped.state,
      startedBeforeGap.request as NonNullable<typeof startedBeforeGap.request>,
      {
        conversationId: "conv-1",
        messages: [makeMessage({ messageId: "m-1", seq: 1, pageSeq: "90071992547409901" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(staleAfterGap.applied).toBe(false);
    expect(staleAfterGap.state.rows.map((r) => r.messageId)).toEqual(["m-100", "m-110"]);

    const olderStep1 = beginOlderBotMessagesRequest(gapped.state);
    expect(olderStep1.request).toEqual({
      conversationId: "conv-1",
      generation: 1,
      beforeSeq: "90071992547410100",
    });
    const afterOlder1 = applyOlderBotMessagesPage(
      olderStep1.state,
      olderStep1.request as NonNullable<typeof olderStep1.request>,
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({
            messageId: "m-50",
            seq: 50,
            pageSeq: "90071992547410050",
            content: "msg 50",
          }),
        ],
        hasMore: true,
        nextBeforeSeq: "90071992547410050",
      },
    );
    expect(afterOlder1.applied).toBe(true);
    expect(afterOlder1.state.rows.map((r) => r.messageId)).toEqual(["m-50", "m-100", "m-110"]);
    expect(afterOlder1.state.olderCursor).toBe("90071992547410050");

    const olderStep2 = beginOlderBotMessagesRequest(afterOlder1.state);
    const afterOlder2 = applyOlderBotMessagesPage(
      olderStep2.state,
      olderStep2.request as NonNullable<typeof olderStep2.request>,
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({
            messageId: "m-1",
            seq: 1,
            pageSeq: "90071992547409901",
            content: "msg 1",
          }),
        ],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(afterOlder2.applied).toBe(true);
    expect(afterOlder2.state.rows.map((r) => r.messageId)).toEqual([
      "m-1",
      "m-50",
      "m-100",
      "m-110",
    ]);
    expect(hasOlderBotMessages(afterOlder2.state)).toBe(false);
    expect(afterOlder2.state.olderCursor).toBeNull();
  });

  it("A-16: binds older requests to {conversationId, generation, beforeSeq}, clears spinner on switch/reconnect/failure, and discards stale responses", () => {
    const loaded = applyLatestBotMessagesPage(
      createEmptyBotTranscript("bot-1", 0),
      { botId: "bot-1", conversationId: null, generation: 0 },
      {
        conversationId: "conv-a",
        messages: [makeMessage({ messageId: "m-2", conversationId: "conv-a", pageSeq: "20" })],
        hasMore: true,
        nextBeforeSeq: "20",
      },
    ).state;

    const reqA = beginOlderBotMessagesRequest(loaded);
    expect(reqA.request).toEqual({ conversationId: "conv-a", generation: 0, beforeSeq: "20" });
    expect(isLoadingOlderBotMessages(reqA.state)).toBe(true);

    const switched = switchBotTranscript(reqA.state, "bot-1", "conv-b");
    expect(switched.olderLoadGeneration).toBe(1);
    expect(isLoadingOlderBotMessages(switched)).toBe(false);
    expect(switched.rows).toHaveLength(0);

    const discardedSwitch = applyOlderBotMessagesPage(
      switched,
      reqA.request as NonNullable<typeof reqA.request>,
      {
        conversationId: "conv-a",
        messages: [makeMessage({ messageId: "m-1", conversationId: "conv-a", pageSeq: "10" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(discardedSwitch.applied).toBe(false);
    expect(discardedSwitch.state.rows).toHaveLength(0);
    expect(isLoadingOlderBotMessages(discardedSwitch.state)).toBe(false);

    const failed = failOlderBotMessagesRequest(
      reqA.state,
      reqA.request as NonNullable<typeof reqA.request>,
    );
    expect(isLoadingOlderBotMessages(failed)).toBe(false);
    expect(failed.olderCursor).toBe("20");

    const reconnected = resetBotTranscriptOnReconnect(reqA.state);
    expect(reconnected.olderLoadGeneration).toBe(1);
    expect(isLoadingOlderBotMessages(reconnected)).toBe(false);
    expect(reconnected.olderCursor).toBe("20");

    const wrongBeforeSeq = applyOlderBotMessagesPage(
      reqA.state,
      { conversationId: "conv-a", generation: 0, beforeSeq: "999" },
      {
        conversationId: "conv-a",
        messages: [makeMessage({ messageId: "m-stale", conversationId: "conv-a", pageSeq: "10" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(wrongBeforeSeq.applied).toBe(false);
    expect(isLoadingOlderBotMessages(wrongBeforeSeq.state)).toBe(true);

    const e3ClearedCursor = applyLatestBotMessagesPage(
      reqA.state,
      { botId: "bot-1", conversationId: "conv-a", generation: 0 },
      {
        conversationId: "conv-a",
        messages: [
          makeMessage({
            messageId: "m-2",
            conversationId: "conv-a",
            pageSeq: "20",
            content: "full tail",
            contentRevision: 2,
          }),
        ],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(e3ClearedCursor.applied).toBe(true);
    expect(e3ClearedCursor.resetGap).toBe(false);
    expect(e3ClearedCursor.state.olderCursor).toBeNull();
    expect(e3ClearedCursor.state.olderLoadGeneration).toBe(1);
    expect(isLoadingOlderBotMessages(e3ClearedCursor.state)).toBe(false);

    const staleAfterE3CursorChange = applyOlderBotMessagesPage(
      e3ClearedCursor.state,
      reqA.request as NonNullable<typeof reqA.request>,
      {
        conversationId: "conv-a",
        messages: [makeMessage({ messageId: "m-1", conversationId: "conv-a", pageSeq: "10" })],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(staleAfterE3CursorChange.applied).toBe(false);
    expect(isLoadingOlderBotMessages(staleAfterE3CursorChange.state)).toBe(false);
  });

  it("A-17: renders rows without phase or with unknown phase while keeping stream active", () => {
    const legacyRow = makeMessage({
      messageId: "m-legacy",
      phase: undefined,
      isFinal: undefined,
      content: "레거시 서버 응답",
    });
    const unknownRow = makeMessage({
      messageId: "m-unknown",
      phase: "unknown",
      isFinal: false,
      content: "미래 단계 응답",
    });

    expect(resolveBotMessagePhase(legacyRow)).toBe("unknown");
    expect(isBotMessageFinal(legacyRow)).toBe(false);
    expect(isBotMessageFinal(unknownRow)).toBe(false);

    const stream: BotChatStreamState = {
      messageId: "m-legacy",
      conversationId: "conv-1",
      content: "스트림 유지",
      seq: 1,
      startedAt: 1000,
    };
    expect(shouldReleaseBotStream(stream, [legacyRow, unknownRow], null)).toBe(false);
    expect(mergeBotChatMessages([legacyRow], [unknownRow]).map((m) => m.messageId)).toEqual([
      "m-legacy",
      "m-unknown",
    ]);

    renderWithClient(
      <BotWorkspace
        bots={[makeBot("bot-1", "Ops Bot")]}
        selectedBotId="bot-1"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        botMessages={[legacyRow, unknownRow]}
        streamingChatMessage={{ messageId: "m-legacy", content: "스트림 유지" }}
      />,
    );

    expect(screen.getByTestId("bot-chat-msg-m-legacy").textContent).toContain("레거시 서버 응답");
    expect(screen.getByTestId("bot-chat-msg-m-unknown").textContent).toContain("미래 단계 응답");
    expect(screen.getByTestId("bot-chat-streaming").textContent).toContain("스트림 유지");
  });

  it("integrates WS bot.chat.message (+00:00/+09:00 RFC3339), non-final vs terminal stream release, and Load Older button in BotsPage", async () => {
    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    const baseClient = createMockClient();
    const liveClient = {
      ...baseClient,
      subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
        wsListener = onMessage;
        return () => {
          if (wsListener === onMessage) wsListener = null;
        };
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(liveClient, queryClient);

    let serverLatestRows: BotChatMessageRow[] = [
      makeMessage({
        messageId: "m-20",
        botId: "bot-ws",
        conversationId: "conv-ws",
        seq: 20,
        pageSeq: "200",
        content: "최신 메시지",
        phase: "done",
        isFinal: true,
        contentRevision: 1,
      }),
      makeMessage({
        messageId: "m-drop-empty",
        botId: "bot-ws",
        conversationId: "",
        seq: 21,
        pageSeq: "201",
        content: "빈 대화 ID는 버려져야 함",
        phase: "done",
        isFinal: true,
      }),
    ];
    let latestHasMore = true;
    let latestNextBeforeSeq: string | null = "200";
    const olderRequests: string[] = [];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const parsedUrl = new URL(String(input), "http://127.0.0.1:4317");
      const path = parsedUrl.pathname;
      if (path === "/api/bots/status") {
        return jsonResponse({ estop: false, estopEpoch: 1, runDriverRunning: true });
      }
      if (path === "/api/bots") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-ws",
              slug: "bot-ws",
              displayName: "WS 봇",
              kind: "specialist",
              role: "실시간",
              soulSha256: "a".repeat(64),
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (path === "/api/bots/bot-ws/messages") {
        const beforeSeq = parsedUrl.searchParams.get("beforeSeq");
        if (beforeSeq) {
          olderRequests.push(beforeSeq);
          return jsonResponse({
            ok: true,
            botId: "bot-ws",
            conversationId: "conv-ws",
            hasMore: false,
            nextBeforeSeq: null,
            messages: [
              makeMessage({
                messageId: "m-10",
                botId: "bot-ws",
                conversationId: "conv-ws",
                seq: 10,
                pageSeq: "100",
                content: "이전 히스토리 메시지",
                phase: "done",
                isFinal: true,
                contentRevision: 1,
              }),
            ],
          });
        }
        return jsonResponse({
          ok: true,
          botId: "bot-ws",
          conversationId: "conv-ws",
          hasMore: latestHasMore,
          nextBeforeSeq: latestNextBeforeSeq,
          messages: serverLatestRows,
        });
      }
      return jsonResponse({ runs: [], blocks: [], rooms: [], packs: [], cards: [], library: [] });
    });

    try {
      renderWithClient(<BotsPage routeBotId="bot-ws" />);

      await waitFor(() => {
        expect(wsListener).not.toBeNull();
        expect(screen.getByTestId("bot-chat-msg-m-20").textContent).toContain("최신 메시지");
      });
      expect(screen.queryByTestId("bot-chat-msg-m-drop-empty")).toBeNull();

      act(() => {
        dispatchBotEvent({
          type: "bot.chat.delta",
          payload: {
            botId: "bot-ws",
            conversationId: "conv-ws",
            messageId: "m-live-30",
            seq: 1,
            delta: "실시간 작성 중",
          },
          ts: "2026-12-03T10:40:10+09:00",
        });
      });
      expect(screen.getByTestId("bot-chat-streaming").textContent).toContain("실시간 작성 중");

      serverLatestRows = [
        ...serverLatestRows,
        makeMessage({
          messageId: "m-live-30",
          botId: "bot-ws",
          conversationId: "conv-ws",
          seq: 30,
          pageSeq: "210",
          content: "1단계 심화 중",
          phase: "pass1",
          isFinal: false,
          contentRevision: 1,
        }),
      ];

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 501,
              sessionId: null,
              type: "bot.chat.message",
              payload: {
                botId: "bot-ws",
                conversationId: "conv-ws",
                messageId: "m-live-30",
                phase: "pass1",
                isFinal: false,
                contentRevision: 1,
                toolEvents: [],
              },
              ts: "2026-12-03T01:40:11+00:00",
            },
          ],
        });
      });

      await waitFor(() => {
        const el = screen.getByTestId("bot-chat-msg-m-live-30");
        expect(el.textContent).toContain("1단계 심화 중");
        expect(el.getAttribute("data-message-phase")).toBe("pass1");
        expect(el.getAttribute("data-message-final")).toBe("false");
      });
      expect(screen.getByTestId("bot-chat-streaming")).toBeTruthy();

      serverLatestRows = [
        serverLatestRows[0] as BotChatMessageRow,
        makeMessage({
          messageId: "m-live-30",
          botId: "bot-ws",
          conversationId: "conv-ws",
          seq: 30,
          pageSeq: "210",
          content: "최종 완료 실행 중…",
          phase: "done",
          isFinal: true,
          contentRevision: 2,
        }),
      ];

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 502,
              sessionId: null,
              type: "bot.chat.message",
              payload: {
                botId: "bot-ws",
                conversationId: "conv-ws",
                messageId: "m-live-30",
                phase: "done",
                isFinal: true,
                contentRevision: 2,
                toolEvents: [],
              },
              ts: "2026-12-03T10:40:12+09:00",
            },
          ],
        });
      });

      await waitFor(() => {
        expect(screen.queryByTestId("bot-chat-streaming")).toBeNull();
        const el = screen.getByTestId("bot-chat-msg-m-live-30");
        expect(el.textContent).toContain("최종 완료 실행 중…");
        expect(el.getAttribute("data-message-phase")).toBe("done");
        expect(el.getAttribute("data-message-final")).toBe("true");
        expect(el.textContent).not.toContain("진행 중");
      });

      const loadOlderBtn = screen.getByTestId("bot-chat-load-older-btn");
      fireEvent.click(loadOlderBtn);
      await waitFor(() => {
        expect(olderRequests).toEqual(["200"]);
        expect(screen.getByTestId("bot-chat-msg-m-10").textContent).toContain(
          "이전 히스토리 메시지",
        );
        expect(screen.queryByTestId("bot-chat-load-older-btn")).toBeNull();
      });

      latestHasMore = true;
      latestNextBeforeSeq = "500";
      serverLatestRows = [
        makeMessage({
          messageId: "m-500",
          botId: "bot-ws",
          conversationId: "conv-ws",
          seq: 500,
          pageSeq: "500",
          content: "갭 이후 최신 메시지",
          phase: "done",
          isFinal: true,
          contentRevision: 1,
        }),
      ];
      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 503,
              sessionId: null,
              type: "bot.chat.message",
              payload: {
                botId: "bot-ws",
                conversationId: "conv-ws",
                messageId: "m-500",
                phase: "done",
                isFinal: true,
                contentRevision: 1,
              },
              ts: "2026-12-03T10:40:15+09:00",
            },
          ],
        });
      });
      await waitFor(() => {
        expect(screen.getByTestId("bot-chat-msg-m-500").textContent).toContain(
          "갭 이후 최신 메시지",
        );
        expect(screen.queryByTestId("bot-chat-msg-m-10")).toBeNull();
        expect(screen.getByTestId("bot-chat-load-older-btn")).toBeTruthy();
      });
    } finally {
      stopRealtime();
    }
  });

  it("A-18: retracts only the missing tail pending pair while preserving completed siblings", () => {
    const doneUser = makeMessage({
      messageId: "u-done",
      seq: 10,
      pageSeq: "10",
      role: "user",
      content: "done prompt",
      phase: "done",
      isFinal: true,
    });
    const doneAssistant = makeMessage({
      messageId: "a-done",
      seq: 11,
      pageSeq: "11",
      role: "assistant",
      content: "done reply",
      phase: "done",
      isFinal: true,
    });
    const pendingUser = makeMessage({
      messageId: "u-pend",
      seq: 12,
      pageSeq: "12",
      role: "user",
      content: "routine prompt",
      phase: "done",
      isFinal: true,
    });
    const pendingAssistant = makeMessage({
      messageId: "a-pend",
      seq: 13,
      pageSeq: "13",
      role: "assistant",
      content: "",
      phase: "pending",
      isFinal: false,
    });

    const empty = createEmptyBotTranscript("bot-1");
    const initRes = applyLatestBotMessagesPage(
      empty,
      { botId: "bot-1", conversationId: null, generation: empty.olderLoadGeneration },
      {
        conversationId: "conv-1",
        messages: [doneUser, doneAssistant, pendingUser, pendingAssistant],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(initRes.applied).toBe(true);
    expect(initRes.state.rows.map((r) => r.messageId)).toEqual([
      "u-done",
      "a-done",
      "u-pend",
      "a-pend",
    ]);

    const afterRetract = applyLatestBotMessagesPage(
      initRes.state,
      {
        botId: "bot-1",
        conversationId: initRes.state.conversationId,
        generation: initRes.state.olderLoadGeneration,
      },
      {
        conversationId: "conv-1",
        messages: [doneUser, doneAssistant],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(afterRetract.applied).toBe(true);
    expect(afterRetract.state.rows.map((r) => r.messageId)).toEqual(["u-done", "a-done"]);
  });

  it("A-19: preserves older loaded pages and cursors while pruning retracted tail pending pair", () => {
    const olderUser = makeMessage({
      messageId: "u-old",
      seq: 1,
      pageSeq: "1",
      role: "user",
      content: "old prompt",
      phase: "done",
      isFinal: true,
    });
    const olderAssistant = makeMessage({
      messageId: "a-old",
      seq: 2,
      pageSeq: "2",
      role: "assistant",
      content: "old reply",
      phase: "done",
      isFinal: true,
    });
    const recentUser = makeMessage({
      messageId: "u-rec",
      seq: 10,
      pageSeq: "10",
      role: "user",
      content: "recent prompt",
      phase: "done",
      isFinal: true,
    });
    const recentAssistant = makeMessage({
      messageId: "a-rec",
      seq: 11,
      pageSeq: "11",
      role: "assistant",
      content: "recent reply",
      phase: "done",
      isFinal: true,
    });
    const pendUser = makeMessage({
      messageId: "u-pend",
      seq: 12,
      pageSeq: "12",
      role: "user",
      content: "deferred prompt",
      phase: "done",
      isFinal: true,
    });
    const pendAssistant = makeMessage({
      messageId: "a-pend",
      seq: 13,
      pageSeq: "13",
      role: "assistant",
      content: "",
      phase: "pending",
      isFinal: false,
    });

    const empty = createEmptyBotTranscript("bot-1");
    let state = applyLatestBotMessagesPage(
      empty,
      { botId: "bot-1", conversationId: null, generation: empty.olderLoadGeneration },
      {
        conversationId: "conv-1",
        messages: [recentUser, recentAssistant, pendUser, pendAssistant],
        hasMore: true,
        nextBeforeSeq: "10",
      },
    ).state;
    const began = beginOlderBotMessagesRequest(state);
    expect(began.request).not.toBeNull();
    if (!began.request) throw new Error("expected older request");
    state = applyOlderBotMessagesPage(began.state, began.request, {
      conversationId: "conv-1",
      messages: [olderUser, olderAssistant],
      hasMore: true,
      nextBeforeSeq: "5",
    }).state;
    expect(state.olderCursor).toBe("5");
    expect(state.rows.map((r) => r.messageId)).toEqual([
      "u-old",
      "a-old",
      "u-rec",
      "a-rec",
      "u-pend",
      "a-pend",
    ]);

    const retracted = applyLatestBotMessagesPage(
      state,
      {
        botId: "bot-1",
        conversationId: state.conversationId,
        generation: state.olderLoadGeneration,
      },
      {
        conversationId: "conv-1",
        messages: [recentUser, recentAssistant],
        hasMore: true,
        nextBeforeSeq: "10",
      },
    );
    expect(retracted.applied).toBe(true);
    expect(retracted.state.rows.map((r) => r.messageId)).toEqual([
      "u-old",
      "a-old",
      "u-rec",
      "a-rec",
    ]);
    expect(retracted.state.olderCursor).toBe("5");
  });

  it("A-20: leaves an empty transcript when the retracted pending pair was the sole turn", () => {
    const soleUser = makeMessage({
      messageId: "u-sole",
      seq: 1,
      pageSeq: "1",
      role: "user",
      content: "sole prompt",
      phase: "done",
      isFinal: true,
    });
    const soleAssistant = makeMessage({
      messageId: "a-sole",
      seq: 2,
      pageSeq: "2",
      role: "assistant",
      content: "",
      phase: "pending",
      isFinal: false,
    });

    const empty = createEmptyBotTranscript("bot-1");
    const initial = applyLatestBotMessagesPage(
      empty,
      { botId: "bot-1", conversationId: null, generation: empty.olderLoadGeneration },
      {
        conversationId: "conv-1",
        messages: [soleUser, soleAssistant],
        hasMore: false,
        nextBeforeSeq: null,
      },
    ).state;
    const retracted = applyLatestBotMessagesPage(
      initial,
      {
        botId: "bot-1",
        conversationId: initial.conversationId,
        generation: initial.olderLoadGeneration,
      },
      {
        conversationId: "conv-1",
        messages: [],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(retracted.applied).toBe(true);
    expect(retracted.state.rows).toEqual([]);
  });

  it("A-21: keeps reload/reconnect transcripts consistent via resetBotTranscriptOnReconnect", () => {
    const doneRow = makeMessage({
      messageId: "a-done",
      seq: 2,
      pageSeq: "2",
      role: "assistant",
      content: "kept",
      phase: "done",
      isFinal: true,
    });
    const pendingUser = makeMessage({
      messageId: "u-pend",
      seq: 3,
      pageSeq: "3",
      role: "user",
      content: "deferred",
      phase: "done",
      isFinal: true,
    });
    const pendingAssistant = makeMessage({
      messageId: "a-pend",
      seq: 4,
      pageSeq: "4",
      role: "assistant",
      content: "",
      phase: "pending",
      isFinal: false,
    });

    const empty = createEmptyBotTranscript("bot-1");
    const pre = applyLatestBotMessagesPage(
      empty,
      { botId: "bot-1", conversationId: null, generation: empty.olderLoadGeneration },
      {
        conversationId: "conv-1",
        messages: [doneRow, pendingUser, pendingAssistant],
        hasMore: false,
        nextBeforeSeq: null,
      },
    ).state;
    const reset = resetBotTranscriptOnReconnect(pre);
    const reconnected = applyLatestBotMessagesPage(
      reset,
      {
        botId: "bot-1",
        conversationId: reset.conversationId,
        generation: reset.olderLoadGeneration,
      },
      {
        conversationId: "conv-1",
        messages: [doneRow],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(reconnected.applied).toBe(true);
    expect(reconnected.state.rows.map((r) => r.messageId)).toEqual(["a-done"]);
  });

  it("A-22: stale latest-page responses never prune newly added surviving or non-pending rows", () => {
    const doneOlder = makeMessage({
      messageId: "a-1",
      seq: 1,
      pageSeq: "1",
      role: "assistant",
      content: "first",
      phase: "done",
      isFinal: true,
    });
    const pendUser = makeMessage({
      messageId: "u-2",
      seq: 2,
      pageSeq: "2",
      role: "user",
      content: "pending prompt",
      phase: "done",
      isFinal: true,
    });
    const pendAssistant = makeMessage({
      messageId: "a-2",
      seq: 3,
      pageSeq: "3",
      role: "assistant",
      content: "",
      phase: "pending",
      isFinal: false,
    });
    const newerUser = makeMessage({
      messageId: "u-3",
      seq: 4,
      pageSeq: "4",
      role: "user",
      content: "new message",
      phase: "done",
      isFinal: true,
    });
    const newerPass1 = makeMessage({
      messageId: "a-3",
      seq: 5,
      pageSeq: "5",
      role: "assistant",
      content: "streaming pass1",
      phase: "pass1",
      isFinal: false,
    });

    const empty = createEmptyBotTranscript("bot-1");
    const loaded = applyLatestBotMessagesPage(
      empty,
      { botId: "bot-1", conversationId: null, generation: empty.olderLoadGeneration },
      {
        conversationId: "conv-1",
        messages: [doneOlder, pendUser, pendAssistant, newerUser, newerPass1],
        hasMore: false,
        nextBeforeSeq: null,
      },
    ).state;

    const req = {
      botId: "bot-1",
      conversationId: loaded.conversationId,
      generation: loaded.olderLoadGeneration,
    };
    const staleNonEmpty = applyLatestBotMessagesPage(loaded, req, {
      conversationId: "conv-1",
      messages: [doneOlder],
      hasMore: true,
      nextBeforeSeq: "1",
    });
    expect(staleNonEmpty.state.rows.map((r) => r.messageId)).toEqual([
      "a-1",
      "u-2",
      "a-2",
      "u-3",
      "a-3",
    ]);

    const staleEmpty = applyLatestBotMessagesPage(loaded, req, {
      conversationId: "conv-1",
      messages: [],
      hasMore: true,
      nextBeforeSeq: "99",
    });
    expect(staleEmpty.state.rows.map((r) => r.messageId)).toEqual([
      "a-1",
      "u-2",
      "a-2",
      "u-3",
      "a-3",
    ]);
  });

  it("A-23: upsertLocalBotMessages bumps olderLoadGeneration and rejects stale pre-send fetches", () => {
    const empty = createEmptyBotTranscript("bot-1");
    const initial = applyLatestBotMessagesPage(
      empty,
      { botId: "bot-1", conversationId: null, generation: empty.olderLoadGeneration },
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({
            messageId: "a-1",
            seq: 1,
            pageSeq: "1",
            phase: "done",
            isFinal: true,
          }),
        ],
        hasMore: true,
        nextBeforeSeq: "1",
      },
    ).state;
    const preSendReq = {
      botId: "bot-1",
      conversationId: initial.conversationId,
      generation: initial.olderLoadGeneration,
    };
    const began = beginOlderBotMessagesRequest(initial);
    expect(began.request).not.toBeNull();
    const localNewUser = makeMessage({
      messageId: "u-new",
      seq: 2,
      pageSeq: "2",
      role: "user",
      content: "hello now",
      phase: "done",
      isFinal: true,
    });
    const localNewPending = makeMessage({
      messageId: "a-new",
      seq: 3,
      pageSeq: "3",
      role: "assistant",
      content: "",
      phase: "pending",
      isFinal: false,
    });
    const afterUpsert = upsertLocalBotMessages(began.state, "conv-1", [
      localNewUser,
      localNewPending,
    ]);
    expect(afterUpsert.olderLoadGeneration).toBe(began.state.olderLoadGeneration + 1);
    expect(afterUpsert.olderRequest).toBeNull();

    const afterStaleLatest = applyLatestBotMessagesPage(afterUpsert, preSendReq, {
      conversationId: "conv-1",
      messages: [
        makeMessage({
          messageId: "a-1",
          seq: 1,
          pageSeq: "1",
          phase: "done",
          isFinal: true,
        }),
      ],
      hasMore: false,
      nextBeforeSeq: null,
    });
    expect(afterStaleLatest.applied).toBe(false);
    expect(afterStaleLatest.state.rows.map((r) => r.messageId)).toEqual(["a-1", "u-new", "a-new"]);
  });
});
