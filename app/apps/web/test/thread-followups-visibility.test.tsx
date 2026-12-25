import type { Item, Session, SessionSnapshot, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThreadView } from "@/components/thread/thread-view";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey, useProjectArchived, useSnapshotData } from "@/lib/queries";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const LABEL = "Run checks";
const PROMPT = "Run the regression checks";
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
            suggestions: [{ label: LABEL, prompt: PROMPT }],
          }),
        ]),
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
  it("toggles past completed followups on, off, and back on for the same session with draft fill and single immediate send", async () => {
    const { queryClient, session, sendMessage } = await setupThread({ id: "s-followups-toggle" });
    const setFollowups = (followups: Snapshot["settings"]["followups"]) => {
      act(() => {
        queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
          prev ? { ...prev, settings: { ...prev.settings, followups } } : prev,
        );
      });
    };

    const chip = await screen.findByRole("button", { name: LABEL });
    const composer = screen.getByLabelText("Message") as HTMLTextAreaElement;
    fireEvent.click(chip);
    expect(composer.value).toBe(PROMPT);
    expect(sendMessage).not.toHaveBeenCalled();

    setFollowups({ enabled: false, sendOnClick: true });
    await waitFor(() => expect(screen.queryByRole("button", { name: LABEL })).toBeNull());

    setFollowups({ enabled: true, sendOnClick: false });
    const restored = await screen.findByRole("button", { name: LABEL });
    await waitFor(() => {
      const probe = screen.getByTestId("thread-state-probe");
      expect(probe.getAttribute("data-followups-enabled")).toBe("true");
      expect(probe.getAttribute("data-followups-send-on-click")).toBe("false");
    });
    fireEvent.change(composer, { target: { value: "" } });
    fireEvent.click(restored);
    expect(composer.value).toBe(PROMPT);
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.change(composer, { target: { value: "" } });
    setFollowups({ enabled: true, sendOnClick: true });
    await waitFor(() => {
      const probe = screen.getByTestId("thread-state-probe");
      expect(probe.getAttribute("data-followups-enabled")).toBe("true");
      expect(probe.getAttribute("data-followups-send-on-click")).toBe("true");
    });
    const immediate = screen.getByRole("button", { name: LABEL });
    fireEvent.click(immediate);
    fireEvent.click(immediate);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    expect(sendMessage).toHaveBeenCalledWith(session.id, { text: PROMPT }, "send", {
      clientMessageId: expect.any(String),
    });
    expect(composer.value).toBe("");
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
