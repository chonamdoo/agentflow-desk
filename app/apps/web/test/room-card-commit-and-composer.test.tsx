import {
  act,
  cleanup,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
  compareRoomMessages,
  formatRoomDurationKo,
  mergeRoomMessages,
  parseRoomOwnerCardOptions,
  reconcileRoomReplyTarget,
  resolveRoomWorkspaceLabel,
} from "@/components/bots/bot-workspace";
import {
  BOT_MESSAGE_SEND_TIMEOUT_MS,
  checkRoomDelivery,
  commitRoomCard,
  fetchBotRoomDetail,
  normalizeRoomMessageRow,
  postBotRoomMessage,
  postStopBotRoom,
} from "@/components/bots/bots-api";
import { RoomExecutionHoldNotice } from "@/components/bots/room-execution-hold";
import * as roomOutboxModule from "@/components/bots/room-outbox";
import { useRoomOutbox } from "@/components/bots/use-room-outbox";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { getNewSessionDraft, useNewSessionStore } from "@/stores/new-session";

const SAMPLE_BOTS: BotRosterItem[] = [
  {
    botId: "bot-research",
    name: "리서치 봇",
    role: "research",
    isPrimary: true,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-research",
    modelLabel: "gpt-5",
    harnessLabel: "default",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  },
  {
    botId: "bot-architect",
    name: "아주긴한글이름을가진설계아키텍트봇",
    role: "architect",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-architect",
    modelLabel: "gpt-5",
    harnessLabel: "default",
    ephemeralSessions: [],
    computerState: "idle",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  },
];

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

beforeEach(() => {
  useLocaleStore.setState({ language: "en" });
  useComposerStore.setState({ drafts: {}, options: {}, focusToken: 0 });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

afterEach(() => {
  cleanup();
  useLocaleStore.setState(useLocaleStore.getInitialState());
  vi.restoreAllMocks();
});

describe("Group Room API clients (commitRoomCard, postBotRoomMessage, fetchBotRoomDetail)", () => {
  it("calls commit endpoint with URL-encoded IDs and parses delegated afRunId + prefill", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      jsonResponse({
        ok: true,
        card: {
          cardId: "card/1",
          kind: "action_proposal",
          roomId: "room 1",
          chainId: "chain-1",
          reason: "새 브랜치 코딩 시작",
          status: "committed",
          committedAction: "start_coding_new_branch",
          committedRef: "af:run-8842",
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
        execution: {
          actionKind: "start_coding_new_branch",
          delegated: true,
          afRunId: "run-8842",
          message: "af 코딩 작업을 시작했습니다.",
          prefill: {
            projectId: "proj-1",
            branchName: "feat/room-ux",
            task: "그룹 룸 카드 실행 연결",
            defaultBranch: "main",
          },
        },
      }),
    );

    const res = await commitRoomCard("room 1", "card/1", {
      actionKind: "start_coding_new_branch",
      optionId: "opt-code",
      params: { projectId: "proj-1" },
    });

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0] ?? [];
    expect(String(url)).toContain("/api/bots/rooms/room%201/cards/card%2F1/commit");
    expect(init?.method).toBe("POST");
    expect(JSON.parse(String(init?.body))).toEqual({
      actionKind: "start_coding_new_branch",
      optionId: "opt-code",
      params: { projectId: "proj-1" },
    });
    expect(res.ok).toBe(true);
    if (res.ok) {
      expect(res.delegated).toBe(true);
      expect(res.afRunId).toBe("run-8842");
      expect(res.committedAction).toBe("start_coding_new_branch");
      expect(res.prefill?.branchName).toBe("feat/room-ux");
      expect(res.prefill?.task).toBe("그룹 룸 카드 실행 연결");
      expect(res.message).toBe("af 코딩 작업을 시작했습니다.");
    }
  });

  it("handles idempotent HTTP 409 card_already_settled and rejects other 409/410 errors cleanly", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "card_already_settled",
              message: "Action proposal card has already been settled",
            },
          },
          409,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "room_not_active",
              message: "Room is halted",
            },
          },
          409,
        ),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "card_expired",
              message: "Action proposal card has expired",
            },
          },
          410,
        ),
      );

    const settledRes = await commitRoomCard("room-1", "card-settled", {
      actionKind: "save_research_artifact",
    });
    expect(settledRes.ok).toBe(true);
    if (settledRes.ok) {
      expect(settledRes.alreadySettled).toBe(true);
      expect(settledRes.status).toBe("already_settled");
    }

    const otherConflict = await commitRoomCard("room-1", "card-halted", {
      actionKind: "save_research_artifact",
    });
    expect(otherConflict.ok).toBe(false);
    if (!otherConflict.ok) {
      expect(otherConflict.statusCode).toBe(409);
      expect(otherConflict.code).toBe("room_not_active");
    }

    const expiredRes = await commitRoomCard("room-1", "card-expired", {
      actionKind: "save_research_artifact",
    });
    expect(expiredRes.ok).toBe(false);
    if (!expiredRes.ok) {
      expect(expiredRes.statusCode).toBe(410);
      expect(expiredRes.code).toBe("card_expired");
    }
  });

  it("sends replyTarget bot, all, and omitted auto modes in postBotRoomMessage", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m1", content: "hi" } }),
      )
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m2", content: "all" } }),
      )
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m3", content: "auto" } }),
      );

    await postBotRoomMessage("room-alpha", {
      clientMessageId: "intent-bot",
      content: "설계 확인",
      replyTarget: { mode: "bot", botId: "bot-architect" },
    });
    await postBotRoomMessage("room-alpha", {
      clientMessageId: "intent-all",
      content: "모두 의견 주세요",
      replyTarget: { mode: "all" },
    });
    await postBotRoomMessage("room-alpha", {
      clientMessageId: "intent-auto",
      content: "자동 라우팅",
    });

    expect(JSON.parse(String(fetchSpy.mock.calls[0]?.[1]?.body))).toEqual({
      clientMessageId: "intent-bot",
      content: "설계 확인",
      sendMode: "steer",
      replyTarget: { mode: "bot", botId: "bot-architect" },
    });
    expect(JSON.parse(String(fetchSpy.mock.calls[1]?.[1]?.body))).toEqual({
      clientMessageId: "intent-all",
      content: "모두 의견 주세요",
      sendMode: "steer",
      replyTarget: { mode: "all" },
    });
    expect(JSON.parse(String(fetchSpy.mock.calls[2]?.[1]?.body))).toEqual({
      clientMessageId: "intent-auto",
      content: "자동 라우팅",
      sendMode: "steer",
    });
  });

  it("treats an empty 200 room send body as uncertain delivery and preserves 409 launchState", async () => {
    vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(jsonResponse({ ok: true }))
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "room_queue_launch_uncertain",
              message: "launch uncertain",
              state: "unknown",
            },
            state: "unknown",
            launchState: "unknown",
          },
          409,
        ),
      );

    expect(
      await postBotRoomMessage("room-alpha", {
        clientMessageId: "intent-empty-200",
        roomSendScope: "a".repeat(64),
        content: "확인 불가 응답",
      }),
    ).toEqual({
      ok: false,
      error: "전송 결과를 확인하지 못했어요.",
    });

    expect(
      await postBotRoomMessage("room-alpha", {
        clientMessageId: "intent-unknown-409",
        roomSendScope: "a".repeat(64),
        content: "결과 불명",
      }),
    ).toEqual({
      ok: false,
      error: "launch uncertain",
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown",
    });
  });

  it("forwards optional attachments in postBotRoomMessage JSON body", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        jsonResponse({ ok: true, message: { messageId: "m-att", content: "첨부 확인" } }),
      );

    await postBotRoomMessage("room-att", {
      clientMessageId: "intent-file",
      content: "첨부 확인",
      replyTarget: { mode: "bot", botId: "bot-research" },
      attachments: [
        {
          type: "file",
          name: "spec.md",
          path: "spec.md",
          mediaType: "text/markdown",
          source: { type: "base64", data: "IyBTcGVj" },
        },
      ],
    });

    expect(JSON.parse(String(fetchSpy.mock.calls[0]?.[1]?.body))).toEqual({
      clientMessageId: "intent-file",
      content: "첨부 확인",
      sendMode: "steer",
      replyTarget: { mode: "bot", botId: "bot-research" },
      attachments: [
        {
          type: "file",
          name: "spec.md",
          path: "spec.md",
          mediaType: "text/markdown",
          source: { type: "base64", data: "IyBTcGVj" },
        },
      ],
    });
  });

  it("hydrates workspacePath, workspaceLabel, and message durationMs via fetchBotRoomDetail", async () => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      jsonResponse({
        roomId: "room-detail-1",
        name: "제품 기획 방",
        memberCount: 2,
        members: ["bot-research", "bot-architect"],
        activeChainStatus: "idle",
        workspacePath: "/tmp/af-workspaces/rooms/room-detail-1",
        workspaceLabel: "테스트",
        messages: [
          {
            messageId: "rm-1",
            roomId: "room-detail-1",
            senderRole: "assistant",
            senderBotId: "bot-research",
            content: "조사 완료했습니다.",
            durationMs: 3200,
            seqOrder: 1,
          },
          {
            messageId: "rm-2",
            roomId: "room-detail-1",
            senderRole: "assistant",
            senderBotId: "bot-architect",
            content: "설계안입니다.",
            elapsedMs: 5400,
            seqOrder: 2,
          },
        ],
      }),
    );

    const detail = await fetchBotRoomDetail("room-detail-1");
    expect(detail).not.toBeNull();
    expect(detail?.workspacePath).toBe("/tmp/af-workspaces/rooms/room-detail-1");
    expect(detail?.workspaceLabel).toBe("테스트");
    expect(detail?.messages?.[0]?.durationMs).toBe(3200);
    expect(detail?.messages?.[1]?.durationMs).toBe(5400);
  });

  it("posts room stop to /api/bots/rooms/:roomId/stop and parses stopped room or API error", async () => {
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(
        jsonResponse({
          room: {
            roomId: "room stop/1",
            name: "중단 방",
            memberCount: 2,
            members: ["bot-research", "bot-architect"],
            activeChainStatus: "idle",
            state: "IDLE",
          },
        }),
      )
      .mockResolvedValueOnce(
        jsonResponse(
          {
            error: {
              code: "room_not_found",
              message: "그룹 방을 찾을 수 없습니다.",
            },
          },
          404,
        ),
      );

    const okRes = await postStopBotRoom("room stop/1");
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0] ?? [];
    expect(String(url)).toContain("/api/bots/rooms/room%20stop%2F1/stop");
    expect(init?.method).toBe("POST");
    expect(okRes.ok).toBe(true);
    if (okRes.ok) {
      expect(okRes.room?.roomId).toBe("room stop/1");
      expect(okRes.room?.activeChainStatus).toBe("idle");
    }

    const errRes = await postStopBotRoom("room-missing");
    expect(errRes.ok).toBe(false);
    if (!errRes.ok) {
      expect(errRes.statusCode).toBe(404);
      expect(errRes.code).toBe("room_not_found");
    }
  });
});

