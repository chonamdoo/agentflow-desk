import type { Item, Session, SessionSnapshot, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { HomeProjectRequestController } from "@/components/orchestration/home-project-request-controller";
import { RoleChat } from "@/components/orchestration/role-chat";
import { ThreadView } from "@/components/thread/thread-view";
import type { SwarmBatchDetail } from "@/lib/api/feature-apis";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey, useProjectArchived, useSnapshotData } from "@/lib/queries";
import { latestFollowups } from "@/lib/transcript/timeline";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import {
  readComposerPlaceholder,
  readComposerText,
  setComposerText,
} from "./composer-test-helpers";
import { renderWithClient } from "./utils";

const LABEL = "Run checks";
const PROMPT = "Run the regression checks";
const LABEL_2 = "Add tests";
const PROMPT_2 = "Add a regression test for this fix";
const TS = "2026-11-27T06:00:00.000Z";

function ThreadStateProbe({ projectId }: { projectId: string | null }) {
  const followups = useSnapshotData((s) => s.settings.followups, null);
  const archived = useProjectArchived(projectId);
  return (
    <div
      data-testid="thread-state-probe"
      hidden
      data-followups-enabled={followups ? String(followups.enabled) : ""}
      data-followups-send-on-click={followups ? String(followups.sendOnClick) : ""}
      data-project-archived={String(archived)}
    />
  );
}

afterEach(() => {
  useTranscriptsStore.setState({
    byId: {},
    subagentStopStatus: {},
    lruOrder: [],
    activeSessionId: null,
    pinnedIds: {},
    evictedCount: 0,
  });
  useConnectionStore.setState({ disconnected: false, viewOnly: false });
  useComposerStore.setState({
    drafts: {},
    options: {},
    focusToken: 0,
    pendingFocus: null,
    storageWarning: null,
  });
  useConnectionStore.setState({ viewOnly: false, disconnected: false });
});

async function setupThread(opts: {
  id: string;
  running?: boolean;
  archived?: boolean;
  sessionArchived?: boolean;
  provider?: string;
  withSuggestions?: boolean;
  extraItems?: Item[];
}) {
  const baseClient = createMockClient();
  const baseSnap = await baseClient.getSnapshot();
  const threadId = `th-${opts.id}`;
  const session = makeSession({
    id: opts.id,
    projectId: opts.archived ? "p-archived-missing" : (baseSnap.projects[0]?.id ?? "p-storefront"),
    role: "agent",
    status: opts.running ? "running" : "idle",
    provider: opts.provider ?? "claude",
    purpose: "Past completed followup test",
    workKey: `issue:${opts.id}`,
    rootThreadId: threadId,
    ...(opts.sessionArchived ? { archivedAt: TS } : {}),
  });
  const sendMessage = vi.fn(async () => undefined);
  const unarchiveSession = vi.fn<() => Promise<Session>>(async () => ({
    ...session,
    archivedAt: null,
  }));
  const record = (position: number, item: Item): SessionSnapshot["items"][number] => ({
    sessionId: session.id,
    threadId,
    turnId: "t-1",
    position,
    createdAt: TS,
    updatedAt: TS,
    item,
  });
  const items: SessionSnapshot["items"] = [
    record(0, { id: "m-1", kind: "assistant_message", status: "completed", text: "Past reply" }),
    ...(opts.withSuggestions === false
      ? []
      : [
          record(1, {
            id: "f-1",
            kind: "followups",
            status: "completed",
            source: "agent",
            suggestions: [
              { label: LABEL, prompt: PROMPT },
              { label: LABEL_2, prompt: PROMPT_2 },
            ],
          }),
        ]),
    ...(opts.extraItems ?? []).map((item, idx) => record(2 + idx, item)),
  ];
  const turns: SessionSnapshot["turns"] = [
    {
      id: "t-1",
      threadId,
      sessionId: session.id,
      status: "completed",
      kind: "work",
      startedAt: TS,
      completedAt: TS,
      error: null,
    },
    ...(opts.running
      ? [
          {
            id: "t-2",
            threadId,
            sessionId: session.id,
            status: "running" as const,
            kind: "work" as const,
            startedAt: TS,
            completedAt: null,
            error: null,
          },
        ]
      : []),
  ];
  const client = {
    ...baseClient,
    sendMessage,
    unarchiveSession,
    getSnapshot: async (): Promise<Snapshot> => ({
      ...baseSnap,
      sessions: [session, ...baseSnap.sessions],
      settings: { ...baseSnap.settings, followups: { enabled: true, sendOnClick: false } },
    }),
    getSessionSnapshot: async (): Promise<SessionSnapshot> => ({
      session,
      seq: 3,
      threads: [
        {
          id: threadId,
          sessionId: session.id,
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: TS,
        },
      ],
      turns,
      items,
      earlierTurns: 0,
      hasMoreTurns: false,
    }),
  };
  return {
    ...renderWithClient(
      <>
        <ThreadView sessionId={session.id} />
        <ThreadStateProbe projectId={session.projectId} />
      </>,
      client,
      { withRouter: true },
    ),
    session,
    sendMessage,
    unarchiveSession,
  };
}

