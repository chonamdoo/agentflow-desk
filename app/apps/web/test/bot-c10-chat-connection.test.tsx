import { type UiServerMessage, UiServerMessage as UiServerMessageSchema } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotC10PersonaPanel } from "@/components/bots/bot-c10-persona-panel";
import {
  recordBotChatProgress,
  recordBotChatTerminal,
  resetBotChatProgressStore,
  resolveActiveBotChatProgress,
} from "@/components/bots/bot-chat-progress";
import {
  applyLatestBotMessagesPage,
  createEmptyBotTranscript,
  formatBotChatTimestamp,
  resolveBotChatPhaseMeta,
  resolveBotChatSpeaker,
} from "@/components/bots/bot-chat-state";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import type { BotChatMessageRow } from "@/components/bots/bots-api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { BotsPage } from "@/routes/bots";
import { useBotConversationStopStore } from "@/stores/bot-conversation-stop";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { purgePersistedComposerDrafts } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeBot(
  botId: string,
  name: string,
  overrides: Partial<BotRosterItem> = {},
): BotRosterItem {
  return {
    botId,
    name,
    role: "리서치",
    instructionsMd: "항상 근거를 함께 제시하세요.",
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
    ...overrides,
  };
}

function makeMessage(overrides: Partial<BotChatMessageRow> = {}): BotChatMessageRow {
  return {
    messageId: "msg-1",
    conversationId: "conv-1",
    botId: "bot-alpha",
    seq: 1,
    pageSeq: "100",
    role: "assistant",
    content: "hello",
    contentRevision: 1,
    phase: "done",
    isFinal: true,
    createdAt: Date.UTC(2026, 11, 13, 9, 15, 30),
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  resetBotChatProgressStore();
  useBotConversationStopStore.getState().purgeAll();
  useConnectionStore.setState({
    socket: "connecting",
    auth: "unknown",
    seq: 0,
    hostInstanceId: null,
    accountScope: null,
    viewOnly: false,
    draftScope: null,
    checkingDrafts: false,
  });
});

