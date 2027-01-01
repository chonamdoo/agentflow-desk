import type { EventEnvelope, SessionSnapshot, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { Toaster } from "sonner";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { LiveEffects } from "@/components/shell/live-effects";
import { ThreadView } from "@/components/thread/thread-view";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { liveClient } from "./support/realtime";

vi.mock("@tanstack/react-virtual", () => ({
  useVirtualizer: ({
    count,
    getItemKey,
  }: {
    count: number;
    getItemKey: (index: number) => string;
  }) => ({
    getTotalSize: () => count * 100,
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: getItemKey(index),
        start: index * 100,
      })),
    measureElement: () => {},
    scrollToIndex: () => {},
  }),
}));

const TS = "2026-12-28T00:00:00.000Z";
const LINE = "집 계정 한도 도달 → 회사 계정으로 이어서 실행";
let stop: (() => void) | undefined;
let show: (sessionId: string) => void = () => {};

function Screen() {
  const [sessionId, setSessionId] = useState("one");
  show = setSessionId;
  return <ThreadView sessionId={sessionId} />;
}

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.setState({
    disconnected: false,
    viewOnly: false,
    auth: "ok",
    hostInstanceId: "host-a",
  });
});

afterEach(() => {
  cleanup();
  stop?.();
  vi.restoreAllMocks();
  useTranscriptsStore.setState({ byId: {} });
});

function sessionSnapshot(id: string, projectId: string | null): SessionSnapshot {
  const threadId = `th-${id}`;
  const session = makeSession({
    id,
    projectId,
    role: "agent",
    status: "running",
    provider: "claude",
    purpose: id,
    workKey: `chat:${id}`,
    rootThreadId: threadId,
  });
  return {
    session,
    seq: 3,
    threads: [
      {
        id: threadId,
        sessionId: id,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: TS,
      },
    ],
    turns: [
      {
        id: `t-${id}`,
        threadId,
        sessionId: id,
        status: "running",
        kind: "work",
        startedAt: TS,
        completedAt: null,
        error: null,
      },
    ],
    items: [
      {
        sessionId: id,
        threadId,
        turnId: `t-${id}`,
        position: 0,
        createdAt: TS,
        updatedAt: TS,
        item: {
          id: `q-${id}`,
          kind: "user_message",
          status: "completed",
          input: { text: `질문 ${id}`, attachments: [] },
        },
      },
    ] as SessionSnapshot["items"],
    earlierTurns: 0,
    hasMoreTurns: false,
  };
}

async function openConversation() {
  const live = await liveClient();
  const projectId = live.snapshot.projects[0]?.id ?? null;
  const details = {
    one: sessionSnapshot("one", projectId),
    two: sessionSnapshot("two", projectId),
  };
  const snapshot: Snapshot = {
    ...live.snapshot,
    settings: {
      ...live.snapshot.settings,
      appearance: { ...live.snapshot.settings.appearance, language: "ko" },
    },
    sessions: [details.one.session, details.two.session],
  };
  let seq = snapshot.seq;
  let setSocket: (state: "open" | "closed") => void = () => {};
  const client: CodeDenClient = {
    ...createMockClient(),
    ...live.client,
    getSnapshot: async () => ({ ...snapshot, seq }),
    getSessionSnapshot: async (id: string) => details[id as "one" | "two"],
    onConnectionChange: (listener) => {
      setSocket = listener;
      return () => {};
    },
  };
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const router = createRouter({
    routeTree: createRootRoute({
      component: () => (
        <>
          <LiveEffects />
          <Toaster />
          <Screen />
        </>
      ),
    }),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });
  const subscribe = vi.spyOn(client, "subscribe");
  stop = startRealtime(client, queryClient);
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByText("질문 one");
  await waitFor(() => expect(subscribe).toHaveBeenCalled());
  act(() => setSocket("open"));
  const send = (event: Record<string, unknown>) =>
    act(() => {
      seq += 1;
      live.push({
        type: "events",
        events: [{ seq, sessionId: null, ts: TS, ...event } as unknown as EventEnvelope],
      });
    });
  const failover = (payload: Record<string, unknown> = {}) =>
    send({
      type: "provider.failover",
      payload: {
        scope: "session",
        reason: "usage_limit_reached",
        from: { provider: "claude", accountId: "home", accountLabel: "집 계정", model: null },
        to: { provider: "claude", accountId: "work", accountLabel: "회사 계정", model: null },
        resetsAt: null,
        targetId: "one",
        projectId,
        title: "t",
        body: "b",
        ...payload,
      },
    });
  return {
    send,
    failover,
    resync: (reason: "gap" | "projection_updated") =>
      act(() => live.push({ type: "resync", reason, seq })),
    setSocket: (state: "open" | "closed") => act(() => setSocket(state)),
    session: details.one.session,
  };
}

