import type { RunnerConnectionStatus, Snapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import { type ComponentType, createElement, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { snapshotKey, useSnapshot } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";

let stop: (() => void) | undefined;
afterEach(() => stop?.());

/** A client with a real snapshot whose live messages the test sends. */
async function liveClient() {
  const snapshot = await createMockClient().getSnapshot();
  let push: (msg: UiServerMessage) => void = () => {};
  const client = {
    getSnapshot: async () => snapshot,
    subscribe: (_fromSeq: number, onMessage: (msg: UiServerMessage) => void) => {
      push = onMessage;
      return () => {};
    },
    onConnectionChange: () => () => {},
  } as unknown as CodeDenClient;
  return { snapshot, client, push: (msg: UiServerMessage) => push(msg) };
}

describe("realtime runner status", () => {
  it("applies a live runner update to the snapshot the pickers read", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    const runner: RunnerConnectionStatus = {
      ...snapshot.runner,
      state: "connected",
      providers: [
        {
          id: "codex",
          displayName: "Codex",
          capabilities: snapshot.runner.providers[0]?.capabilities ?? ({} as never),
          models: [
            {
              id: "gpt-6.1-sol",
              label: "GPT-6.1-Sol",
              efforts: ["low", "medium", "high", "xhigh", "max"],
              isDefault: true,
            },
          ],
        },
      ],
    };
    push({ type: "runner", runner });

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.runner.providers[0]?.models.map((m) => m.id)).toEqual(["gpt-6.1-sol"]);
    expect(cached?.sessions).toBe(snapshot.sessions);
    expect(useConnectionStore.getState().runner).toEqual(runner);
  });

  function outageItem(generatedAt: string) {
    return {
      id: "af:p-storefront:c1:run-1:pr_unreachable",
      kind: "run_failed" as const,
      status: "open" as const,
      priority: "high" as const,
      notify: "failure" as const,
      title: "PR unreachable: Feature",
      body: "GitHub PR polling failed: HTTP 503",
      projectId: "p-storefront",
      sessionId: null,
      threadId: null,
      itemId: null,
      requestId: null,
      issue: null,
      pr: null,
      automationRunId: null,
      attempts: 4,
      createdAt: generatedAt,
      updatedAt: generatedAt,
      resolvedAt: null,
      resolution: { af: { project: "p-storefront", cardKey: "c1", run: "run-1" } },
    };
  }

  it("applies live inbox updates for PR outage entry, recovery, and run replacement while preserving resolved items", async () => {
    const { snapshot, client, push } = await liveClient();
    const resolvedItem = snapshot.inbox.find((item) => item.status !== "open");
    const openItems = snapshot.inbox.filter((item) => item.status === "open");
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    const alert = outageItem(snapshot.generatedAt);
    push({ type: "inbox", items: [...openItems, alert] });
    const afterEntry = queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox ?? [];
    expect(afterEntry.some((item) => item.id === alert.id)).toBe(true);
    if (resolvedItem) {
      expect(afterEntry.some((item) => item.id === resolvedItem.id)).toBe(true);
    }

    push({ type: "inbox", items: openItems });
    const afterRecovery = queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox ?? [];
    expect(afterRecovery.some((item) => item.id === alert.id)).toBe(false);
    if (resolvedItem) {
      expect(afterRecovery.some((item) => item.id === resolvedItem.id)).toBe(true);
    }
  });

  function createMockWebSocketClass() {
    const sockets: MockWebSocket[] = [];
    class MockWebSocket {
      static readonly OPEN = 1;
      readyState = 0;
      onopen?: () => void;
      onmessage?: (event: { data: string }) => void;
      readonly send = vi.fn<(message: string) => void>();

      constructor() {
        sockets.push(this);
      }

      open() {
        this.readyState = MockWebSocket.OPEN;
        this.onopen?.();
      }

      receive(message: UiServerMessage) {
        this.onmessage?.({ data: JSON.stringify(message) });
      }

      close() {
        this.readyState = 3;
      }
    }
    return { MockWebSocket, sockets };
  }

  function snapshotHookWrapper(client: CodeDenClient, queryClient: QueryClient) {
    const Provider = ClientProvider as ComponentType<{
      client: CodeDenClient;
      children?: ReactNode;
    }>;
    return ({ children }: { children: ReactNode }) =>
      createElement(
        Provider,
        { client },
        createElement(QueryClientProvider, { client: queryClient }, children),
      );
  }

  it.each([
    { reason: "gap", snapshotOffset: 1, receivesResolution: false },
    { reason: "gap", snapshotOffset: 1, receivesResolution: true },
    { reason: "server_restarted", snapshotOffset: -1, receivesResolution: false },
  ] as const)(
    "keeps a live PR recovery through resync ($reason, resolution: $receivesResolution)",
    async ({ reason, snapshotOffset, receivesResolution }) => {
      const { MockWebSocket, sockets } = createMockWebSocketClass();

      const snapshot = await createMockClient().getSnapshot();
      const alert = outageItem(snapshot.generatedAt);
      const item = snapshot.inbox.find(
        (entry) => entry.status === "open" && !entry.id.startsWith("af:"),
      );
      if (!item) throw new Error("Expected an open regular inbox item");
      const resolved = snapshot.inbox.filter((item) => item.status !== "open");
      const initial = {
        ...snapshot,
        inbox: receivesResolution ? [alert, item, ...resolved] : [alert, ...resolved],
      };
      const httpSeq = snapshot.seq + snapshotOffset;
      const resolvedItem = {
        ...item,
        status: "resolved" as const,
        resolvedAt: snapshot.generatedAt,
      };
      const request = Promise.withResolvers<Snapshot>();
      const getSnapshot = vi
        .fn<CodeDenClient["getSnapshot"]>()
        .mockResolvedValueOnce(initial)
        .mockReturnValueOnce(request.promise);
      const socket = new RealtimeSocket("ws://localhost/ws");
      const client: CodeDenClient = {
        ...createMockClient(),
        getSnapshot,
        subscribe: socket.subscribe.bind(socket),
        onConnectionChange: socket.onState.bind(socket),
      };
      const queryClient = new QueryClient();
      const alertCount = () =>
        queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.inbox.filter((item) => item.id === alert.id).length;
      const counts: Array<number | undefined> = [];
      vi.stubGlobal("WebSocket", MockWebSocket);
      const offCache = queryClient.getQueryCache().subscribe(() => counts.push(alertCount()));
      const unwatch = socket.watch("session-1", snapshot.seq, () => {});
      stop = startRealtime(client, queryClient);

      try {
        await expect.poll(alertCount).toBe(1);
        const ws = sockets[0];
        if (!ws) throw new Error("Expected an active WebSocket");
        ws.open();
        ws.receive({ type: "resync", reason, seq: httpSeq });
        await expect.poll(() => getSnapshot.mock.calls.length).toBe(2);

        ws.receive({ type: "inbox", items: receivesResolution ? [item] : [] });
        expect(alertCount()).toBe(0);
        counts.length = 0;
        if (receivesResolution) {
          ws.receive({
            type: "events",
            events: [
              {
                seq: httpSeq + 1,
                ts: snapshot.generatedAt,
                sessionId: item.sessionId,
                type: "inbox.updated",
                payload: { item: resolvedItem },
              },
            ],
          });
        }
        request.resolve({ ...initial, seq: httpSeq });

        const expectedSeq = receivesResolution ? httpSeq + 1 : httpSeq;
        await expect
          .poll(() => ws.send)
          .toHaveBeenCalledWith(
            JSON.stringify({ type: "subscribe", fromSeq: expectedSeq, agentEvents: false }),
          );
        expect(alertCount()).toBe(0);
        expect(counts).not.toContain(1);
        expect(useConnectionStore.getState().seq).toBe(expectedSeq);
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual(
          receivesResolution ? [resolvedItem, ...resolved] : resolved,
        );
        expect(sockets).toEqual([ws]);
        expect(ws.readyState).toBe(MockWebSocket.OPEN);
      } finally {
        stop?.();
        unwatch();
        offCache();
        vi.unstubAllGlobals();
      }
    },
  );

  it.each([
    { scenario: "creation", resolvesBeforeSnapshot: false },
    { scenario: "newer resolution", resolvesBeforeSnapshot: true },
  ])(
    "keeps a live PR recovery and regular inbox $scenario through an invalidated useSnapshot refetch",
    async ({ resolvesBeforeSnapshot }) => {
      const { MockWebSocket, sockets } = createMockWebSocketClass();
      const snapshot = await createMockClient().getSnapshot();
      const alert = outageItem(snapshot.generatedAt);
      const item = snapshot.inbox.find(
        (entry) => entry.status === "open" && !entry.id.startsWith("af:"),
      );
      if (!item) throw new Error("Expected an open regular inbox item");
      const resolved = snapshot.inbox.filter((item) => item.status !== "open");
      const initial = {
        ...snapshot,
        seq: 1000,
        inbox: resolvesBeforeSnapshot ? [alert, item, ...resolved] : [alert, ...resolved],
      };
      const nextSeq = initial.seq + 1;
      const updatedGeneratedAt = "2026-11-23T00:00:00.000Z";
      const updatedItem = {
        ...item,
        status: "resolved" as const,
        updatedAt: updatedGeneratedAt,
        resolvedAt: updatedGeneratedAt,
      };
      const request = Promise.withResolvers<Response>();
      const fetchSnapshot = vi
        .fn<typeof fetch>()
        .mockResolvedValueOnce(Response.json(initial))
        .mockReturnValueOnce(request.promise);
      const client = createHttpClient("http://localhost");
      const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      const alertCount = () =>
        queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.inbox.filter((item) => item.id === alert.id).length;
      const counts: Array<number | undefined> = [];
      const hookCounts: Array<number | undefined> = [];
      vi.stubGlobal("WebSocket", MockWebSocket);
      vi.stubGlobal("fetch", fetchSnapshot);
      const offCache = queryClient.getQueryCache().subscribe(() => counts.push(alertCount()));
      stop = startRealtime(client, queryClient);

      const wrapper = snapshotHookWrapper(client, queryClient);
      let hook: ReturnType<typeof renderHook<ReturnType<typeof useSnapshot>, unknown>> | undefined;

      try {
        await expect.poll(alertCount).toBe(1);
        const ws = sockets[0];
        if (!ws) throw new Error("Expected an active WebSocket");
        ws.open();

        hook = renderHook(
          () => {
            const result = useSnapshot();
            hookCounts.push(result.data?.inbox.filter((item) => item.id === alert.id).length);
            return result;
          },
          { wrapper },
        );
        await expect.poll(() => hook?.result.current.data?.seq).toBe(initial.seq);
        expect(hookCounts).toContain(1);
        expect(fetchSnapshot).toHaveBeenCalledTimes(1);

        const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
        await expect.poll(() => fetchSnapshot.mock.calls.length).toBe(2);
        expect(fetchSnapshot).toHaveBeenLastCalledWith(
          "http://localhost/api/snapshot",
          expect.objectContaining({ method: "GET" }),
        );

        act(() => {
          ws.receive({ type: "inbox", items: resolvesBeforeSnapshot ? [item] : [] });
        });
        expect(alertCount()).toBe(0);
        await expect.poll(() => hookCounts.at(-1)).toBe(0);
        counts.length = 0;
        hookCounts.length = 0;

        const event = {
          seq: nextSeq,
          ts: updatedGeneratedAt,
          sessionId: item.sessionId,
          type: "inbox.created",
          payload: { item },
        } as const;
        if (resolvesBeforeSnapshot) {
          act(() => {
            ws.receive({
              type: "events",
              events: [
                {
                  ...event,
                  seq: nextSeq + 1,
                  type: "inbox.updated",
                  payload: { item: updatedItem },
                },
              ],
            });
          });
        }

        await act(async () => {
          request.resolve(
            Response.json({
              ...initial,
              seq: nextSeq,
              generatedAt: updatedGeneratedAt,
              inbox: [alert, item, ...resolved],
            }),
          );
          await invalidated;
        });

        const expectedSeq = resolvesBeforeSnapshot ? nextSeq + 1 : nextSeq;
        const expectedGeneratedAt = resolvesBeforeSnapshot
          ? initial.generatedAt
          : updatedGeneratedAt;
        const expectedInbox = [resolvesBeforeSnapshot ? updatedItem : item, ...resolved];
        await expect.poll(() => hook?.result.current.data?.seq).toBe(expectedSeq);

        if (!resolvesBeforeSnapshot) {
          act(() => ws.receive({ type: "events", events: [event] }));
        }

        expect(alertCount()).toBe(0);
        expect(counts).not.toContain(1);
        expect(hookCounts).not.toContain(1);
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual(expectedInbox);
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(expectedSeq);
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.generatedAt).toBe(
          expectedGeneratedAt,
        );
        expect(hook.result.current.data?.inbox).toEqual(expectedInbox);
        expect(hook.result.current.data?.generatedAt).toBe(expectedGeneratedAt);
        expect(sockets).toEqual([ws]);
        expect(ws.readyState).toBe(MockWebSocket.OPEN);
      } finally {
        hook?.unmount();
        stop?.();
        offCache();
        vi.unstubAllGlobals();
      }
    },
  );

  it("discards a useSnapshot response started before a server restart", async () => {
    const { MockWebSocket, sockets } = createMockWebSocketClass();
    const snapshot = await createMockClient().getSnapshot();
    const item = snapshot.inbox.find(
      (entry) => entry.status === "open" && !entry.id.startsWith("af:"),
    );
    if (!item) throw new Error("Expected an open regular inbox item");
    const alert = outageItem(snapshot.generatedAt);
    const initial = { ...snapshot, seq: 1000, inbox: [alert] };
    const restarted = { ...snapshot, seq: 10, inbox: [] };
    const current = {
      ...restarted,
      seq: 11,
      inbox: [item],
      generatedAt: "2026-11-23T00:00:00.000Z",
    };
    const oldRequest = Promise.withResolvers<Response>();
    const fetchSnapshot = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(initial))
      .mockReturnValueOnce(oldRequest.promise)
      .mockResolvedValueOnce(Response.json(restarted))
      .mockResolvedValueOnce(Response.json(current));
    const client = createHttpClient("http://localhost");
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const cached = () => queryClient.getQueryData<Snapshot>(snapshotKey);
    vi.stubGlobal("WebSocket", MockWebSocket);
    vi.stubGlobal("fetch", fetchSnapshot);
    stop = startRealtime(client, queryClient);
    const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

    try {
      await expect.poll(() => hook.result.current.data?.seq).toBe(1000);
      const ws = sockets[0];
      if (!ws) throw new Error("Expected an active WebSocket");
      ws.open();

      const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
      expect(fetchSnapshot).toHaveBeenCalledTimes(2);
      act(() => ws.receive({ type: "resync", reason: "server_restarted", seq: 10 }));
      await expect
        .poll(() => ws.send)
        .toHaveBeenCalledWith(
          JSON.stringify({ type: "subscribe", fromSeq: 10, agentEvents: false }),
        );
      await expect.poll(() => hook.result.current.data?.seq).toBe(10);

      await act(async () => {
        oldRequest.resolve(Response.json({ ...initial, seq: 1001 }));
        await invalidated;
      });
      expect(cached()).toEqual(restarted);
      await expect.poll(() => hook.result.current.data).toEqual(restarted);

      act(() =>
        ws.receive({
          type: "events",
          events: [
            {
              type: "inbox.created",
              seq: 11,
              ts: snapshot.generatedAt,
              sessionId: item.sessionId,
              payload: { item },
            },
          ],
        }),
      );
      expect(cached()).toMatchObject({ seq: 11, inbox: [item] });
      await act(() => queryClient.invalidateQueries({ queryKey: snapshotKey }));
      expect(fetchSnapshot).toHaveBeenCalledTimes(4);
      expect(cached()).toEqual(current);
      await expect.poll(() => hook.result.current.data).toEqual(current);
    } finally {
      hook.unmount();
      stop?.();
      vi.unstubAllGlobals();
    }
  });

  it("uses the HTTP approval projection alongside a newer live regular inbox resolution", async () => {
    const { snapshot, client, push } = await liveClient();
    const item = snapshot.inbox.find(
      (entry) => entry.status === "open" && !entry.id.startsWith("af:"),
    );
    if (!item) throw new Error("Expected an open regular inbox item");
    const alert = outageItem(snapshot.generatedAt);
    const approval = {
      ...alert,
      id: "af:p-storefront:c2:approval:0",
      kind: "approval" as const,
      notify: "needs_you" as const,
      title: "Review changes",
      body: null,
      attempts: 1,
      resolution: { af: { project: "p-storefront", cardKey: "c2", run: "run-2" } },
    };
    const initial = { ...snapshot, seq: 1000, inbox: [item, alert] };
    const resolved = { ...item, status: "resolved" as const, resolvedAt: snapshot.generatedAt };
    const request = Promise.withResolvers<Snapshot>();
    client.getSnapshot = vi
      .fn<CodeDenClient["getSnapshot"]>()
      .mockResolvedValueOnce(initial)
      .mockReturnValueOnce(request.promise);
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

    try {
      await expect.poll(() => hook.result.current.data?.seq).toBe(1000);
      const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
      expect(client.getSnapshot).toHaveBeenCalledTimes(2);
      act(() =>
        push({
          type: "events",
          events: [
            {
              type: "inbox.updated",
              seq: 1002,
              ts: snapshot.generatedAt,
              sessionId: item.sessionId,
              payload: { item: resolved },
            },
          ],
        }),
      );
      await act(async () => {
        request.resolve({ ...initial, seq: 1001, inbox: [item, approval] });
        await invalidated;
      });

      const expected = { seq: 1002, inbox: [resolved, approval] };
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)).toMatchObject(expected);
      await expect.poll(() => hook.result.current.data).toMatchObject(expected);
    } finally {
      hook.unmount();
    }
  });

  it("keeps the restarted snapshot when both requests finish before the cache write", async () => {
    const { snapshot, client, push } = await liveClient();
    const initial = { ...snapshot, seq: 1000 };
    const restarted = { ...snapshot, seq: 10 };
    const oldRequest = Promise.withResolvers<Snapshot>();
    const resyncRequest = Promise.withResolvers<Snapshot>();
    client.getSnapshot = vi
      .fn<CodeDenClient["getSnapshot"]>()
      .mockResolvedValueOnce(initial)
      .mockReturnValueOnce(oldRequest.promise)
      .mockReturnValueOnce(resyncRequest.promise);
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

    try {
      await expect.poll(() => hook.result.current.data?.seq).toBe(1000);
      const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
      act(() => push({ type: "resync", reason: "server_restarted", seq: 10 }));
      expect(client.getSnapshot).toHaveBeenCalledTimes(3);

      await act(async () => {
        resyncRequest.resolve(restarted);
        await Promise.resolve();
        oldRequest.resolve({ ...initial, seq: 1001 });
        await invalidated;
      });

      expect(useConnectionStore.getState().seq).toBe(10);
      expect(queryClient.getQueryData(snapshotKey)).toEqual(restarted);
      await expect.poll(() => hook.result.current.data).toEqual(restarted);
    } finally {
      hook.unmount();
    }
  });
});
