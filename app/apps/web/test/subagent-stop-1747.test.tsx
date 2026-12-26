import type { ItemOf, Session, SessionSnapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SubagentCard } from "@/components/thread/cards/subagent-card";
import { ApiRequestError, CONNECTION_ID_HEADER } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { mockExportSession } from "@/lib/api/mock/export-session";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { coversTranscript } from "@/lib/transcript/merge";
import { transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { resolveControllableSubagentId } from "@/lib/transcript/subagent-control";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), {
    info: vi.fn(),
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(),
  }),
);
vi.mock("sonner", () => ({ toast }));

function makeSubagent(overrides: Partial<ItemOf<"subagent">> = {}): ItemOf<"subagent"> {
  return {
    id: "sub-1",
    kind: "subagent",
    status: "in_progress",
    childThreadId: "th-child-1",
    agentType: "research",
    description: "Worker child1",
    controllable: true,
    controlId: "ctrl-child-1",
    ...overrides,
  };
}

function makeSnapshot(session: Session, items: ItemOf<"subagent">[], seq = 10): SessionSnapshot {
  return {
    seq,
    session,
    threads: [
      {
        id: "th-root",
        sessionId: session.id,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: "2026-12-20T00:00:00Z",
      },
      ...items.map((item) => ({
        id: item.childThreadId,
        sessionId: session.id,
        parentThreadId: "th-root",
        parentItemId: item.id,
        title: item.description ?? null,
        agentType: item.agentType ?? null,
        createdAt: "2026-12-20T00:00:00Z",
      })),
    ],
    turns: [
      {
        id: "turn-1",
        sessionId: session.id,
        threadId: "th-root",
        status: "running",
        startedAt: "2026-12-20T00:00:00Z",
        completedAt: null,
        error: null,
      },
    ],
    items: items.map((item, idx) => ({
      sessionId: session.id,
      threadId: "th-root",
      turnId: "turn-1",
      position: idx + 1,
      item,
      createdAt: "2026-12-20T00:00:00Z",
      updatedAt: "2026-12-20T00:00:00Z",
    })),
    earlierTurns: 0,
  };
}

