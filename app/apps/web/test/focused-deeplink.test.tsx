import type { SessionSnapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { act, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { startRealtime } from "@/lib/realtime";
import { emptyTranscript, hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { createAppRouter } from "@/router";
import { useTranscriptsStore } from "@/stores/transcripts";
import "./focused-deeplink-setup";

describe("older item deep-links under live events", () => {
  it("finds an already loaded root turn through deep subagent cards and stops at a cycle", () => {
    const transcript = emptyTranscript("s-deep");
    transcript.rootThreadId = "thread-0";
    transcript.threads["thread-0"] = {
      id: "thread-0",
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      turnIds: ["root-turn"],
      itemIds: ["card-0"],
    };
    for (let depth = 0; depth < 64; depth += 1) {
      const id = `card-${depth}`;
      transcript.items[id] = {
        threadId: `thread-${depth}`,
        turnId: depth === 0 ? "root-turn" : `turn-${depth}`,
        item: {
          id,
          kind: "subagent",
          status: "completed",
          childThreadId: `thread-${depth + 1}`,
          agentType: "reviewer",
          prompt: "Inspect",
        },
      };
    }
    transcript.items.leaf = {
      threadId: "thread-64",
      turnId: "leaf-turn",
      item: { id: "leaf", kind: "assistant_message", status: "completed", text: "Found" },
    };
    expect(hasLoadedRootTurn(transcript, "leaf")).toBe(true);

    const rootCard = transcript.items["card-0"];
    if (!rootCard) throw new Error("expected the root card");
    rootCard.threadId = "thread-64";
    expect(hasLoadedRootTurn(transcript, "leaf")).toBe(false);
  });

  it("opens the focused child panel from the session route with only an item and keeps it through live updates", async () => {
    const base = createMockClient();
    const baseSnapshot = await base.getSnapshot();
    const baseSession = baseSnapshot.sessions[0];
    if (!baseSession) throw new Error("missing fixture session");
    const session = {
      ...baseSession,
      id: "s-deep",
      role: "agent" as const,
      rootThreadId: "t-root",
    };
    const rootThread = {
      id: "t-root",
      sessionId: "s-deep",
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      createdAt: "2026-11-21T00:00:00.000Z",
    };
    const childThread = {
      id: "c-old",
      sessionId: "s-deep",
      parentThreadId: "t-root",
      parentItemId: "sub-2",
      title: "Older subagent",
      agentType: "reviewer",
      createdAt: "2026-11-21T00:01:00.000Z",
    };
    const focusedSnapshot: SessionSnapshot = {
      seq: 10,
      session,
      threads: [rootThread],
      turns: [
        {
          id: "u20",
          sessionId: "s-deep",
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
        threads: [rootThread, childThread],
        turns: [
          {
            id: "u2",
            sessionId: "s-deep",
            threadId: "t-root",
            status: "completed",
            startedAt: "2026-11-21T00:02:00.000Z",
            rowId: 2,
            completedAt: "2026-11-21T00:02:30.000Z",
            error: null,
          },
          {
            id: "c-old-turn",
            sessionId: "s-deep",
            threadId: "c-old",
            status: "completed",
            startedAt: "2026-11-21T00:02:05.000Z",
            completedAt: "2026-11-21T00:02:25.000Z",
            error: null,
          },
        ],
        items: [
          {
            sessionId: "s-deep",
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
            sessionId: "s-deep",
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
            sessionId: "s-deep",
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
        ],
      },
    };
    const liveListeners: Array<(msg: UiServerMessage) => void> = [];
    const client = Object.assign(base, {
      getSnapshot: vi.fn(async () => ({ ...baseSnapshot, seq: 10, sessions: [session] })),
      getSessionSnapshot: vi.fn(async () => focusedSnapshot),
      subscribe: vi.fn((_fromSeq, onMessage) => {
        liveListeners.push(onMessage);
        return () => {};
      }),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stopRealtime = startRealtime(client, queryClient);
    const router = createAppRouter(
      createMemoryHistory({ initialEntries: ["/sessions/s-deep?item=c2-msg-2"] }),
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
    await waitFor(() => expect(liveListeners.length).toBeGreaterThan(0));

    await act(async () => {
      const focused = focusedSnapshot.focused;
      const parentItem = focused?.items[0];
      if (!focused || !parentItem) throw new Error("missing focused turn fixture");
      for (const listener of liveListeners) {
        listener({
          type: "events",
          events: [
            {
              seq: 11,
              sessionId: "s-deep",
              type: "agent.thread.started",
              payload: {
                type: "thread.started",
                thread: {
                  id: childThread.id,
                  parentThreadId: childThread.parentThreadId ?? undefined,
                  parentItemId: childThread.parentItemId ?? undefined,
                  title: childThread.title ?? undefined,
                  agentType: childThread.agentType ?? undefined,
                },
              },
              ts: "2026-11-21T00:20:05.000Z",
            },
            {
              seq: 12,
              sessionId: "s-deep",
              type: "agent.item.completed",
              payload: {
                type: "item.completed",
                threadId: "c-old",
                turnId: "c-old-turn",
                item: {
                  id: "c2-msg-2",
                  kind: "assistant_message",
                  status: "completed",
                  text: "Focused older child message updated",
                },
              },
              ts: "2026-11-21T00:20:05.000Z",
            },
          ],
        });
      }
    });
    stopRealtime();

    expect(screen.getByText("Earlier turn")).toBeTruthy();
    expect(screen.getByText("First older child message")).toBeTruthy();

    await act(async () => {
      useTranscriptsStore.setState((state) => {
        const prev = state.byId["s-deep"];
        if (!prev) throw new Error("missing live transcript");
        return {
          byId: {
            ...state.byId,
            "s-deep": {
              ...prev,
              threads: {
                ...prev.threads,
                "c-old": {
                  id: "c-old",
                  parentThreadId: "t-root",
                  parentItemId: "sub-2",
                  title: "Older subagent",
                  agentType: "reviewer",
                  itemIds: ["c2-msg-2"],
                  turnIds: ["c-old-turn"],
                },
              },
              items: {
                ...prev.items,
                "c2-msg-2": {
                  threadId: "c-old",
                  turnId: "c-old-turn",
                  position: 1,
                  item: {
                    id: "c2-msg-2",
                    kind: "assistant_message",
                    status: "completed",
                    text: "Orphaned update without parent root turn",
                  },
                },
              },
            },
          },
        };
      });
    });

    expect(screen.getByText("Earlier turn")).toBeTruthy();
    expect(screen.getByText("First older child message")).toBeTruthy();
  });
});
