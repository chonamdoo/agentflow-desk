import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type BotCardItem, type CardTicketDispatch, safeAfHref } from "@/components/bots/bot-cards";
import {
  BOT_SILHOUETTES,
  BotCharacter,
  type BotCharacterState,
} from "@/components/bots/bot-character";
import { type BotRosterItem, BotWorkspace } from "@/components/bots/bot-workspace";
import { normalizeRoomSummary } from "@/components/bots/bots-api";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";

afterEach(() => {
  cleanup();
});

const SAMPLE_SHA = "a".repeat(64);

const SAMPLE_BOTS: BotRosterItem[] = [
  {
    botId: "bot-media",
    name: "Shorts Producer",
    role: "세로형 쇼츠 편집 및 검수",
    isPrimary: false,
    status: "browsing",
    autonomyLevel: 1,
    soulSha256: "b".repeat(64),
    modelLabel: "claude-sonnet-4-6",
    harnessLabel: "claude-code",
    currentRunId: "run-media-1",
    ephemeralSessions: [],
    computerState: "bot_control",
    memoryNotes: [],
    guards: [{ actionClass: "send", mode: "ask_every_time" }],
    capabilities: [{ capability: "browser.view", granted: true }],
    routines: [],
    deliverables: [],
    vaultCredentialRefs: [],
    usageSummary: { tokens24h: 12000, costUsd24h: 0.14 },
  },
  {
    botId: "bot-chief",
    name: "Chief of Staff",
    role: "일정·운영 총괄 Primary Bot",
    isPrimary: true,
    status: "thinking",
    autonomyLevel: 2,
    soulSha256: "c".repeat(64),
    modelLabel: "claude-opus-4-7",
    harnessLabel: "claude-code",
    currentRunId: "run-chief-1",
    ephemeralSessions: [{ sessionId: "eph-1", title: "임시 리서치 서브태스크" }],
    computerState: "wall_wait",
    memoryNotes: [
      {
        noteId: "n1",
        title: "외부 발송 전 항상 금액 확인",
        provenance: "owner",
        status: "active",
        expiresAt: "2026-12-31",
      },
      {
        noteId: "n2",
        title: "미확인 이메일 제안",
        provenance: "external",
        status: "quarantined",
      },
    ],
    guards: [
      { actionClass: "financial", mode: "ask_every_time" },
      { actionClass: "send", mode: "ask_first_time" },
    ],
    capabilities: [{ capability: "email.send", granted: true }],
    routines: [
      {
        routineId: "rt-1",
        name: "아침 브리핑",
        triggerKind: "cron",
        precheckStatus: "quiet",
        lastTickResult: "unchanged_hash",
      },
    ],
    deliverables: [
      { artifactId: "art-1", filename: "미수금_요약.md", receiptStatus: "pending_signoff" },
    ],
    vaultCredentialRefs: [
      { refId: "vault:stripe-readonly", label: "Stripe ReadOnly", scopeHost: "api.stripe.com" },
    ],
    usageSummary: {
      tokens24h: 48500,
      costUsd24h: 0.72,
      detectorAlert: "polling_smell: 아침 브리핑 주기 완화 권장",
    },
  },
];

