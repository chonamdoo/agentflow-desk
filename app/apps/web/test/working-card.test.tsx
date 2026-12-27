import type { Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ApprovalCard } from "@/components/thread/cards/approval-card";
import { ThreadView } from "@/components/thread/thread-view";
import { formatWorkingElapsed } from "@/components/thread/working-card";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { renderWithClient } from "./utils";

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
});
