import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { BotCardItem } from "@/components/bots/bot-cards";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { normalizeServerGenUiBlock } from "@/components/ui/genui";
import { dispatchBotEvent } from "@/lib/realtime";
import { BotsPage } from "@/routes/bots";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const FORBIDDEN_PRIMARY_COPY_RE =
  /\b(?:run\.done|L0|L1|L2|L3|CodeDen|no_git_sha|SOUL\s+SHA-256|Inert|Orchestrator|PM)\b|\baf\b|단일 코어 원장|\b(?:orca|rakazo|hermes|openclaw|nanoclaw|goose|paseo)\b/i;

function stripDiagnosticsText(root: HTMLElement): string {
  const clone = root.cloneNode(true) as HTMLElement;
  for (const el of Array.from(clone.querySelectorAll('[data-diagnostics-drawer="true"]'))) {
    el.remove();
  }
  return clone.textContent ?? "";
}

function makeBot(overrides?: Partial<BotRosterItem>): BotRosterItem {
  return {
    botId: "bot-conv-1",
    name: "리서치 봇",
    role: "자료 조사와 요약을 담당합니다",
    originTemplateId: "research_watch",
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
    usageSummary: { tokens24h: 1200, costUsd24h: 0.03 },
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  act(() => {
    useLocaleStore.getState().setLanguage("en");
  });
});