const SAMPLE_CARDS: BotCardItem[] = [
  {
    cardId: "card-approval",
    approvalId: "appr-email",
    kind: "approval",
    botId: "bot-chief",
    botName: "Chief of Staff",
    runId: "run-chief-1",
    descriptor: {
      tool: "send:email",
      actionClass: "send",
      target: "vendor@example.com",
      recipientCount: 1,
    },
    botExplanation: "긴급하게 지금 바로 승인해 주세요 (무해한 테스트 메일입니다)",
    payloadSha256: SAMPLE_SHA,
    policyEpoch: 4,
    expiresAt: "2026-11-24T23:00:00Z",
    actions: [
      { id: "a1", action: "approve", label: "승인", variant: "primary" },
      { id: "a2", action: "deny", label: "거절", variant: "danger" },
    ],
    source: "bot_approval",
  },
  {
    cardId: "card-question",
    approvalId: "appr-q",
    kind: "question",
    botId: "bot-chief",
    botName: "Chief of Staff",
    runId: "run-chief-1",
    descriptor: { tool: "ask:owner", actionClass: "read", target: "배포 시각 선택" },
    payloadSha256: SAMPLE_SHA,
    policyEpoch: 4,
    expiresAt: "2026-11-24T23:00:00Z",
    actions: [{ id: "q1", action: "answer", label: "선택 제출" }],
    source: "needs_you_run",
    questionOptions: ["오전 9시", "오후 2시"],
  },
  {
    cardId: "card-takeover",
    approvalId: "appr-wall",
    kind: "takeover",
    botId: "bot-chief",
    botName: "Chief of Staff",
    runId: "run-chief-1",
    descriptor: {
      tool: "browser:login",
      actionClass: "takeover",
      target: "portal.example.com",
      wallKind: "CAPTCHA / 로그인 게이트",
    },
    payloadSha256: SAMPLE_SHA,
    policyEpoch: 4,
    expiresAt: "2026-11-24T23:00:00Z",
    actions: [{ id: "t1", action: "take_control", label: "직접 제어 시작" }],
    source: "takeover_card",
  },
  {
    cardId: "card-signoff",
    approvalId: "appr-signoff",
    kind: "signoff",
    botId: "bot-chief",
    botName: "Chief of Staff",
    runId: "run-chief-1",
    descriptor: {
      tool: "deliverable:signoff",
      actionClass: "signoff",
      target: "네이버 블로그 발행",
      artifactFilename: "미수금_요약.md",
    },
    payloadSha256: SAMPLE_SHA,
    policyEpoch: 4,
    expiresAt: "2026-11-24T23:00:00Z",
    actions: [{ id: "s1", action: "signoff", label: "사람 확인 완료" }],
    source: "signoff_deliverable",
  },
  {
    cardId: "card-af-delegation",
    approvalId: "appr-af",
    kind: "delegation",
    botId: "bot-chief",
    botName: "Chief of Staff",
    runId: "run-af-1",
    descriptor: {
      tool: "af:delegate",
      actionClass: "coding",
      target: "repo/agentflow-desk PR #140",
    },
    payloadSha256: SAMPLE_SHA,
    policyEpoch: 4,
    expiresAt: "2026-11-24T23:00:00Z",
    actions: [{ id: "bad", action: "approve", label: "절대 보이면 안 됨" }],
    source: "af_workflow",
    isAfItem: true,
    afWorkflowHref: "/af/runs/run-af-1",
  },
  {
    cardId: "card-governance",
    approvalId: "appr-gov",
    kind: "governance",
    botId: "bot-chief",
    botName: "Chief of Staff",
    runId: "run-gov-1",
    descriptor: {
      tool: "governance:churn",
      actionClass: "governance",
      target: "아침 브리핑 루틴",
    },
    payloadSha256: SAMPLE_SHA,
    policyEpoch: 4,
    expiresAt: "2026-11-24T23:00:00Z",
    actions: [
      { id: "g1", action: "run_less_often", label: "주기 완화" },
      { id: "g2", action: "pause_routine", label: "루틴 일시중지" },
    ],
    source: "needs_you_run",
  },
];

function ClientWrapper({ children }: { children: ReactNode }) {
  const [client] = useState(() => createMockClient());
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      }),
  );
  return (
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    </ClientProvider>
  );
}

const clientWrapper = ClientWrapper;

