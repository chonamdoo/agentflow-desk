import type { Snapshot } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { snapshotKey, useSnapshot } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";
import {
  approvalItem,
  createMockWebSocketClass,
  liveClient,
  outageItem,
  snapshotHookWrapper,
} from "./support/realtime";

let stop: (() => void) | undefined;
afterEach(() => stop?.());

describe("realtime inbox", () => {
  it("retries a failed resync and keeps the held approval until live inbox delivery", async () => {
    const { MockWebSocket, sockets } = createMockWebSocketClass();
    const snapshot = await createMockClient().getSnapshot();
    const approval = approvalItem(snapshot.generatedAt);
    const regular = snapshot.inbox.find((item) => !item.id.startsWith("af:"));
    if (!regular) throw new Error("Expected a regular inbox item");
    const held = {
      ...snapshot,
      seq: 1000,
      inbox: [approval],
      afInboxVersion: { serverId: "old", revision: 2 },
    };
    const degraded = { ...snapshot, seq: 10, inbox: [regular], afInboxVersion: undefined };
    const fetchSnapshot = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(held))
      .mockResolvedValueOnce(new Response(null, { status: 500 }))
      .mockResolvedValueOnce(Response.json(degraded));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    vi.stubGlobal("WebSocket", MockWebSocket);
    vi.stubGlobal("fetch", fetchSnapshot);
    vi.useFakeTimers();
    stop = startRealtime(createHttpClient("http://localhost"), queryClient);

    try {
      await vi.advanceTimersByTimeAsync(0);
      const ws = sockets[0];
      if (!ws) throw new Error("Expected an active WebSocket");
      ws.open();
      ws.receive({ type: "resync", reason: "server_restarted", seq: degraded.seq });
      await vi.advanceTimersByTimeAsync(0);
      expect(fetchSnapshot).toHaveBeenCalledTimes(2);
      expect(queryClient.getQueryData(snapshotKey)).toMatchObject(held);

      await vi.advanceTimersByTimeAsync(1000);
      expect(fetchSnapshot).toHaveBeenCalledTimes(3);
      expect(ws.send).toHaveBeenLastCalledWith(
        JSON.stringify({ type: "subscribe", fromSeq: degraded.seq, agentEvents: false }),
      );
      expect(queryClient.getQueryData(snapshotKey)).toMatchObject({
        seq: degraded.seq,
        inbox: [regular, approval],
        afInboxVersion: held.afInboxVersion,
      });
      expect(sockets).toEqual([ws]);
      ws.receive({
        type: "inbox",
        items: [regular],
        afInboxVersion: { serverId: "new", revision: 1 },
      });
      expect(queryClient.getQueryData(snapshotKey)).toMatchObject({ inbox: [regular] });
    } finally {
      stop?.();
      queryClient.clear();
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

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
        const expectedInbox =
          reason === "server_restarted"
            ? []
            : receivesResolution
              ? [resolvedItem, ...resolved]
              : resolved;
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual(expectedInbox);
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

  it("discards a useSnapshot response started before a server restart", async () => {
    const { MockWebSocket, sockets } = createMockWebSocketClass();
    const snapshot = await createMockClient().getSnapshot();
    const item = snapshot.inbox.find(
      (entry) => entry.status === "open" && !entry.id.startsWith("af:"),
    );
    if (!item) throw new Error("Expected an open regular inbox item");
    const alert = outageItem(snapshot.generatedAt);
    const resolved = { ...item, status: "resolved" as const, resolvedAt: snapshot.generatedAt };
    const initial = { ...snapshot, seq: 1000, inbox: [alert, resolved] };
    const restarted = { ...snapshot, seq: 10, inbox: [] };
    const current = {
      ...restarted,
      seq: 11,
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

      await act(() => queryClient.invalidateQueries({ queryKey: snapshotKey }));
      expect(fetchSnapshot).toHaveBeenCalledTimes(4);
      expect(cached()).toEqual(current);
      await expect.poll(() => hook.result.current.data).toEqual(current);
      act(() =>
        ws.receive({
          type: "events",
          events: [
            {
              type: "inbox.created",
              seq: 12,
              ts: snapshot.generatedAt,
              sessionId: item.sessionId,
              payload: { item },
            },
          ],
        }),
      );
      expect(cached()).toMatchObject({ seq: 12, inbox: [item] });
    } finally {
      hook.unmount();
      stop?.();
      vi.unstubAllGlobals();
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
  it("keeps the resynced approval when an earlier HTTP response arrives before the next WS inbox", async () => {
    const { snapshot, client, push } = await liveClient();
    const alert = outageItem(snapshot.generatedAt);
    const approval = approvalItem(snapshot.generatedAt);
    const version = { serverId: "server-1", revision: 1 };
    const initial = { ...snapshot, seq: 1000, inbox: [alert], afInboxVersion: version };
    const resynced = {
      ...initial,
      seq: 52000,
      inbox: [approval],
      afInboxVersion: { ...version, revision: 3 },
    };
    const oldRequest = Promise.withResolvers<Snapshot>();
    client.getSnapshot = vi
      .fn<CodeDenClient["getSnapshot"]>()
      .mockResolvedValueOnce(initial)
      .mockReturnValueOnce(oldRequest.promise)
      .mockResolvedValueOnce(resynced);
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

    try {
      await expect.poll(() => hook.result.current.data?.inbox).toEqual([alert]);
      const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
      expect(client.getSnapshot).toHaveBeenCalledTimes(2);
      act(() => push({ type: "resync", reason: "too_far_behind", seq: resynced.seq }));
      await expect.poll(() => hook.result.current.data).toEqual(resynced);

      await act(async () => {
        oldRequest.resolve({
          ...initial,
          seq: 1001,
          afInboxVersion: { ...version, revision: 2 },
        });
        await invalidated;
      });
      expect(queryClient.getQueryData(snapshotKey)).toEqual(resynced);
      await expect.poll(() => hook.result.current.data).toEqual(resynced);
    } finally {
      hook.unmount();
    }
  });

  it("ignores WS messages from the previous server after HTTP reads the replacement server", async () => {
    const { snapshot, client, push } = await liveClient();
    const alert = outageItem(snapshot.generatedAt);
    const approval = approvalItem(snapshot.generatedAt);
    const oldVersion = { serverId: "server-1", revision: 100 };
    const newVersion = { serverId: "server-2", revision: 1 };
    const initial = { ...snapshot, inbox: [alert], afInboxVersion: oldVersion };
    const replacement = { ...snapshot, inbox: [approval], afInboxVersion: newVersion };
    client.getSnapshot = vi
      .fn<CodeDenClient["getSnapshot"]>()
      .mockResolvedValueOnce(initial)
      .mockResolvedValueOnce(replacement);
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

    try {
      await expect.poll(() => hook.result.current.data).toEqual(initial);
      await act(() => queryClient.invalidateQueries({ queryKey: snapshotKey }));
      await expect.poll(() => hook.result.current.data).toEqual(replacement);
      act(() =>
        push({ type: "inbox", items: [alert], afInboxVersion: { ...oldVersion, revision: 101 } }),
      );
      expect(queryClient.getQueryData(snapshotKey)).toEqual(replacement);

      act(() => push({ type: "inbox", items: [], afInboxVersion: { ...newVersion, revision: 2 } }));
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual([]);
    } finally {
      hook.unmount();
    }
  });
});