describe("ADR-0005 Unified 4-Noun IA, Conversational Bot Chat & GenUI Alignment", () => {
  it("supports 0-click focus, Enter-to-send, Shift+Enter newline, non-blocking inline approvals, Markdown replies, and GenUI schema alignment", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const onRunBot = vi.fn();
    const onSubmitGenUiForm = vi.fn();

    const pendingApproval: BotCardItem = {
      cardId: "card-nonblock",
      approvalId: "appr-nonblock",
      kind: "approval",
      botId: "bot-conv-1",
      botName: "리서치 봇",
      runId: "run-1",
      descriptor: { tool: "send:slack", actionClass: "send", target: "#general" },
      payloadSha256: "a".repeat(64),
      policyEpoch: 1,
      expiresAt: "2026-12-01T00:00:00Z",
      actions: [{ id: "a1", action: "approve", label: "승인", variant: "primary" }],
      source: "bot_approval",
    };

    const serverProgressBlock = normalizeServerGenUiBlock(
      {
        blockId: "blk-progress-1",
        kind: "progress_group",
        title: "진행 상태",
        progress: [{ label: "테스트 실행", fraction: 0.75, status: "running" }],
      },
      "blk-progress-1",
    );
    expect(serverProgressBlock.kind).toBe("progress_group");
    if (serverProgressBlock.kind === "progress_group" && "items" in serverProgressBlock) {
      expect(serverProgressBlock.items?.[0]?.percent).toBe(75);
    }

    const serverChoiceBlock = normalizeServerGenUiBlock(
      {
        blockId: "blk-choice-1",
        kind: "choice_list",
        title: "옵션 선택",
        options: [{ id: "opt-a", title: "옵션 A", subtitle: "추천" }],
      },
      "blk-choice-1",
    );
    expect(serverChoiceBlock.kind).toBe("choice_list");
    if (serverChoiceBlock.kind === "choice_list" && "items" in serverChoiceBlock) {
      expect(serverChoiceBlock.items?.[0]).toEqual({
        id: "opt-a",
        label: "옵션 A",
        detail: "추천",
      });
    }

    const { container } = renderWithClient(
      <BotWorkspace
        bots={[makeBot()]}
        rooms={[]}
        needsYouCards={[pendingApproval]}
        studios={[]}
        afProjects={[]}
        botRuns={[
          {
            runId: "run-md-1",
            botId: "bot-conv-1",
            state: "done",
            prompt: "요약해줘",
            summary: "**핵심 요약**이 준비되었습니다.",
            createdAt: 1000,
            updatedAt: 2000,
          },
        ]}
        genUiBlocks={[
          {
            blockId: "blk-form-1",
            messageId: "msg-form-1",
            runId: "run-md-1",
            activityType: "GENUI_FORM",
            status: "open",
            content: {
              blockId: "blk-form-1",
              kind: "form",
              title: "배포 확인",
              submitLabel: "제출",
              fields: [{ id: "target_env", label: "대상 환경", defaultValue: "staging" }],
            },
            createdAt: 1500,
            updatedAt: 1500,
          },
        ]}
        onDispatchTicket={() => {}}
        onRunBot={onRunBot}
        onSubmitGenUiForm={onSubmitGenUiForm}
      />,
    );

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    expect(document.activeElement).toBe(promptInput);
    expect(promptInput.disabled).toBe(false);
    expect(screen.queryByTestId("bot-run-project-select")).toBeNull();
    expect(screen.queryByTestId("bot-inspector")).toBeNull();
    expect(screen.getByTestId("bot-inline-approvals")).toBeTruthy();

    expect(screen.getByText("핵심 요약").getAttribute("data-streamdown")).toBe("strong");
    const activityStrip = screen.getByTestId("bot-run-activity-run-md-1") as HTMLDetailsElement;
    expect(activityStrip.open).toBe(false);

    fireEvent.change(promptInput, { target: { value: "줄바꿈 테스트" } });
    fireEvent.keyDown(promptInput, { key: "Enter", shiftKey: true });
    expect(onRunBot).not.toHaveBeenCalled();

    fireEvent.keyDown(promptInput, { key: "Enter" });
    expect(onRunBot).toHaveBeenCalledWith("bot-conv-1", "줄바꿈 테스트");

    const genuiMount = screen.getByTestId("bot-genui-mount");
    expect(genuiMount.textContent).toContain("배포 확인");
    fireEvent.click(within(genuiMount).getByRole("button", { name: "제출" }));
    await waitFor(() => {
      expect(onSubmitGenUiForm).toHaveBeenCalledWith("bot-conv-1", "blk-form-1", {
        target_env: "staging",
      });
    });

    expect(stripDiagnosticsText(container)).not.toMatch(FORBIDDEN_PRIMARY_COPY_RE);
  });

  it("wires BotsPage live persistent chat, WS bot.chat.delta/done streaming, and inline approval execute", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });

    const calls: Array<{ method: string; path: string; body?: unknown }> = [];
    const messages: Array<Record<string, unknown>> = [
      {
        messageId: "msg-hist-1",
        conversationId: "conv-live-1",
        botId: "bot-conv-1",
        seq: 1,
        role: "user",
        content: "이전 대화 기억해?",
        createdAt: 1000,
      },
      {
        messageId: "msg-hist-2",
        conversationId: "conv-live-1",
        botId: "bot-conv-1",
        seq: 2,
        role: "assistant",
        content: "네, 이전 대화를 기억하고 있습니다.",
        statusCode: "completed",
        toolEvents: [{ tool: "list_registered_projects", status: "allowed", summary: "1 project" }],
        createdAt: 2000,
      },
    ];

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const path = new URL(String(input), "http://127.0.0.1:4317").pathname;
      const method = init?.method ?? "GET";
      const body = typeof init?.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      calls.push({ method, path, body });

      const json = (payload: unknown, status = 200) =>
        new Response(JSON.stringify(payload), {
          status,
          headers: { "content-type": "application/json" },
        });

      if (method === "GET" && path === "/api/bots/status") {
        return json({ estop: false, estopEpoch: 1, runDriverRunning: true, classBEnabled: true });
      }
      if (method === "GET" && path === "/api/bots") {
        return json({
          bots: [
            {
              botId: "bot-conv-1",
              slug: "research-bot",
              displayName: "리서치 봇",
              kind: "specialist",
              role: "자료 조사",
              soulSha256: "a".repeat(64),
              autonomyLevel: 1,
              execTier: 1,
              policyEpoch: 2,
              state: "active",
            },
          ],
        });
      }
      if (method === "GET" && path === "/api/bots/approvals") {
        return json({
          cards: [
            {
              cardId: "card-exec-1",
              approvalId: "appr-exec-1",
              kind: "approval",
              botId: "bot-conv-1",
              botName: "리서치 봇",
              runId: "run-1",
              descriptor: { tool: "mail.send", actionClass: "send", target: "team@example.com" },
              payloadSha256: "b".repeat(64),
              policyEpoch: 2,
              expiresAt: "2026-12-01T00:00:00Z",
              actions: [{ id: "a1", action: "approve", label: "승인", variant: "primary" }],
              source: "bot_approval",
            },
          ],
        });
      }
      if (method === "GET" && path === "/api/bots/bot-conv-1/messages") {
        return json({
          ok: true,
          conversation: { conversationId: "conv-live-1", botId: "bot-conv-1" },
          conversationId: "conv-live-1",
          botId: "bot-conv-1",
          messages,
        });
      }
      if (method === "POST" && path === "/api/bots/bot-conv-1/messages") {
        const reqBody = body as {
          content?: string;
          conversationId?: string;
          clientMessageId?: string;
        };
        const userMessage = {
          messageId: "msg-live-3",
          conversationId: reqBody.conversationId ?? "conv-live-1",
          botId: "bot-conv-1",
          seq: 3,
          role: "user",
          content: reqBody.content ?? "",
          clientMessageId: reqBody.clientMessageId ?? null,
          createdAt: 3000,
        };
        const assistantMessage = {
          messageId: "msg-live-4",
          conversationId: reqBody.conversationId ?? "conv-live-1",
          botId: "bot-conv-1",
          seq: 4,
          role: "assistant",
          content: "실시간 대화 응답이 저장되었습니다.",
          statusCode: "completed",
          createdAt: 3100,
        };
        messages.push(userMessage, assistantMessage);
        return json(
          {
            ok: true,
            conversationId: "conv-live-1",
            duplicate: false,
            deduplicated: false,
            userMessage,
            assistantMessage,
            statusCode: "completed",
            reasonCode: null,
          },
          201,
        );
      }
      if (method === "POST" && path === "/api/bots/bot-conv-1/approvals/appr-exec-1/execute") {
        return json({ ok: true, actionId: "act-exec-1", status: "executed" });
      }
      return json({ runs: [], blocks: [], rooms: [], packs: [], library: [] });
    });

    renderWithClient(<BotsPage routeBotId="bot-conv-1" />);

    await waitFor(() => {
      expect(screen.getByTestId("bot-chat-msg-msg-hist-2").textContent).toContain(
        "네, 이전 대화를 기억하고 있습니다.",
      );
      expect(screen.getByTestId("bot-chat-tools-msg-hist-2")).toBeTruthy();
    });

    act(() => {
      dispatchBotEvent({
        type: "bot.chat.delta",
        payload: {
          botId: "bot-conv-1",
          conversationId: "conv-live-1",
          messageId: "msg-stream-1",
          seq: 1,
          delta: "실시간 ",
        },
        ts: "2026-11-26T00:00:01.000Z",
      });
      dispatchBotEvent({
        type: "bot.chat.delta",
        payload: {
          botId: "bot-conv-1",
          conversationId: "conv-live-1",
          messageId: "msg-stream-1",
          seq: 2,
          delta: "스트리밍 중",
        },
        ts: "2026-11-26T00:00:02.000Z",
      });
    });

    expect(screen.getByTestId("bot-chat-streaming").textContent).toContain("실시간 스트리밍 중");

    act(() => {
      dispatchBotEvent({
        type: "bot.chat.done",
        payload: {
          botId: "bot-conv-1",
          conversationId: "conv-live-1",
          messageId: "msg-stream-1",
          seq: 5,
          role: "assistant",
          content: "실시간 스트리밍 완료",
          statusCode: "completed",
        },
        ts: "2026-11-26T00:00:03.000Z",
      });
    });

    await waitFor(() => {
      expect(screen.queryByTestId("bot-chat-streaming")).toBeNull();
      expect(screen.getByTestId("bot-chat-msg-msg-stream-1").textContent).toContain(
        "실시간 스트리밍 완료",
      );
    });

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    fireEvent.change(promptInput, { target: { value: "두 번째 질문입니다" } });
    fireEvent.keyDown(promptInput, { key: "Enter" });

    await waitFor(() => {
      const postCall = calls.find(
        (c) => c.method === "POST" && c.path === "/api/bots/bot-conv-1/messages",
      );
      expect(postCall).toBeTruthy();
      expect((postCall?.body as { content?: string })?.content).toBe("두 번째 질문입니다");
      expect((postCall?.body as { clientMessageId?: string })?.clientMessageId).toBeTruthy();
      expect(screen.getByTestId("bot-chat-msg-msg-live-4").textContent).toContain(
        "실시간 대화 응답이 저장되었습니다.",
      );
    });

    const card = screen.getByTestId("bot-card-card-exec-1");
    fireEvent.click(within(card).getByRole("button", { name: "승인" }));
    await waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "POST" &&
            c.path === "/api/bots/bot-conv-1/approvals/appr-exec-1/execute" &&
            (c.body as { expectedPolicyEpoch?: number })?.expectedPolicyEpoch === 2,
        ),
      ).toBe(true);
    });
  });
});
