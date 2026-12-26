import type { Item, SessionSnapshot, Snapshot } from "@codeden/contracts";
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
});

async function setupThread(opts: {
  id: string;
  running?: boolean;
  archived?: boolean;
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
    provider: "claude",
    purpose: "Past completed followup test",
    workKey: `issue:${opts.id}`,
    rootThreadId: threadId,
  });
  const sendMessage = vi.fn(async () => undefined);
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
  };
}

describe("ThreadView follow-up visibility", () => {
  it("shows one inline suggestion inside an empty composer and supports Tab, arrows, Esc, IME guard, gating, and sendOnClick", async () => {
    const { queryClient, session, sendMessage } = await setupThread({ id: "s-followups-toggle" });
    const setFollowups = (followups: Snapshot["settings"]["followups"]) => {
      act(() => {
        queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
          prev ? { ...prev, settings: { ...prev.settings, followups } } : prev,
        );
      });
    };

    const composer = (await screen.findByLabelText("Message")) as HTMLTextAreaElement;
    await screen.findByTestId("composer-followup-suggestion");
    expect(composer.placeholder).toBe(PROMPT);

    fireEvent.keyDown(composer, { key: "Enter" });
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.keyDown(composer, { key: "Tab", isComposing: true });
    expect(composer.value).toBe("");
    fireEvent.keyDown(composer, { key: "Tab", keyCode: 229 });
    expect(composer.value).toBe("");

    fireEvent.keyDown(composer, { key: "ArrowDown" });
    expect(composer.placeholder).toBe(PROMPT_2);
    expect(screen.getByTestId("composer-followup-cycle").textContent).toBe("2/2");

    fireEvent.keyDown(composer, { key: "ArrowUp" });
    expect(composer.placeholder).toBe(PROMPT);

    fireEvent.click(screen.getByTestId("composer-followup-cycle"));
    expect(composer.placeholder).toBe(PROMPT_2);

    fireEvent.click(screen.getByTestId("composer-followup-apply"));
    expect(composer.value).toBe(PROMPT_2);
    expect(sendMessage).not.toHaveBeenCalled();
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();

    fireEvent.change(composer, { target: { value: "" } });
    await screen.findByTestId("composer-followup-suggestion");
    fireEvent.keyDown(composer, { key: "Escape" });
    expect(screen.queryByTestId("composer-followup-suggestion")).toBeNull();
    expect(composer.value).toBe("");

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
    expect(composer.value).toBe(PROMPT);
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.change(composer, { target: { value: "" } });
    setFollowups({ enabled: true, sendOnClick: true });
    await waitFor(() => {
      const probe = screen.getByTestId("thread-state-probe");
      expect(probe.getAttribute("data-followups-send-on-click")).toBe("true");
    });

    fireEvent.keyDown(composer, { key: "Tab" });
    expect(composer.value).toBe(PROMPT);
    expect(sendMessage).not.toHaveBeenCalled();

    fireEvent.change(composer, { target: { value: "" } });
    const immediate = await screen.findByTestId("composer-followup-apply");
    fireEvent.click(immediate);
    fireEvent.click(immediate);
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    expect(sendMessage).toHaveBeenCalledWith(session.id, { text: PROMPT }, "send", {
      clientMessageId: expect.any(String),
    });
    expect(composer.value).toBe("");
  });
});
