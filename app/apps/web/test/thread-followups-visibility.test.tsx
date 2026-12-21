import type { Item, SessionSnapshot, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ThreadView } from "@/components/thread/thread-view";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { t } from "@/lib/i18n";
import { snapshotKey, useProjectArchived, useSnapshotData } from "@/lib/queries";
import { activeTurn } from "@/lib/transcript/reducer";
import { latestFollowups } from "@/lib/transcript/timeline";
import { useComposerStore } from "@/stores/composer";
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
    expect(sendMessage).toHaveBeenCalledWith(session.id, { text: PROMPT }, "send");
    expect(composer.value).toBe("");
  });

  it.each([
    { label: "running", opts: { id: "s-fu-running", running: true } },
    { label: "archived", opts: { id: "s-fu-archived", archived: true } },
    { label: "no suggestions", opts: { id: "s-fu-none", withSuggestions: false } },
  ])("hides followups when $label even with followups enabled", async ({ opts }) => {
    const { container, queryClient, session } = await setupThread(opts);
    await waitFor(() => {
      const transcript = useTranscriptsStore.getState().byId[opts.id];
      const threadId = transcript?.rootThreadId;
      expect(transcript?.sessionId).toBe(opts.id);
      expect(threadId).toBe(session.rootThreadId);
      if (!transcript || !threadId) throw new Error("transcript not retained");
      expect(transcript.items["m-1"]?.item).toMatchObject({
        kind: "assistant_message",
        text: "Past reply",
      });
      const snapshot = queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(snapshot?.sessions.some((s) => s.id === opts.id)).toBe(true);
      expect(
        container
          .querySelector("[data-retained-transcripts]")
          ?.getAttribute("data-retained-transcripts"),
      ).toBe("1");
      const probe = screen.getByTestId("thread-state-probe");
      expect(probe.getAttribute("data-followups-enabled")).toBe("true");
      expect(probe.getAttribute("data-project-archived")).toBe(String(Boolean(opts.archived)));
      if (opts.running) {
        expect(activeTurn(transcript, threadId)?.status).toBe("running");
      } else {
        expect(activeTurn(transcript, threadId)).toBeNull();
      }
      if (opts.archived) {
        expect(screen.getByRole("status").textContent).toContain(
          t("composer.archivedProjectReadonly"),
        );
        expect(latestFollowups(transcript, threadId)).toEqual([{ label: LABEL, prompt: PROMPT }]);
      }
      if (opts.withSuggestions === false) {
        expect(latestFollowups(transcript, threadId)).toBeNull();
      }
    });
    expect(screen.queryByRole("button", { name: LABEL })).toBeNull();
  });
});
