import type { InboxItem, SessionSnapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { useTranscriptsStore } from "@/stores/transcripts";
import "./focused-deeplink-setup";

describe("INBOX plan deep-links under live events", () => {
  it("preserves INBOX plan context when the unloaded plan turn shares the loaded turn's timestamp", async () => {
    const base = createMockClient();
    const baseSnapshot = await base.getSnapshot();
    const baseSession = baseSnapshot.sessions[0];
    if (!baseSession) throw new Error("missing fixture session");
    const session = {
      ...baseSession,
      id: "s-inbox-plan",
      rootThreadId: "t-root",
    };
    const rootThread = {
      id: "t-root",
      sessionId: "s-inbox-plan",
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      createdAt: "2026-11-21T00:00:00.000Z",
    };
    const snapshot: SessionSnapshot = {
      seq: 10,
      session,
      threads: [rootThread],
      turns: [
        {
          id: "u20",
          sessionId: "s-inbox-plan",
          threadId: "t-root",
          status: "running",
          startedAt: "2026-11-21T00:02:00.000Z",
          rowId: 20,
          completedAt: null,
          error: null,
        },
      ],
      items: [],
      earlierTurns: 19,
      focused: {
        threads: [rootThread],
        turns: [
          {
            id: "u2",
            sessionId: "s-inbox-plan",
            threadId: "t-root",
            status: "completed",
            startedAt: "2026-11-21T00:02:00.000Z",
            rowId: 2,
            completedAt: "2026-11-21T00:02:30.000Z",
            error: null,
          },
        ],
        items: [
          {
            sessionId: "s-inbox-plan",
            threadId: "t-root",
            turnId: "u2",
            position: 4,
            item: {
              id: "plan-2",
              kind: "plan",
              status: "completed",
              text: "Ship the migration carefully",
            },
            createdAt: "2026-11-21T00:02:05.000Z",
            updatedAt: "2026-11-21T00:02:05.000Z",
          },
          {
            sessionId: "s-inbox-plan",
            threadId: "t-root",
            turnId: "u2",
            position: 5,
            item: {
              id: "apr-2",
              kind: "approval_request",
              status: "in_progress",
              requestId: "req-2",
              action: "plan",
              title: "Approve the plan and start implementing",
              options: ["allow_once", "deny"],
            },
            createdAt: "2026-11-21T00:02:10.000Z",
            updatedAt: "2026-11-21T00:02:10.000Z",
          },
        ],
      },
    };
    const liveListeners: Array<(msg: UiServerMessage) => void> = [];
    const client = Object.assign(base, {
      getSnapshot: vi.fn(async () => ({ ...baseSnapshot, seq: 10, sessions: [session] })),
      getSessionSnapshot: vi.fn(async () => snapshot),
      subscribe: vi.fn((_fromSeq, onMessage) => {
        liveListeners.push(onMessage);
        return () => {};
      }),
    });
    const inboxItem: InboxItem = {
      id: "ib-plan",
      kind: "approval",
      status: "open",
      priority: "normal",
      notify: "needs_you",
      title: "Approve plan",
      body: null,
      projectId: session.projectId,
      sessionId: "s-inbox-plan",
      threadId: "t-root",
      itemId: "apr-2",
      requestId: "req-2",
      issue: null,
      pr: null,
      automationRunId: null,
      attempts: 1,
      createdAt: "2026-11-21T00:02:10.000Z",
      updatedAt: "2026-11-21T00:02:10.000Z",
      resolvedAt: null,
      resolution: null,
    };

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(client, queryClient);
    const router = createRouter({
      routeTree: createRootRoute({
        component: () => <InboxEntry item={inboxItem} />,
      }),
      history: createMemoryHistory({ initialEntries: ["/"] }),
    });

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByText("Ship the migration carefully");
    await waitFor(() => expect(liveListeners.length).toBeGreaterThan(0));

    await act(async () => {
      for (const listener of liveListeners) {
        listener({
          type: "events",
          events: [
            {
              seq: 11,
              sessionId: "s-inbox-plan",
              type: "agent.item.updated",
              payload: {
                type: "item.updated",
                threadId: "t-root",
                turnId: "u2",
                item: {
                  id: "apr-2",
                  kind: "approval_request",
                  status: "in_progress",
                  requestId: "req-2",
                  action: "plan",
                  title: "Approve the plan and start implementing",
                  options: ["allow_once", "deny"],
                },
              },
              ts: "2026-11-21T00:20:05.000Z",
            },
          ],
        });
      }
    });
    stopRealtime();

    expect(screen.getByText("Ship the migration carefully")).toBeTruthy();

    await act(async () => {
      useTranscriptsStore.setState((state) => {
        const prev = state.byId["s-inbox-plan"];
        if (!prev) throw new Error("missing live transcript");
        return {
          byId: {
            ...state.byId,
            "s-inbox-plan": {
              ...prev,
              items: {
                ...prev.items,
                "apr-2": {
                  threadId: "t-root",
                  turnId: "u2",
                  position: 5,
                  item: {
                    id: "apr-2",
                    kind: "approval_request",
                    status: "in_progress",
                    requestId: "req-2",
                    action: "plan",
                    title: "Approve the plan and start implementing",
                    options: ["allow_once", "deny"],
                  },
                },
              },
            },
          },
        };
      });
    });

    expect(screen.getByText("Ship the migration carefully")).toBeTruthy();
  });
});