const line = () => screen.queryByTestId("failover-timeline-line")?.textContent ?? null;

it("shows one line under the message it interrupted and keeps it there as the answer grows", async () => {
  const { send, failover } = await openConversation();
  failover({ targetId: "two" });
  failover({ scope: "bot" });
  expect(line()).toBeNull();
  failover();
  expect(line()).toBe(LINE);
  expect(screen.getAllByText("회사 계정")).toHaveLength(1);
  send({
    sessionId: "one",
    type: "agent.item.completed",
    payload: {
      type: "item.completed",
      sessionId: "one",
      threadId: "th-one",
      turnId: "t-one",
      item: { id: "a-one", kind: "assistant_message", status: "completed", text: "이어서 답함" },
    },
  });
  const answer = await screen.findByText("이어서 답함");
  const shown = screen.getByTestId("failover-timeline-line");
  const follows = Node.DOCUMENT_POSITION_FOLLOWING;
  expect(screen.getByText("질문 one").compareDocumentPosition(shown) & follows).toBe(follows);
  expect(shown.compareDocumentPosition(answer) & follows).toBe(follows);
});

it("names the cause, and says so when no account is left", async () => {
  const { failover } = await openConversation();
  failover({ reason: "proactive_threshold" });
  expect(line()).toBe("집 계정 한도 임박 → 회사 계정으로 이어서 실행");
  failover({
    reason: "something_new",
    to: { provider: "claude", accountId: null, accountLabel: "학교", model: null },
  });
  expect(line()).toBe("집 계정 → 학교로 계정 전환");
  failover({ reason: "all_exhausted", to: null });
  expect(line()).toBe("집 계정 한도 도달 · 전환할 계정 없음");
  for (const hint of ["5pm (UTC)", "Apr 1 (UTC)"]) {
    failover({ reason: "all_exhausted", to: null, resetsAt: hint });
    expect(line()).toBe(`집 계정 한도 도달 · 전환할 계정 없음 · ${hint} 초기화`);
  }
  failover({ reason: "all_exhausted", to: null, resetsAt: "2099-01-02T00:00:00.000Z" });
  expect(line()).toMatch(/전환할 계정 없음 · 2099\.1\/\d \d\d:\d\d .*UTC.* 초기화$/);
});

it("names the models, not one account twice, when only the model changes", async () => {
  const { failover } = await openConversation();
  const home = { provider: "claude", accountId: "home", accountLabel: "집 계정" };
  const change = (from: string | null, to: string | null) =>
    failover({
      reason: "model_usage_limit_reached",
      from: { ...home, model: from },
      to: { ...home, model: to },
    });
  change("model-a", "model-b");
  expect(line()).toBe("model-a 한도 도달 → model-b로 이어서 실행");
  change(null, "model-b");
  expect(line()).toBe("집 계정 한도 도달 → model-b로 이어서 실행");
  change(null, null);
  expect(line()).toBe("집 계정 한도 도달 · 같은 계정으로 이어서 실행");
});

it("goes away with the conversation or the connection, not with ordinary updates", async () => {
  const { send, failover, resync, setSocket, session } = await openConversation();
  const appears = () => {
    failover();
    expect(line()).toBe(LINE);
  };
  appears();
  resync("projection_updated");
  send({ type: "session.updated", payload: { session: { ...session, title: "새 이름" } } });
  expect(line()).not.toBeNull();

  resync("gap");
  expect(line()).toBeNull();
  appears();
  setSocket("closed");
  expect(line()).toBeNull();
  setSocket("open");
  appears();
  act(() => useConnectionStore.setState({ hostInstanceId: "host-b" }));
  expect(line()).toBeNull();
  await screen.findByText("질문 one");
  appears();
  act(() => show("two"));
  await screen.findByText("질문 two");
  act(() => show("one"));
  await screen.findByText("질문 one");
  expect(line()).toBeNull();
  appears();
  send({
    type: "session.updated",
    payload: { session: { ...session, status: "archived", archivedAt: TS } },
  });
  expect(line()).toBeNull();
});

it("goes away when the conversation is deleted", async () => {
  const { send, failover } = await openConversation();
  failover();
  expect(line()).not.toBeNull();
  send({ type: "session.deleted", payload: { sessionId: "one", projectId: null } });
  expect(line()).toBeNull();
});
