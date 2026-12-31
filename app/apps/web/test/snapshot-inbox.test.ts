import type { Snapshot } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey, useOptionalSnapshotData, useSnapshot, useSnapshotData } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { useConnectionStore } from "@/stores/connection";
import {
  approvalItem,
  createMockWebSocketClass,
  liveClient,
  outageItem,
  snapshotHookWrapper,
  stubSnapshotFetch,
} from "./support/realtime";

let stop: (() => void) | undefined;

describe("snapshot inbox refetch", () => {
  beforeEach(() => {
    const initialConnection = useConnectionStore.getState();
    initialConnection.setHostMode("normal", "boot");
    return () => {
      stop?.();
      stop = undefined;
      useConnectionStore.setState(initialConnection, true);
    };
  });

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
      stubSnapshotFetch(fetchSnapshot);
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

  it("uses the HTTP approval projection alongside a newer live regular inbox resolution", async () => {
    const { snapshot, client, push } = await liveClient();
    const item = snapshot.inbox.find(
      (entry) => entry.status === "open" && !entry.id.startsWith("af:"),
    );
    if (!item) throw new Error("Expected an open regular inbox item");
    const alert = outageItem(snapshot.generatedAt);
    const approval = approvalItem(snapshot.generatedAt);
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

  it("keeps an approval captured over HTTP after the WS recovery at the same event seq", async () => {
    const { MockWebSocket, sockets } = createMockWebSocketClass();
    const snapshot = await createMockClient().getSnapshot();
    const alert = outageItem(snapshot.generatedAt);
    const approval = approvalItem(snapshot.generatedAt);
    const version = { serverId: "server-1", revision: 1 };
    const initial = { ...snapshot, seq: 1000, inbox: [alert], afInboxVersion: version };
    const recovery = {
      type: "inbox" as const,
      items: [],
      afInboxVersion: { ...version, revision: 2 },
    };
    const request = Promise.withResolvers<Response>();
    const fetchSnapshot = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(Response.json(initial))
      .mockReturnValueOnce(request.promise);
    const client = createHttpClient("http://localhost");
    const queryClient = new QueryClient();
    vi.stubGlobal("WebSocket", MockWebSocket);
    stubSnapshotFetch(fetchSnapshot);
    stop = startRealtime(client, queryClient);
    const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

    try {
      await expect.poll(() => hook.result.current.data?.inbox).toEqual([alert]);
      const ws = sockets[0];
      if (!ws) throw new Error("Expected an active WebSocket");
      ws.open();
      const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
      expect(fetchSnapshot).toHaveBeenCalledTimes(2);
      act(() => ws.receive(recovery));
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual([]);

      await act(async () => {
        request.resolve(
          Response.json({
            ...initial,
            inbox: [approval],
            afInboxVersion: { ...version, revision: 3 },
          }),
        );
        await invalidated;
      });
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual([approval]);
      await expect.poll(() => hook.result.current.data?.inbox).toEqual([approval]);
      act(() => ws.receive(recovery));
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual([approval]);
    } finally {
      hook.unmount();
      stop?.();
      vi.unstubAllGlobals();
    }
  });

  it.each([
    { serverId: "old", revision: 101, expectedRevision: 3 },
    { serverId: "replacement", revision: 2, expectedRevision: 3 },
    { serverId: "replacement", revision: 4, expectedRevision: 4 },
  ])(
    "reconciles HTTP $serverId revision $revision with WS replacement revision 3 after resync",
    async ({ serverId, revision, expectedRevision }) => {
      const { snapshot, client, push } = await liveClient();
      const alert = outageItem(snapshot.generatedAt);
      const approval = approvalItem(snapshot.generatedAt);
      const initial = {
        ...snapshot,
        seq: 1000,
        inbox: [alert],
        afInboxVersion: { serverId: "old", revision: 100 },
      };
      const version = { serverId: "replacement", revision: 1 };
      const restarted = { ...snapshot, seq: 10, inbox: [], afInboxVersion: version };
      const request = Promise.withResolvers<Snapshot>();
      client.getSnapshot = vi
        .fn<CodeDenClient["getSnapshot"]>()
        .mockResolvedValueOnce(initial)
        .mockReturnValueOnce(request.promise)
        .mockResolvedValueOnce(restarted);
      const queryClient = new QueryClient();
      stop = startRealtime(client, queryClient);
      const hook = renderHook(useSnapshot, { wrapper: snapshotHookWrapper(client, queryClient) });

      try {
        await expect.poll(() => hook.result.current.data).toEqual(initial);
        const invalidated = queryClient.invalidateQueries({ queryKey: snapshotKey });
        expect(client.getSnapshot).toHaveBeenCalledTimes(2);
        act(() => push({ type: "resync", reason: "server_restarted", seq: restarted.seq }));
        await expect.poll(() => hook.result.current.data).toEqual(restarted);

        const live = {
          type: "inbox" as const,
          items: [],
          afInboxVersion: { ...version, revision: 3 },
        };
        act(() => push(live));
        expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.afInboxVersion).toEqual(
          live.afInboxVersion,
        );
        await act(async () => {
          request.resolve({
            ...(serverId === version.serverId ? restarted : { ...initial, seq: 1001 }),
            inbox: [approval],
            afInboxVersion: { serverId, revision },
          });
          await invalidated;
        });
        const expected = {
          ...restarted,
          inbox: expectedRevision === 4 ? [approval] : [],
          afInboxVersion: { ...version, revision: expectedRevision },
        };
        expect(queryClient.getQueryData(snapshotKey)).toEqual(expected);
        await expect.poll(() => hook.result.current.data).toEqual(expected);
        act(() => push(live));
        expect(queryClient.getQueryData(snapshotKey)).toEqual(expected);
      } finally {
        hook.unmount();
      }
    },
  );

  it("skips rerendering unrelated snapshot selectors when another session updates", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const target = baseSnapshot.sessions[0];
    const other = baseSnapshot.sessions[1];
    if (!target || !other) throw new Error("Expected at least two sessions");
    const initial: Snapshot = { ...baseSnapshot, af: undefined };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(snapshotKey, initial);
    const wrapper = snapshotHookWrapper(client, queryClient);

    let projectsRenders = 0;
    let filteredRenders = 0;
    let optionalCapsRenders = 0;
    let loadedUndefinedRenders = 0;
    let otherTitleRenders = 0;

    const projectsHook = renderHook(
      () => {
        projectsRenders += 1;
        return useSnapshotData((s) => s.projects, []);
      },
      { wrapper },
    );
    const filteredHook = renderHook(
      () => {
        filteredRenders += 1;
        return useSnapshotData((s) => s.sessions.filter((x) => x.id === target.id), []);
      },
      { wrapper },
    );
    const optionalCapsHook = renderHook(
      () => {
        optionalCapsRenders += 1;
        return useOptionalSnapshotData((s) => s.capabilities, undefined);
      },
      { wrapper },
    );
    const loadedUndefinedHook = renderHook(
      () => {
        loadedUndefinedRenders += 1;
        return useSnapshotData((s) => s.af?.hold, null);
      },
      { wrapper },
    );
    const otherTitleHook = renderHook(
      () => {
        otherTitleRenders += 1;
        return useSnapshotData((s) => s.sessions.find((x) => x.id === other.id)?.title, undefined);
      },
      { wrapper },
    );

    try {
      const projectsBefore = projectsRenders;
      const filteredBefore = filteredRenders;
      const optionalCapsBefore = optionalCapsRenders;
      const loadedUndefinedBefore = loadedUndefinedRenders;
      const otherTitleBefore = otherTitleRenders;

      act(() => {
        queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
          prev
            ? applyDomainEvent(prev, {
                seq: prev.seq + 1,
                sessionId: other.id,
                ts: prev.generatedAt,
                type: "session.updated",
                payload: { session: { ...other, title: "Updated session title" } },
              })
            : prev,
        );
      });

      await waitFor(() => expect(otherTitleHook.result.current).toBe("Updated session title"));
      expect(projectsRenders).toBe(projectsBefore);
      expect(filteredRenders).toBe(filteredBefore);
      expect(optionalCapsRenders).toBe(optionalCapsBefore);
      expect(loadedUndefinedRenders).toBe(loadedUndefinedBefore);
      expect(loadedUndefinedHook.result.current).toBeUndefined();
      expect(otherTitleRenders).toBe(otherTitleBefore + 1);
    } finally {
      projectsHook.unmount();
      filteredHook.unmount();
      optionalCapsHook.unmount();
      loadedUndefinedHook.unmount();
      otherTitleHook.unmount();
    }
  });
});
