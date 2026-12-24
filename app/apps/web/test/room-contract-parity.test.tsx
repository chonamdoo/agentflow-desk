import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
  formatOwnerCardKindKo,
  formatOwnerCardSettledSummaryKo,
  formatOwnerCardStatusKo,
  isBudgetHaltedRoom,
  isHaltedRoom,
  mapRoomStatusToFsm,
  resolveRoomChainMeta,
} from "../src/components/bots/bot-workspace";

afterEach(() => {
  cleanup();
});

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
    computerState: "bot_control",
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
    name: "설계 봇",
    role: "architect",
    isPrimary: false,
    status: "idle",
    autonomyLevel: 1,
    soulSha256: "sha-architect",
    modelLabel: "gpt-5",
    harnessLabel: "default",
    ephemeralSessions: [],
    computerState: "bot_control",
    memoryNotes: [],
    guards: [],
    capabilities: [],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 0, costUsd24h: 0 },
  },
];

describe("Web Group Room wire contract parity", () => {
  it("resolves all Rust activeChainStatus values and states without crashing", () => {
    expect(resolveRoomChainMeta({ activeChainStatus: "idle" }).label).toBe("대기");
    expect(resolveRoomChainMeta({ activeChainStatus: "running" }).label).toBe("대화 중");
    expect(resolveRoomChainMeta({ activeChainStatus: "completed" }).label).toBe("완료");
    expect(resolveRoomChainMeta({ activeChainStatus: "archived" }).label).toBe("보관됨");
    expect(resolveRoomChainMeta({ activeChainStatus: "halted" }).label).toBe("중단됨");
    expect(resolveRoomChainMeta({ activeChainStatus: "halted", state: "HALTED_LOOP" }).label).toBe(
      "반복 중단",
    );
    expect(
      resolveRoomChainMeta({ activeChainStatus: "halted", state: "HALTED_BUDGET" }).label,
    ).toBe("예산 중단");
    expect(
      resolveRoomChainMeta({ activeChainStatus: "running", state: "AWAITING_OWNER" }).label,
    ).toBe("확인 필요");
    expect(resolveRoomChainMeta({ activeChainStatus: "halted_loop" }).label).toBe("반복 중단");

    expect(isHaltedRoom({ activeChainStatus: "halted" })).toBe(true);
    expect(isHaltedRoom({ activeChainStatus: "idle", state: "HALTED_BUDGET" })).toBe(true);
    expect(isBudgetHaltedRoom({ activeChainStatus: "halted", state: "HALTED_BUDGET" })).toBe(true);
    expect(isBudgetHaltedRoom({ activeChainStatus: "halted", state: "HALTED_LOOP" })).toBe(false);
    expect(mapRoomStatusToFsm("halted", "HALTED_BUDGET")).toBe("HALTED_BUDGET");
    expect(mapRoomStatusToFsm("halted", "HALTED_LOOP")).toBe("HALTED_LOOP");
    expect(mapRoomStatusToFsm("halted")).toBe("HALTED_LOOP");
    expect(mapRoomStatusToFsm("completed")).toBe("IDLE");
    expect(mapRoomStatusToFsm("archived")).toBe("IDLE");
  });

  it("maps ownerCard kinds and deterministic settled states accurately", () => {
    expect(formatOwnerCardKindKo("ask_owner")).toBe("확인 요청");
    expect(formatOwnerCardKindKo("halted_loop")).toBe("반복 중단");
    expect(formatOwnerCardKindKo("halted_budget")).toBe("예산 중단");
    expect(formatOwnerCardKindKo("action_proposal")).toBe("다음 작업 제안");

    expect(formatOwnerCardStatusKo({ status: "pending" }, 1_000_000)).toEqual({
      label: "대기 중",
      tone: "needs",
      settled: false,
    });
    expect(formatOwnerCardStatusKo({ status: "committed" }, 1_000_000)).toEqual({
      label: "실행됨",
      tone: "done",
      settled: true,
    });
    expect(formatOwnerCardStatusKo({ status: "dismissed" }, 1_000_000)).toEqual({
      label: "취소됨",
      tone: "idle",
      settled: true,
    });
    expect(formatOwnerCardStatusKo({ status: "expired" }, 1_000_000)).toEqual({
      label: "만료됨",
      tone: "refusal",
      settled: true,
    });
    expect(
      formatOwnerCardStatusKo(
        { status: "pending", expiresAt: 1_796_213_000_000 },
        1_796_214_000_000,
      ),
    ).toEqual({
      label: "만료됨",
      tone: "refusal",
      settled: true,
    });
    expect(
      formatOwnerCardSettledSummaryKo({
        status: "committed",
        committedAction: "save_research_artifact",
      }),
    ).toBe("문서 저장 완료");
    expect(
      formatOwnerCardSettledSummaryKo({
        status: "committed",
        committedAction: "continue_with_bot",
      }),
    ).toBe("1:1 대화로 이어감");
    expect(
      formatOwnerCardSettledSummaryKo({
        status: "committed",
        committedAction: "start_coding_new_branch",
      }),
    ).toBe("새 브랜치 작업 준비됨");
  });

  it.each(["ARCHIVED", "HALTED_LOOP", "HALTED_BUDGET"])(
    "does not send from a closed or unversioned %s snapshot",
    (state) => {
      const onSendRoomMessage = vi.fn();
      render(
        <ClientProvider client={createMockClient()}>
          <BotWorkspace
            bots={SAMPLE_BOTS}
            rooms={[
              { roomId: "r", name: "대화", memberCount: 2, activeChainStatus: "idle", state },
            ]}
            needsYouCards={[]}
            studios={[]}
            afProjects={[]}
            selectedRoomId="r"
            onDispatchTicket={vi.fn()}
            onSendRoomMessage={onSendRoomMessage}
          />
        </ClientProvider>,
      );
      const input = screen.getByTestId("room-composer-input");
      fireEvent.change(input, { target: { value: "보관할 초안" } });
      fireEvent.keyDown(input, { key: "Enter" });
      fireEvent.submit(screen.getByTestId("room-composer-form"));
      expect(onSendRoomMessage).not.toHaveBeenCalled();
      expect(screen.queryByTestId("room-composer-resume-btn")).toBeNull();
      expect((screen.getByTestId("room-composer-submit-btn") as HTMLButtonElement).disabled).toBe(
        true,
      );
      expect((input as HTMLTextAreaElement).value).toBe("보관할 초안");
    },
  );

  it("renders halted room with token budget and read-only ownerCards from Rust snapshot", () => {
    const rooms: BotRoomSummary[] = [
      {
        roomId: "room-budget-1",
        name: "기획 검토 룸",
        memberCount: 2,
        activeChainStatus: "halted",
        state: "HALTED_BUDGET",
        activeChainTokensUsed: 650,
        activeChainTokenBudget: 500,
        ownerCards: [
          {
            cardId: "card-ask-1",
            kind: "ask_owner",
            roomId: "room-budget-1",
            chainId: "chain-1",
            reason: "추가 범위 확인 필요",
            botId: "bot-research",
            prompt: "모바일 앱 범위도 함께 조사할까요?",
            status: "pending",
            createdAt: 1_796_213_600_000,
            seqOrder: 0,
          },
          {
            cardId: "card-prop-done",
            kind: "action_proposal",
            roomId: "room-budget-1",
            chainId: "chain-1",
            reason: "리서치 요약 저장 완료",
            botId: "bot-architect",
            prompt: "조사 문서를 저장했습니다.",
            status: "committed",
            committedAction: "save_research_artifact",
            committedRef: "artifact_42",
            createdAt: 1_796_213_700_000,
            seqOrder: 1,
          },
          {
            cardId: "card-prop-dismissed",
            kind: "action_proposal",
            roomId: "room-budget-1",
            chainId: "chain-1",
            reason: "사용자가 닫음",
            status: "dismissed",
            createdAt: 1_796_213_800_000,
            seqOrder: 2,
          },
          {
            cardId: "card-prop-expired",
            kind: "action_proposal",
            roomId: "room-budget-1",
            chainId: "chain-1",
            reason: "유효 시간 경과",
            status: "pending",
            expiresAt: 1_000,
            createdAt: 1_796_213_900_000,
            seqOrder: 3,
          },
        ],
      },
    ];

    render(
      <ClientProvider client={createMockClient()}>
        <BotWorkspace
          bots={SAMPLE_BOTS}
          rooms={rooms}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          selectedRoomId="room-budget-1"
          onDispatchTicket={vi.fn()}
        />
      </ClientProvider>,
    );

    expect(screen.getByTestId("room-thread-view")).toBeTruthy();
    expect(screen.getByTestId("room-token-budget-badge").textContent).toContain("650 / 500");
    expect(screen.getByTestId("room-owner-cards")).toBeTruthy();
    expect(screen.getByTestId("room-owner-card-card-ask-1").textContent).toContain("대기 중");
    expect(screen.getByTestId("room-owner-card-card-prop-done").textContent).toContain("실행됨");
    expect(screen.getByTestId("room-owner-card-card-prop-done").textContent).toContain(
      "문서 저장 완료",
    );
    expect(screen.getByTestId("room-owner-card-card-prop-done").textContent).not.toContain(
      "artifact_42",
    );
    expect(screen.getByTestId("room-owner-card-card-prop-dismissed").textContent).toContain(
      "취소됨",
    );
    expect(screen.getByTestId("room-owner-card-card-prop-expired").textContent).toContain("만료됨");
  });
});