describe("Group Room Proposal Card Commits & Composer UX in BotWorkspace", () => {
  it("parses optionsJson, formats durations, and resolves workspace labels accurately", () => {
    const parsed = parseRoomOwnerCardOptions({
      optionsJson: JSON.stringify([
        {
          optionId: "o1",
          actionKind: "continue_with_bot",
          label: "설계 봇과 이어가기",
          params: { botId: "bot-architect" },
        },
        { optionId: "o2", actionKind: "dismiss", label: "나중에" },
      ]),
    });
    expect(parsed).toHaveLength(2);
    expect(parsed[0]?.actionKind).toBe("continue_with_bot");
    expect(formatRoomDurationKo(2600)).toBe("3s 작업 완료");
    expect(formatRoomDurationKo(null)).toBeNull();
    expect(resolveRoomWorkspaceLabel({ workspaceLabel: "테스트", workspacePath: "/a/b/c" })).toBe(
      "테스트",
    );
    expect(
      resolveRoomWorkspaceLabel({ workspaceLabel: null, workspacePath: "/work/rooms/room-xyz" }),
    ).toBe("room-xyz");
    expect(resolveRoomWorkspaceLabel({ workspaceLabel: null, workspacePath: null })).toBeNull();
  });

  it("commits continue_with_bot card, switches to target 1:1 bot, and prefills prompt", async () => {
    const onSelectBot = vi.fn();
    const onSelectRoom = vi.fn();
    const onRefreshRoom = vi.fn();
    const onCommitRoomCard = vi.fn().mockResolvedValue({
      ok: true,
      status: "committed",
      committedAction: "continue_with_bot",
      committedRef: "bot:bot-architect",
      delegated: false,
      afRunId: null,
      artifactPath: null,
      previewPath: null,
      message: null,
      prefill: {
        botId: "bot-architect",
        prompt: "아키텍처 스펙 초안을 작성해 주세요.",
      },
      card: null,
      room: null,
    });

    const room: BotRoomSummary = {
      roomId: "room-handoff",
      name: "아키텍처 논의",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      ownerCards: [
        {
          cardId: "card-bot-1",
          kind: "action_proposal",
          roomId: "room-handoff",
          chainId: "chain-1",
          reason: "설계 봇과 1:1로 이어가기",
          prompt: "세부 설계를 진행할까요?",
          status: "pending",
          optionsJson: JSON.stringify([
            {
              optionId: "opt-continue",
              actionKind: "continue_with_bot",
              label: "설계 봇 1:1로 이어가기",
              params: { botId: "bot-architect" },
            },
          ]),
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
      ],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-handoff"
          onSelectBot={onSelectBot}
          onSelectRoom={onSelectRoom}
          onRefreshRoom={onRefreshRoom}
          onCommitRoomCard={onCommitRoomCard}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const commitBtn = screen.getByTestId("room-owner-card-commit-card-bot-1-opt-continue");
    fireEvent.click(commitBtn);

    await waitFor(() => {
      expect(onCommitRoomCard).toHaveBeenCalledWith("room-handoff", "card-bot-1", {
        actionKind: "continue_with_bot",
        optionId: "opt-continue",
        params: { botId: "bot-architect" },
      });
    });
    expect(onSelectBot).toHaveBeenCalledWith("bot-architect");
    expect(onSelectRoom).toHaveBeenCalledWith(null);
    expect(onRefreshRoom).toHaveBeenCalledWith("room-handoff");
  });

  it("handles start_coding_new_branch delegated afRunId and prefill fallback cleanly", async () => {
    const onCommitRoomCard = vi
      .fn()
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "start_coding_new_branch",
        committedRef: "af:run-771",
        delegated: true,
        afRunId: "run-771",
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: null,
        card: null,
        room: null,
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "start_coding_new_branch",
        committedRef: "session_start:proj-1:feat/cards",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          projectId: "proj-1",
          branchName: "feat/cards",
          task: "카드 커밋 UI 연결",
          defaultBranch: "main",
        },
        card: null,
        room: null,
      });

    const room: BotRoomSummary = {
      roomId: "room-code",
      name: "개발 회의",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      ownerCards: [
        {
          cardId: "card-af-1",
          kind: "action_proposal",
          roomId: "room-code",
          chainId: "chain-1",
          reason: "af 위임 실행",
          status: "pending",
          optionsJson: JSON.stringify([
            {
              optionId: "opt-af",
              actionKind: "start_coding_new_branch",
              label: "새 브랜치로 코딩 시작",
            },
          ]),
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
        {
          cardId: "card-prefill-2",
          kind: "action_proposal",
          roomId: "room-code",
          chainId: "chain-1",
          reason: "세션 프리필 실행",
          status: "pending",
          optionsJson: JSON.stringify([
            {
              optionId: "opt-prefill",
              actionKind: "start_coding_new_branch",
              label: "새 브랜치 초안 열기",
            },
          ]),
          createdAt: 1_700_000_000_100,
          seqOrder: 2,
        },
      ],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[
            {
              id: "proj-1",
              name: "agentflow-desk",
              kind: "af_project",
              categoryLabel: "/repo",
              updatedAt: "",
            },
          ]}
          selectedRoomId="room-code"
          onCommitRoomCard={onCommitRoomCard}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-af-1-opt-af"));
    const afFeedback = await screen.findByTestId("room-owner-card-feedback-card-af-1");
    expect(afFeedback.textContent).toContain("run-771");

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-prefill-2-opt-prefill"));
    await waitFor(() => {
      const draft = useComposerStore.getState().drafts[newSessionDraftKey("proj-1")];
      expect(draft?.text).toContain("feat/cards");
      expect(draft?.text).toContain("카드 커밋 UI 연결");
      expect(getNewSessionDraft(useNewSessionStore.getState(), "proj-1").workKey).toBe(
        "feat/cards",
      );
    });
  });

  it("handles save_research_artifact, dismiss, and commit error feedback", async () => {
    const onRefreshRoom = vi.fn();
    const onCommitRoomCard = vi
      .fn()
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "save_research_artifact",
        committedRef: "rooms/r1/artifacts/report.md",
        delegated: false,
        afRunId: null,
        artifactPath: "rooms/r1/artifacts/report.md",
        previewPath: null,
        message: null,
        prefill: null,
        card: null,
        room: null,
      })
      .mockResolvedValueOnce({
        ok: false,
        error: "저장소 쓰기 실패",
        statusCode: 500,
      });

    const room: BotRoomSummary = {
      roomId: "room-artifacts",
      name: "리서치 룸",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      ownerCards: [
        {
          cardId: "card-save",
          kind: "action_proposal",
          roomId: "room-artifacts",
          chainId: "c1",
          reason: "리서치 문서 저장",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "opt-save", actionKind: "save_research_artifact", label: "문서 저장" },
          ]),
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
        {
          cardId: "card-err",
          kind: "action_proposal",
          roomId: "room-artifacts",
          chainId: "c1",
          reason: "프리뷰 생성",
          status: "pending",
          optionsJson: JSON.stringify([
            {
              optionId: "opt-wire",
              actionKind: "generate_wireframe_preview",
              label: "프리뷰 생성",
            },
          ]),
          createdAt: 1_700_000_000_100,
          seqOrder: 2,
        },
      ],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-artifacts"
          onRefreshRoom={onRefreshRoom}
          onCommitRoomCard={onCommitRoomCard}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-save-opt-save"));
    const saveFeedback = await screen.findByTestId("room-owner-card-feedback-card-save");
    expect(saveFeedback.textContent).toContain("rooms/r1/artifacts/report.md");
    expect(onRefreshRoom).toHaveBeenCalledWith("room-artifacts");

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-err-opt-wire"));
    const errFeedback = await screen.findByTestId("room-owner-card-feedback-card-err");
    expect(errFeedback.textContent).toContain("저장소 쓰기 실패");
  });

  it("supports replyTarget selector pill, quick reply button + focus, duration badge, workspace footer, and zero dead approval button", async () => {
    const onSendRoomMessage = vi.fn().mockResolvedValue({ ok: true, room: null, message: null });

    const room: BotRoomSummary = {
      roomId: "room-ux-1",
      name: "디자인 리뷰 룸",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      workspacePath: "/Users/test/agentflow-workspaces/rooms/room-ux-1",
      workspaceLabel: "테스트",
      messages: [
        {
          messageId: "msg-user-1",
          roomId: "room-ux-1",
          senderRole: "user",
          content: "이번 화면 레이아웃 봐주세요",
          seqOrder: 1,
        },
        {
          messageId: "msg-bot-1",
          roomId: "room-ux-1",
          senderRole: "assistant",
          senderBotId: "bot-architect",
          content: "상단 간격을 줄이면 더 깔끔합니다.",
          durationMs: 3100,
          seqOrder: 2,
        },
      ],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-ux-1"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const workspaceFooter = screen.getByTestId("room-workspace-footer");
    expect(workspaceFooter.textContent).toContain("📁");
    expect(workspaceFooter.textContent).toContain("테스트");
    expect(workspaceFooter.className).toContain("min-w-0");

    const durationBadge = screen.getByTestId("room-msg-duration-msg-bot-1");
    expect(durationBadge.textContent).toBe("3s 작업 완료");

    const composerForm = screen.getByTestId("room-composer-form");
    expect(composerForm.textContent).not.toContain("✋");

    const replyPill = screen.getByTestId("room-reply-target-pill");
    expect(replyPill.textContent).toBe("답장: 자동");
    expect(replyPill.className).toContain("min-w-0");
    expect(replyPill.className).toContain("max-w-full");

    const submitBtn = screen.getByTestId("room-composer-submit-btn");
    expect(submitBtn.className).toContain("shrink-0");

    fireEvent.click(screen.getByTestId("room-msg-reply-btn-msg-bot-1"));
    expect(replyPill.textContent).toBe("답장: 아주긴한글이름을가진설계아키텍트봇");
    const roomInput = screen.getByTestId("room-composer-input");
    expect(document.activeElement).toBe(roomInput);

    fireEvent.change(roomInput, { target: { value: "이 부분 조금 더 다듬어 주세요" } });
    fireEvent.submit(composerForm);
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledWith("room-ux-1", {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "이 부분 조금 더 다듬어 주세요",
        sendMode: "steer",
        replyTarget: { mode: "bot", botId: "bot-architect" },
      });
    });

    fireEvent.click(replyPill);
    const menu = screen.getByTestId("room-reply-target-menu");
    fireEvent.click(within(menu).getByTestId("room-reply-option-all"));
    expect(replyPill.textContent).toBe("답장: 모든 봇");

    fireEvent.change(roomInput, { target: { value: "전체 의견 부탁드립니다" } });
    fireEvent.submit(composerForm);
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledWith("room-ux-1", {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "전체 의견 부탁드립니다",
        sendMode: "steer",
        replyTarget: { mode: "all" },
      });
    });
    expect(onSendRoomMessage.mock.calls[0]?.[1]?.clientMessageId).not.toBe(
      onSendRoomMessage.mock.calls[1]?.[1]?.clientMessageId,
    );
  });

  it("hides workspace footer when neither workspaceLabel nor workspacePath is present", () => {
    const room: BotRoomSummary = {
      roomId: "room-no-ws",
      name: "일반 방",
      memberCount: 1,
      members: ["bot-research"],
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-no-ws"
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    expect(screen.queryByTestId("room-workspace-footer")).toBeNull();
  });

  it("attaches files via picker, drag-drop, and clipboard paste, forwards attachments, and preserves draft on send error", async () => {
    const onSendRoomMessage = vi
      .fn()
      .mockResolvedValueOnce({ ok: false, error: "네트워크 오류" })
      .mockResolvedValueOnce({ ok: true, room: null, message: null });

    const room: BotRoomSummary = {
      roomId: "room-attach-1",
      name: "첨부 테스트 룸",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      workspaceLabel: "room-attach-1",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-attach-1"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const attachBtn = screen.getByTestId("room-attach-btn");
    expect(attachBtn.className).toContain("shrink-0");

    const fileInput = screen.getByTestId("room-file-input") as HTMLInputElement;
    const notesFile = new File(["hello room"], "notes.txt", { type: "text/plain" });
    fireEvent.change(fileInput, { target: { files: [notesFile] } });

    await screen.findByText("notes.txt");

    const composerForm = screen.getByTestId("room-composer-form");
    const droppedFile = new File(["# Plan"], "plan.md", { type: "text/markdown" });
    fireEvent.drop(composerForm, { dataTransfer: { files: [droppedFile] } });
    await screen.findByText("plan.md");

    const roomInput = screen.getByTestId("room-composer-input");
    const pastedImg = new File([new Uint8Array([137, 80, 78, 71])], "shot.png", {
      type: "image/png",
    });
    fireEvent.paste(roomInput, { clipboardData: { files: [pastedImg] } });
    await screen.findByAltText("shot.png");

    fireEvent.change(roomInput, { target: { value: "파일 검토 부탁해요" } });
    fireEvent.submit(composerForm);

    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledTimes(1);
    });
    const firstCall = onSendRoomMessage.mock.calls[0];
    expect(firstCall?.[0]).toBe("room-attach-1");
    expect(firstCall?.[1].content).toBe("파일 검토 부탁해요");
    expect(firstCall?.[1].attachments).toHaveLength(3);

    await screen.findByTestId("room-composer-error");
    expect((roomInput as HTMLTextAreaElement).value).toBe("파일 검토 부탁해요");
    expect(screen.getByText("notes.txt")).toBeTruthy();
    expect(screen.getByText("plan.md")).toBeTruthy();
    expect(screen.getByAltText("shot.png")).toBeTruthy();

    fireEvent.submit(composerForm);
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledTimes(2);
      expect(onSendRoomMessage.mock.calls[1]).toEqual(firstCall);
    });
    await waitFor(() => {
      expect((roomInput as HTMLTextAreaElement).value).toBe("");
      expect(screen.queryByText("notes.txt")).toBeNull();
      expect(screen.queryByText("plan.md")).toBeNull();
      expect(screen.queryByAltText("shot.png")).toBeNull();
    });
  });

  it("isolates a pending send by sender scope, blocks duplicate in-flight submits, and retries unchanged after halt", async () => {
    const send = vi
      .fn()
      .mockResolvedValueOnce({ ok: false, error: "offline" })
      .mockResolvedValueOnce({ ok: false, statusCode: 409, error: "conflict" })
      .mockResolvedValueOnce({ ok: false, error: "lost" })
      .mockResolvedValueOnce({ ok: false, statusCode: 403, error: "revoked" });
    const client = createMockClient();
    const view = (scope: string, state = "IDLE", foreignId?: string) => (
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "same",
              name: "same",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
              state,
              turnSeq: 4,
              messages: foreignId
                ? [
                    normalizeRoomMessageRow({
                      roomId: "other-room",
                      messageId: "foreign",
                      senderRole: "user",
                      content: "외부 대화",
                      executionHold: { reason: "sender_corrected", clientMessageId: foreignId },
                    }),
                  ]
                : [],
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="same"
          onSendRoomMessage={send}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>
    );
    const scopeA = "a".repeat(64);
    const { rerender } = render(view(scopeA));
    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(input.disabled).toBe(false));
    fireEvent.change(input, { target: { value: "동일한 요청" } });
    fireEvent.submit(form);
    fireEvent.submit(form);
    await screen.findByText("같은 요청 다시 보내기");
    expect(send).toHaveBeenCalledTimes(1);
    rerender(view("b".repeat(64)));
    await waitFor(() => expect(input.disabled).toBe(false));
    expect(input.value).toBe("");
    expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
    rerender(view(scopeA, "HALTED_LOOP", send.mock.calls[0]?.[1].clientMessageId));
    fireEvent.click(screen.getByText("같은 요청 다시 보내기"));
    await screen.findByText("conflict");
    expect(send.mock.calls[1]).toEqual(send.mock.calls[0]);
    expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
    rerender(view(scopeA));
    fireEvent.submit(form);
    fireEvent.click(await screen.findByText("새 요청으로 편집"));
    await waitFor(() => expect(input.disabled).toBe(false));
    fireEvent.submit(form);
    await screen.findByText("revoked");
    expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
    expect(input.value).toBe("동일한 요청");
    expect(new Set(send.mock.calls.map(([, payload]) => payload.clientMessageId)).size).toBe(3);
  });

  it("unlocks a room send that never gets an answer and retries it with the same id", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const posts: string[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
        if (!String(input).endsWith("/rooms/silent-room/messages")) {
          return Promise.resolve(jsonResponse({}));
        }
        posts.push(JSON.parse(String(init?.body)).clientMessageId);
        return new Promise((_, reject) => {
          init?.signal?.addEventListener("abort", () => reject(new Error("aborted")));
        });
      });
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "silent-room",
                name: "silent-room",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: "c".repeat(64),
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="silent-room"
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
      await waitFor(() => expect(input.disabled).toBe(false));
      fireEvent.change(input, { target: { value: "답 없는 요청" } });
      fireEvent.submit(screen.getByTestId("room-composer-form"));
      await waitFor(() => expect(posts).toHaveLength(1));
      expect(screen.queryByText("같은 요청 다시 보내기")).toBeNull();
      await act(() => vi.advanceTimersByTimeAsync(BOT_MESSAGE_SEND_TIMEOUT_MS));
      fireEvent.click(await screen.findByText("같은 요청 다시 보내기"));
      await waitFor(() => expect(posts).toHaveLength(2));
      expect(posts[1]).toBe(posts[0]);
      expect(input.value).toBe("답 없는 요청");
    } finally {
      vi.useRealTimers();
    }
  });

  it("blocks re-POST on §39 409 unknown/reserved and exposes read-only status recheck only", async () => {
    const refresh = vi.fn();
    const send = vi.fn().mockResolvedValueOnce({
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown" as const,
      error: "launch state unknown",
    });
    const scope = "e".repeat(64);
    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "unknown-room",
              name: "unknown-room",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="unknown-room"
          onSendRoomMessage={send}
          onRefreshRoom={refresh}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(input.disabled).toBe(false));
    fireEvent.change(input, { target: { value: "불확정 요청" } });
    fireEvent.submit(form);

    const recheckBtn = await screen.findByTestId("room-composer-recheck-btn");
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    fireEvent.submit(form);
    expect(send).toHaveBeenCalledTimes(1);

    const lookup = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValue(jsonResponse({ status: "unknown" }));
    fireEvent.click(recheckBtn);
    await waitFor(() =>
      expect(
        screen.getByText("아직 실행 여부를 확인할 수 없어요. 잠시 후 다시 확인해 주세요."),
      ).toBeTruthy(),
    );
    expect(lookup).toHaveBeenCalledTimes(1);
    expect(lookup.mock.calls[0]?.[0]).toContain("/api/bots/rooms/unknown-room/delivery-status");
    expect(JSON.parse(String(lookup.mock.calls[0]?.[1]?.body))).toEqual({
      roomSendScope: scope,
      clientMessageId: send.mock.calls[0]?.[1].clientMessageId,
    });
    expect(send).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByText("새 요청으로 편집"));
    await waitFor(() => expect(input.disabled).toBe(false));
    expect(input.value).toBe("불확정 요청");
  });

  it("keeps unknown, not_executed and reserved blocked until the original request is accepted", async () => {
    const refresh = vi.fn();
    const recheck = vi
      .fn()
      .mockResolvedValueOnce({ status: "unknown" as const, statusMessage: "still checking" })
      .mockResolvedValueOnce({ status: "not_executed" as const });
    const send = vi.fn().mockResolvedValueOnce({
      ok: false,
      statusCode: 409,
      code: "room_queue_launch_uncertain",
      launchState: "unknown" as const,
      error: "launch state unknown",
    });
    const scope = "f".repeat(64);
    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "reconcile-room",
              name: "reconcile-room",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="reconcile-room"
          onSendRoomMessage={send}
          onRefreshRoom={refresh}
          onRecheckRoomDelivery={recheck}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(input.disabled).toBe(false));
    fireEvent.change(input, { target: { value: "상태 조회 수렴 메시지" } });
    fireEvent.submit(form);

    const recheckBtn = await screen.findByTestId("room-composer-recheck-btn");
    fireEvent.click(recheckBtn);
    await waitFor(() => expect(recheck).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    expect(send).toHaveBeenCalledTimes(1);

    fireEvent.click(recheckBtn);
    await waitFor(() => expect(recheck).toHaveBeenCalledTimes(2));
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    fireEvent.submit(form);
    expect(send).toHaveBeenCalledTimes(1);

    recheck.mockResolvedValueOnce({ status: "reserved" as const });
    fireEvent.click(recheckBtn);
    await screen.findByText("원래 요청이 대기 중이거나 실행을 준비하고 있어요.");
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    fireEvent.submit(form);
    expect(send).toHaveBeenCalledTimes(1);
    recheck.mockResolvedValueOnce({ status: "accepted" as const });
    fireEvent.click(recheckBtn);
    await waitFor(() => expect(recheck).toHaveBeenCalledTimes(4));
    for (const call of recheck.mock.calls)
      expect(call).toEqual(["reconcile-room", send.mock.calls[0]?.[1].clientMessageId]);
    await waitFor(() => expect(screen.queryByTestId("room-composer-recheck-btn")).toBeNull());
    await waitFor(() => expect(input.disabled).toBe(false));
    expect(input.value).toBe("");
  });

  it.each([
    { status: "not_executed" },
    { status: "resumable" },
    { status: "resumable", resumeToken: " " },
    { status: "accepted", resumeToken: "old" },
    { status: "accepted", extra: true },
  ])("rejects invalid delivery responses %j", async (body) => {
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(jsonResponse(body));
    await expect(
      checkRoomDelivery("room", "1".repeat(64), "2".repeat(32), new AbortController().signal),
    ).rejects.toThrow();
  });

  it.each(["roomId", "scope", "clientMessageId"] as const)(
    "isolates held execution checks on a %s change without remounting",
    async (field) => {
      useLocaleStore.setState({ language: "en" });
      const scope = "a".repeat(64);
      const { result } = renderHook(() =>
        useRoomOutbox({
          activeRoomScope: scope,
          hasCustomSend: true,
          hasRefreshRoom: true,
          onRestored: vi.fn(),
          onClearError: vi.fn(),
        }),
      );
      const accepted = vi.fn();
      const view = (next: boolean, busy = false, locked = false) => (
        <RoomExecutionHoldNotice
          roomId={next && field === "roomId" ? "next" : "original"}
          scope={next && field === "scope" ? "b".repeat(64) : scope}
          hold={{
            reason: "sender_corrected",
            clientMessageId: next && field === "clientMessageId" ? "c".repeat(32) : "a".repeat(32),
          }}
          outbox={result.current}
          onAccepted={accepted}
          promptRevision={{ current: 0 }}
          busy={busy}
          locked={locked}
        />
      );
      const late = Promise.withResolvers<Response>();
      const active = Promise.withResolvers<Response>();
      const api = vi
        .spyOn(globalThis, "fetch")
        .mockReturnValueOnce(late.promise)
        .mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "old" }))
        .mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "locked" }))
        .mockReturnValueOnce(active.promise);
      const { rerender } = render(view(false));
      const check = () => screen.getByRole("button", { name: "Check status" });
      fireEvent.click(check());
      rerender(view(true));
      expect(api.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
      fireEvent.click(check());
      await screen.findByText("Run again");
      await act(async () => late.resolve(jsonResponse({ status: "accepted" })));
      expect(accepted).not.toHaveBeenCalled();
      rerender(view(false));
      fireEvent.click(check());
      await screen.findByText("Run again");
      rerender(view(false, false, true));
      expect(check()).toHaveProperty("disabled", true);
      rerender(view(false));
      fireEvent.click(check());
      rerender(view(false, true));
      expect(api.mock.calls[3]?.[1]?.signal?.aborted).toBe(false);
      await act(async () => active.resolve(jsonResponse({ status: "accepted" })));
      expect(accepted).toHaveBeenCalledTimes(1);
      rerender(view(false, false, true));
      rerender(view(false));
      expect(screen.getByText("Run request accepted.")).toBeTruthy();
      rerender(view(true));
      expect(check()).toHaveProperty("disabled", false);
      expect(api.mock.calls.every(([url]) => String(url).endsWith("/delivery-status"))).toBe(true);
    },
  );

  it("checks sender corrections without replaying the message and resumes only with the confirmed token", async () => {
    const send = vi.fn();
    const refresh = vi.fn();
    const client = createMockClient();
    const clientMessageId = "a".repeat(32);
    const roomSendScope = "b".repeat(64);
    const hold = { reason: "sender_corrected", clientMessageId };
    for (const invalid of [
      { ...hold, reason: "unknown" },
      { ...hold, clientMessageId: "" },
      { ...hold, resumeToken: "untrusted" },
    ]) {
      expect(normalizeRoomMessageRow({ executionHold: invalid }).executionHold).toBeUndefined();
    }
    const message = normalizeRoomMessageRow({
      roomId: "hold-room",
      messageId: "held",
      senderRole: "user",
      content: "보류한 메시지",
      executionHold: hold,
    });
    const view = (scope?: string, state = "IDLE") => (
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "hold-room",
              state,
              roomSendScope: scope,
              name: "모임",
              memberCount: 1,
              activeChainStatus: "idle",
              messages: [message],
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="hold-room"
          onSendRoomMessage={send}
          onRefreshRoom={refresh}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>
    );
    useLocaleStore.setState({ language: "ko" });
    const { rerender } = render(view());
    expect(screen.queryByText("상태 확인")).toBeNull();
    rerender(view(roomSendScope));
    await screen.findByText("보낸 사람 정보를 확인된 계정으로 수정해 자동 실행을 보류했어요.");
    const check = () => screen.findByText("상태 확인");
    const late = Promise.withResolvers<Response>();
    const api = vi
      .spyOn(globalThis, "fetch")
      .mockReturnValueOnce(late.promise)
      .mockResolvedValueOnce(jsonResponse({ status: "unknown" }))
      .mockResolvedValueOnce(jsonResponse({ status: "reserved" }))
      .mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "confirmed" }))
      .mockResolvedValueOnce(jsonResponse({ status: "accepted" }));
    fireEvent.click(await check());
    rerender(view("c".repeat(64)));
    await act(async () =>
      late.resolve(jsonResponse({ status: "resumable", resumeToken: "stale" })),
    );
    expect(screen.queryByText("다시 실행")).toBeNull();
    rerender(view(roomSendScope));
    for (const reason of [/아직 실행 여부/, /실행을 준비/]) {
      fireEvent.click(await check());
      await screen.findByText(reason);
      expect(screen.queryByText("다시 실행")).toBeNull();
    }
    fireEvent.click(await check());
    const resume = await screen.findByText("다시 실행");
    expect(api).toHaveBeenCalledTimes(4);
    for (const [url, options] of api.mock.calls) {
      expect(String(url)).toMatch(/hold-room\/delivery-status$/);
      expect(JSON.parse(String(options?.body))).toEqual({ roomSendScope, clientMessageId });
    }
    fireEvent.click(resume);
    fireEvent.click(resume);
    await screen.findByText("실행 요청을 접수했어요.");
    expect(api).toHaveBeenCalledTimes(5);
    const [url, options] = api.mock.calls[4] ?? [];
    expect(String(url)).toMatch(/hold-room\/resume-delivery$/);
    expect(JSON.parse(String(options?.body))).toEqual({
      roomSendScope,
      clientMessageId,
      resumeToken: "confirmed",
    });
    expect(send).not.toHaveBeenCalled();
    expect(refresh).toHaveBeenCalledWith("hold-room");
    rerender(view(roomSendScope, "HALTED_LOOP"));
    rerender(view(roomSendScope));
    act(() => useLocaleStore.setState({ language: "en" }));
    await screen.findByText("Run request accepted.");
  });

  it("resumes only after confirmation, rechecks after failure, and ignores late scope responses", async () => {
    const send = vi
      .fn()
      .mockResolvedValue({ ok: false, statusCode: 409, launchState: "reserved", error: "예약" });
    const original = "3".repeat(64);
    const client = createMockClient();
    const view = (scope: string) => (
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "test/room",
              name: "모임",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="test/room"
          onSendRoomMessage={send}
          onRefreshRoom={vi.fn()}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>
    );
    const { rerender } = render(view(original));
    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    await waitFor(() => expect(input.disabled).toBe(false));
    fireEvent.change(input, { target: { value: "원본" } });
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    const recheck = () => screen.findByTestId("room-composer-recheck-btn");
    const confirm = () => screen.findByTestId("room-delivery-confirm");
    const late = Promise.withResolvers<Response>();
    const btn = await recheck();
    const api = vi.spyOn(globalThis, "fetch").mockReturnValueOnce(late.promise);
    fireEvent.click(btn);
    fireEvent.click(btn);
    expect(api).toHaveBeenCalledTimes(1);
    rerender(view("4".repeat(64)));
    expect(api.mock.calls[0]?.[1]?.signal?.aborted).toBe(true);
    late.resolve(jsonResponse({ status: "accepted" }));
    await waitFor(() => expect(input.value).toBe(""));
    rerender(view(original));
    await waitFor(() => expect(input.value).toBe("원본"));
    const offer = (token: string) =>
      api.mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: token }));
    offer("cancelled");
    const lookup = await recheck();
    fireEvent.click(lookup);
    const confirmation = await confirm();
    expect(await recheck()).toBe(lookup);
    expect((lookup as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(lookup);
    expect(api).toHaveBeenCalledTimes(2);
    const step = screen.getByRole("group", { name: "원본 요청 재개 확인" });
    expect(within(step).getByRole("button", { name: "원본 요청 재개" })).toBe(confirmation);
    expect(step.contains(lookup)).toBe(false);
    fireEvent.click(within(step).getByRole("button", { name: "취소" }));
    expect(screen.queryByTestId("room-delivery-confirm")).toBeNull();
    expect((lookup as HTMLButtonElement).disabled).toBe(false);
    expect(api).toHaveBeenCalledTimes(2);
    offer("expired");
    fireEvent.click(await recheck());
    api.mockResolvedValueOnce(jsonResponse({ status: "accepted" }, 409));
    fireEvent.click(await confirm());
    await screen.findByText("재개 여부를 확인할 수 없어요. 전송 상태를 다시 확인해 주세요.");
    expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
    expect(input.value).toBe("원본");
    offer("valid");
    fireEvent.click(await recheck());
    const done = Promise.withResolvers<Response>();
    api.mockReturnValueOnce(done.promise);
    const action = await confirm();
    fireEvent.click(action);
    fireEvent.click(action);
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    expect(api).toHaveBeenCalledTimes(6);
    const expected = {
      roomSendScope: original,
      clientMessageId: send.mock.calls[0]?.[1].clientMessageId,
    };
    for (const [i, [url, options]] of api.mock.calls.entries()) {
      const token = i === 3 ? "expired" : i === 5 ? "valid" : undefined;
      expect(url).toContain(
        `/api/bots/rooms/test%2Froom/${token ? "resume-delivery" : "delivery-status"}`,
      );
      expect(options?.method).toBe("POST");
      expect(JSON.parse(String(options?.body))).toEqual(
        token ? { ...expected, resumeToken: token } : expected,
      );
    }
    done.resolve(jsonResponse({ status: "accepted" }));
    await waitFor(() => expect(input.disabled).toBe(false));
    expect(input.value).toBe("");
    expect(send).toHaveBeenCalledTimes(1);
  });

  it.each(["delivery-status", "resume-delivery"])(
    "times out %s without resending or clearing the original request",
    async (path) => {
      const send = vi
        .fn()
        .mockResolvedValue({ ok: false, statusCode: 409, launchState: "reserved", error: "예약" });
      const scope = "8".repeat(64);
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "timeout-room",
                name: "모임",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: scope,
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="timeout-room"
            onSendRoomMessage={send}
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
      const form = screen.getByTestId("room-composer-form");
      await waitFor(() => expect(input.disabled).toBe(false));
      fireEvent.change(input, { target: { value: "보관할 원본" } });
      fireEvent.submit(form);
      let action = await screen.findByTestId("room-composer-recheck-btn");
      const api = vi.spyOn(globalThis, "fetch");
      if (path === "resume-delivery") {
        api.mockResolvedValueOnce(jsonResponse({ status: "resumable", resumeToken: "once" }));
        fireEvent.click(action);
        action = await screen.findByTestId("room-delivery-confirm");
      }
      const late = Promise.withResolvers<Response>();
      api.mockReturnValueOnce(late.promise);
      vi.useFakeTimers();
      try {
        fireEvent.click(action);
        const call = api.mock.calls.at(-1);
        expect(call?.[0]).toContain(`/timeout-room/${path}`);
        expect(call?.[1]?.signal?.aborted).toBe(false);
        await act(() => vi.advanceTimersByTimeAsync(15_000));
        expect(call?.[1]?.signal?.aborted).toBe(true);
        await act(async () => late.resolve(jsonResponse({ status: "accepted" })));
      } finally {
        vi.useRealTimers();
      }
      const retry = screen.getByTestId("room-composer-recheck-btn") as HTMLButtonElement;
      expect(retry.disabled).toBe(false);
      expect(input.disabled).toBe(true);
      expect(input.value).toBe("보관할 원본");
      expect(screen.queryByTestId("room-composer-retry-btn")).toBeNull();
      fireEvent.submit(form);
      expect(send).toHaveBeenCalledTimes(1);
      expect(api).toHaveBeenCalledTimes(path === "resume-delivery" ? 2 : 1);
      api.mockResolvedValueOnce(jsonResponse({ status: "accepted" }));
      fireEvent.click(retry);
      await waitFor(() => expect(input.disabled).toBe(false));
      const last = api.mock.calls.at(-1);
      expect(last?.[0]).toContain("/timeout-room/delivery-status");
      expect(JSON.parse(String(last?.[1]?.body))).toEqual({
        roomSendScope: scope,
        clientMessageId: send.mock.calls[0]?.[1].clientMessageId,
      });
      expect(input.value).toBe("");
      expect(send).toHaveBeenCalledTimes(1);
    },
  );

  it.each([
    "new text with attachment",
    "same text without attachment",
    "same text after a sender correction",
  ])(
    "preserves the next draft when clearing the accepted receipt is slow (%s)",
    async (variant) => {
      const held = variant === "same text after a sender correction";
      const clearing = Promise.withResolvers<void>();
      const clear = vi.fn().mockReturnValue(clearing.promise);
      const scope = "6".repeat(64);
      const id = "7".repeat(32);
      vi.spyOn(roomOutboxModule, "openRoomOutbox").mockResolvedValue({
        clonedFromParent: false,
        read: async () => ({
          payload: {
            clientMessageId: id,
            roomSendScope: scope,
            content: "첫 번째 글",
            sendMode: "steer",
          },
          deliveryState: "unknown",
          recoveryLost: false,
          clonedFromParent: false,
        }),
        preSendCheck: async () => ({ ok: true, clonedFromParent: false, keyLost: false }),
        save: vi.fn(),
        clear,
      });
      const refresh = vi.fn();
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "slow",
                messages: held
                  ? [
                      normalizeRoomMessageRow({
                        roomId: "slow",
                        messageId: "held",
                        senderRole: "user",
                        content: "첫 번째 글",
                        executionHold: { reason: "sender_corrected", clientMessageId: id },
                      }),
                    ]
                  : [],
                name: "검토",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: scope,
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="slow"
            onRefreshRoom={refresh}
            onRecheckRoomDelivery={async () => ({ status: "accepted" })}
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
      if (held) {
        act(() => useLocaleStore.setState({ language: "en" }));
        await waitFor(() => expect(input.value).toBe("첫 번째 글"));
        vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(jsonResponse({ status: "accepted" }));
        expect(screen.queryByTestId("room-composer-recheck-btn")).toBeNull();
        fireEvent.click(await screen.findByText("Check status"));
      } else {
        fireEvent.click(await screen.findByTestId("room-composer-recheck-btn"));
      }
      await waitFor(() => expect(clear).toHaveBeenCalledWith(id));
      await waitFor(() => expect(input.disabled).toBe(false));
      const calls = refresh.mock.calls.length;
      const withFile = variant === "new text with attachment";
      const text = withFile ? "새 글" : "첫 번째 글";
      expect(input.value).toBe("첫 번째 글");
      fireEvent.change(input, { target: { value: "" } });
      fireEvent.change(input, { target: { value: text } });
      if (withFile) {
        const file = new File(["new"], "next.txt", { type: "text/plain" });
        fireEvent.change(screen.getByTestId("room-file-input"), { target: { files: [file] } });
        await screen.findByText("next.txt");
      }
      clearing.resolve();
      await waitFor(() => expect(refresh).toHaveBeenCalledTimes(calls + 1));
      if (withFile) expect(screen.getByText("next.txt")).toBeTruthy();
      expect(input.value).toBe(text);
    },
  );

  it("deduplicates outbox hydration under React StrictMode so recoveryLost notice is preserved", async () => {
    const read = vi
      .fn()
      .mockResolvedValueOnce({ payload: null, recoveryLost: true, clonedFromParent: false })
      .mockResolvedValue({ payload: null, recoveryLost: false, clonedFromParent: false });
    const openSpy = vi.spyOn(roomOutboxModule, "openRoomOutbox").mockResolvedValue({
      clonedFromParent: false,
      read,
      preSendCheck: vi
        .fn()
        .mockResolvedValue({ ok: true, clonedFromParent: false, keyLost: false }),
      save: vi.fn().mockResolvedValue(undefined),
      clear: vi.fn().mockResolvedValue(undefined),
    });
    const scope = "c".repeat(64);
    const client = createMockClient();

    render(
      <StrictMode>
        <ClientProvider client={client}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              {
                roomId: "strict-room",
                name: "strict-room",
                memberCount: 1,
                activeChainStatus: "idle",
                roomSendScope: scope,
              },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="strict-room"
            onSendRoomMessage={vi.fn()}
            onDispatchTicket={vi.fn()}
          />
        </ClientProvider>
      </StrictMode>,
    );

    const notice = await screen.findByTestId("room-outbox-recovery-lost-notice");
    expect(notice.textContent).toContain("이전 전송 키가 유실되어");
    expect(openSpy).toHaveBeenCalledTimes(1);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("re-persists active retry on bfcache resume and isolates ownership_conflict without throwing", async () => {
    let resumeCallback: (() => void) | null = null;
    const unsub = vi.fn(() => {
      resumeCallback = null;
    });
    const save = vi.fn().mockResolvedValue(undefined);
    const read = vi
      .fn()
      .mockResolvedValueOnce({ payload: null, recoveryLost: false, clonedFromParent: false })
      .mockResolvedValueOnce({ payload: null, recoveryLost: true, clonedFromParent: false })
      .mockRejectedValueOnce(new roomOutboxModule.OutboxUnavailableError("ownership_conflict"));
    const preSendCheck = vi
      .fn()
      .mockResolvedValue({ ok: true, clonedFromParent: false, keyLost: false });
    vi.spyOn(roomOutboxModule, "openRoomOutbox").mockResolvedValue({
      clonedFromParent: false,
      read,
      preSendCheck,
      save,
      clear: vi.fn().mockResolvedValue(undefined),
      onResume: (listener) => {
        resumeCallback = listener;
        return unsub;
      },
    });
    const send = vi.fn().mockResolvedValueOnce({ ok: false, error: "offline" });
    const scope = "d".repeat(64);
    const client = createMockClient();

    render(
      <ClientProvider client={client}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "bfcache-room",
              name: "bfcache-room",
              memberCount: 1,
              activeChainStatus: "idle",
              roomSendScope: scope,
            },
          ]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="bfcache-room"
          onSendRoomMessage={send}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    const form = screen.getByTestId("room-composer-form");
    await waitFor(() => expect(input.disabled).toBe(false));
    fireEvent.change(input, { target: { value: "bfcache 재저장 검증" } });
    fireEvent.submit(form);
    await screen.findByText("같은 요청 다시 보내기");
    expect(save).toHaveBeenCalledTimes(1);

    const firstResume = resumeCallback as (() => void) | null;
    expect(firstResume).not.toBeNull();
    firstResume?.();
    await waitFor(() => {
      expect(save).toHaveBeenCalledTimes(2);
    });
    expect(save.mock.calls[1]?.[0]).toEqual(save.mock.calls[0]?.[0]);

    const secondResume = resumeCallback as (() => void) | null;
    secondResume?.();
    const isolatedNotice = await screen.findByTestId("room-outbox-unavailable-notice");
    expect(isolatedNotice.textContent).toContain(
      "다른 탭이 이 세션의 전송 기록을 소유하고 있어요.",
    );
    expect(unsub).toHaveBeenCalledTimes(1);
  });

  it("enforces 0-byte, 8 MB single, 12 MB total, and max-4 attachment limits in room composer", async () => {
    const room: BotRoomSummary = {
      roomId: "room-limits-1",
      name: "제한 테스트 룸",
      memberCount: 1,
      members: ["bot-research"],
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-limits-1"
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const fileInput = screen.getByTestId("room-file-input") as HTMLInputElement;

    const emptyFile = new File([], "empty.txt", { type: "text/plain" });
    fireEvent.change(fileInput, { target: { files: [emptyFile] } });
    const emptyErr = await screen.findByTestId("room-composer-error");
    expect(emptyErr.textContent).toContain("빈 파일(0바이트)");
    expect(screen.queryByText("empty.txt")).toBeNull();

    const oversized = new File([new Uint8Array(9 * 1024 * 1024)], "huge.bin", {
      type: "application/octet-stream",
    });
    fireEvent.change(fileInput, { target: { files: [oversized] } });
    await waitFor(() => {
      expect(screen.getByTestId("room-composer-error").textContent).toContain("8 MB");
    });
    expect(screen.queryByText("huge.bin")).toBeNull();

    const batchFive = [1, 2, 3, 4, 5].map(
      (idx) => new File([`content-${idx}`], `doc-${idx}.txt`, { type: "text/plain" }),
    );
    fireEvent.change(fileInput, { target: { files: batchFive } });
    await screen.findByText("doc-4.txt");
    expect(screen.queryByText("doc-5.txt")).toBeNull();
    expect(screen.getByTestId("room-composer-error").textContent).toContain("최대 4개");
  });

  it("enforces 12 MB total attachment limit across files in room composer", async () => {
    const room: BotRoomSummary = {
      roomId: "room-limits-total",
      name: "총합 제한 테스트 룸",
      memberCount: 1,
      members: ["bot-research"],
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-limits-total"
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const fileInput = screen.getByTestId("room-file-input") as HTMLInputElement;
    const sevenMbA = new File([new Uint8Array(7 * 1024 * 1024)], "part-a.bin", {
      type: "application/octet-stream",
    });
    const sevenMbB = new File([new Uint8Array(7 * 1024 * 1024)], "part-b.bin", {
      type: "application/octet-stream",
    });
    fireEvent.change(fileInput, { target: { files: [sevenMbA, sevenMbB] } });

    await screen.findByText("part-a.bin");
    expect(screen.queryByText("part-b.bin")).toBeNull();
    expect(screen.getByTestId("room-composer-error").textContent).toContain("12 MB");
  });

  it("hides quick-reply button on system/af-core and non-member messages and reconciles stale replyTarget", async () => {
    const onSendRoomMessage = vi.fn().mockResolvedValue({ ok: true, room: null, message: null });

    const baseRoom: BotRoomSummary = {
      roomId: "room-reconcile",
      name: "멤버 변경 방",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      messages: [
        {
          messageId: "msg-sys-1",
          roomId: "room-reconcile",
          senderRole: "system",
          authorRef: "af-core",
          content: "af 실행 완료",
          seqOrder: 1,
        },
        {
          messageId: "msg-ghost-1",
          roomId: "room-reconcile",
          senderRole: "assistant",
          senderBotId: "bot-removed",
          content: "이전 멤버 답변",
          seqOrder: 2,
        },
        {
          messageId: "msg-active-1",
          roomId: "room-reconcile",
          senderRole: "assistant",
          senderBotId: "bot-architect",
          content: "설계 검토 완료",
          seqOrder: 3,
        },
      ],
    };

    const { rerender } = render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[baseRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-reconcile"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    expect(screen.queryByTestId("room-msg-reply-btn-msg-sys-1")).toBeNull();
    expect(screen.queryByTestId("room-msg-reply-btn-msg-ghost-1")).toBeNull();
    const activeReplyBtn = screen.getByTestId("room-msg-reply-btn-msg-active-1");
    fireEvent.click(activeReplyBtn);
    expect(screen.getByTestId("room-reply-target-pill").textContent).toBe(
      "답장: 아주긴한글이름을가진설계아키텍트봇",
    );

    const pausedBots = SAMPLE_BOTS.map((b) =>
      b.botId === "bot-architect" ? { ...b, status: "paused" as const } : b,
    );
    rerender(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={pausedBots}
          rooms={[baseRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-reconcile"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    expect(screen.queryByTestId("room-msg-reply-btn-msg-active-1")).toBeNull();
    const target = screen.getByTestId("room-reply-target-pill");
    expect(target.textContent).not.toBe("답장: 자동");
    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "다시 보내기" } });
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    expect(onSendRoomMessage).not.toHaveBeenCalled();
    expect(input.value).toBe("다시 보내기");
    fireEvent.click(target);
    fireEvent.click(screen.getByTestId("room-reply-option-auto"));
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    await waitFor(() => {
      expect(onSendRoomMessage).toHaveBeenCalledWith("room-reconcile", {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "다시 보내기",
        sendMode: "steer",
      });
    });
  });

  it("refreshes room on HTTP 410 card_expired, avoids arbitrary project/bot fallback, and preserves existing drafts", async () => {
    const onRefreshRoom = vi.fn();
    const onRefreshWorkspace = vi.fn();
    const onSelectBot = vi.fn();
    const onCommitRoomCard = vi
      .fn()
      .mockResolvedValueOnce({
        ok: false,
        error: "Action proposal card has expired",
        statusCode: 410,
        code: "card_expired",
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "start_coding_new_branch",
        committedRef: "session_start:unscoped:feat/x",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          projectId: null,
          branchName: "feat/x",
          task: "unscoped task",
        },
        card: null,
        room: null,
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "start_coding_new_branch",
        committedRef: "session_start:proj-1:feat/y",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          projectId: "proj-1",
          branchName: "feat/y",
          task: "overwrite attempt",
        },
        card: null,
        room: null,
      })
      .mockResolvedValueOnce({
        ok: true,
        status: "committed",
        committedAction: "continue_with_bot",
        committedRef: "bot:missing-bot",
        delegated: false,
        afRunId: null,
        artifactPath: null,
        previewPath: null,
        message: null,
        prefill: {
          botId: "missing-bot",
          prompt: "should not route",
        },
        card: null,
        room: null,
      });

    useComposerStore.getState().setText(newSessionDraftKey("proj-1"), "기존 사용자 작성 초안");

    const room: BotRoomSummary = {
      roomId: "room-guard-cards",
      name: "가드 검증 방",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
      ownerCards: [
        {
          cardId: "card-exp",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "만료 테스트",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "o-exp", actionKind: "save_research_artifact", label: "문서 저장" },
          ]),
          createdAt: 1_700_000_000_000,
          seqOrder: 1,
        },
        {
          cardId: "card-noproj",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "프로젝트 미지정",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "o-noproj", actionKind: "start_coding_new_branch", label: "미지정 브랜치" },
          ]),
          createdAt: 1_700_000_000_100,
          seqOrder: 2,
        },
        {
          cardId: "card-keepdraft",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "초안 보존",
          status: "pending",
          optionsJson: JSON.stringify([
            {
              optionId: "o-keep",
              actionKind: "start_coding_new_branch",
              label: "초안 유지 브랜치",
            },
          ]),
          createdAt: 1_700_000_000_200,
          seqOrder: 3,
        },
        {
          cardId: "card-nobot",
          kind: "action_proposal",
          roomId: "room-guard-cards",
          chainId: "c1",
          reason: "봇 미존재",
          status: "pending",
          optionsJson: JSON.stringify([
            { optionId: "o-nobot", actionKind: "continue_with_bot", label: "없는 봇 이어가기" },
          ]),
          createdAt: 1_700_000_000_300,
          seqOrder: 4,
        },
      ],
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[
            {
              id: "proj-1",
              name: "agentflow-desk",
              kind: "af_project",
              categoryLabel: "/repo",
              updatedAt: "",
            },
          ]}
          selectedRoomId="room-guard-cards"
          onSelectBot={onSelectBot}
          onRefreshRoom={onRefreshRoom}
          onRefreshWorkspace={onRefreshWorkspace}
          onCommitRoomCard={onCommitRoomCard}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-exp-o-exp"));
    await waitFor(() => {
      expect(onRefreshRoom).toHaveBeenCalledWith("room-guard-cards");
      expect(onRefreshWorkspace).toHaveBeenCalled();
    });

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-noproj-o-noproj"));
    const noProjFeedback = await screen.findByTestId("room-owner-card-feedback-card-noproj");
    expect(noProjFeedback.textContent).toContain("프로젝트가 지정되지 않아");
    expect(useComposerStore.getState().drafts[newSessionDraftKey("proj-1")]?.text).toBe(
      "기존 사용자 작성 초안",
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-keepdraft-o-keep"));
    const keepFeedback = await screen.findByTestId("room-owner-card-feedback-card-keepdraft");
    expect(keepFeedback.textContent).toContain("기존 새 세션 초안을 유지");
    expect(useComposerStore.getState().drafts[newSessionDraftKey("proj-1")]?.text).toBe(
      "기존 사용자 작성 초안",
    );

    fireEvent.click(screen.getByTestId("room-owner-card-commit-card-nobot-o-nobot"));
    const noBotFeedback = await screen.findByTestId("room-owner-card-feedback-card-nobot");
    expect(noBotFeedback.textContent).toContain("대상 봇을 찾을 수 없어");
    expect(onSelectBot).not.toHaveBeenCalled();
  });

  it("ignores file drops under E-STOP and orders/dedups room messages without mixing seq and timestamps", async () => {
    const room: BotRoomSummary = {
      roomId: "room-estop-drop",
      name: "정지 방",
      memberCount: 1,
      members: ["bot-research"],
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-estop-drop"
          estopActive
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const dropped = new File(["blocked"], "blocked.txt", { type: "text/plain" });
    const composerForm = screen.getByTestId("room-composer-form");
    const dragOverDataTransfer = { dropEffect: "copy" };
    const dragOverEvent = new Event("dragover", { bubbles: true, cancelable: true });
    Object.defineProperty(dragOverEvent, "dataTransfer", {
      value: dragOverDataTransfer,
      writable: true,
    });
    composerForm.dispatchEvent(dragOverEvent);
    expect(dragOverEvent.defaultPrevented).toBe(true);
    expect(dragOverDataTransfer.dropEffect).toBe("none");

    fireEvent.drop(composerForm, {
      dataTransfer: { files: [dropped] },
    });
    expect(screen.queryByText("blocked.txt")).toBeNull();

    const seqMsgOld = {
      messageId: "m-seq-1",
      roomId: "r1",
      senderRole: "user",
      content: "첫 메시지",
      seqOrder: 1,
      createdAt: 1_700_000_010_000,
    };
    const seqMsgNew = {
      messageId: "m-seq-2",
      roomId: "r1",
      senderRole: "user",
      content: "둘째 메시지",
      seqOrder: 2,
      createdAt: 1_700_000_001_000,
    };
    const optimisticNoSeq = {
      messageId: "m-opt",
      roomId: "r1",
      senderRole: "user",
      content: "낙관적 후속 메시지",
      seqOrder: null,
      turnSeq: null,
      createdAt: 1_700_000_005_000,
    };
    const dupEmptyId = {
      messageId: "",
      roomId: "r1",
      senderRole: "user",
      content: "첫 메시지",
      seqOrder: null,
      createdAt: 1_700_000_001_000,
    };
    expect(compareRoomMessages(seqMsgOld, seqMsgNew)).toBeLessThan(0);
    expect(compareRoomMessages(seqMsgNew, optimisticNoSeq)).toBeLessThan(0);
    expect(compareRoomMessages(seqMsgOld, optimisticNoSeq)).toBeLessThan(0);
    const merged = mergeRoomMessages([seqMsgOld, seqMsgNew], [optimisticNoSeq, dupEmptyId]);
    expect(merged.map((m) => m.messageId)).toEqual(["m-seq-1", "m-seq-2", "m-opt"]);
    expect(
      reconcileRoomReplyTarget({ mode: "bot", botId: "bot-gone" }, [{ botId: "bot-research" }]),
    ).toBeNull();
  });

  it("prevents dragover during send and requires a new choice after invalid_reply_target", async () => {
    let resolveSend!: (val: { ok: false; error: string; statusCode: number; code: string }) => void;
    const pendingSend = new Promise<{
      ok: false;
      error: string;
      statusCode: number;
      code: string;
    }>((resolve) => {
      resolveSend = resolve;
    });
    const onSendRoomMessage = vi.fn().mockReturnValueOnce(pendingSend).mockResolvedValueOnce({
      ok: false,
      error: "invalid_reply_target",
      statusCode: 400,
      code: "invalid_reply_target",
    });

    const room: BotRoomSummary = {
      roomId: "room-busy-drag",
      name: "전송 중 방",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-busy-drag"
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const replyPill = screen.getByTestId("room-reply-target-pill");
    fireEvent.click(replyPill);
    fireEvent.click(
      within(screen.getByTestId("room-reply-target-menu")).getByTestId(
        "room-reply-option-bot-bot-research",
      ),
    );
    expect(replyPill.textContent).toBe("답장: 리서치 봇");

    const roomInput = screen.getByTestId("room-composer-input");
    const composerForm = screen.getByTestId("room-composer-form");
    fireEvent.change(roomInput, { target: { value: "테스트 메시지" } });
    fireEvent.submit(composerForm);

    const busyDragDataTransfer = { dropEffect: "copy" };
    const busyDragEvent = new Event("dragover", { bubbles: true, cancelable: true });
    Object.defineProperty(busyDragEvent, "dataTransfer", {
      value: busyDragDataTransfer,
      writable: true,
    });
    composerForm.dispatchEvent(busyDragEvent);
    expect(busyDragEvent.defaultPrevented).toBe(true);
    expect(busyDragDataTransfer.dropEffect).toBe("none");

    resolveSend({
      ok: false,
      error: "첨부 파일 오류",
      statusCode: 400,
      code: "attachment_invalid",
    });
    await screen.findByTestId("room-composer-error");
    expect(replyPill.textContent).toBe("답장: 리서치 봇");

    fireEvent.submit(composerForm);
    await waitFor(() => {
      expect(replyPill.textContent).not.toBe("답장: 리서치 봇");
    });
    expect(replyPill.textContent).not.toBe("답장: 자동");
    expect((roomInput as HTMLTextAreaElement).value).toBe("테스트 메시지");
    fireEvent.submit(composerForm);
    expect(onSendRoomMessage).toHaveBeenCalledTimes(2);
  });

  it("keeps Enter non-destructive, queues once and rejects replacing a stale turn without losing the draft", async () => {
    const send = vi
      .fn()
      .mockResolvedValueOnce({ ok: true, message: null, room: null })
      .mockResolvedValueOnce({ ok: true, queued: true, message: null, room: null })
      .mockResolvedValueOnce({ ok: false, code: "turn_seq_conflict", error: "턴이 바뀌었습니다." });
    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[
            {
              roomId: "active",
              name: "응답 중",
              members: ["bot-research", "bot-architect"],
              memberCount: 2,
              state: "TURN_ACTIVE",
              activeChainStatus: "running",
              turnSeq: 6,
            },
          ]}
          selectedRoomId="active"
          onSendRoomMessage={send}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    const input = screen.getByTestId("room-composer-input") as HTMLTextAreaElement;
    fireEvent.change(input, { target: { value: "추가 지시" } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => expect(input.value).toBe(""));
    fireEvent.change(input, { target: { value: "다음 요청" } });
    fireEvent.click(screen.getByRole("button", { name: "대기열에 추가" }));
    await waitFor(() => expect(input.value).toBe(""));
    fireEvent.change(input, { target: { value: "새 요청" } });
    fireEvent.click(screen.getByRole("button", { name: "답변 중단 후 보내기" }));
    await screen.findByTestId("room-composer-error");
    expect(input.value).toBe("새 요청");
    expect(send.mock.calls.map(([, payload]) => payload)).toEqual([
      {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "추가 지시",
        sendMode: "steer",
      },
      {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "다음 요청",
        sendMode: "queue",
        turnSeq: 6,
      },
      {
        clientMessageId: expect.stringMatching(/^[a-f0-9]{32}$/),
        content: "새 요청",
        sendMode: "stop_and_send",
        turnSeq: 6,
      },
    ]);
    expect(new Set(send.mock.calls.map(([, payload]) => payload.clientMessageId)).size).toBe(3);
  });

  it("allows stopping without a sender but disables both message interventions", () => {
    const onStopRoom = vi.fn();
    const room: BotRoomSummary = {
      roomId: "room-stop-only",
      name: "중단 전용",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "running",
      turnSeq: 7,
    };
    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={[room]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId={room.roomId}
          onStopRoom={onStopRoom}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    const form = within(screen.getByTestId("room-composer-form"));
    fireEvent.click(form.getByTestId("room-composer-stop-btn"));
    expect(onStopRoom).toHaveBeenCalledWith(room.roomId, 7);
    fireEvent.change(form.getByTestId("room-composer-input"), { target: { value: "추가 지시" } });
    for (const name of ["대기열에 추가", "답변 중단 후 보내기"]) {
      expect(form.getByRole("button", { name }).hasAttribute("disabled")).toBe(true);
    }
    expect(onStopRoom).toHaveBeenCalledTimes(1);
  });

  it("unifies Group Room Stop into the composer only and omits Stop buttons on WorkingRoom", async () => {
    const onStopRoom = vi.fn();
    const onToggleBotState = vi.fn();
    const leakedPerItemStop = vi.fn();
    const runningRoom: BotRoomSummary = {
      roomId: "room-stop-unify",
      name: "통합 정지 테스트 룸",
      memberCount: 2,
      members: ["bot-research", "bot-architect"],
      activeChainStatus: "running",
      turnSeq: 7,
    };
    const runningBots: BotRosterItem[] = SAMPLE_BOTS.map((bot, idx) => ({
      ...bot,
      status: idx === 0 ? "thinking" : "browsing",
    }));

    const { rerender } = render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={runningBots}
          rooms={[{ ...runningRoom, activeChainStatus: "idle" }]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-stop-unify"
          onSendRoomMessage={vi.fn()}
          onStopRoom={onStopRoom}
          onToggleBotState={onToggleBotState}
          onDispatchTicket={vi.fn()}
          roomWorkingItems={[
            {
              id: "bot-research",
              bot: { id: "bot-research", name: "리서치 봇" },
              stage: "thinking",
              status: "running",
              onStop: leakedPerItemStop,
            },
            {
              id: "bot-architect",
              bot: { id: "bot-architect", name: "설계 봇" },
              stage: "reading",
              status: "running",
              onStop: leakedPerItemStop,
            },
          ]}
        />
      </ClientProvider>,
    );

    const workingPanel = screen.getByTestId("room-working-panel");
    expect(within(workingPanel).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();

    const composerForm = screen.getByTestId("room-composer-form");
    const stopBtn = within(composerForm).getByTestId("room-composer-stop-btn");
    expect(stopBtn.getAttribute("aria-label")).toBe("대화 멈추기");
    expect(within(composerForm).queryByTestId("room-composer-submit-btn")).toBeNull();
    fireEvent.click(stopBtn);
    expect(onStopRoom).toHaveBeenCalledWith("room-stop-unify", 7);
    expect(leakedPerItemStop).not.toHaveBeenCalled();

    const roomInput = screen.getByTestId("room-composer-input");
    fireEvent.change(roomInput, { target: { value: "추가 지시" } });
    expect(within(composerForm).queryByTestId("room-composer-stop-btn")).toBeNull();
    expect(
      within(composerForm).getByRole("button", { name: "대기열에 추가" }).hasAttribute("disabled"),
    ).toBe(false);
    expect(
      within(composerForm)
        .getByRole("button", { name: "답변 중단 후 보내기" })
        .hasAttribute("disabled"),
    ).toBe(false);
    expect(within(composerForm).getByTestId("room-composer-submit-btn")).toBeTruthy();

    fireEvent.change(roomInput, { target: { value: "" } });
    expect(within(composerForm).getByTestId("room-composer-stop-btn")).toBeTruthy();

    const fileInput = screen.getByTestId("room-file-input") as HTMLInputElement;
    const attached = new File(["hello"], "note.txt", { type: "text/plain" });
    fireEvent.change(fileInput, { target: { files: [attached] } });
    await screen.findByText("note.txt");
    expect(within(composerForm).queryByTestId("room-composer-stop-btn")).toBeNull();
    expect(
      within(composerForm).getByRole("button", { name: "대기열에 추가" }).hasAttribute("disabled"),
    ).toBe(false);
    expect(within(composerForm).getByTestId("room-composer-submit-btn")).toBeTruthy();

    const unrelatedBot: BotRosterItem = {
      ...(SAMPLE_BOTS[0] as BotRosterItem),
      botId: "bot-unrelated",
      name: "무관한 봇",
      isPrimary: true,
      status: "thinking",
    };
    const memberOnlyRoom: BotRoomSummary = {
      ...runningRoom,
      roomId: "room-stop-fallback",
      memberCount: 1,
      members: ["bot-architect"],
      turnOwner: "bot-architect",
    };

    rerender(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={[unrelatedBot, runningBots[1] as BotRosterItem]}
          rooms={[memberOnlyRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-stop-fallback"
          onToggleBotState={onToggleBotState}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const fallbackPanel = screen.getByTestId("room-working-panel");
    expect(within(fallbackPanel).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();
    expect(fallbackPanel.textContent).not.toContain("무관한 봇");
    const fallbackStopBtn = within(screen.getByTestId("room-composer-form")).getByTestId(
      "room-composer-stop-btn",
    );
    fireEvent.click(fallbackStopBtn);
    expect(onToggleBotState).toHaveBeenCalledTimes(1);
    expect(onToggleBotState).toHaveBeenCalledWith("bot-architect", "paused");

    rerender(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={runningBots}
          rooms={[runningRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-stop-unify"
          estopActive
          onStopRoom={onStopRoom}
          onToggleBotState={onToggleBotState}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    expect(
      within(screen.getByTestId("room-composer-form")).queryByTestId("room-composer-stop-btn"),
    ).toBeNull();

    let resolveRoomSend!: (val: { ok: true; room: null; message: null }) => void;
    const pendingRoomSend = new Promise<{ ok: true; room: null; message: null }>((resolve) => {
      resolveRoomSend = resolve;
    });
    const onSendRoomMessage = vi.fn().mockReturnValueOnce(pendingRoomSend);
    rerender(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={runningBots}
          rooms={[runningRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-stop-unify"
          onStopRoom={onStopRoom}
          onSendRoomMessage={onSendRoomMessage}
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );
    const busyInput = screen.getByTestId("room-composer-input");
    fireEvent.change(busyInput, { target: { value: "조타 지시" } });
    fireEvent.submit(screen.getByTestId("room-composer-form"));
    expect(
      within(screen.getByTestId("room-composer-form")).queryByTestId("room-composer-stop-btn"),
    ).toBeNull();
    resolveRoomSend({ ok: true, room: null, message: null });
    await waitFor(() => {
      expect(
        within(screen.getByTestId("room-composer-form")).getByTestId("room-composer-stop-btn"),
      ).toBeTruthy();
    });
  });

  it("bounds group room reply-target member list with scroll while keeping auto and all pinned", () => {
    const baseBot = SAMPLE_BOTS[0] as BotRosterItem;
    const manyBots: BotRosterItem[] = Array.from({ length: 18 }, (_, i) => ({
      ...baseBot,
      botId: `bot-member-${i + 1}`,
      name: `Member Bot ${i + 1}`,
    }));
    const bigRoom: BotRoomSummary = {
      roomId: "room-many-members",
      name: "대규모 협업 방",
      memberCount: manyBots.length,
      members: manyBots.map((b) => b.botId),
      activeChainStatus: "idle",
    };

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={manyBots}
          rooms={[bigRoom]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-many-members"
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    const trigger = screen.getByRole("button", { name: /자동/ });
    fireEvent.click(trigger);

    const menu = screen.getByTestId("room-reply-target-menu");
    const workspace = screen.getByTestId("bot-workspace");
    let ancestor: HTMLElement | null = menu.parentElement;
    while (ancestor) {
      expect(ancestor.className).not.toContain("overflow-hidden");
      if (ancestor === workspace) break;
      ancestor = ancestor.parentElement;
    }
    const membersContainer = within(menu).getByTestId("room-reply-target-members");
    expect(membersContainer.className).toContain("max-h-64");
    expect(membersContainer.className).toContain("overflow-y-auto");
    expect(membersContainer.contains(within(menu).getByTestId("room-reply-option-auto"))).toBe(
      false,
    );
    expect(membersContainer.contains(within(menu).getByTestId("room-reply-option-all"))).toBe(
      false,
    );
    expect(
      within(membersContainer).getByTestId("room-reply-option-bot-bot-member-18"),
    ).toBeTruthy();
  });
});