describe("subagent individual stop (#1747)", () => {
  const session = makeSession({
    id: "s-parent",
    projectId: "p-1",
    role: "agent",
    status: "running",
    provider: "claude",
    model: "opus",
    autonomy: "auto",
    purpose: "Parallel subagents",
    workKey: "issue:1747",
  });

  beforeEach(() => {
    toast.mockReset();
    toast.info.mockReset();
    toast.warning.mockReset();
    toast.error.mockReset();
    localStorage.clear();
    sessionStorage.clear();
    useTranscriptsStore.setState({
      byId: {},
      subagentStopStatus: {},
      lruOrder: [],
      activeSessionId: null,
      pinnedIds: {},
      evictedCount: 0,
    });
    useConnectionStore.setState({
      socket: "open",
      auth: "ok",
      disconnected: false,
      viewOnly: false,
    });
  });

  afterEach(() => {
    useTranscriptsStore.getState().clearSubagentControls();
  });

  it("enforces fail-closed rules for controllable subagent resolution", () => {
    const valid = makeSubagent();
    const transcript = transcriptFromSnapshot(makeSnapshot(session, [valid]));
    const base = {
      item: valid,
      sessionId: session.id,
      transcript,
      session,
      archived: false,
      connected: true,
      viewOnly: false,
      stopPhase: undefined,
    } as const;

    expect(resolveControllableSubagentId(base)).toBe("ctrl-child-1");
    expect(
      resolveControllableSubagentId({
        ...base,
        item: makeSubagent({ controllable: undefined, controlId: undefined }),
      }),
    ).toBeNull();
    expect(
      resolveControllableSubagentId({
        ...base,
        item: makeSubagent({ controllable: false }),
      }),
    ).toBeNull();
    expect(
      resolveControllableSubagentId({
        ...base,
        item: makeSubagent({ controlId: " ctrl-padded " }),
      }),
    ).toBeNull();
    expect(
      resolveControllableSubagentId({
        ...base,
        item: makeSubagent({ controlId: session.id }),
      }),
    ).toBeNull();
    expect(
      resolveControllableSubagentId({
        ...base,
        item: makeSubagent({ status: "completed" }),
      }),
    ).toBeNull();
    expect(resolveControllableSubagentId({ ...base, connected: false })).toBeNull();
    expect(resolveControllableSubagentId({ ...base, viewOnly: true })).toBeNull();
    expect(resolveControllableSubagentId({ ...base, archived: true })).toBeNull();
    expect(
      resolveControllableSubagentId({
        ...base,
        session: { archivedAt: null, autonomy: "read_only" },
      }),
    ).toBeNull();
    expect(resolveControllableSubagentId({ ...base, stopPhase: "stopping" })).toBeNull();

    const dup1 = makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "dup-ctrl" });
    const dup2 = makeSubagent({ id: "sub-2", childThreadId: "th-2", controlId: "dup-ctrl" });
    const dupTranscript = transcriptFromSnapshot(makeSnapshot(session, [dup1, dup2]));
    expect(
      resolveControllableSubagentId({ ...base, item: dup1, transcript: dupTranscript }),
    ).toBeNull();
  });

  it("clears controlId on disconnect/reconnect, updates on same-seq snapshot, and strips from export", () => {
    const child1 = makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-1" });
    const snap1 = makeSnapshot(session, [child1], 10);
    useTranscriptsStore.getState().load(snap1);
    useTranscriptsStore.getState().setSubagentStopStatus(session.id, "sub-1", "requested");

    const exported = mockExportSession(snap1);
    const exportedJson = JSON.stringify(exported.json);
    expect(exportedJson).not.toContain("ctrl-1");
    expect(exportedJson).not.toContain("controlId");
    expect(exportedJson).not.toContain("controllable");

    useTranscriptsStore.getState().clearSubagentControls();
    const afterClear = useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item;
    expect(afterClear?.kind === "subagent" ? afterClear.controlId : "bad").toBeUndefined();
    expect(afterClear?.kind === "subagent" ? afterClear.controllable : "bad").toBeUndefined();
    expect(useTranscriptsStore.getState().subagentStopStatus).toEqual({});

    const freshSnap = makeSnapshot(
      session,
      [makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-fresh" })],
      10,
    );
    const have = useTranscriptsStore.getState().byId[session.id];
    expect(have).toBeDefined();
    if (have) {
      expect(coversTranscript(have, transcriptFromSnapshot(freshSnap))).toBe(false);
    }
    useTranscriptsStore.getState().load(freshSnap);
    const afterReload = useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item;
    expect(afterReload?.kind === "subagent" ? afterReload.controlId : null).toBe("ctrl-fresh");
  });

  it("hides stop button when observe-only and stops only target child on 202 requested", async () => {
    const child1 = makeSubagent({
      id: "sub-1",
      childThreadId: "th-1",
      description: "Worker child1",
      controlId: "ctrl-1",
    });
    const child2 = makeSubagent({
      id: "sub-2",
      childThreadId: "th-2",
      description: "Worker child2",
      controllable: undefined,
      controlId: undefined,
    });
    useTranscriptsStore.getState().load(makeSnapshot(session, [child1, child2]));

    const client = createMockClient();
    const stopSpy = vi.spyOn(client, "stopSubagent").mockResolvedValue({ status: "requested" });
    const interruptSpy = vi.spyOn(client, "interrupt");

    renderWithClient(
      <div>
        <SubagentCard item={child1} sessionId={session.id} />
        <SubagentCard item={child2} sessionId={session.id} />
      </div>,
      client,
    );

    const stopButtons = screen.getAllByTestId("subagent-stop-button");
    expect(stopButtons).toHaveLength(1);
    expect(stopButtons[0]?.getAttribute("aria-label")).toBe("Worker child1 멈추기");

    fireEvent.click(stopButtons[0] as HTMLElement);

    await waitFor(() => {
      expect(stopSpy).toHaveBeenCalledWith(session.id, {
        itemId: "sub-1",
        controlId: "ctrl-1",
      });
    });
    expect(interruptSpy).not.toHaveBeenCalled();
    expect(toast.info).toHaveBeenCalledWith(
      "하위 작업 멈춤을 요청했습니다. 다른 작업과 부모 대화는 계속 진행됩니다.",
    );

    const stored1 = useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item;
    expect(stored1?.status).toBe("in_progress");
    expect(stored1?.kind === "subagent" ? stored1.controlId : "bad").toBeUndefined();
    expect(useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"]).toEqual({
      phase: "requested",
      controlId: "ctrl-1",
    });
    expect(JSON.stringify(localStorage)).not.toContain("ctrl-1");
    expect(JSON.stringify(sessionStorage)).not.toContain("ctrl-1");
  });

  it("attaches X-AF-Connection-Id in memory only, clears on close/401/403/restart, and stays backwards-compatible", async () => {
    class FakeWebSocket {
      static readonly OPEN = 1;
      static readonly CLOSED = 3;
      static instances: FakeWebSocket[] = [];
      readyState = FakeWebSocket.OPEN;
      onopen: (() => void) | null = null;
      onmessage: ((event: { data: string }) => void) | null = null;
      onclose: ((event: { code: number; reason: string }) => void) | null = null;
      sent: string[] = [];

      constructor(readonly url: string) {
        FakeWebSocket.instances.push(this);
      }

      send(data: string): void {
        this.sent.push(data);
      }

      close(): void {
        this.readyState = FakeWebSocket.CLOSED;
      }

      emitHello(connectionId?: string): void {
        this.onmessage?.({
          data: JSON.stringify({
            type: "hello",
            protocolVersion: 1,
            serverVersion: "0.2.0",
            seq: 10,
            ...(connectionId !== undefined ? { connectionId } : {}),
          }),
        });
      }

      emitResync(reason: "gap" | "server_restarted"): void {
        this.onmessage?.({
          data: JSON.stringify({ type: "resync", reason, seq: 11 }),
        });
      }

      emitClose(code = 1006, reason = ""): void {
        this.readyState = FakeWebSocket.CLOSED;
        this.onclose?.({ code, reason });
      }
    }

    const recorded: Array<{
      url: string;
      method: string;
      headers: Record<string, string>;
      body?: string;
    }> = [];
    let nextStatus = 200;
    let nextPayload: unknown = {};
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? "GET";
      const headers = (init?.headers ?? {}) as Record<string, string>;
      recorded.push({
        url,
        method,
        headers: { ...headers },
        body: typeof init?.body === "string" ? init.body : undefined,
      });
      const status = nextStatus;
      const payload = nextPayload;
      nextStatus = 200;
      return new Response(JSON.stringify(payload), {
        status,
        headers: { "content-type": "application/json" },
      });
    });

    const originalWebSocket = globalThis.WebSocket;
    vi.stubGlobal("WebSocket", FakeWebSocket);
    vi.stubGlobal("fetch", fetchMock);

    try {
      const client = createHttpClient("http://127.0.0.1:4318");
      const unsub = client.subscribe(0, () => {});
      const ws = FakeWebSocket.instances[0];
      expect(ws).toBeDefined();

      const snap = makeSnapshot(session, [makeSubagent({ controlId: "ctrl-live-1" })]);
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBeUndefined();

      const connId1 = "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
      ws?.emitHello(connId1);

      expect(JSON.stringify(localStorage)).not.toContain(connId1);
      expect(JSON.stringify(sessionStorage)).not.toContain(connId1);
      expect(JSON.stringify(mockExportSession(snap).json)).not.toContain(connId1);

      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBe(connId1);

      nextPayload = {
        session,
        usage: null,
        followups: null,
        startMeta: null,
        queuedMessages: 0,
      };
      await client.getSessionDetail(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBe(connId1);

      nextPayload = { status: "requested" };
      await client.stopSubagent(session.id, { itemId: "sub-1", controlId: "ctrl-live-1" });
      const stopCall = recorded.at(-1);
      expect(stopCall?.headers[CONNECTION_ID_HEADER]).toBe(connId1);
      expect(JSON.parse(stopCall?.body ?? "{}")).toEqual({
        itemId: "sub-1",
        controlId: "ctrl-live-1",
      });

      nextPayload = { ok: true, name: "agentflow", version: "0.2.0", uptimeSec: 1 };
      await client.getHealth();
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBeUndefined();

      useTranscriptsStore.getState().load(snap);
      nextStatus = 403;
      nextPayload = { error: { code: "ssrf_blocked", message: "blocked url" } };
      await expect(client.getSessionSnapshot(session.id)).rejects.toMatchObject({ status: 403 });
      expect(useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item).toHaveProperty(
        "controlId",
        "ctrl-live-1",
      );
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBe(connId1);

      nextStatus = 403;
      nextPayload = { error: { code: "readonly_forbidden", message: "readonly" } };
      await expect(
        client.stopSubagent(session.id, { itemId: "sub-1", controlId: "ctrl-live-1" }),
      ).rejects.toMatchObject({ status: 403 });
      expect(
        useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item,
      ).not.toHaveProperty("controlId");
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBeUndefined();

      const connId2 = "wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
      ws?.emitHello(connId2);
      useTranscriptsStore.getState().load(snap);
      nextStatus = 401;
      nextPayload = { error: { code: "unauthorized", message: "expired" } };
      await expect(client.getSessionSnapshot(session.id)).rejects.toMatchObject({ status: 401 });
      expect(
        useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item,
      ).not.toHaveProperty("controlId");
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBeUndefined();

      const connId3 = "wsc_cccccccccccccccccccccccccccccccc";
      ws?.emitHello(connId3);
      ws?.emitResync("server_restarted");
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBe(connId3);

      ws?.emitHello(undefined);
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBeUndefined();

      ws?.emitHello(connId3);
      ws?.emitClose();
      nextPayload = snap;
      await client.getSessionSnapshot(session.id);
      expect(recorded.at(-1)?.headers[CONNECTION_ID_HEADER]).toBeUndefined();

      unsub();
    } finally {
      vi.stubGlobal("WebSocket", originalWebSocket);
      vi.unstubAllGlobals();
    }
  });

  it("ignores late errors and responses from a previous controlId after reconnect", async () => {
    const child1 = makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-1" });
    useTranscriptsStore.getState().load(makeSnapshot(session, [child1], 10));

    const first = Promise.withResolvers<{ status: "requested" }>();
    const second = Promise.withResolvers<{ status: "requested" }>();
    const client = createMockClient();
    const stopSpy = vi
      .spyOn(client, "stopSubagent")
      .mockImplementationOnce(() => first.promise)
      .mockImplementationOnce(() => second.promise);

    renderWithClient(<SubagentCard item={child1} sessionId={session.id} />, client);

    fireEvent.click(screen.getByTestId("subagent-stop-button"));
    await waitFor(() =>
      expect(stopSpy).toHaveBeenNthCalledWith(1, session.id, {
        itemId: "sub-1",
        controlId: "ctrl-1",
      }),
    );

    act(() => {
      useTranscriptsStore.getState().clearSubagentControls();
      useTranscriptsStore
        .getState()
        .load(
          makeSnapshot(
            session,
            [makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-2" })],
            11,
          ),
        );
    });

    fireEvent.click(screen.getByTestId("subagent-stop-button"));
    await waitFor(() =>
      expect(stopSpy).toHaveBeenNthCalledWith(2, session.id, {
        itemId: "sub-1",
        controlId: "ctrl-2",
      }),
    );

    await act(async () => {
      first.reject(new Error("late failure"));
      await Promise.resolve();
    });
    expect(useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"]).toEqual({
      phase: "stopping",
      controlId: "ctrl-2",
    });
    expect(toast.error).not.toHaveBeenCalled();

    const third = Promise.withResolvers<{ status: "requested" }>();
    stopSpy.mockImplementationOnce(() => third.promise);
    act(() => {
      useTranscriptsStore.getState().clearSubagentControls();
      useTranscriptsStore
        .getState()
        .load(
          makeSnapshot(
            session,
            [makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-3" })],
            12,
          ),
        );
    });

    fireEvent.click(screen.getByTestId("subagent-stop-button"));
    await waitFor(() =>
      expect(stopSpy).toHaveBeenNthCalledWith(3, session.id, {
        itemId: "sub-1",
        controlId: "ctrl-3",
      }),
    );

    await act(async () => {
      second.resolve({ status: "requested" });
      await Promise.resolve();
    });
    expect(useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"]).toEqual({
      phase: "stopping",
      controlId: "ctrl-3",
    });
    expect(toast.info).not.toHaveBeenCalled();

    await act(async () => {
      third.resolve({ status: "requested" });
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"]).toEqual({
        phase: "requested",
        controlId: "ctrl-3",
      }),
    );
    expect(toast.info).toHaveBeenCalledTimes(1);
  });

  it("shows why a stop failed even when losing access already cleared the controls", async () => {
    const child = makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-1" });
    useTranscriptsStore.getState().load(makeSnapshot(session, [child], 10));
    const client = createMockClient();
    vi.spyOn(client, "stopSubagent").mockImplementationOnce(async () => {
      useTranscriptsStore.getState().clearSubagentControls();
      throw new ApiRequestError(403, "readonly_forbidden", "forbidden");
    });

    renderWithClient(<SubagentCard item={child} sessionId={session.id} />, client);
    fireEvent.click(screen.getByTestId("subagent-stop-button"));

    await waitFor(() =>
      expect(
        vi.mocked(toast.error).mock.calls.length + vi.mocked(toast.warning).mock.calls.length,
      ).toBe(1),
    );
  });

  it("shows stop confirmation even when controls were cleared before the success response resolved", async () => {
    const child = makeSubagent({ id: "sub-1", childThreadId: "th-1", controlId: "ctrl-1" });
    useTranscriptsStore.getState().load(makeSnapshot(session, [child], 10));
    const client = createMockClient();
    vi.spyOn(client, "stopSubagent").mockImplementationOnce(async () => {
      useTranscriptsStore.getState().clearSubagentControls();
      return { status: "requested" };
    });

    renderWithClient(<SubagentCard item={child} sessionId={session.id} />, client);
    fireEvent.click(screen.getByTestId("subagent-stop-button"));

    await waitFor(() => expect(toast.info).toHaveBeenCalledTimes(1));
  });
});
