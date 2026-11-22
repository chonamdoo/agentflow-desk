import type { RunnerConnectionStatus, Snapshot, UiServerMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { snapshotKey } from "@/lib/queries";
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

  it("keeps a live PR recovery through a late resync snapshot on the same socket", async () => {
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

    const snapshot = await createMockClient().getSnapshot();
    const alert = outageItem(snapshot.generatedAt);
    const resolved = snapshot.inbox.filter((item) => item.status !== "open");
    const initial = { ...snapshot, inbox: [alert, ...resolved] };
    const nextSeq = snapshot.seq + 1;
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
      queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox.filter((item) => item.id === alert.id)
        .length;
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
      ws.receive({ type: "resync", reason: "gap", seq: nextSeq });
      await expect.poll(() => getSnapshot.mock.calls.length).toBe(2);

      ws.receive({ type: "inbox", items: [] });
      expect(alertCount()).toBe(0);
      counts.length = 0;
      request.resolve({ ...initial, seq: nextSeq });

      await expect.poll(() => useConnectionStore.getState().seq).toBe(nextSeq);
      expect(alertCount()).toBe(0);
      expect(counts).not.toContain(1);
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.inbox).toEqual(resolved);
      expect(ws.send).toHaveBeenCalledWith(
        JSON.stringify({ type: "subscribe", fromSeq: nextSeq, agentEvents: false }),
      );
      expect(sockets).toEqual([ws]);
      expect(ws.readyState).toBe(MockWebSocket.OPEN);
    } finally {
      stop?.();
      unwatch();
      offCache();
      vi.unstubAllGlobals();
    }
  });
});