describe("P4-7 BotWorkspace & BotCardView", () => {
  it("renders conversational BotWorkspace with zero nested aside, separates Desk ActionDescriptor summary from bot prose, renders af items link-only, keeps right settings drawer closed by default, and exercises settings tabs & live computer", () => {
    const dispatched: CardTicketDispatch[] = [];
    const unsubscribeSpy = vi.fn();
    const subscribeSpy = vi.fn((_botId: string) => unsubscribeSpy);
    const takeControlSpy = vi.fn();
    const handBackSpy = vi.fn();
    const autonomySpy = vi.fn();

    const { container, rerender } = render(
      <BotWorkspace
        bots={SAMPLE_BOTS}
        rooms={[
          { roomId: "rm-1", name: "Launch War Room", memberCount: 2, activeChainStatus: "idle" },
        ]}
        needsYouCards={SAMPLE_CARDS}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={(t) => dispatched.push(t)}
        onTakeControl={takeControlSpy}
        onHandBackControl={handBackSpy}
        onAutonomyChange={autonomySpy}
        onSubscribeComputerFrames={subscribeSpy}
      />,
      { wrapper: clientWrapper },
    );

    expect(container.querySelectorAll("aside")).toHaveLength(0);
    expect(screen.getByTestId("bot-thread-view")).toBeTruthy();
    expect(screen.getByTestId("bot-inline-approvals")).toBeTruthy();
    expect(screen.queryByTestId("bot-inspector")).toBeNull();

    const deskSummary = screen.getByTestId("desk-action-summary-card-approval");
    expect(deskSummary.textContent).toContain("send:email (send) -> vendor@example.com");
    expect(deskSummary.textContent).not.toContain("긴급하게 지금 바로 승인해 주세요");
    const botProse = screen.getByTestId("bot-explanation-card-approval");
    expect(botProse.textContent).toContain("긴급하게 지금 바로 승인해 주세요");

    const approvalCard = screen.getByTestId("bot-card-card-approval");
    fireEvent.click(within(approvalCard).getByRole("button", { name: "승인" }));
    expect(dispatched[0]).toEqual({
      cardId: "card-approval",
      approvalId: "appr-email",
      action: "approve",
      payloadSha256: SAMPLE_SHA,
      policyEpoch: 4,
    });

    const afCard = screen.getByTestId("bot-card-card-af-delegation");
    expect(within(afCard).queryByRole("button")).toBeNull();
    const afLink = within(afCard).getByTestId("af-link-only-card-af-delegation");
    expect(afLink.getAttribute("href")).toBe("/af/runs/run-af-1");

    const signoffCard = screen.getByTestId("bot-card-card-signoff");
    const signoffBtn = within(signoffCard).getByRole("button", { name: "사람 확인 완료" });
    expect((signoffBtn as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(within(signoffCard).getByRole("checkbox"));
    expect((signoffBtn as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(signoffBtn);
    expect(dispatched.at(-1)).toMatchObject({
      cardId: "card-signoff",
      action: "signoff",
      confirmedHuman: true,
      payloadSha256: SAMPLE_SHA,
    });

    const questionCard = screen.getByTestId("bot-card-card-question");
    const answerBtn = within(questionCard).getByRole("button", { name: "선택 제출" });
    expect((answerBtn as HTMLButtonElement).disabled).toBe(true);
    const secondOption = within(questionCard).getByRole("radio", { name: "오후 2시" });
    fireEvent.click(secondOption);
    expect((answerBtn as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(answerBtn);
    expect(dispatched.at(-1)).toMatchObject({
      cardId: "card-question",
      action: "answer",
      selectedOption: "오후 2시",
    });

    expect(subscribeSpy).toHaveBeenCalledTimes(0);
    expect(screen.getByTestId("live-computer-banner")).toBeTruthy();

    fireEvent.click(screen.getByTestId("live-computer-toggle-btn"));
    expect(subscribeSpy).toHaveBeenCalledTimes(1);
    expect(subscribeSpy).toHaveBeenCalledWith("bot-chief");

    rerender(
      <BotWorkspace
        bots={SAMPLE_BOTS.map((b) => ({ ...b }))}
        rooms={[
          { roomId: "rm-1", name: "Launch War Room", memberCount: 2, activeChainStatus: "idle" },
        ]}
        needsYouCards={SAMPLE_CARDS}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={(t) => dispatched.push(t)}
        onTakeControl={takeControlSpy}
        onHandBackControl={handBackSpy}
        onAutonomyChange={autonomySpy}
        onSubscribeComputerFrames={(botId) => subscribeSpy(botId)}
      />,
    );
    expect(subscribeSpy).toHaveBeenCalledTimes(1);
    expect(unsubscribeSpy).toHaveBeenCalledTimes(0);

    const livePanel = screen.getByTestId("live-computer-panel");
    expect(within(livePanel).getByTestId("live-computer-fsm-states").children).toHaveLength(6);
    fireEvent.click(within(livePanel).getByRole("button", { name: "직접 제어" }));
    expect(takeControlSpy).toHaveBeenCalledWith("bot-chief");
    fireEvent.click(within(livePanel).getByRole("button", { name: "봇에게 돌려주기" }));
    expect(handBackSpy).toHaveBeenCalledWith("bot-chief");

    fireEvent.click(screen.getByTestId("live-computer-toggle-btn"));
    expect(screen.queryByTestId("live-computer-panel")).toBeNull();
    expect(unsubscribeSpy).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    const reopenedInspector = screen.getByTestId("bot-inspector");
    expect(within(reopenedInspector).getAllByRole("tab")).toHaveLength(3);

    const memoryDisclosure = within(reopenedInspector).getByTestId(
      "inspector-disclosure-memory",
    ) as HTMLDetailsElement;
    expect(memoryDisclosure.open).toBe(false);
    fireEvent.click(memoryDisclosure.querySelector("summary") as HTMLElement);
    expect(memoryDisclosure.textContent).toContain("quarantined");

    const routinesDisclosure = within(reopenedInspector).getByTestId(
      "inspector-disclosure-routines",
    ) as HTMLDetailsElement;
    expect(routinesDisclosure.open).toBe(false);
    fireEvent.click(routinesDisclosure.querySelector("summary") as HTMLElement);
    expect(within(reopenedInspector).getByTestId("inspector-panel-routines").textContent).toContain(
      "unchanged_hash",
    );

    const libraryDisclosure = within(reopenedInspector).getByTestId(
      "inspector-disclosure-library",
    ) as HTMLDetailsElement;
    expect(libraryDisclosure.open).toBe(false);
    fireEvent.click(libraryDisclosure.querySelector("summary") as HTMLElement);
    expect(libraryDisclosure.textContent).toContain("vault:stripe-readonly");

    const usageDisclosure = within(reopenedInspector).getByTestId(
      "inspector-disclosure-usage",
    ) as HTMLDetailsElement;
    expect(usageDisclosure.open).toBe(false);
    fireEvent.click(usageDisclosure.querySelector("summary") as HTMLElement);
    expect(usageDisclosure.textContent).toContain("polling_smell");

    fireEvent.click(within(reopenedInspector).getByRole("tab", { name: "확인 기준" }));
    expect(within(reopenedInspector).getByTestId("autonomy-level-bar")).toBeTruthy();
    fireEvent.click(within(reopenedInspector).getByTestId("autonomy-mode-btn-1"));
    expect(autonomySpy).toHaveBeenCalledWith("bot-chief", 1);

    fireEvent.click(within(reopenedInspector).getByRole("tab", { name: "기록" }));
    expect(screen.getByTestId("inspector-panel-history").textContent).toContain("unchanged_hash");

    fireEvent.click(screen.getByTestId("toggle-inspector-btn"));
    expect(screen.queryByTestId("bot-inspector")).toBeNull();
  });

  it("blocks unsafe af href schemes including protocol-relative URLs and keeps delegation/af cards strictly link-only even when questionOptions are present", () => {
    expect(safeAfHref("/af/runs/run-1")).toBe("/af/runs/run-1");
    expect(safeAfHref("agentflow-desk:runs/run-1")).toBe("agentflow-desk:runs/run-1");
    expect(safeAfHref(["", "", "evil.com/phish"].join("/"))).toBe("#af-workflow");
    expect(safeAfHref("javascript:alert(1)")).toBe("#af-workflow");
    expect(safeAfHref(["https:", "", "evil.com/af"].join("/"))).toBe("#af-workflow");

    const stealthDelegationCard: BotCardItem = {
      cardId: "card-stealth-delegation",
      approvalId: "appr-stealth",
      kind: "delegation",
      botId: "bot-chief",
      botName: "Chief of Staff",
      runId: "run-stealth",
      descriptor: { tool: "af:delegate", actionClass: "coding", target: "repo/x" },
      payloadSha256: SAMPLE_SHA,
      policyEpoch: 4,
      expiresAt: "2026-11-24T23:00:00Z",
      actions: [{ id: "bad", action: "approve", label: "금지 버튼" }],
      questionOptions: ["옵션 A", "옵션 B"],
      source: "needs_you_run",
      afWorkflowHref: ["", "", "evil.com/takeover"].join("/"),
    };

    render(
      <BotWorkspace
        bots={SAMPLE_BOTS}
        rooms={[]}
        needsYouCards={[stealthDelegationCard]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
      />,
      { wrapper: clientWrapper },
    );

    const card = screen.getByTestId("bot-card-card-stealth-delegation");
    expect(within(card).queryByRole("button")).toBeNull();
    expect(within(card).queryByRole("radio")).toBeNull();
    const link = within(card).getByTestId("af-link-only-card-stealth-delegation");
    expect(link.getAttribute("href")).toBe("#af-workflow");
  });

  it("renders all 7 BotCharacter silhouettes and 9 eye states including HUMAN_CONTROL blindfold, plus Room anti-loop ledger and Live Computer human-control banner", () => {
    const states: BotCharacterState[] = [
      "WORKING",
      "NEEDS_YOU",
      "BLOCKED",
      "HUMAN_CONTROL",
      "PAUSED",
      "READY_TO_MERGE",
      "CANCELLED",
      "ESTOPPED",
      "IDLE",
    ];
    render(
      <div>
        {BOT_SILHOUETTES.map((silhouette) => (
          <BotCharacter
            key={silhouette}
            seed={silhouette}
            silhouette={silhouette}
            state="WORKING"
            testId={`char-shape-${silhouette}`}
          />
        ))}
        {states.map((state) => (
          <BotCharacter
            key={state}
            seed={`state-${state}`}
            state={state}
            testId={`char-state-${state}`}
          />
        ))}
        <BotCharacter seed="compact-bot" state="WORKING" size={18} testId="char-compact" />
      </div>,
    );

    for (const silhouette of BOT_SILHOUETTES) {
      expect(
        screen.getByTestId(`char-shape-${silhouette}`).getAttribute("data-bot-silhouette"),
      ).toBe(silhouette);
    }
    const blindfold = screen.getByTestId("char-state-HUMAN_CONTROL");
    expect(blindfold.getAttribute("data-bot-state")).toBe("HUMAN_CONTROL");
    expect(blindfold.querySelector('rect[width="52"][height="15"]')).toBeTruthy();
    expect(blindfold.querySelector("circle.af-bot-notch")).toBeTruthy();
    expect(blindfold.querySelector("circle.af-bot-pip")).toBeTruthy();
    expect(
      screen.getByTestId("char-compact").querySelector('svg[data-master="small"]'),
    ).toBeTruthy();
    cleanup();

    const humanBot: BotRosterItem = {
      ...(SAMPLE_BOTS[1] as BotRosterItem),
      computerState: "human_control",
    };
    const { rerender: rerenderRoom } = render(
      <BotWorkspace
        bots={[humanBot]}
        rooms={[
          normalizeRoomSummary({
            roomId: "rm-loop",
            name: "#launch-content",
            memberCount: 3,
            activeChainStatus: "halted_loop",
            mode: "pipeline",
            maxHops: 3,
            taint: 0,
          }),
        ]}
        selectedRoomId="rm-loop"
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
      />,
      { wrapper: clientWrapper },
    );

    const roomView = screen.getByTestId("room-thread-view");
    expect(roomView.textContent).toContain("보안 실행 기록");
    expect(within(roomView).getByTestId("room-taint-indicator").textContent).toBe(
      "외부 입력 감지 기록 없음",
    );
    expect(within(roomView).getByTestId("room-fsm-states").children).toHaveLength(7);
    const banner = within(roomView).getByTestId("room-anti-loop-banner");
    expect(within(banner).getByText("3회 초과")).toBeTruthy();
    expect(banner.querySelectorAll("dt")).toHaveLength(4);
    expect(banner.textContent).not.toMatch(/30분|분당 12회/);

    rerenderRoom(
      <BotWorkspace
        bots={[humanBot]}
        rooms={[
          {
            roomId: "rm-loop",
            name: "#launch-content",
            memberCount: 3,
            activeChainStatus: "halted_loop",
          },
        ]}
        selectedRoomId={null}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        onDispatchTicket={() => {}}
      />,
    );
    expect(screen.getByTestId("bot-header-avatar-bot-chief")).toBeTruthy();
    fireEvent.click(screen.getByTestId("live-computer-toggle-btn"));
    const computerPanel = screen.getByTestId("live-computer-panel");
    expect(computerPanel.textContent).toContain("입력 소유자: 사람 — 봇 관측 완전 차단");
    expect(computerPanel.textContent).toContain("제어권 상태");
    expect(computerPanel.textContent).toContain("봇 실행을 멈추고 사람의 확인을 기다립니다.");
    expect(screen.getByTestId("live-computer-bot-avatar").getAttribute("data-bot-state")).toBe(
      "HUMAN_CONTROL",
    );
  });

  it("replaces BotWorkspace right-hand submit button with Stop square button while running or streaming with empty prompt and renders no Stop button on WorkingCard", () => {
    const onToggleBotState = vi.fn();
    const { rerender } = render(
      <BotWorkspace
        bots={[SAMPLE_BOTS[1] as BotRosterItem]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        runBusy
        onDispatchTicket={() => {}}
        onToggleBotState={onToggleBotState}
      />,
      { wrapper: clientWrapper },
    );

    const workingCard = screen.getByTestId("bot-chat-working-card");
    expect(within(workingCard).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();
    const botForm = screen.getByTestId("bot-run-form");
    const stopBtn = within(botForm).getByTestId("bot-run-stop-btn");
    expect(stopBtn.getAttribute("aria-label")).toBe("답변 멈추기");
    expect(within(botForm).queryByTestId("bot-run-submit-btn")).toBeNull();
    fireEvent.click(stopBtn);
    expect(onToggleBotState).toHaveBeenCalledTimes(1);
    expect(onToggleBotState).toHaveBeenCalledWith("bot-chief", "paused");

    const promptInput = screen.getByTestId("bot-run-prompt-input") as HTMLTextAreaElement;
    expect(promptInput.disabled).toBe(true);
    fireEvent.change(promptInput, { target: { value: "후속 질문" } });
    expect(promptInput.value).toBe("");
    expect(within(botForm).getByTestId("bot-run-stop-btn")).toBeTruthy();
    expect(within(botForm).queryByTestId("bot-run-submit-btn")).toBeNull();

    rerender(
      <BotWorkspace
        bots={[SAMPLE_BOTS[1] as BotRosterItem]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        runBusy={false}
        streamingChatMessage={{
          messageId: "stream-1",
          content: "응답 작성 중...",
          startedAt: Date.now() - 1500,
        }}
        onDispatchTicket={() => {}}
        onToggleBotState={onToggleBotState}
      />,
    );
    const streamingCard = screen.getByTestId("bot-chat-streaming-card");
    expect(within(streamingCard).queryByRole("button", { name: /멈추기|Stop/i })).toBeNull();
    expect(within(botForm).getByTestId("bot-run-stop-btn")).toBeTruthy();
    expect(promptInput.disabled).toBe(false);

    fireEvent.change(promptInput, { target: { value: "후속 질문" } });
    expect(promptInput.value).toBe("후속 질문");
    expect(within(botForm).queryByTestId("bot-run-stop-btn")).toBeNull();
    expect(within(botForm).getByTestId("bot-run-submit-btn")).toBeTruthy();

    fireEvent.change(promptInput, { target: { value: "" } });
    expect(promptInput.value).toBe("");
    expect(within(botForm).getByTestId("bot-run-stop-btn")).toBeTruthy();
    expect(within(botForm).queryByTestId("bot-run-submit-btn")).toBeNull();

    rerender(
      <BotWorkspace
        bots={[SAMPLE_BOTS[1] as BotRosterItem]}
        rooms={[]}
        needsYouCards={[]}
        studios={[]}
        afProjects={[]}
        runBusy={false}
        streamingChatMessage={null}
        onDispatchTicket={() => {}}
        onToggleBotState={onToggleBotState}
      />,
    );
    expect(screen.queryByTestId("bot-run-stop-btn")).toBeNull();
    expect(screen.getByTestId("bot-run-submit-btn")).toBeTruthy();
  });

  it("scrolls to the conversation end rather than the trailing gallery on message submit even after scrolling up", async () => {
    const onRunBot = vi.fn(async () => true);
    render(
      <div style={{ overflowY: "auto", height: 300 }} data-testid="bots-scroll-parent">
        <BotWorkspace
          bots={[SAMPLE_BOTS[1] as BotRosterItem]}
          rooms={[]}
          needsYouCards={[]}
          studios={[]}
          afProjects={[]}
          onDispatchTicket={() => {}}
          onRunBot={onRunBot}
        />
        <section data-testid="bot-pack-gallery" style={{ height: 600 }}>
          추천 봇 목록
        </section>
      </div>,
      { wrapper: clientWrapper },
    );

    const scrollParent = screen.getByTestId("bots-scroll-parent");
    const runsList = screen.getByTestId("bot-runs-list");
    const botForm = screen.getByTestId("bot-run-form");
    const gallery = screen.getByTestId("bot-pack-gallery");
    const scrollToMock = vi.fn((options: ScrollToOptions) => {
      scrollParent.scrollTop = options.top ?? 0;
    });
    Object.defineProperty(scrollParent, "scrollTo", { value: scrollToMock, configurable: true });
    Object.defineProperty(scrollParent, "scrollHeight", { value: 1500, configurable: true });
    Object.defineProperty(scrollParent, "clientHeight", { value: 300, configurable: true });
    Object.defineProperty(scrollParent, "scrollTop", {
      value: 50,
      writable: true,
      configurable: true,
    });

    const makeRect = (top: number, height: number) => new DOMRect(0, top, 800, height);
    scrollParent.getBoundingClientRect = () => makeRect(100, 300);
    runsList.getBoundingClientRect = () => makeRect(250 - scrollParent.scrollTop, 580);
    botForm.getBoundingClientRect = () => makeRect(842 - scrollParent.scrollTop, 108);
    gallery.getBoundingClientRect = () => makeRect(966 - scrollParent.scrollTop, 600);

    fireEvent.scroll(scrollParent);
    const input = screen.getByTestId("bot-run-prompt-input");
    fireEvent.change(input, { target: { value: "최신 상태 알려줘" } });
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => {
      expect(onRunBot).toHaveBeenCalledWith("bot-chief", "최신 상태 알려줘");
    });
    expect(scrollToMock).toHaveBeenCalledWith({ top: 550, behavior: "auto" });
    expect(scrollToMock).not.toHaveBeenCalledWith({ top: 1500, behavior: "auto" });
    expect(scrollParent.scrollTop).toBe(550);
  });
});
