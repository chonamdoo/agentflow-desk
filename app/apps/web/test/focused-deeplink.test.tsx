import type { InboxItem, SessionSnapshot, TranscriptMessage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { emptyTranscript, hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { createAppRouter } from "@/router";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";

beforeEach(() => {
  useTranscriptsStore.setState({ byId: {} });
  useLayoutStore.setState({ childThread: null, rightOpen: false, rightSheetOpen: false });
  if (!Element.prototype.scrollTo) {
    Element.prototype.scrollTo = () => {};
  }
  vi.spyOn(window, "scrollTo").mockImplementation(() => {});
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(800);
});

afterEach(() => {
  vi.restoreAllMocks();
});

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
    const watchListeners: Array<(msg: TranscriptMessage) => void> = [];
    const client = Object.assign(base, {
      getSnapshot: vi.fn(async () => ({ ...baseSnapshot, sessions: [session] })),
      getSessionSnapshot: vi.fn(async () => focusedSnapshot),
      watchSession: vi.fn((_sessionId, _seq, onMessage) => {
        watchListeners.push(onMessage);
        return () => {};
      }),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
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

    await act(async () => {
      const focused = focusedSnapshot.focused;
      const parentItem = focused?.items[0];
      if (!focused || !parentItem) throw new Error("missing focused turn fixture");
      for (const listener of watchListeners) {
        listener({
          type: "transcript",
          sessionId: "s-deep",
          seq: 11,
          threads: [childThread],
          turns: focused.turns,
          items: [
            parentItem,
            {
              sessionId: "s-deep",
              threadId: "c-old",
              turnId: "c-old-turn",
              position: 1,
              item: {
                id: "c2-msg-2",
                kind: "assistant_message",
                status: "completed",
                text: "Focused older child message updated",
              },
              createdAt: "2026-11-21T00:02:10.000Z",
              updatedAt: "2026-11-21T00:20:05.000Z",
            },
          ],
        });
      }
    });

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
    const watchListeners: Array<(msg: TranscriptMessage) => void> = [];
    const client = Object.assign(base, {
      getSnapshot: vi.fn(async () => ({ ...baseSnapshot, sessions: [session] })),
      getSessionSnapshot: vi.fn<typeof base.getSessionSnapshot>(async () => currentSnapshot),
      watchSession: vi.fn((_sessionId, _seq, onMessage) => {
        watchListeners.push(onMessage);
        return () => {};
      }),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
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
      for (const listener of watchListeners) {
        listener({
          type: "transcript",
          sessionId: "s-card-deep",
          seq: 11,
          threads: [lateThread],
          turns: [],
          items: [],
        });
      }
    });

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
    const watchListeners: Array<(msg: TranscriptMessage) => void> = [];
    const client = Object.assign(base, {
      getSnapshot: vi.fn(async () => ({ ...baseSnapshot, sessions: [session] })),
      getSessionSnapshot: vi.fn(async () => snapshot),
      watchSession: vi.fn((_sessionId, _seq, onMessage) => {
        watchListeners.push(onMessage);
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

    await act(async () => {
      for (const listener of watchListeners) {
        listener({
          type: "transcript",
          sessionId: "s-inbox-plan",
          seq: 11,
          threads: [],
          turns: snapshot.focused?.turns ?? [],
          items: [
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
              updatedAt: "2026-11-21T00:20:05.000Z",
            },
          ],
        });
      }
    });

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
