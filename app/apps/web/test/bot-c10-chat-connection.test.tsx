import type { UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotC10PersonaPanel } from "@/components/bots/bot-c10-persona-panel";
import {
  recordBotChatProgress,
  recordBotChatTerminal,
  resetBotChatProgressStore,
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
  useConnectionStore.setState({ socket: "connecting", auth: "unknown", seq: 0 });
});

describe("C10 1:1 bot chat instructions, tone, live progress, and speaker separation", () => {
  it("edits per-bot role, bot-only instructions, and tone separately from global user instructions and surfaces 403/offline errors without faking success", async () => {
    const requests: Array<{ method: string; path: string; body: unknown }> = [];
    let currentTone: {
      fileName: string;
      content: string;
      sha256: string;
      bytes: number;
      updatedAt: number;
    } | null = null;
    let rejectNextTone = false;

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
        if (rejectNextTone) {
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
        const p = body as { role?: string; instructionsMd?: string | null };
        return jsonResponse({
          ok: true,
          bot: {
            botId: "bot-alpha",
            role: p.role,
            instructionsMd: p.instructionsMd ?? null,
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
    );

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));

    const scopeNotice = await screen.findByTestId("bot-c10-user-instructions-scope");
    expect(scopeNotice.textContent).toContain("INSTRUCTIONS.md");
    expect(scopeNotice.textContent).toContain("이 봇 전용");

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

    rejectNextTone = true;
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
    });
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
    standalone.unmount();
  });

  it("preserves live bot.chat.progress across unmount/remount before first reply, never advances seq on ephemeral progress, and drops late heartbeats after terminal phase", async () => {
    const client = createMockClient();
    let wsListener: ((msg: UiServerMessage) => void) | null = null;
    vi.spyOn(client, "subscribe").mockImplementation((_fromSeq, listener) => {
      wsListener = listener;
      return () => {
        wsListener = null;
      };
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(client, queryClient);

    try {
      await waitFor(() => {
        expect(wsListener).not.toBeNull();
      });
      const initialSeq = useConnectionStore.getState().seq;

      const view = renderWithClient(
        <BotWorkspace
          bots={[makeBot("bot-alpha", "Alpha Bot")]}
          selectedBotId="bot-alpha"
          rooms={[]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={() => {}}
          botMessages={[]}
        />,
      );

      view.unmount();

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: initialSeq + 50,
              sessionId: null,
              type: "bot.chat.progress",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-1",
                messageId: "msg-first",
                phase: "pass1",
                label: "Alpha Bot · 1단계: 4항목 분석 및 프롬프트 심화 중…",
                heartbeat: false,
                hasOutput: false,
              },
              ts: "2026-12-13T09:10:00.000Z",
            },
            {
              seq: initialSeq + 50,
              sessionId: null,
              type: "bot.chat.progress",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-1",
                messageId: "msg-first",
                phase: "pass2",
                label: "Alpha Bot · 2단계: 재작성된 프롬프트 자동 실행 중…",
                heartbeat: true,
                hasOutput: true,
              },
              ts: "2026-12-13T09:10:08.000Z",
            },
          ],
        });
      });

      expect(useConnectionStore.getState().seq).toBe(initialSeq);

      const returned = renderWithClient(
        <BotWorkspace
          bots={[makeBot("bot-alpha", "Alpha Bot")]}
          selectedBotId="bot-alpha"
          rooms={[]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={() => {}}
          botMessages={[]}
        />,
      );

      const progressEl = screen.getByTestId("bot-chat-progress");
      expect(progressEl.getAttribute("data-progress-phase")).toBe("pass2");
      expect(progressEl.textContent).toContain("2단계: 재작성된 프롬프트 자동 실행 중…");

      act(() => {
        wsListener?.({
          type: "events",
          events: [
            {
              seq: initialSeq + 1,
              sessionId: null,
              type: "bot.chat.message",
              payload: {
                botId: "bot-alpha",
                conversationId: "conv-1",
                messageId: "msg-first",
                phase: "done",
                isFinal: true,
                contentRevision: 2,
              },
              ts: "2026-12-13T09:10:15.000Z",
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
            conversationId: "conv-1",
            messageId: "msg-first",
            phase: "pass2",
            label: "늦게 도착한 하트비트",
            heartbeat: true,
            hasOutput: false,
          },
          ts: "2026-12-13T09:10:20.000Z",
        });
      });
      expect(screen.queryByTestId("bot-chat-progress")).toBeNull();
      returned.unmount();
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

    recordBotChatTerminal("bot-alpha", "msg-first");
  });
});
