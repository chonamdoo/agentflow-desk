import type { SessionSnapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { act, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { createAppRouter } from "@/router";
import { useLayoutStore } from "@/stores/layout";
import "./focused-deeplink-setup";

describe("card-linked subagent deep-links under live events", () => {
  it("opens and preserves a card-linked subagent panel from ?item= when childThread.parentItemId is null", async () => {
    const base = createMockClient();
    const baseSnapshot = await base.getSnapshot();
    const baseSession = baseSnapshot.sessions[0];
    if (!baseSession) throw new Error("missing fixture session");
    const session = {
      ...baseSession,
      id: "s-card-deep",
      role: "agent" as const,
      rootThreadId: "t-root",
    };
    const rootThread = {
      id: "t-root",
      sessionId: "s-card-deep",
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      createdAt: "2026-11-21T00:00:00.000Z",
    };
    const childThread = {
      id: "c-old",
      sessionId: "s-card-deep",
      parentThreadId: "t-root",
      parentItemId: null,
      title: "Card-linked subagent",
      agentType: "reviewer",
      createdAt: "2026-11-21T00:01:00.000Z",
    };
    const lateThread = {
      ...childThread,
      id: "c-late",
      parentThreadId: childThread.id,
      title: "Nested card-linked subagent",
    };
    const cardLinkedSnapshot: SessionSnapshot = {
      seq: 10,
      session,
      threads: [rootThread],
      turns: [
        {
          id: "u20",
          sessionId: "s-card-deep",
          threadId: "t-root",
          status: "running",
          startedAt: "2026-11-21T00:05:00.000Z",
          rowId: 20,
          completedAt: null,
          error: null,
        },
      ],
      items: [],
      earlierTurns: 19,
      focused: {
        threads: [rootThread, childThread],
        turns: [
          {
            id: "u2",
            sessionId: "s-card-deep",
            threadId: "t-root",
            status: "completed",
            startedAt: "2026-11-21T00:02:00.000Z",
            rowId: 2,
            completedAt: "2026-11-21T00:02:30.000Z",
            error: null,
          },
          {
            id: "c-old-turn",
            sessionId: "s-card-deep",
            threadId: "c-old",
            status: "completed",
            startedAt: "2026-11-21T00:02:05.000Z",
            completedAt: "2026-11-21T00:02:25.000Z",
            error: null,
          },
        ],
        items: [
          {
            sessionId: "s-card-deep",
            threadId: "t-root",
            turnId: "u2",
            position: 4,
            item: {
              id: "sub-2",
              kind: "subagent",
              status: "completed",
              childThreadId: "c-old",
              agentType: "reviewer",
              prompt: "Inspect older turn",
            },
            createdAt: "2026-11-21T00:02:01.000Z",
            updatedAt: "2026-11-21T00:02:25.000Z",
          },
          {
            sessionId: "s-card-deep",
            threadId: "c-old",
            turnId: "c-old-turn",
            position: 0,
            item: {
              id: "c2-msg-1",
              kind: "assistant_message",
              status: "completed",
              text: "First older child message",
            },
            createdAt: "2026-11-21T00:02:06.000Z",
            updatedAt: "2026-11-21T00:02:06.000Z",
          },
          {
            sessionId: "s-card-deep",
            threadId: "c-old",
            turnId: "c-old-turn",
            position: 1,
            item: {
              id: "c2-msg-2",
              kind: "assistant_message",
              status: "completed",
              text: "Focused older child message",
            },
            createdAt: "2026-11-21T00:02:10.000Z",
            updatedAt: "2026-11-21T00:02:10.000Z",
          },
          {
            sessionId: "s-card-deep",
            threadId: "c-old",
            turnId: "c-old-turn",
            position: 2,
            item: {
              id: "sub-late",
              kind: "subagent",
              status: "in_progress",
              childThreadId: lateThread.id,
            },
            createdAt: "2026-11-21T00:02:12.000Z",
            updatedAt: "2026-11-21T00:02:12.000Z",
          },
        ],
      },
    };
    let currentSnapshot = cardLinkedSnapshot;
    const liveListeners: Array<(msg: UiServerMessage) => void> = [];
    const client = Object.assign(base, {
      getSnapshot: vi.fn(async () => ({ ...baseSnapshot, seq: 10, sessions: [session] })),
      getSessionSnapshot: vi.fn<typeof base.getSessionSnapshot>(async () => currentSnapshot),
      subscribe: vi.fn((_fromSeq, onMessage) => {
        liveListeners.push(onMessage);
        return () => {};
      }),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(client, queryClient);
    const router = createAppRouter(
      createMemoryHistory({ initialEntries: ["/sessions/s-card-deep?item=c2-msg-2"] }),
    );

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByText("Earlier turn");
    expect(await screen.findByText("First older child message")).toBeTruthy();
    expect(screen.getByText("Focused older child message")).toBeTruthy();
    expect(screen.queryByText(/You can't message a helper directly/)).toBeNull();
    expect(useLayoutStore.getState().childThread).toEqual({
      sessionId: "s-card-deep",
      threadId: "c-old",
      focusItemId: "c2-msg-2",
    });

    const focused = cardLinkedSnapshot.focused;
    if (!focused) throw new Error("missing focused turn fixture");
    const focusedRequests = () =>
      client.getSessionSnapshot.mock.calls.filter(([, query]) => query?.item === "c2-msg-2");
    expect(focusedRequests()).toHaveLength(1);
    await waitFor(() => expect(liveListeners.length).toBeGreaterThan(0));
    currentSnapshot = {
      ...cardLinkedSnapshot,
      seq: 11,
      focused: {
        ...focused,
        threads: [...focused.threads, lateThread],
        items: focused.items.map((entry) =>
          entry.item.id === "c2-msg-2" && entry.item.kind === "assistant_message"
            ? { ...entry, item: { ...entry.item, text: "Focused older child message updated" } }
            : entry,
        ),
      },
    };
    await act(async () => {
      for (const listener of liveListeners) {
        listener({
          type: "events",
          events: [
            {
              seq: 11,
              sessionId: "s-card-deep",
              type: "agent.thread.started",
              payload: {
                type: "thread.started",
                thread: {
                  id: lateThread.id,
                  parentThreadId: lateThread.parentThreadId ?? undefined,
                  parentItemId: lateThread.parentItemId ?? undefined,
                  title: lateThread.title ?? undefined,
                  agentType: lateThread.agentType ?? undefined,
                },
              },
              ts: "2026-11-21T00:20:05.000Z",
            },
          ],
        });
      }
    });
    stopRealtime();

    expect(await screen.findByText("Focused older child message updated")).toBeTruthy();
    expect(screen.queryByText("Focused older child message")).toBeNull();
    expect(focusedRequests()).toHaveLength(2);
    expect(screen.getByText("Earlier turn")).toBeTruthy();
    expect(screen.getByText("First older child message")).toBeTruthy();
    expect(useLayoutStore.getState().childThread).toEqual({
      sessionId: "s-card-deep",
      threadId: "c-old",
      focusItemId: "c2-msg-2",
    });
  });
});
