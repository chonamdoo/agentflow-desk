import { afterEach, describe, expect, it, vi } from "vitest";
import { createHttpClient } from "../src/lib/api/http-client";
import { RealtimeSocket } from "../src/lib/api/realtime-socket";
import { RemoteContinuityLifecycle } from "../src/lib/remote/remote-continuity-lifecycle";
import { useConnectionStore } from "../src/stores/connection";

interface FakeSocket {
  readyState: number;
  onopen: (() => void) | null;
  onmessage: ((e: { data: string }) => void) | null;
  onclose: ((e: { code: number; reason: string }) => void) | null;
  send: (data: string) => void;
  close: () => void;
}

afterEach(() => {
  vi.unstubAllGlobals();
  useConnectionStore.getState().setAuth("ok");
});

describe("RemoteContinuityLifecycle wiring regressions", () => {
  it("blocks duplicate, unknown-outcome, and revoked sendMessage before fetch, keeps readonly 403 unrevoked, and recovers after unauthorized to ok", async () => {
    const fetchMock = vi.fn<typeof fetch>();
    vi.stubGlobal("fetch", fetchMock);
    const client = createHttpClient("https://host-r2.example");

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    await client.sendMessage("sess-1", { text: "hi" }, "send", {
      clientMessageId: "dup-1",
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    await expect(
      client.sendMessage("sess-1", { text: "hi" }, "send", {
        clientMessageId: "dup-1",
      }),
    ).rejects.toMatchObject({ status: 409, code: "duplicate_settled" });
    expect(fetchMock).toHaveBeenCalledTimes(1);

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ error: { code: "readonly_forbidden", message: "ro" } }), {
        status: 403,
      }),
    );
    await expect(
      client.sendMessage("sess-1", { text: "ro" }, "send", {
        clientMessageId: "ro-1",
      }),
    ).rejects.toMatchObject({ status: 403 });

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    await client.sendMessage("sess-1", { text: "after-ro" }, "send", {
      clientMessageId: "after-ro-1",
    });
    expect(fetchMock).toHaveBeenCalledTimes(3);

    fetchMock.mockRejectedValueOnce(new TypeError("network down"));
    await expect(
      client.sendMessage("sess-1", { text: "lost" }, "send", {
        clientMessageId: "lost-1",
      }),
    ).rejects.toThrow();
    await expect(
      client.sendMessage("sess-1", { text: "lost" }, "send", {
        clientMessageId: "lost-1",
      }),
    ).rejects.toMatchObject({ status: 409, code: "unknown_outcome_pending" });
    expect(fetchMock).toHaveBeenCalledTimes(4);

    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ error: { code: "unauthorized", message: "expired" } }), {
        status: 401,
      }),
    );
    await expect(
      client.sendMessage("sess-1", { text: "auth" }, "send", {
        clientMessageId: "auth-1",
      }),
    ).rejects.toMatchObject({ status: 401 });

    await expect(
      client.sendMessage("sess-1", { text: "blocked" }, "send", {
        clientMessageId: "auth-2",
      }),
    ).rejects.toMatchObject({ status: 401, code: "revoked" });
    expect(fetchMock).toHaveBeenCalledTimes(5);

    useConnectionStore.getState().setAuth("ok");
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ok: true }), { status: 200 }));
    await client.sendMessage("sess-1", { text: "after-relogin" }, "send", {
      clientMessageId: "auth-3",
    });
    expect(fetchMock).toHaveBeenCalledTimes(6);
  });

  it("resets sub.seq on server_restarted so subsequent events cannot re-pollute lastWsSeq", () => {
    const lifecycle = new RemoteContinuityLifecycle({ hostId: "https://host-r2.example" });
    const captured: { socket: FakeSocket | null } = { socket: null };
    const socket = new RealtimeSocket("wss://host-r2.example/ws", {
      continuityLifecycle: lifecycle,
      createSocket: () => {
        captured.socket = {
          readyState: 1,
          onopen: null,
          onmessage: null,
          onclose: null,
          send: () => undefined,
          close: () => undefined,
        };
        return captured.socket as unknown as WebSocket;
      },
    });
    const unsubscribe = socket.subscribe(0, () => undefined);
    captured.socket?.onmessage?.({
      data: JSON.stringify({
        type: "events",
        events: [{ seq: 500, sessionId: null, type: "inbox.updated", payload: {}, ts: 1 }],
      }),
    });
    expect(lifecycle.snapshot().lastWsSeq).toBe(500);
    captured.socket?.onmessage?.({
      data: JSON.stringify({ type: "resync_required", reason: "server_restarted", seq: 3 }),
    });
    expect(lifecycle.snapshot().lastWsSeq).toBe(3);
    captured.socket?.onmessage?.({
      data: JSON.stringify({
        type: "events",
        events: [{ seq: 4, sessionId: null, type: "inbox.updated", payload: {}, ts: 2 }],
      }),
    });
    expect(lifecycle.snapshot().lastWsSeq).toBe(4);
    unsubscribe();
  });

  it("keeps socket alive on visibilitychange after readonly 403 but closes it after revocation", () => {
    const lifecycle = new RemoteContinuityLifecycle({ hostId: "https://host-r2.example" });
    const closeSpy = vi.fn();
    const captured: { socket: FakeSocket | null } = { socket: null };
    const socket = new RealtimeSocket("wss://host-r2.example/ws", {
      continuityLifecycle: lifecycle,
      createSocket: () => {
        captured.socket = {
          readyState: 1,
          onopen: null,
          onmessage: null,
          onclose: null,
          send: () => undefined,
          close: closeSpy,
        };
        return captured.socket as unknown as WebSocket;
      },
    });
    const unsubscribe = socket.subscribe(0, () => undefined);
    captured.socket?.onmessage?.({
      data: JSON.stringify({ type: "hello", seq: 1, connectionId: "conn-1" }),
    });
    document.dispatchEvent(new Event("visibilitychange"));
    expect(closeSpy).toHaveBeenCalledTimes(0);

    lifecycle.onPermissionRevoked();
    document.dispatchEvent(new Event("visibilitychange"));
    expect(closeSpy).toHaveBeenCalledTimes(1);
    unsubscribe();
  });

  it("stops RealtimeSocket reconnect and checkRevoked once hostOriginExpired is set without clearing auth", async () => {
    vi.useFakeTimers();
    const checkRevoked = vi.fn(async () => false);
    const created: FakeSocket[] = [];
    const socket = new RealtimeSocket("wss://host-r2.example/ws", {
      isStopped: () => useConnectionStore.getState().hostOriginExpired,
      checkRevoked,
      createSocket: () => {
        const ws: FakeSocket = {
          readyState: 1,
          onopen: null,
          onmessage: null,
          onclose: null,
          send: () => undefined,
          close: () => undefined,
        };
        created.push(ws);
        return ws as unknown as WebSocket;
      },
    });
    const unsubscribe = socket.subscribe(0, () => undefined);
    expect(created).toHaveLength(1);
    useConnectionStore.getState().markHostOriginExpired(Date.now());
    created[0]?.onclose?.({ code: 1006, reason: "" });
    window.dispatchEvent(new Event("online"));
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(20_000);
    expect(checkRevoked).toHaveBeenCalledTimes(0);
    expect(created).toHaveLength(1);
    expect(useConnectionStore.getState().auth).toBe("ok");
    unsubscribe();
    useConnectionStore.getState().resetHostConnection();
    vi.useRealTimers();
  });
});