describe("ThreadView follow-up visibility", () => {
  it("shows one tappable suggestion above an empty composer and supports Tab, arrows, Esc, IME guard, gating, and sendOnClick", async () => {
    const { queryClient, session, sendMessage } = await setupThread({ id: "s-followups-toggle" });
    const setFollowups = (followups: Snapshot["settings"]["followups"]) => {
      act(() => {
        queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
          prev ? { ...prev, settings: { ...prev.settings, followups } } : prev,
        );
      });
    };

    const composer = await screen.findByLabelText("Message");
    const ownPlaceholder = readComposerPlaceholder(composer);
    const row = await screen.findByTestId("composer-followup-apply");
    expect(row.textContent).toBe(PROMPT);
    expect(row.getAttribute("aria-label")).toBe(`Insert: ${PROMPT}`);
    expect(ownPlaceholder).not.toBe(PROMPT);

    fireEvent.keyDown(composer, { key: "Enter" });
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.keyDown(composer, { key: "Tab", isComposing: true });
    expect(readComposerText(composer)).toBe("");
    fireEvent.keyDown(composer, { key: "Tab", keyCode: 229 });
    expect(readComposerText(composer)).toBe("");

    fireEvent.keyDown(composer, { key: "ArrowDown" });
    expect(screen.getByTestId("composer-followup-apply").textContent).toBe(PROMPT_2);

    fireEvent.keyDown(composer, { key: "ArrowUp" });
    expect(screen.getByTestId("composer-followup-apply").textContent).toBe(PROMPT);

    fireEvent.keyDown(composer, { key: "ArrowUp" });
    expect(screen.getByTestId("composer-followup-apply").textContent).toBe(PROMPT_2);
    expect(readComposerPlaceholder(composer)).toBe(ownPlaceholder);

    fireEvent.click(screen.getByTestId("composer-followup-apply"));
    expect(readComposerText(composer)).toBe(PROMPT_2);
    expect(sendMessage).not.toHaveBeenCalled();
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();

    setComposerText(composer, "");
    await screen.findByTestId("composer-followup-suggestion");
    fireEvent.keyDown(composer, { key: "Escape" });
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();
    expect(readComposerText(composer)).toBe("");

    setFollowups({ enabled: false, sendOnClick: true });
    await waitFor(() => {
      const probe = screen.getByTestId("thread-state-probe");
      expect(probe.getAttribute("data-followups-enabled")).toBe("false");
    });
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();

    setFollowups({ enabled: true, sendOnClick: false });
    await screen.findByTestId("composer-followup-suggestion");
    act(() => useConnectionStore.setState({ disconnected: true }));
    await waitFor(() => expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull());
    act(() => useConnectionStore.setState({ disconnected: false, viewOnly: true }));
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();
    act(() => useConnectionStore.setState({ viewOnly: false }));

    await screen.findByTestId("composer-followup-suggestion");
    fireEvent.keyDown(composer, { key: "Tab" });
    expect(readComposerText(composer)).toBe(PROMPT);
    expect(sendMessage).not.toHaveBeenCalled();

    setComposerText(composer, "");
    setFollowups({ enabled: true, sendOnClick: true });
    await waitFor(() => {
      const probe = screen.getByTestId("thread-state-probe");
      expect(probe.getAttribute("data-followups-send-on-click")).toBe("true");
    });

    fireEvent.keyDown(composer, { key: "Tab" });
    expect(readComposerText(composer)).toBe(PROMPT);
    expect(sendMessage).not.toHaveBeenCalled();

    setComposerText(composer, "");
    setComposerText(composer, "my own words");
    expect(readComposerText(composer)).toBe("my own words");
    expect(sendMessage).not.toHaveBeenCalled();
    setComposerText(composer, "");
    const immediate = await screen.findByTestId("composer-followup-apply");
    expect(immediate.getAttribute("aria-label")).toBe(`Send: ${PROMPT}`);
    fireEvent.click(immediate);
    fireEvent.click(immediate);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    expect(sendMessage).toHaveBeenCalledWith(session.id, { text: PROMPT }, "send", {
      clientMessageId: expect.any(String),
    });
    expect(readComposerText(composer)).toBe("");
  });

  it("hides follow-up suggestion when transcript has an in-progress approval_request", async () => {
    const { session } = await setupThread({
      id: "s-followups-approval",
      extraItems: [
        {
          id: "a-1",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-1",
          action: "command",
          title: "Run rm",
          options: ["allow_once", "allow_session", "deny"],
        },
      ],
    });
    await screen.findByLabelText("Message");
    await screen.findByTestId("transcript-scroll");
    await waitFor(() => {
      const t = useTranscriptsStore.getState().byId[session.id];
      expect(t && latestFollowups(t, `th-${session.id}`)?.length).toBeGreaterThan(0);
    });
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();
  });

  it("hides follow-up suggestion when RoleChat aboveComposer shows a proposed SwarmApproval batch", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const projectId = baseSnap.projects[0]?.id ?? "p-storefront";
    const threadId = "th-pm-swarm";
    const session = makeSession({
      id: "s-pm-swarm",
      projectId,
      role: "pm",
      status: "idle",
      provider: "claude",
      purpose: "PM swarm test",
      workKey: "pm:swarm",
      rootThreadId: threadId,
    });
    const proposedBatch: SwarmBatchDetail = {
      batchId: "batch-1",
      planSha: "sha-v1",
      state: "proposed",
      baseOid: "abc1234",
      boardAvailable: true,
      slices: [
        {
          ref: "alpha",
          sliceId: "slice-alpha",
          attemptCount: 1,
          state: "scoped",
          status: "proposed",
          task: "Update alpha",
          ownedPaths: ["alpha.ts"],
          acceptanceCommand: "pnpm test",
          provider: "claude",
          model: "claude-sonnet-4-5",
          effort: null,
          afRunId: null,
          retryable: false,
        },
      ],
    };
    const client = {
      ...baseClient,
      orchestration: {
        ...baseClient.orchestration,
        listBatches: vi.fn(async () => ({ batches: [proposedBatch] })),
      },
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [session, ...baseSnap.sessions],
        roleSessions: { orchestrator: null, pms: { [projectId]: session.id } },
        settings: { ...baseSnap.settings, followups: { enabled: true, sendOnClick: false } },
      }),
      getSessionSnapshot: async (): Promise<SessionSnapshot> => ({
        session,
        seq: 2,
        threads: [
          {
            id: threadId,
            sessionId: session.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: TS,
          },
        ],
        turns: [
          {
            id: "t-1",
            threadId,
            sessionId: session.id,
            status: "completed",
            kind: "work",
            startedAt: TS,
            completedAt: TS,
            error: null,
          },
        ],
        items: [
          {
            sessionId: session.id,
            threadId,
            turnId: "t-1",
            position: 0,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "m-pm",
              kind: "assistant_message",
              status: "completed",
              text: "PM reply rendered",
            },
          },
          {
            sessionId: session.id,
            threadId,
            turnId: "t-1",
            position: 1,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "f-pm",
              kind: "followups",
              status: "completed",
              source: "agent",
              suggestions: [{ label: LABEL, prompt: PROMPT }],
            },
          },
        ],
        earlierTurns: 0,
        hasMoreTurns: false,
      }),
    };
    renderWithClient(<RoleChat kind="pm" projectId={projectId} empty={() => null} />, client, {
      withRouter: true,
    });
    await screen.findByTestId("transcript-scroll");
    await screen.findByTestId("swarm-batches-panel");
    await waitFor(() => {
      const t = useTranscriptsStore.getState().byId[session.id];
      expect(t && latestFollowups(t, threadId)?.length).toBeGreaterThan(0);
    });
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();
  });

  it("hides follow-up suggestion when RoleChat aboveComposer shows an ambiguous HomeProjectRequestCard", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const threadId = "th-home-ambig";
    const session = makeSession({
      id: "s-home-ambig",
      projectId: null,
      role: "orchestrator",
      status: "idle",
      provider: "claude",
      purpose: "Home ambiguous test",
      workKey: "home:ambig",
      rootThreadId: threadId,
    });
    const client = {
      ...baseClient,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [session, ...baseSnap.sessions],
        roleSessions: { orchestrator: session.id, pms: {} },
        settings: { ...baseSnap.settings, followups: { enabled: true, sendOnClick: false } },
      }),
      getSessionSnapshot: async (): Promise<SessionSnapshot> => ({
        session,
        seq: 2,
        threads: [
          {
            id: threadId,
            sessionId: session.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: TS,
          },
        ],
        turns: [
          {
            id: "t-1",
            threadId,
            sessionId: session.id,
            status: "completed",
            kind: "work",
            startedAt: TS,
            completedAt: TS,
            error: null,
          },
        ],
        items: [
          {
            sessionId: session.id,
            threadId,
            turnId: "t-1",
            position: 0,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "m-home",
              kind: "assistant_message",
              status: "completed",
              text: "Home reply rendered",
            },
          },
          {
            sessionId: session.id,
            threadId,
            turnId: "t-1",
            position: 1,
            createdAt: TS,
            updatedAt: TS,
            item: {
              id: "f-home",
              kind: "followups",
              status: "completed",
              source: "agent",
              suggestions: [{ label: LABEL, prompt: PROMPT }],
            },
          },
        ],
        earlierTurns: 0,
        hasMoreTurns: false,
      }),
    };
    const homeController: HomeProjectRequestController = {
      state: {
        phase: "ambiguous",
        bindingId: "hb-1",
        reason: "multiple_matches",
        content: "Fix flaky test",
        candidates: [
          { projectId: "p-a", projectName: "Alpha", targetEpoch: "ep-a" },
          { projectId: "p-b", projectName: "Beta", targetEpoch: "ep-b" },
        ],
        error: null,
      },
      isLocked: false,
      isBusy: false,
      projects: [],
      selectedProjectId: null,
      selectedMaterial: null,
      materialBlocked: null,
      refreshingMaterial: false,
      refreshMaterial: vi.fn(async () => undefined),
      unlinkMaterial: vi.fn(),
      showTargetPicker: false,
      setSelectedProjectId: vi.fn(),
      setSelectedMaterial: vi.fn(),
      checkIntercept: vi.fn(() => ({ kind: "none" as const })),
      reportBlocked: vi.fn(),
      sendTargeted: vi.fn(async () => null),
      confirmCandidate: vi.fn(async () => undefined),
      dismiss: vi.fn(),
    };
    renderWithClient(
      <RoleChat
        kind="orchestrator"
        projectId={null}
        empty={() => null}
        homeController={homeController}
      />,
      client,
      { withRouter: true },
    );
    await screen.findByTestId("transcript-scroll");
    await screen.findByTestId("home-project-candidate-p-a");
    await waitFor(() => {
      const t = useTranscriptsStore.getState().byId[session.id];
      expect(t && latestFollowups(t, threadId)?.length).toBeGreaterThan(0);
    });
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();
  });

  it("hides follow-ups and replaces the composer with a guarded restore notice for archived agent sessions", async () => {
    useComposerStore.getState().setText("s-archived-agent", "keep this draft");
    const gate = Promise.withResolvers<void>();
    const { session, unarchiveSession } = await setupThread({
      id: "s-archived-agent",
      sessionArchived: true,
      provider: "never-seen",
    });
    unarchiveSession.mockImplementationOnce(async () => {
      await gate.promise;
      return { ...session, archivedAt: null };
    });

    const notice = await screen.findByRole("status");
    expect(notice.textContent).toMatch(/archived and read-only|보관된 대화라 읽기 전용/);
    expect(screen.queryByRole("button", { name: LABEL })).toBeNull();
    expect(screen.queryByLabelText("Message")).toBeNull();
    expect(useComposerStore.getState().drafts["s-archived-agent"]?.text).toBe("keep this draft");

    const restoreBtn = screen.getByRole("button", {
      name: /^(Unarchive|보관 해제)$/,
    }) as HTMLButtonElement;

    act(() => useConnectionStore.setState({ viewOnly: true }));
    expect(restoreBtn.disabled).toBe(true);
    expect(notice.textContent).toMatch(/view only|보기 전용/);
    fireEvent.click(restoreBtn);
    expect(unarchiveSession).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ viewOnly: false, disconnected: true }));
    expect(restoreBtn.disabled).toBe(true);
    expect(notice.textContent).toMatch(/offline|오프라인/);
    fireEvent.click(restoreBtn);
    expect(unarchiveSession).toHaveBeenCalledTimes(0);

    act(() => useConnectionStore.setState({ disconnected: false, hostMode: "boot-hold" }));
    expect(restoreBtn.disabled).toBe(false);
    fireEvent.click(restoreBtn);
    fireEvent.click(restoreBtn);
    await waitFor(() => expect(unarchiveSession).toHaveBeenCalledTimes(1));
    await act(async () => gate.resolve());
  });
});
