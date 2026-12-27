import type { Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { SubagentCard } from "@/components/thread/cards/subagent-card";
import { SubtasksSheet } from "@/components/thread/subtasks-sheet";
import { ThreadView } from "@/components/thread/thread-view";
import { ToolRow } from "@/components/thread/work/tool-row";
import { formatWorkingElapsed, WorkingCard } from "@/components/thread/working-card";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

afterEach(() => {
  vi.useRealTimers();
  useConnectionStore.getState().resetHostConnection();
  useLocaleStore.getState().setLanguage("en");
  useTranscriptsStore.setState({ byId: {}, subagentStopStatus: {} });
});

describe("WorkingCard", () => {
  it.each([
    [40_000, "40초"],
    [760_000, "12분 40초"],
    [3_599_999, "59분 59초"],
    [3_600_000, "1시간 0분"],
    [20_860_000, "5시간 47분"],
  ])("formats %i ms of work as %s", (elapsedMs, label) => {
    expect(formatWorkingElapsed(elapsedMs)).toBe(label);
  });

  it("synchronizes snapshot inbox state immediately when approving an inline ApprovalCard", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const respond = vi.fn(async () => undefined);
    const openApprovalItem = {
      id: "inbox-app-1",
      kind: "approval" as const,
      status: "open" as const,
      priority: "high" as const,
      notify: "needs_you" as const,
      title: "Run check",
      body: null,
      projectId: "p-1",
      sessionId: "sess-1",
      threadId: "th-1",
      itemId: "item-1",
      requestId: "req-sync-1",
      issue: null,
      pr: null,
      automationRunId: null,
      createdAt: "2026-11-27T06:00:00Z",
      updatedAt: "2026-11-27T06:00:00Z",
      resolvedAt: null,
      resolution: null,
    };

    const client = {
      ...baseClient,
      respond,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        inbox: [openApprovalItem],
      }),
    };

    const { queryClient } = renderWithClient(
      <ApprovalCard
        sessionId="sess-1"
        item={{
          id: "item-1",
          kind: "approval_request",
          status: "in_progress",
          requestId: "req-sync-1",
          action: "command",
          title: "Run check",
          options: ["allow_once", "deny"],
        }}
      />,
      client,
    );
    queryClient.setQueryData<Snapshot>(snapshotKey, {
      ...baseSnap,
      inbox: [openApprovalItem],
    });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.click(screen.getByRole("button", { name: /Approve/i }));

    await waitFor(() => {
      expect(respond).toHaveBeenCalledWith("sess-1", "req-sync-1", {
        kind: "approval",
        decision: "allow_once",
      });
    });
    await waitFor(() => {
      const updated = queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(updated?.inbox.find((i) => i.id === "inbox-app-1")?.status).toBe("resolved");
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
  });

  it("renders exactly one Stop button in ThreadView (composer only) with zero Stop buttons in subagent-wait-strip, queued-messages, or WorkingCard", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const session = makeSession({
      id: "s-unify-thread",
      projectId: "p-storefront",
      role: "agent",
      status: "running",
      provider: "claude",
      purpose: "Verify single composer stop",
      workKey: "issue:unify",
      rootThreadId: "th-unify",
    });
    const interrupt = vi.fn(async () => undefined);
    const client = {
      ...baseClient,
      interrupt,
      getSnapshot: async (): Promise<Snapshot> => ({
        ...baseSnap,
        sessions: [session, ...baseSnap.sessions],
      }),
      getSessionSnapshot: async () => ({
        session,
        seq: 3,
        threads: [
          {
            id: "th-unify",
            sessionId: session.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: "2026-11-27T06:00:00.000Z",
          },
        ],
        turns: [
          {
            id: "t-unify-1",
            threadId: "th-unify",
            sessionId: session.id,
            status: "running" as const,
            kind: "work" as const,
            startedAt: "2026-11-27T06:00:01.000Z",
            completedAt: null,
            error: null,
          },
        ],
        items: [
          {
            sessionId: session.id,
            threadId: "th-unify",
            turnId: "t-unify-1",
            position: 0,
            createdAt: "2026-11-27T06:00:02.000Z",
            updatedAt: "2026-11-27T06:00:02.000Z",
            item: {
              id: "sub-1",
              kind: "subagent" as const,
              status: "in_progress" as const,
              childThreadId: "th-child-1",
              agentType: "explore",
              description: "Inspecting workspace",
            },
          },
        ],
        earlierTurns: 0,
        hasMoreTurns: false,
      }),
      queue: {
        ...baseClient.queue,
        list: async () => [
          {
            id: "q-unify-1",
            sessionId: session.id,
            from: "user" as const,
            input: { text: "Next follow-up", attachments: [] },
            createdAt: "2026-11-27T06:00:03.000Z",
          },
        ],
      },
    };

    renderWithClient(<ThreadView sessionId={session.id} />, client, { withRouter: true });

    const subagentStrip = await screen.findByTestId("subagent-wait-strip");
    expect(within(subagentStrip).queryByRole("button", { name: /Stop|멈추기/i })).toBeNull();

    const queuedTray = await screen.findByTestId("queued-messages");
    expect(within(queuedTray).queryByRole("button", { name: /Stop|멈추기/i })).toBeNull();

    const stopButtons = await screen.findAllByRole("button", { name: /Stop|멈추기/i });
    expect(stopButtons).toHaveLength(1);
    expect(stopButtons[0]?.getAttribute("aria-label")).toBe("답변 멈추기");
    fireEvent.click(stopButtons[0] as HTMLElement);
    await waitFor(() => expect(interrupt).toHaveBeenCalledWith(session.id));
  });

  it("freezes elapsed time, suppresses late warnings, and pauses spinners while disconnected", () => {
    vi.useFakeTimers();
    const start = Date.parse("2026-12-27T00:00:00.000Z");
    vi.setSystemTime(start + 5_000);
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useConnectionStore.getState().resetHostConnection();
      useTranscriptsStore.getState().setSubagentStopStatus("sess-dc", "sub-stop", "stopping", "c1");
    });

    const view = renderWithClient(
      <>
        <WorkingCard
          startedAt={new Date(start).toISOString()}
          lastActivityAt={new Date(start).toISOString()}
          lateThresholdMs={10_000}
          subtaskCount={2}
          onOpenSubtasks={() => undefined}
        />
        <ToolRow
          sessionId="sess-dc"
          entry={{
            id: "tool-1",
            kind: "tool_call",
            toolKind: "command",
            toolName: "Bash",
            status: "in_progress",
            command: "echo hi",
          }}
        />
        <SubagentCard
          sessionId="sess-dc"
          item={{
            id: "sub-stop",
            kind: "subagent",
            status: "in_progress",
            childThreadId: "th-stop",
            description: "Stopping child",
          }}
        />
      </>,
      createMockClient(),
    );

    const card = screen.getByTestId("working-card");
    expect(card.getAttribute("data-status")).toBe("running");
    expect(card.querySelector(".el")?.textContent).toBe("5초");
    expect(screen.getByTestId("working-subtasks").className).toContain(
      "min-h-[var(--sz-control-sm)]",
    );
    expect(view.container.querySelectorAll(".animate-spin").length).toBeGreaterThanOrEqual(3);
    expect(view.container.querySelectorAll(".text-shine").length).toBeGreaterThanOrEqual(2);

    act(() => useConnectionStore.getState().markDisconnected(Date.now()));
    act(() => vi.advanceTimersByTime(25_000));

    expect(card.getAttribute("data-status")).toBe("running");
    expect(card.getAttribute("data-late")).toBeNull();
    expect(card.getAttribute("data-paused")).toBe("");
    expect(card.querySelector(".el")?.textContent).toBe("5초");
    expect(view.container.querySelectorAll(".animate-spin")).toHaveLength(0);
    expect(view.container.querySelectorAll(".text-shine")).toHaveLength(0);
  });

  it("drives every ticking card from one shared 1s timer that pauses while the tab is hidden", () => {
    vi.useFakeTimers();
    const start = Date.parse("2026-12-27T00:00:00.000Z");
    vi.setSystemTime(start + 5_000);
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const intervals = vi.spyOn(globalThis, "setInterval");
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    const startedAt = new Date(start).toISOString();

    try {
      const view = renderWithClient(
        <>
          <WorkingCard startedAt={startedAt} lateThresholdMs={0} />
          <WorkingCard startedAt={startedAt} lateThresholdMs={0} />
          <WorkingCard startedAt={startedAt} lateThresholdMs={0} />
        </>,
        createMockClient(),
      );
      const labels = () =>
        screen.getAllByTestId("working-card").map((card) => card.querySelector(".el")?.textContent);

      expect(intervals.mock.calls.filter(([, ms]) => ms === 1000)).toHaveLength(1);
      act(() => vi.advanceTimersByTime(1_000));
      expect(labels()).toEqual(["6초", "6초", "6초"]);

      hidden.mockReturnValue(true);
      act(() => document.dispatchEvent(new Event("visibilitychange")));
      act(() => vi.advanceTimersByTime(3_000));
      expect(labels()).toEqual(["6초", "6초", "6초"]);

      hidden.mockReturnValue(false);
      act(() => document.dispatchEvent(new Event("visibilitychange")));
      expect(labels()).toEqual(["9초", "9초", "9초"]);
      view.unmount();
    } finally {
      intervals.mockRestore();
      hidden.mockRestore();
    }
  });

  it("shows per-row elapsed time in SubtasksSheet from stats durationMs or start timestamp", () => {
    vi.useFakeTimers();
    const start = Date.parse("2026-12-27T00:00:00.000Z");
    vi.setSystemTime(start + 12_000);
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useConnectionStore.getState().resetHostConnection();
    });

    renderWithClient(
      <SubtasksSheet
        open
        subtasks={[
          {
            id: "sub-running",
            kind: "subagent",
            status: "in_progress",
            childThreadId: "th-1",
            description: "Running worker",
          },
          {
            id: "sub-done",
            kind: "subagent",
            status: "completed",
            childThreadId: "th-2",
            description: "Done worker",
            stats: { durationMs: 76_000 },
          },
        ]}
        startedAtById={{ "sub-running": new Date(start).toISOString() }}
        onSelect={() => undefined}
        onClose={() => undefined}
      />,
      createMockClient(),
    );

    const rows = screen.getAllByTestId("subtask-row");
    expect(rows[0]?.textContent).toContain("12초");
    expect(rows[1]?.textContent).toContain("1분 16초");

    act(() => vi.advanceTimersByTime(3_000));
    expect(rows[0]?.textContent).toContain("15초");

    act(() => useConnectionStore.getState().markDisconnected(Date.now()));
    act(() => vi.advanceTimersByTime(10_000));
    expect(rows[0]?.textContent).toContain("15초");
  });

  it("renders SubtasksSheet closed and open with real timers without infinite update loops", async () => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useConnectionStore.getState().resetHostConnection();
    });
    const startedAt = new Date(Date.now() - 2_000).toISOString();
    const subtasks = [
      {
        id: "sub-real",
        kind: "subagent" as const,
        status: "in_progress" as const,
        childThreadId: "th-real",
        description: "Real timer worker",
      },
    ];
    const view = renderWithClient(
      <SubtasksSheet
        open={false}
        subtasks={subtasks}
        startedAtById={{ "sub-real": startedAt }}
        onSelect={() => undefined}
        onClose={() => undefined}
      />,
      createMockClient(),
    );
    expect(screen.queryByTestId("subtasks-sheet")).toBeNull();
    await new Promise((resolve) => setTimeout(resolve, 2));
    view.rerender(
      <SubtasksSheet
        open
        subtasks={subtasks}
        startedAtById={{ "sub-real": startedAt }}
        onSelect={() => undefined}
        onClose={() => undefined}
      />,
    );
    await new Promise((resolve) => setTimeout(resolve, 2));
    expect(screen.getByTestId("subtasks-sheet")).toBeTruthy();
    expect(screen.getAllByTestId("subtask-row")).toHaveLength(1);
  });

  it("shows elapsed time frozen at disconnect when SubtasksSheet was closed during disconnect", () => {
    vi.useFakeTimers();
    const start = Date.parse("2026-12-27T01:00:00.000Z");
    vi.setSystemTime(start);
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useConnectionStore.getState().resetHostConnection();
    });
    const subtasks = [
      {
        id: "sub-closed-dc",
        kind: "subagent" as const,
        status: "in_progress" as const,
        childThreadId: "th-closed-dc",
        description: "Disconnected while closed",
      },
    ];
    const view = renderWithClient(
      <SubtasksSheet
        open={false}
        subtasks={subtasks}
        startedAtById={{ "sub-closed-dc": new Date(start).toISOString() }}
        onSelect={() => undefined}
        onClose={() => undefined}
      />,
      createMockClient(),
    );

    act(() => vi.advanceTimersByTime(2_500));
    act(() => useConnectionStore.getState().markDisconnected(start + 2_500));
    act(() => vi.advanceTimersByTime(10_000));

    view.rerender(
      <SubtasksSheet
        open
        subtasks={subtasks}
        startedAtById={{ "sub-closed-dc": new Date(start).toISOString() }}
        onSelect={() => undefined}
        onClose={() => undefined}
      />,
    );

    const row = screen.getByTestId("subtask-row");
    expect(row.textContent).toContain("2.5초");
    expect(row.textContent).not.toContain("0초");
    expect(row.textContent).not.toContain("12.5초");
  });
});