describe("C10 1:1 bot chat instructions, tone, live progress, and speaker separation", () => {
  it("edits and clears bot-only instructions using empty string, blocks mismatched 200 responses, surfaces tone GET/PUT errors, and refreshes cache without stale drafts", async () => {
    const requests: Array<{ method: string; path: string; body: unknown }> = [];
    let currentTone: {
      fileName: string;
      content: string;
      sha256: string;
      bytes: number;
      updatedAt: number;
    } | null = null;
    let rejectNextTonePut = false;
    let returnStaleInstructions = false;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const path = new URL(url, "http://127.0.0.1").pathname;
      const method = (init?.method ?? "GET").toUpperCase();
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : null;
      requests.push({ method, path, body });

      if (path === "/api/bots/bot-alpha/tone" && method === "GET") {
        return jsonResponse({ botId: "bot-alpha", tone: currentTone });
      }
      if (path === "/api/bots/bot-alpha/tone" && method === "PUT") {
        if (rejectNextTonePut) {
          return jsonResponse(
            { error: { message: "Readonly session cannot modify bot tone" } },
            403,
          );
        }
        const p = body as { fileName: string; content: string };
        currentTone = {
          fileName: p.fileName,
          content: p.content,
          sha256: "b".repeat(64),
          bytes: p.content.length,
          updatedAt: 1700000000000,
        };
        return jsonResponse({ ok: true, botId: "bot-alpha", tone: currentTone });
      }
      if (path === "/api/bots/bot-alpha/tone" && method === "DELETE") {
        currentTone = null;
        return jsonResponse({ ok: true, botId: "bot-alpha", removed: true });
      }
      if (path === "/api/bots/bot-alpha" && method === "PATCH") {
        const p = body as { role?: string; instructionsMd?: string };
        if (returnStaleInstructions) {
          return jsonResponse({
            bot: {
              botId: "bot-alpha",
              role: p.role,
              instructionsMd: "서버가 삭제하지 않은 구 지침",
            },
          });
        }
        return jsonResponse({
          bot: {
            botId: "bot-alpha",
            role: p.role,
            instructionsMd:
              p.instructionsMd && p.instructionsMd.trim().length > 0 ? p.instructionsMd : null,
          },
        });
      }
      return jsonResponse({});
    });

    const onRefreshWorkspace = vi.fn();
    renderWithClient(
      <BotWorkspace
        bots={[makeBot("bot-alpha", "Alpha Bot")]}
        selectedBotId="bot-alpha"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        onRefreshWorkspace={onRefreshWorkspace}
      />,
      undefined,
      { withRouter: true },
    );

    fireEvent.click(await screen.findByTestId("toggle-inspector-btn"));

    const scopeNotice = await screen.findByTestId("bot-c10-user-instructions-scope");
    expect(scopeNotice.textContent).toContain("INSTRUCTIONS.md");
    expect(scopeNotice.textContent).toContain("이 봇 전용");
    expect(screen.getByTestId("bot-c10-global-settings-link").getAttribute("href")).toBe(
      "/settings",
    );

    fireEvent.change(screen.getByTestId("bot-c10-role-input"), {
      target: { value: "릴리스 검수관" },
    });
    fireEvent.change(screen.getByTestId("bot-c10-instructions-input"), {
      target: { value: "변경 근거와 위험만 3줄로 정리하세요." },
    });
    fireEvent.click(screen.getByTestId("bot-c10-persona-save-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-persona-saved").textContent).toContain("저장했습니다");
    });
    expect(requests.some((r) => r.path === "/api/settings")).toBe(false);
    expect(
      requests.find((r) => r.method === "PATCH" && r.path === "/api/bots/bot-alpha")?.body,
    ).toEqual({
      role: "릴리스 검수관",
      instructionsMd: "변경 근거와 위험만 3줄로 정리하세요.",
    });

    returnStaleInstructions = true;
    fireEvent.change(screen.getByTestId("bot-c10-instructions-input"), {
      target: { value: "" },
    });
    fireEvent.click(screen.getByTestId("bot-c10-persona-save-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-persona-error").textContent).toContain(
        "일치하지 않습니다",
      );
    });
    expect(screen.queryByTestId("bot-c10-persona-saved")).toBeNull();

    returnStaleInstructions = false;
    fireEvent.click(screen.getByTestId("bot-c10-persona-save-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-persona-saved").textContent).toContain("비우기를 완료");
    });
    const lastPatch = requests
      .filter((r) => r.method === "PATCH" && r.path === "/api/bots/bot-alpha")
      .at(-1);
    expect(lastPatch?.body).toEqual({
      role: "릴리스 검수관",
      instructionsMd: "",
    });
    expect((screen.getByTestId("bot-c10-instructions-input") as HTMLTextAreaElement).value).toBe(
      "",
    );

    fireEvent.change(screen.getByTestId("bot-c10-tone-filename"), {
      target: { value: "concise.md" },
    });
    fireEvent.change(screen.getByTestId("bot-c10-tone-content"), {
      target: { value: "답변 끝에 [TONE-C10]을 붙이세요." },
    });
    fireEvent.click(screen.getByTestId("bot-c10-tone-save-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-tone-saved").textContent).toContain("concise.md");
      expect(screen.getByTestId("bot-c10-tone-status").textContent).toContain("concise.md");
    });

    rejectNextTonePut = true;
    fireEvent.change(screen.getByTestId("bot-c10-tone-content"), {
      target: { value: "권한 없는 변경 시도" },
    });
    fireEvent.click(screen.getByTestId("bot-c10-tone-save-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-tone-error").textContent).toContain(
        "Readonly session cannot modify bot tone",
      );
    });
    expect(screen.queryByTestId("bot-c10-tone-saved")).toBeNull();

    fireEvent.click(screen.getByTestId("bot-c10-tone-delete-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-tone-saved").textContent).toContain("제거했습니다");
      expect(screen.getByTestId("bot-c10-tone-status").textContent).toBe("미설정");
    });
    expect((screen.getByTestId("bot-c10-tone-content") as HTMLTextAreaElement).value).toBe("");
    expect(onRefreshWorkspace).toHaveBeenCalled();

    cleanup();
    const standalone = render(
      <BotC10PersonaPanel
        botId="bot-alpha"
        initialRole="단독 역할"
        initialInstructionsMd="단독 지침"
        estopActive={false}
        bootHold={false}
      />,
    );
    expect((screen.getByTestId("bot-c10-role-input") as HTMLInputElement).value).toBe("단독 역할");
    standalone.rerender(
      <BotC10PersonaPanel
        botId="bot-alpha"
        initialRole="서버 갱신 역할"
        initialInstructionsMd="서버 갱신 지침"
        estopActive={false}
        bootHold={false}
      />,
    );
    expect((screen.getByTestId("bot-c10-role-input") as HTMLInputElement).value).toBe(
      "서버 갱신 역할",
    );
    expect((screen.getByTestId("bot-c10-instructions-input") as HTMLTextAreaElement).value).toBe(
      "서버 갱신 지침",
    );
    standalone.unmount();
  });

  it("surfaces tone GET 403/500/offline errors instead of silently showing unset", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      jsonResponse({ error: { message: "Tone endpoint forbidden" } }, 403),
    );

    const view = render(
      <BotC10PersonaPanel
        botId="bot-ro"
        initialRole="관찰자"
        initialInstructionsMd={null}
        estopActive={false}
        bootHold={false}
      />,
    );

    await waitFor(() => {
      expect(screen.getByTestId("bot-c10-tone-status").textContent).toBe("불러오기 실패");
      expect(screen.getByTestId("bot-c10-tone-error").textContent).toContain(
        "Tone endpoint forbidden",
      );
    });
    expect(screen.getByTestId("bot-c10-tone-status").textContent).not.toBe("미설정");
    view.unmount();
  });

  it("accepts ephemeral seq 0 progress, isolates conversations, resets on reconnect/resync, clears derived turn_id on base terminal, and unifies isFinal/statusCode termination", async () => {
    const client = createMockClient();
    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    let connStateListener: ((state: "connecting" | "open" | "closed") => void) | null = null;
    vi.spyOn(client, "subscribe").mockImplementation((_fromSeq, listener) => {
      wsListener = listener;
      return () => {
        wsListener = null;
      };
    });
    vi.spyOn(client, "onConnectionChange").mockImplementation((listener) => {
      connStateListener = listener;
      listener("open");
      return () => {
        connStateListener = null;
      };
    });

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(client, queryClient);
    const firstStop = Promise.withResolvers<boolean>();
    const secondStop = Promise.withResolvers<boolean>();
    const thirdStop = Promise.withResolvers<boolean>();
    const onStopBotConversation = vi
      .fn((_botId: string, _conversationId: string): Promise<boolean> => Promise.resolve(true))
      .mockImplementationOnce(() => firstStop.promise)
      .mockImplementationOnce(() => secondStop.promise)
      .mockImplementationOnce(() => thirdStop.promise);
    const onToggleBotState = vi.fn();
    const stopBtn = () => screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;
    const settleStop = async (deferred: typeof firstStop, ok: boolean) => {
      await act(async () => {
        deferred.resolve(ok);
        await deferred.promise;
      });
    };

    try {
      await waitFor(() => {
        expect(wsListener).not.toBeNull();
      });
      const initialSeq = useConnectionStore.getState().seq;

      const ephemeralSeqZeroFrame = UiServerMessageSchema.parse({
        type: "events",
        events: [
          {
            seq: 0,
            sessionId: null,
            type: "bot.chat.progress",
            payload: {
              botId: "bot-alpha",
              conversationId: "conv-A",
              messageId: "msg-1:pass1",
              phase: "waiting_workspace",
              label: "작업 폴더 대기 중…",
              heartbeat: false,
              hasOutput: false,
            },
            ts: "2026-12-13T09:10:00.000Z",
          },
          {
            seq: 0,
            sessionId: null,
            type: "bot.chat.progress",
            payload: {
              botId: "bot-alpha",
              conversationId: "conv-B",
              messageId: "msg-other",
              phase: "pass2",
              label: "다른 대화 진행 중…",
              heartbeat: false,
              hasOutput: true,
            },
            ts: "2026-12-13T09:10:02.000Z",
          },
        ],
      });

      act(() => {
        wsListener?.(ephemeralSeqZeroFrame);
      });
      expect(useConnectionStore.getState().seq).toBe(initialSeq);

      const convAView = renderWithClient(
        <BotWorkspace
          bots={[makeBot("bot-alpha", "Alpha Bot")]}
          selectedBotId="bot-alpha"
          rooms={[]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={() => {}}
          onToggleBotState={onToggleBotState}
          onStopBotConversation={onStopBotConversation}
          botMessages={[
            makeMessage({
              messageId: "user-a",
              conversationId: "conv-A",
              role: "user",
              content: "대화 A 질문",
            }),
          ]}
        />,
      );

      const progressA = screen.getByTestId("bot-chat-progress");
      expect(progressA.getAttribute("data-progress-phase")).toBe("waiting_workspace");
      expect(progressA.textContent).toContain("작업 폴더 대기 중…");
      expect(progressA.textContent).not.toContain("다른 대화 진행 중…");
      expect(screen.queryByTestId("bot-chat-streaming")).toBeNull();
      expect(screen.getAllByTestId("bot-run-stop-btn")).toHaveLength(1);
      expect(convAView.container.querySelectorAll("[data-composer-stop]")).toHaveLength(1);
      expect(screen.queryByTestId("bot-run-submit-btn")).toBeNull();

      const promptInput = screen.getByTestId("bot-run-prompt-input");
      fireEvent.change(promptInput, { target: { value: "후속 질문" } });
      expect(screen.queryByTestId("bot-run-stop-btn")).toBeNull();
      expect(screen.getByTestId("bot-run-submit-btn")).toBeTruthy();

      fireEvent.change(promptInput, { target: { value: "" } });
      expect(screen.getAllByTestId("bot-run-stop-btn")).toHaveLength(1);
      expect(screen.queryByTestId("bot-run-submit-btn")).toBeNull();

      expect(stopBtn().disabled).toBe(false);
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(1);
      expect(onStopBotConversation).toHaveBeenCalledWith("bot-alpha", "conv-A");
      expect(onToggleBotState).not.toHaveBeenCalled();

      expect(stopBtn().disabled).toBe(true);
      fireEvent.click(stopBtn());
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(1);

      await settleStop(firstStop, true);

      expect(screen.getByTestId("bot-chat-progress")).toBeTruthy();
      expect(screen.queryByTestId("bot-run-submit-btn")).toBeNull();
      expect(stopBtn().disabled).toBe(true);
      fireEvent.click(stopBtn());
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(1);
      expect(onToggleBotState).not.toHaveBeenCalled();

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: initialSeq + 1,
              sessionId: null,
              type: "bot.chat.done",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-A",
                messageId: "msg-1",
                seq: 1,
                content: "완료",
              },
              ts: "2026-12-13T09:10:05.000Z",
            },
          ],
        });
      });
      expect(screen.queryByTestId("bot-chat-progress")).toBeNull();

      act(() => {
        recordBotChatProgress({
          type: "bot.chat.progress",
          payload: {
            botId: "bot-alpha",
            conversationId: "conv-A",
            messageId: "msg-1:pass2",
            phase: "pass2",
            label: "종결 후 늦은 파생 하트비트",
            heartbeat: true,
            hasOutput: false,
            invocationId: null,
            parentInvocationId: null,
          },
          ts: "2026-12-13T09:10:08.000Z",
        });
      });
      expect(screen.queryByTestId("bot-chat-progress")).toBeNull();

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 0,
              sessionId: null,
              type: "bot.chat.progress",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-A",
                messageId: "msg-2",
                phase: "pass1",
                label: "isFinal 종결 테스트",
                heartbeat: false,
                hasOutput: false,
              },
              ts: "2026-12-13T09:11:00.000Z",
            },
          ],
        });
      });
      expect(screen.getByTestId("bot-chat-progress").textContent).toContain("isFinal 종결 테스트");
      expect(stopBtn().disabled).toBe(false);

      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(2);
      expect(onStopBotConversation).toHaveBeenLastCalledWith("bot-alpha", "conv-A");
      expect(stopBtn().disabled).toBe(true);

      await settleStop(secondStop, false);

      expect(stopBtn().disabled).toBe(false);
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(3);
      expect(onStopBotConversation).toHaveBeenLastCalledWith("bot-alpha", "conv-A");
      expect(onToggleBotState).not.toHaveBeenCalled();
      expect(stopBtn().disabled).toBe(true);

      await settleStop(thirdStop, true);

      expect(stopBtn().disabled).toBe(true);
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(3);

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: initialSeq + 2,
              sessionId: null,
              type: "bot.chat.message",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-A",
                messageId: "msg-2",
                phase: "pending",
                isFinal: true,
                statusCode: "cancelled",
              },
              ts: "2026-12-13T09:11:03.000Z",
            },
          ],
        });
      });
      expect(screen.queryByTestId("bot-chat-progress")).toBeNull();

      expect(
        resolveActiveBotChatProgress(
          "bot-alpha",
          "conv-A",
          [
            makeMessage({
              messageId: "msg-3",
              conversationId: "conv-A",
              phase: "pending",
              isFinal: true,
              statusCode: "failed",
            }),
          ],
          {
            botId: "bot-alpha",
            conversationId: "conv-A",
            messageId: "msg-3:synthesis",
            phase: "synthesis",
            label: "종합 중",
            heartbeat: false,
            hasOutput: false,
            startedAt: 1,
            updatedAt: 2,
          },
        ),
      ).toBeNull();

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 0,
              sessionId: null,
              type: "bot.chat.progress",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-A",
                messageId: "msg-reconnect",
                phase: "pass1",
                label: "재연결 전 진행 상태",
                heartbeat: false,
                hasOutput: false,
              },
              ts: "2026-12-13T09:12:00.000Z",
            },
          ],
        });
      });
      expect(screen.getByTestId("bot-chat-progress").textContent).toContain("재연결 전 진행 상태");

      act(() => {
        connStateListener?.("closed");
        connStateListener?.("open");
      });
      expect(screen.queryByTestId("bot-chat-progress")).toBeNull();

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: 0,
              sessionId: null,
              type: "bot.chat.progress",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-A",
                messageId: "msg-resync",
                phase: "pass1",
                label: "resync 전 진행 상태",
                heartbeat: false,
                hasOutput: false,
              },
              ts: "2026-12-13T09:13:00.000Z",
            },
          ],
        });
      });
      expect(screen.getByTestId("bot-chat-progress").textContent).toContain("resync 전 진행 상태");

      act(() => {
        wsListener?.({
          type: "resync",
          reason: "gap",
          seq: initialSeq + 10,
        });
      });
      expect(screen.queryByTestId("bot-chat-progress")).toBeNull();

      convAView.unmount();
    } finally {
      stopRealtime();
    }
  });

  it("separates speakers and owners across user, system, tool, failed, resumed, and foreign-bot rows without promoting chat done to coding run.done", () => {
    const bots = [makeBot("bot-alpha", "Alpha Bot"), makeBot("bot-beta", "Beta Bot")];
    const t0 = Date.UTC(2026, 11, 13, 9, 20, 1);
    const t1 = Date.UTC(2026, 11, 13, 9, 20, 5);
    const t2 = Date.UTC(2026, 11, 13, 9, 20, 10);
    const t3 = Date.UTC(2026, 11, 13, 9, 20, 15);
    const t4 = Date.UTC(2026, 11, 13, 9, 20, 20);

    const messages: BotChatMessageRow[] = [
      makeMessage({
        messageId: "m-user",
        seq: 1,
        role: "user",
        content: "릴리스 상태 확인해줘",
        createdAt: t0,
      }),
      makeMessage({
        messageId: "m-failed",
        seq: 2,
        role: "assistant",
        botId: "bot-alpha",
        content: "프로바이더 연결 실패",
        phase: "failed",
        isFinal: true,
        reasonCode: "provider_timeout",
        createdAt: t1,
      }),
      makeMessage({
        messageId: "m-sys",
        seq: 3,
        role: "system",
        botId: "bot-alpha",
        content: "이전 턴 실패 후 재개되었습니다.",
        phase: "done",
        isFinal: true,
        createdAt: t2,
      }),
      makeMessage({
        messageId: "m-tool",
        seq: 4,
        role: "tool",
        botId: "bot-alpha",
        content: "git status clean",
        phase: "done",
        isFinal: true,
        createdAt: t3,
      }),
      makeMessage({
        messageId: "m-resumed-done",
        seq: 5,
        role: "assistant",
        botId: "bot-alpha",
        content: "재개 후 점검 결과 [TONE-C10]",
        phase: "done",
        isFinal: true,
        linkedRunId: "run-coding-998877",
        createdAt: t4,
      }),
    ];

    renderWithClient(
      <BotWorkspace
        bots={bots}
        selectedBotId="bot-alpha"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        botMessages={messages}
      />,
    );

    const userRow = screen.getByTestId("bot-chat-msg-m-user");
    expect(userRow.getAttribute("data-message-role")).toBe("user");
    expect(userRow.getAttribute("data-message-owner")).toBe("user");
    expect(screen.getByTestId("bot-chat-msg-speaker-m-user").textContent).toBe("나");
    expect(screen.getByTestId("bot-chat-msg-time-m-user").textContent).toBe(
      formatBotChatTimestamp(t0),
    );

    const failedRow = screen.getByTestId("bot-chat-msg-m-failed");
    expect(failedRow.getAttribute("data-message-phase")).toBe("failed");
    expect(failedRow.getAttribute("data-message-owner")).toBe("bot-alpha");
    expect(screen.getByTestId("bot-chat-msg-reason-m-failed").textContent).toContain(
      "provider_timeout",
    );

    const sysRow = screen.getByTestId("bot-chat-msg-m-sys");
    expect(sysRow.getAttribute("data-message-role")).toBe("system");
    expect(sysRow.getAttribute("data-message-owner")).toBe("system");
    expect(screen.getByTestId("bot-chat-msg-speaker-m-sys").textContent).toBe("시스템");
    expect(sysRow.textContent).not.toContain("Alpha Bot");

    const toolRow = screen.getByTestId("bot-chat-msg-m-tool");
    expect(toolRow.getAttribute("data-message-role")).toBe("tool");
    expect(toolRow.getAttribute("data-message-owner")).toBe("tool");
    expect(screen.getByTestId("bot-chat-msg-speaker-m-tool").textContent).toBe("도구");
    expect(toolRow.textContent).not.toContain("Alpha Bot");

    const doneRow = screen.getByTestId("bot-chat-msg-m-resumed-done");
    expect(doneRow.getAttribute("data-message-phase")).toBe("done");
    expect(doneRow.getAttribute("data-coding-run-complete")).toBe("false");
    expect(screen.getByTestId("bot-chat-msg-speaker-m-resumed-done").textContent).toBe("Alpha Bot");
    expect(
      screen.getByTestId("bot-chat-coding-non-promotion-m-resumed-done").textContent,
    ).toContain("run.done");

    const primaryBot = bots[0];
    if (!primaryBot) throw new Error("expected primary bot");
    expect(
      resolveBotChatSpeaker({ role: "assistant", botId: "bot-beta" }, primaryBot, bots),
    ).toMatchObject({
      kind: "assistant",
      label: "Beta Bot",
      ownerId: "bot-beta",
    });

    expect(resolveBotChatPhaseMeta({ phase: "done", statusCode: "completed" })).toMatchObject({
      phase: "done",
      label: "응답 완료",
      promotesCodingCompletion: false,
    });
    expect(resolveBotChatPhaseMeta({ phase: "done", statusCode: "failed" })).toMatchObject({
      phase: "failed",
      label: "실패",
      promotesCodingCompletion: false,
    });

    const transcript = createEmptyBotTranscript("bot-alpha", 1);
    const merged = applyLatestBotMessagesPage(
      transcript,
      { botId: "bot-alpha", conversationId: null, generation: 1 },
      {
        conversationId: "conv-1",
        messages: [
          makeMessage({ messageId: "m-alpha", botId: "bot-alpha", conversationId: "conv-1" }),
          makeMessage({ messageId: "m-foreign", botId: "bot-beta", conversationId: "conv-1" }),
        ],
        hasMore: false,
        nextBeforeSeq: null,
      },
    );
    expect(merged.applied).toBe(true);
    expect(merged.state.rows.map((row) => row.messageId)).toEqual(["m-alpha"]);

    recordBotChatTerminal("bot-alpha", "msg-first", "conv-1");
  });

  it.each([true, false])(
    "records stop intent before messageId arrives, sends exactly one POST when its send ends, and unlocks on termination (idArrivesFirst=%s)",
    async (idArrivesFirst) => {
      const firstStop = Promise.withResolvers<boolean>();
      const onStopBotConversation = vi
        .fn((_botId: string, _conversationId: string): Promise<boolean> => Promise.resolve(true))
        .mockImplementationOnce(() => firstStop.promise);
      const onToggleBotState = vi.fn();
      const stopBtn = () => screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;
      const baseProps = {
        bots: [makeBot("bot-alpha", "Alpha Bot")],
        selectedBotId: "bot-alpha",
        activeConversationId: "conv-A",
        rooms: [],
        needsYouCards: [],
        studios: [],
        afProjects: [],
        onDispatchTicket: () => {},
        onToggleBotState,
        onStopBotConversation,
      };
      const stream = (messageId: string) => ({
        messageId,
        conversationId: "conv-A",
        content: "응답",
      });
      type TurnProps = {
        runBusy: boolean;
        streamingChatMessage: ReturnType<typeof stream> | null;
      };
      const view = render(
        <BotWorkspace {...baseProps} runBusy={true} streamingChatMessage={null} />,
      );
      const updateTurn = (next: TurnProps) => {
        view.rerender(<BotWorkspace {...baseProps} {...next} />);
      };

      const stopStore = useBotConversationStopStore.getState();
      const sendToken = stopStore.beginSend("bot-alpha");
      const ownAnswer = makeMessage({
        messageId: "m1",
        conversationId: "conv-A",
        phase: "pending",
        isFinal: false,
      });

      expect(stopBtn().disabled).toBe(false);
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(0);
      expect(stopBtn().disabled).toBe(true);
      expect(onToggleBotState).not.toHaveBeenCalled();

      if (idArrivesFirst) {
        updateTurn({ runBusy: true, streamingChatMessage: stream("m1") });
        expect(onStopBotConversation).toHaveBeenCalledTimes(0);
        expect(stopBtn().disabled).toBe(true);
      }
      act(() => {
        stopStore.endSend(sendToken, ownAnswer);
      });
      expect(onStopBotConversation).toHaveBeenCalledTimes(1);
      expect(onStopBotConversation).toHaveBeenCalledWith("bot-alpha", "conv-A");
      updateTurn({ runBusy: false, streamingChatMessage: stream("m1") });
      expect(stopBtn().disabled).toBe(true);

      await act(async () => {
        firstStop.resolve(true);
        await firstStop.promise;
      });
      expect(stopBtn().disabled).toBe(true);
      fireEvent.click(stopBtn());
      expect(onStopBotConversation).toHaveBeenCalledTimes(1);

      updateTurn({ runBusy: false, streamingChatMessage: null });
      expect(screen.queryByTestId("bot-run-stop-btn")).toBeNull();
      expect(screen.getByTestId("bot-run-submit-btn")).toBeTruthy();

      updateTurn({ runBusy: false, streamingChatMessage: stream("m2") });
      expect(stopBtn().disabled).toBe(false);
      await act(async () => {
        fireEvent.click(stopBtn());
        await Promise.resolve();
      });
      expect(onStopBotConversation).toHaveBeenCalledTimes(2);
      expect(onStopBotConversation).toHaveBeenLastCalledWith("bot-alpha", "conv-A");
      expect(onToggleBotState).not.toHaveBeenCalled();
      view.unmount();
    },
  );

  it("drops stop intent on send failure so the next message can be stopped", async () => {
    const onStopBotConversation = vi.fn(() => Promise.resolve(true));
    const onToggleBotState = vi.fn();
    const baseProps = {
      bots: [makeBot("bot-alpha", "Alpha Bot")],
      selectedBotId: "bot-alpha",
      activeConversationId: "conv-A",
      rooms: [],
      needsYouCards: [],
      studios: [],
      afProjects: [],
      onDispatchTicket: () => {},
      onToggleBotState,
      onStopBotConversation,
    };
    const view = render(<BotWorkspace {...baseProps} runBusy={true} streamingChatMessage={null} />);
    const stopBtn = () => screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;

    const sendToken = useBotConversationStopStore.getState().beginSend("bot-alpha");
    fireEvent.click(stopBtn());
    expect(stopBtn().disabled).toBe(true);
    expect(onStopBotConversation).toHaveBeenCalledTimes(0);

    act(() => {
      useBotConversationStopStore.getState().endSend(sendToken, null);
    });
    view.rerender(
      <BotWorkspace
        {...baseProps}
        runBusy={false}
        streamingChatMessage={{ messageId: "m-next", conversationId: "conv-A", content: "새 답변" }}
      />,
    );
    expect(stopBtn().disabled).toBe(false);
    await act(async () => {
      fireEvent.click(stopBtn());
      await Promise.resolve();
    });
    expect(onStopBotConversation).toHaveBeenCalledTimes(1);
    expect(onToggleBotState).not.toHaveBeenCalled();
    view.unmount();
  });

  it("keeps bot A stop disabled after unmount -> bot B -> late 200 -> remount bot A until termination", async () => {
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-1", accountScope: "user-1" });
    const heldStop = Promise.withResolvers<boolean>();
    const onStopBotConversation = vi.fn(
      (_botId: string, _conversationId: string): Promise<boolean> => heldStop.promise,
    );
    const onToggleBotState = vi.fn();
    const bots = [makeBot("bot-alpha", "Alpha Bot"), makeBot("bot-beta", "Beta Bot")];
    const pendingA = makeMessage({
      messageId: "m-a1",
      botId: "bot-alpha",
      conversationId: "conv-A",
      phase: "pending",
      isFinal: false,
      content: "",
    });
    const baseProps = {
      bots,
      rooms: [],
      needsYouCards: [],
      studios: [],
      afProjects: [],
      onDispatchTicket: () => {},
      onToggleBotState,
      onStopBotConversation,
    };

    const viewA1 = render(
      <BotWorkspace
        {...baseProps}
        selectedBotId="bot-alpha"
        activeConversationId="conv-A"
        botMessages={[pendingA]}
      />,
    );
    const stopBtnA1 = screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;
    expect(stopBtnA1.disabled).toBe(false);
    fireEvent.click(stopBtnA1);
    expect(onStopBotConversation).toHaveBeenCalledTimes(1);
    expect(onStopBotConversation).toHaveBeenCalledWith("bot-alpha", "conv-A");
    expect(stopBtnA1.disabled).toBe(true);
    viewA1.unmount();

    const viewB = render(
      <BotWorkspace
        {...baseProps}
        selectedBotId="bot-beta"
        activeConversationId="conv-B"
        botMessages={[
          makeMessage({
            messageId: "m-b1",
            botId: "bot-beta",
            conversationId: "conv-B",
            phase: "pending",
            isFinal: false,
            content: "",
          }),
        ]}
      />,
    );
    expect((screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement).disabled).toBe(false);

    await act(async () => {
      heldStop.resolve(true);
      await heldStop.promise;
    });
    expect(useBotConversationStopStore.getState().entries["bot-alpha\0conv-A"]?.kind).toBe("sent");
    viewB.unmount();

    const viewA2 = render(
      <BotWorkspace
        {...baseProps}
        selectedBotId="bot-alpha"
        activeConversationId="conv-A"
        botMessages={[pendingA]}
      />,
    );
    const stopBtnA2 = screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;
    expect(stopBtnA2.disabled).toBe(true);
    fireEvent.click(stopBtnA2);
    expect(onStopBotConversation).toHaveBeenCalledTimes(1);
    expect(onToggleBotState).not.toHaveBeenCalled();

    viewA2.rerender(
      <BotWorkspace
        {...baseProps}
        selectedBotId="bot-alpha"
        activeConversationId="conv-A"
        botMessages={[{ ...pendingA, phase: "failed", isFinal: true }]}
      />,
    );
    expect(useBotConversationStopStore.getState().entries["bot-alpha\0conv-A"]).toBeUndefined();
    expect(screen.queryByTestId("bot-run-stop-btn")).toBeNull();
    viewA2.unmount();
  });

  it("disables composer stop button in viewOnly mode and releases on 403 refusal for retry", async () => {
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "host-1",
      accountScope: "user-1",
      viewOnly: true,
    });
    const onStopBotConversation = vi
      .fn<(_botId: string, _conversationId: string) => Promise<boolean>>()
      .mockResolvedValueOnce(false)
      .mockResolvedValueOnce(true);
    const onToggleBotState = vi.fn();
    const pendingA = makeMessage({
      messageId: "m-ro",
      botId: "bot-alpha",
      conversationId: "conv-A",
      phase: "pending",
      isFinal: false,
    });
    const view = render(
      <BotWorkspace
        bots={[makeBot("bot-alpha", "Alpha Bot")]}
        selectedBotId="bot-alpha"
        activeConversationId="conv-A"
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
        onToggleBotState={onToggleBotState}
        onStopBotConversation={onStopBotConversation}
        botMessages={[pendingA]}
      />,
    );
    const stopBtn = () => screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;
    expect(stopBtn().disabled).toBe(true);
    fireEvent.click(stopBtn());
    expect(onStopBotConversation).toHaveBeenCalledTimes(0);

    act(() => {
      useConnectionStore.setState({ viewOnly: false });
    });
    expect(stopBtn().disabled).toBe(false);
    await act(async () => {
      fireEvent.click(stopBtn());
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(onStopBotConversation).toHaveBeenCalledTimes(1);
    expect(onToggleBotState).not.toHaveBeenCalled();
    expect(stopBtn().disabled).toBe(false);

    await act(async () => {
      fireEvent.click(stopBtn());
      await Promise.resolve();
    });
    expect(onStopBotConversation).toHaveBeenCalledTimes(2);
    expect(stopBtn().disabled).toBe(true);
    expect(onToggleBotState).not.toHaveBeenCalled();
    view.unmount();
  });

  it("wires voice stopWork to conversation stop and disables it while stop is pending", async () => {
    const win = window as unknown as { SpeechRecognition?: unknown };
    const prevRecognition = win.SpeechRecognition;
    class FakeSpeechRecognition {
      lang = "";
      continuous = false;
      interimResults = false;
      onstart: (() => void) | null = null;
      onend: (() => void) | null = null;
      onresult: ((event: unknown) => void) | null = null;
      onerror: ((event: unknown) => void) | null = null;
      start() {
        this.onstart?.();
      }
      stop() {
        this.onend?.();
      }
      abort() {
        this.onend?.();
      }
    }
    win.SpeechRecognition = FakeSpeechRecognition;
    try {
      const heldStop = Promise.withResolvers<boolean>();
      const onStopBotConversation = vi.fn(() => heldStop.promise);
      const onToggleBotState = vi.fn();
      const pendingA = makeMessage({
        messageId: "m-voice",
        botId: "bot-alpha",
        conversationId: "conv-A",
        phase: "pending",
        isFinal: false,
      });
      const view = renderWithClient(
        <BotWorkspace
          bots={[makeBot("bot-alpha", "Alpha Bot")]}
          selectedBotId="bot-alpha"
          activeConversationId="conv-A"
          rooms={[]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={() => {}}
          onToggleBotState={onToggleBotState}
          onStopBotConversation={onStopBotConversation}
          botMessages={[pendingA]}
        />,
      );
      const micBtn = view.container.querySelector(
        'button[data-composer-voice=""], button[aria-pressed]',
      ) as HTMLButtonElement | null;
      expect(micBtn).not.toBeNull();
      if (!micBtn) throw new Error("expected voice button");
      fireEvent.click(micBtn);

      const voiceTaskBtn = view.container.querySelector(
        "button[data-voice-task]",
      ) as HTMLButtonElement | null;
      expect(voiceTaskBtn).not.toBeNull();
      if (!voiceTaskBtn) throw new Error("expected voice stop button");
      expect(voiceTaskBtn.disabled).toBe(false);

      fireEvent.click(voiceTaskBtn);
      expect(onStopBotConversation).toHaveBeenCalledTimes(1);
      expect(onStopBotConversation).toHaveBeenCalledWith("bot-alpha", "conv-A");
      expect(onToggleBotState).not.toHaveBeenCalled();
      expect(voiceTaskBtn.disabled).toBe(true);

      await act(async () => {
        heldStop.resolve(true);
        await heldStop.promise;
      });
      expect(voiceTaskBtn.disabled).toBe(true);
      view.unmount();
    } finally {
      win.SpeechRecognition = prevRecognition;
    }
  });

  const UNSEEN_MODEL = { provider: "unseen-provider", accountId: "acct-9", model: "unseen-1" };

  const VERIFIED_SCOPE = {
    origin: "http://127.0.0.1:4317",
    hostEnvironmentId: "host-1",
    accountScope: "user-1",
    deviceId: "dev-1",
  };

  const reconnectUnverified = () =>
    act(() => {
      useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
      purgePersistedComposerDrafts();
      useConnectionStore.setState({ checkingDrafts: false });
    });

  function mountBotPage() {
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-1", accountScope: "user-1" });
    useBotDraftStore.getState().purgeAll();
    const row = (
      messageId: string,
      seq: number,
      role: "user" | "assistant",
      pending = false,
    ): BotChatMessageRow =>
      makeMessage({
        messageId,
        botId: "bot-dup",
        conversationId: "conv-dup",
        role,
        seq,
        pageSeq: String(seq),
        content: pending ? "" : `본문 ${messageId}`,
        phase: pending ? "pending" : "done",
        isFinal: !pending,
      });
    const server: { rows: BotChatMessageRow[]; hold: Promise<void> | null } = {
      rows: [row("u-0", 1, "user"), row("m-0", 2, "assistant")],
      hold: null,
    };
    const sends: {
      readonly clientMessageId: string;
      readonly modelSelection: unknown;
      readonly reply: PromiseWithResolvers<Response>;
    }[] = [];
    const stopPosts: string[] = [];
    const patches: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const rawUrl =
        typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      const { pathname } = new URL(rawUrl, "http://127.0.0.1");
      const method = (init?.method ?? "GET").toUpperCase();
      if (pathname === "/api/bots" && method === "GET") {
        return jsonResponse({
          bots: [
            {
              botId: "bot-dup",
              slug: "bot-dup",
              displayName: "Dup Bot",
              kind: "specialist",
              role: "테스트",
              soulSha256: "a".repeat(64),
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 1,
              state: "active",
            },
          ],
        });
      }
      if (pathname === "/api/bots/bot-dup/messages" && method === "GET") {
        await server.hold;
        return jsonResponse({
          ok: true,
          botId: "bot-dup",
          conversationId: "conv-dup",
          hasMore: false,
          nextBeforeSeq: null,
          messages: server.rows,
        });
      }
      if (pathname === "/api/bots/bot-dup/messages" && method === "POST") {
        const body = typeof init?.body === "string" ? JSON.parse(init.body) : {};
        const reply = Promise.withResolvers<Response>();
        sends.push({
          clientMessageId: String(body.clientMessageId ?? ""),
          modelSelection: body.modelSelection,
          reply,
        });
        return reply.promise;
      }
      if (pathname === "/api/bots/bot-dup/chat-models") {
        return jsonResponse({ models: [{ ...UNSEEN_MODEL, label: "Unseen One" }] });
      }
      if (method === "PATCH") patches.push(pathname);
      if (pathname === "/api/bots/bot-dup/runs" && method === "POST") {
        return jsonResponse({
          run: {
            runId: "run-1",
            botId: "bot-dup",
            state: "queued",
            prompt: "실패할 질문",
            summary: null,
            createdAt: 1,
            updatedAt: 1,
          },
        });
      }
      if (
        /^\/api\/bots\/bot-dup\/conversations\/[^/]+\/stop$/.test(pathname) &&
        method === "POST"
      ) {
        stopPosts.push(pathname);
        return jsonResponse({ ok: true, botId: "bot-dup", conversationId: "conv-dup" });
      }
      return jsonResponse({ runs: [], blocks: [], rooms: [], packs: [], cards: [], library: [] });
    });
    const view = renderWithClient(<BotsPage routeBotId="bot-dup" />);
    const input = () => screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    const stopBtn = () => screen.getByTestId("bot-run-stop-btn") as HTMLButtonElement;
    const submit = async (text: string) => {
      const before = sends.length;
      fireEvent.change(input(), { target: { value: text } });
      await waitFor(() => {
        expect((screen.getByTestId("bot-run-submit-btn") as HTMLButtonElement).disabled).toBe(
          false,
        );
      });
      fireEvent.click(screen.getByTestId("bot-run-submit-btn"));
      await waitFor(() => {
        expect(sends).toHaveLength(before + 1);
      });
      return sends[before] as (typeof sends)[number];
    };
    const settle = async (send: (typeof sends)[number], reply: Response | Error) => {
      await act(async () => {
        if (reply instanceof Error) send.reply.reject(reply);
        else send.reply.resolve(reply);
        await send.reply.promise.catch(() => null);
        await new Promise((resolve) => setTimeout(resolve, 0));
      });
    };
    const accepted = (user: BotChatMessageRow, assistant: BotChatMessageRow, duplicate = false) =>
      jsonResponse(
        {
          ok: true,
          ...(duplicate ? { duplicate: true } : {}),
          conversationId: assistant.conversationId,
          userMessage: user,
          assistantMessage: assistant,
        },
        duplicate ? 200 : 201,
      );
    const refresh = async (rows: BotChatMessageRow[]) => {
      server.rows = rows;
      act(() => {
        window.dispatchEvent(new Event("focus"));
      });
      await waitFor(() => {
        expect(screen.getByTestId(`bot-chat-msg-${rows.at(-1)?.messageId}`)).toBeTruthy();
      });
    };
    const expectNextAnswerUntouched = async () => {
      const user = row("u-next", 8, "user");
      const answer = row("m-next", 9, "assistant", true);
      const send = await submit("다음 질문");
      server.rows = [...server.rows, user, answer];
      await settle(send, accepted(user, answer));
      await waitFor(() => {
        expect(screen.getByTestId("bot-chat-progress")).toBeTruthy();
      });
      expect(stopPosts).toHaveLength(0);
      expect(stopBtn().disabled).toBe(false);
      fireEvent.click(stopBtn());
      expect(stopPosts).toHaveLength(1);
      expect(stopBtn().disabled).toBe(true);
    };
    return {
      view,
      row,
      server,
      sends,
      stopPosts,
      patches,
      input,
      stopBtn,
      submit,
      settle,
      accepted,
      refresh,
      expectNextAnswerUntouched,
      ready: () => waitFor(() => expect(screen.getByTestId("bot-chat-msg-m-0")).toBeTruthy()),
    };
  }

  const otherConversationReply = {
    ok: true,
    conversationId: "conv-other",
    userMessage: makeMessage({
      messageId: "u-other",
      botId: "bot-dup",
      conversationId: "conv-other",
      role: "user",
    }),
    assistantMessage: makeMessage({
      messageId: "m-other",
      botId: "bot-dup",
      conversationId: "conv-other",
      phase: "pending",
      isFinal: false,
    }),
  };

  it("ends the stop intent on duplicate 200 for a finished attachment retry so the next message stays stoppable", async () => {
    const page = mountBotPage();
    await page.ready();
    fireEvent.change(screen.getByTestId("bot-attach-input"), {
      target: { files: [new File(["hello"], "note.txt", { type: "text/plain" })] },
    });
    const first = await page.submit("첨부 질문");
    const u1 = page.row("u-1", 3, "user");
    const m1 = page.row("m-1", 4, "assistant");
    await page.settle(first, new TypeError("network lost after server commit"));
    await waitFor(() => {
      expect(page.input().value).toBe("첨부 질문");
    });
    await page.refresh([...page.server.rows, u1, m1]);

    const retry = await page.submit("첨부 질문");
    expect(retry.clientMessageId).toBe(first.clientMessageId);
    fireEvent.change(page.input(), { target: { value: "" } });
    expect(page.stopBtn().disabled).toBe(false);
    fireEvent.click(page.stopBtn());
    expect(page.stopBtn().disabled).toBe(true);
    expect(page.stopPosts).toHaveLength(0);

    await page.settle(retry, page.accepted(u1, m1, true));
    expect(useBotConversationStopStore.getState().entries).toEqual({});
    await page.expectNextAnswerUntouched();
    page.view.unmount();
  });

  it.each([
    ["500", () => jsonResponse({ error: "boom" }, 500)],
    ["network loss", () => new TypeError("network lost")],
    ["fallback run", () => jsonResponse({ error: "missing" }, 404)],
    ["unreadable body", () => jsonResponse({ ok: true }, 200)],
    ["another conversation", () => jsonResponse(otherConversationReply, 201)],
  ])("ends the stop intent when the send exits by %s", async (name, reply) => {
    const page = mountBotPage();
    await page.ready();
    const send = await page.submit("실패할 질문");
    fireEvent.click(page.stopBtn());
    expect(page.stopBtn().disabled).toBe(true);
    await page.settle(send, reply());
    await waitFor(() => {
      expect(useBotConversationStopStore.getState().entries).toEqual({});
    });
    expect(page.stopPosts).toHaveLength(0);
    if (name !== "another conversation") await page.expectNextAnswerUntouched();
    page.view.unmount();
  });

  const attachNote = () =>
    fireEvent.change(screen.getByTestId("bot-attach-input"), {
      target: { files: [new File(["hello"], "note.txt", { type: "text/plain" })] },
    });

  it("restores text and attachment without a stop when a stopped send is refused", async () => {
    const page = mountBotPage();
    await page.ready();
    attachNote();
    const refused = await page.submit("거절될 원문");
    expect(page.input().value).toBe("");
    expect(page.input().disabled).toBe(true);
    fireEvent.click(page.stopBtn());
    await page.settle(refused, jsonResponse({ error: { message: "refused by host" } }, 500));

    expect(page.input().value).toBe("거절될 원문");
    expect(page.input().disabled).toBe(false);
    expect(screen.getByText("note.txt")).toBeTruthy();
    expect(screen.getByTestId("bots-dispatch-error").textContent).toBe("refused by host");
    expect(page.stopPosts).toHaveLength(0);
    expect(useBotConversationStopStore.getState().entries).toEqual({});

    const retry = await page.submit("거절될 원문");
    expect(retry.clientMessageId).toBe(refused.clientMessageId);
    const answer = page.row("m-1", 4, "assistant");
    await page.settle(retry, page.accepted(page.row("u-1", 3, "user"), answer));
    expect(page.input().value).toBe("");
    expect(page.input().disabled).toBe(false);
    expect(screen.queryByText("note.txt")).toBeNull();
    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
    expect(page.sends).toHaveLength(2);
    page.view.unmount();
  });

  it("keeps the lock and shows the refusal after leaving, before the conversation has loaded", async () => {
    const page = mountBotPage();
    await page.ready();
    const send = await page.submit("떠난 뒤 거절");
    page.view.unmount();
    const hold = Promise.withResolvers<void>();
    page.server.hold = hold.promise;
    const back = renderWithClient(<BotsPage routeBotId="bot-dup" />);
    await waitFor(() => expect(page.input()).toBeTruthy());
    expect(page.input().disabled).toBe(true);

    await page.settle(send, jsonResponse({ error: { message: "refused by host" } }, 500));
    expect(page.input().disabled).toBe(false);
    expect(page.input().value).toBe("떠난 뒤 거절");
    expect(screen.getByTestId("bots-dispatch-error").textContent).toBe("refused by host");
    expect(page.sends).toHaveLength(1);
    await act(async () => {
      hold.resolve();
      await hold.promise;
    });
    back.unmount();
  });

  it("shows the running send and can stop it after leaving and coming back", async () => {
    const page = mountBotPage();
    page.server.rows = [];
    await waitFor(() => expect(page.input()).toBeTruthy());
    const send = await page.submit("떠난 뒤 멈춤");
    page.view.unmount();
    const hold = Promise.withResolvers<void>();
    page.server.hold = hold.promise;
    const back = renderWithClient(<BotsPage routeBotId="bot-dup" />);
    await waitFor(() => expect(page.input()).toBeTruthy());
    expect(screen.getByTestId("bot-chat-working-card")).toBeTruthy();
    expect(screen.queryByText("Dup Bot와 대화를 시작하세요")).toBeNull();
    expect(screen.queryByTestId("bot-run-stop-btn")).toBeNull();

    page.server.rows = [page.row("u-0", 1, "user"), page.row("m-0", 2, "assistant")];
    await act(async () => {
      hold.resolve();
      await hold.promise;
    });
    await page.ready();
    expect(page.stopBtn().disabled).toBe(false);
    fireEvent.click(page.stopBtn());
    expect(page.stopBtn().disabled).toBe(true);
    expect(page.stopPosts).toHaveLength(0);

    const user = page.row("u-1", 3, "user");
    const answer = page.row("m-1", 4, "assistant", true);
    page.server.rows = [...page.server.rows, user, answer];
    await page.settle(send, page.accepted(user, answer));
    expect(page.stopPosts).toEqual(["/api/bots/bot-dup/conversations/conv-dup/stop"]);
    expect(page.patches).toEqual([]);
    back.unmount();
  });

  it("sends the restored text again with the same model after leaving and coming back", async () => {
    const page = mountBotPage();
    await page.ready();
    const picker = () => {
      const trigger = screen
        .getByTestId("bot-run-form")
        .querySelector<HTMLButtonElement>('.message-role-options button[aria-haspopup="menu"]');
      if (!trigger) throw new Error("expected the model picker");
      return trigger;
    };
    fireEvent.keyDown(picker(), { key: "Enter" });
    fireEvent.click(await screen.findByText("Unseen One"));
    await waitFor(() => expect(picker().textContent).toContain("unseen-1"));
    const first = await page.submit("고른 모델로 전송");
    expect(first.modelSelection).toEqual(UNSEEN_MODEL);
    page.view.unmount();
    const back = renderWithClient(<BotsPage routeBotId="bot-dup" />);
    await page.ready();
    expect(picker().textContent).not.toContain("unseen-1");
    await page.settle(first, new TypeError("network lost after server commit"));
    expect(page.input().value).toBe("고른 모델로 전송");
    expect(picker().textContent).toContain("unseen-1");

    const retry = await page.submit("고른 모델로 전송");
    expect(retry.modelSelection).toEqual(UNSEEN_MODEL);
    expect(retry.clientMessageId).toBe(first.clientMessageId);
    await page.settle(
      retry,
      page.accepted(page.row("u-1", 3, "user"), page.row("m-1", 4, "assistant")),
    );
    expect(picker().textContent).not.toContain("unseen-1");
    back.unmount();
  });

  it.each([
    ["as a new message with the default", false],
    ["as the refused message with its model", true],
  ])("keeps the default picked after a refusal, then sends %s", async (_name, pickAgain) => {
    const page = mountBotPage();
    await page.ready();
    const form = () => screen.getByTestId("bot-run-form");
    const picker = () => {
      const trigger = form().querySelector<HTMLButtonElement>(
        '.message-role-options button[aria-haspopup="menu"]',
      );
      if (!trigger) throw new Error("expected the model picker");
      return trigger;
    };
    const pick = async (label: RegExp) => {
      fireEvent.keyDown(picker(), { key: "Enter" });
      fireEvent.click(await screen.findByRole("menuitem", { name: label }));
    };
    await pick(/Unseen One/);
    const first = await page.submit("모델을 바꿀 글");
    await page.settle(first, new TypeError("network lost"));
    expect(picker().textContent).toContain("unseen-1");
    await pick(/Bot default|봇 기본값/);
    expect(picker().textContent).not.toContain("unseen-1");
    page.view.unmount();

    const back = renderWithClient(<BotsPage routeBotId="bot-dup" />);
    await page.ready();
    expect(page.input().value).toBe("모델을 바꿀 글");
    expect(picker().textContent).not.toContain("unseen-1");
    if (pickAgain) await pick(/Unseen One/);
    const next = await page.submit("모델을 바꿀 글");
    expect(next.modelSelection).toEqual(pickAgain ? UNSEEN_MODEL : undefined);
    expect(next.clientMessageId === first.clientMessageId).toBe(pickAgain);
    await page.settle(next, new TypeError("network lost"));
    back.unmount();
  });

  it.each([
    ["returns to the same device", "dev-1", true],
    ["never reaches another device", "dev-2", false],
  ])("hides a failed send while the user is checked, then it %s", async (_name, deviceId, kept) => {
    const page = mountBotPage();
    act(() => useConnectionStore.setState({ draftScope: VERIFIED_SCOPE }));
    await page.ready();
    const send = await page.submit("확인 전 글");
    await page.settle(send, jsonResponse({ error: { message: "refused by host" } }, 500));
    expect(screen.getByTestId("bots-dispatch-error").textContent).toBe("refused by host");

    act(() => useConnectionStore.setState({ draftScope: null, checkingDrafts: true }));
    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
    expect(page.input().value).toBe("");

    act(() =>
      useConnectionStore.setState({
        draftScope: { ...VERIFIED_SCOPE, deviceId },
        checkingDrafts: false,
      }),
    );
    await page.ready();
    expect(page.input().value).toBe(kept ? "확인 전 글" : "");
    expect(screen.queryByTestId("bots-dispatch-error") !== null).toBe(kept);
    const next = await page.submit("확인 전 글");
    expect(next.clientMessageId === send.clientMessageId).toBe(kept);
    await page.settle(next, new TypeError("network lost"));
    page.view.unmount();
  });

  it.each([
    ["keeps the text and its id", "was never verified", null, true],
    ["drops everything", "can no longer be verified", VERIFIED_SCOPE, false],
  ])("%s when a reconnected device %s", async (_result, _name, draftScope, kept) => {
    const page = mountBotPage();
    act(() => useConnectionStore.setState({ draftScope }));
    await page.ready();
    const send = await page.submit("재연결 전 글");
    await page.settle(send, jsonResponse({ error: { message: "refused by host" } }, 500));
    reconnectUnverified();
    await page.ready();
    expect(page.input().value).toBe(kept ? "재연결 전 글" : "");
    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
    const next = await page.submit("재연결 전 글");
    expect(next.clientMessageId === send.clientMessageId).toBe(kept);
    await page.settle(next, new TypeError("network lost"));
    page.view.unmount();
  });

  it("drops the refusal when the restored text is edited", async () => {
    const page = mountBotPage();
    await page.ready();
    const send = await page.submit("고칠 글");
    await page.settle(send, jsonResponse({ error: { message: "refused by host" } }, 500));
    expect(screen.getByTestId("bots-dispatch-error").textContent).toBe("refused by host");
    fireEvent.change(page.input(), { target: { value: "" } });
    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
    page.view.unmount();
  });

  it("drops a view-only refusal but keeps the text when the device may send again", async () => {
    const page = mountBotPage();
    await page.ready();
    const send = await page.submit("권한 회복 뒤 보낼 글");
    await page.settle(
      send,
      jsonResponse({ error: { code: "readonly_forbidden", message: "Read-only." } }, 403),
    );
    expect(useConnectionStore.getState().viewOnly).toBe(true);
    expect(screen.getByTestId("bots-dispatch-error").textContent).toBe(VIEW_ONLY_CHANGE_REASON);
    act(() => {
      useConnectionStore.setState({ viewOnly: false });
    });
    expect(screen.queryByTestId("bots-dispatch-error")).toBeNull();
    expect(page.input().disabled).toBe(false);
    expect(page.input().value).toBe("권한 회복 뒤 보낼 글");
    page.view.unmount();
  });

  it("reuses the message id for an untouched first message and not for text typed again", async () => {
    const page = mountBotPage();
    const hold = Promise.withResolvers<void>();
    page.server.hold = hold.promise;
    await waitFor(() => expect(page.input()).toBeTruthy());
    const first = await page.submit("계속");
    await page.settle(first, new TypeError("network lost after server commit"));
    hold.resolve();
    await page.ready();

    const retry = await page.submit("계속");
    expect(retry.clientMessageId).toBe(first.clientMessageId);
    await page.settle(retry, new TypeError("network lost again"));
    fireEvent.change(page.input(), { target: { value: "" } });
    const typedAgain = await page.submit("계속");
    expect(typedAgain.clientMessageId).not.toBe(first.clientMessageId);
    await page.settle(typedAgain, new TypeError("network lost"));
    page.view.unmount();
  });

  it.each<[string, () => void, boolean]>([
    [
      "nothing back after the account changed",
      () => {
        act(() => {
          useConnectionStore.setState({ accountScope: "user-2" });
          useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
        });
      },
      false,
    ],
    [
      "nothing back after another device was verified",
      () => {
        act(() =>
          useConnectionStore.setState({ draftScope: { ...VERIFIED_SCOPE, deviceId: "dev-2" } }),
        );
      },
      false,
    ],
    ["the text back after an unverified device reconnected", reconnectUnverified, true],
  ])("gives %s during a send", async (_name, change, kept) => {
    const page = mountBotPage();
    act(() => useConnectionStore.setState({ draftScope: kept ? null : VERIFIED_SCOPE }));
    await page.ready();
    const send = await page.submit("전송 중 원문");
    change();
    await page.ready();
    expect(page.input().disabled).toBe(false);
    await page.settle(send, jsonResponse({ error: { message: "refused by host" } }, 500));
    expect(page.input().value).toBe(kept ? "전송 중 원문" : "");
    expect(screen.queryByTestId("bots-dispatch-error") !== null).toBe(kept);
    fireEvent.change(page.input(), { target: { value: "새로 쓴 글" } });
    expect(page.input().value).toBe("새로 쓴 글");
    page.view.unmount();
  });

  it("does not spend the stop intent on another answer that shows up during the send", async () => {
    const page = mountBotPage();
    await page.ready();
    const send = await page.submit("내 질문");
    fireEvent.click(page.stopBtn());
    const base = page.server.rows;
    const routine = page.row("m-routine", 3, "assistant", true);
    await page.refresh([...base, routine]);
    expect(page.stopPosts).toHaveLength(0);

    const own = page.row("m-own", 5, "assistant", true);
    const user = page.row("u-own", 4, "user");
    page.server.rows = [...base, routine, user, own];
    await page.settle(send, page.accepted(user, own));
    expect(page.stopPosts).toEqual(["/api/bots/bot-dup/conversations/conv-dup/stop"]);
    expect(useBotConversationStopStore.getState().entries["bot-dup\0conv-dup"]).toMatchObject({
      kind: "sent",
      messageId: "m-own",
    });
    page.view.unmount();
  });

  it("keeps the running answer locked when a queued follow-up is accepted", async () => {
    const page = mountBotPage();
    await page.ready();
    const u1 = page.row("u-1", 3, "user");
    const m1 = page.row("m-1", 4, "assistant", true);
    const first = await page.submit("첫 질문");
    page.server.rows = [...page.server.rows, u1, m1];
    await page.settle(first, page.accepted(u1, m1));
    fireEvent.click(page.stopBtn());
    expect(page.stopPosts).toHaveLength(1);

    const u2 = page.row("u-2", 5, "user");
    const m2 = page.row("m-2", 6, "assistant", true);
    const followUp = await page.submit("후속 질문");
    page.server.rows = [...page.server.rows, u2, m2];
    await page.settle(followUp, page.accepted(u2, m2));
    expect(useBotConversationStopStore.getState().entries["bot-dup\0conv-dup"]).toMatchObject({
      kind: "sent",
      messageId: "m-1",
    });
    page.view.unmount();
  });

  it("does not post a stop for a send that ends after the auth epoch changed", async () => {
    const page = mountBotPage();
    await page.ready();
    const send = await page.submit("이전 계정 질문");
    const stop = vi.fn(() => Promise.resolve(true));
    act(() => {
      useComposerDraftAuthEpoch.setState((epoch) => epoch + 1);
    });
    expect(
      useBotConversationStopStore.getState().requestStop("bot-dup", "conv-dup", null, stop),
    ).toBe(true);
    await page.settle(
      send,
      page.accepted(page.row("u-1", 3, "user"), page.row("m-1", 4, "assistant", true)),
    );
    expect(stop).toHaveBeenCalledTimes(0);
    expect(page.stopPosts).toHaveLength(0);
    expect(useBotConversationStopStore.getState().entries).toEqual({});
    page.view.unmount();
  });
});
