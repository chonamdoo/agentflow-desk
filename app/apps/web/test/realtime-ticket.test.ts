import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiRequestError } from "@/lib/api/http";
import { RealtimeSocket } from "@/lib/api/realtime-socket";

class FakeWs {
  readyState = 1;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;
  sent: string[] = [];
  closed = false;

  constructor(readonly url: string) {}

  send(data: string) {
    this.sent.push(data);
  }

  close() {
    this.closed = true;
  }

  emitOpen() {
    this.onopen?.();
  }

  emitMessage(payload: unknown) {
    this.onmessage?.({ data: JSON.stringify(payload) });
  }

  emitClose(code = 1006, reason = "") {
    this.onclose?.({ code, reason });
  }
}

afterEach(() => {
  vi.useRealTimers();
});

describe("RealtimeSocket ticketed & cookie modes", () => {
  it("issues a fresh ticket on every reconnect when resolveUrl is configured", async () => {
    vi.useFakeTimers();
    let ticketSeq = 0;
    const created: FakeWs[] = [];
    const resolveUrl = vi.fn(async () => {
      ticketSeq += 1;
      return `ws://127.0.0.1:4318/ws?ticket=tk_${ticketSeq}`;
    });

    const socket = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      resolveUrl,
      createSocket: (url) => {
        const ws = new FakeWs(url);
        created.push(ws);
        return ws as unknown as WebSocket;
      },
    });

    const stop = socket.subscribe(0, () => {});
    await vi.waitFor(() => expect(created).toHaveLength(1));
    expect(created[0]?.url).toBe("ws://127.0.0.1:4318/ws?ticket=tk_1");

    created[0]?.emitOpen();
    created[0]?.emitClose(1006);

    await vi.advanceTimersByTimeAsync(600);
    await vi.waitFor(() => expect(created).toHaveLength(2));
    expect(created[1]?.url).toBe("ws://127.0.0.1:4318/ws?ticket=tk_2");
    expect(resolveUrl).toHaveBeenCalledTimes(2);

    stop();
  });

  it("discards stale ticket resolution if unsubscribed while issuance is in flight", async () => {
    const pending: { resolve?: (url: string) => void } = {};
    const createSocket = vi.fn();
    let aborted = false;

    const socket = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      resolveUrl: (signal) =>
        new Promise<string>((resolve) => {
          signal.addEventListener("abort", () => {
            aborted = true;
          });
          pending.resolve = resolve;
        }),
      createSocket,
    });

    const stop = socket.subscribe(0, () => {});
    stop();
    expect(aborted).toBe(true);

    pending.resolve?.("ws://127.0.0.1:4318/ws?ticket=tk_stale");
    await Promise.resolve();
    expect(createSocket).not.toHaveBeenCalled();
  });

  it("stops reconnecting on 401/403 from resolveUrl without falling back to cookie URL", async () => {
    vi.useFakeTimers();
    const onAuthRevoked = vi.fn();
    const createSocket = vi.fn();
    const resolveUrl = vi.fn(async () => {
      throw new ApiRequestError(401, "unauthorized", "Mobile session required");
    });

    const socket = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      resolveUrl,
      onAuthRevoked,
      createSocket,
    });

    const stop = socket.subscribe(0, () => {});
    await vi.waitFor(() => expect(onAuthRevoked).toHaveBeenCalledWith("unauthorized"));

    await vi.advanceTimersByTimeAsync(2_000);
    expect(resolveUrl).toHaveBeenCalledTimes(1);
    expect(createSocket).not.toHaveBeenCalled();
    stop();
  });

  it("preserves default cookie WS connection and personal_assist revocation event delivery", () => {
    const created: FakeWs[] = [];
    const received: unknown[] = [];

    const socket = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      createSocket: (url) => {
        const ws = new FakeWs(url);
        created.push(ws);
        return ws as unknown as WebSocket;
      },
    });

    const stop = socket.subscribe(0, (msg) => received.push(msg));
    expect(created).toHaveLength(1);
    expect(created[0]?.url).toBe("ws://127.0.0.1:4318/ws");

    created[0]?.emitOpen();
    created[0]?.emitMessage({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "0.0.0",
      seq: 1,
      connectionId: "conn-owner-1",
    });
    created[0]?.emitMessage({
      type: "events",
      events: [
        {
          seq: 0,
          type: "personal_assist.access_revoked",
          payload: {},
          sessionId: null,
          ts: 1766000000001,
        },
      ],
    });

    expect(socket.getConnectionId()).toBe("conn-owner-1");
    expect(received.length).toBeGreaterThanOrEqual(2);
    stop();
  });
});
