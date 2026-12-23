import {
  type ItemOf,
  type Session,
  type SessionSnapshot,
  StopSubagentRequest,
  StopSubagentResponse,
  SubagentItem,
  UiServerMessage,
} from "@codeden/contracts";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SubagentCard } from "@/components/thread/cards/subagent-card";
import { ChildThreadPanel } from "@/components/workbench/child-thread-panel";
import { ApiRequestError, CONNECTION_ID_HEADER, normalizeConnectionId } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { mockExportSession } from "@/lib/api/mock/export-session";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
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

  it("parses SubagentItem controlId and enforces strict StopSubagentRequest", () => {
    const parsed = SubagentItem.parse(makeSubagent());
    expect(parsed.controllable).toBe(true);
    expect(parsed.controlId).toBe("ctrl-child-1");

    expect(StopSubagentRequest.parse({ itemId: "sub-1", controlId: "ctrl-1" })).toEqual({
      itemId: "sub-1",
      controlId: "ctrl-1",
    });
    expect(
      StopSubagentRequest.safeParse({ itemId: "sub-1", controlId: "ctrl-1", extra: true }).success,
    ).toBe(false);
    expect(StopSubagentResponse.parse({ status: "requested" })).toEqual({ status: "requested" });
    expect(StopSubagentResponse.parse({ status: "unknown" })).toEqual({ status: "unknown" });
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
    expect(useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"]).toBe(
      "requested",
    );
    expect(JSON.stringify(localStorage)).not.toContain("ctrl-1");
    expect(JSON.stringify(sessionStorage)).not.toContain("ctrl-1");
  });

  it("handles 202 unknown with Korean warning and invalidates session query", async () => {
    const child1 = makeSubagent();
    useTranscriptsStore.getState().load(makeSnapshot(session, [child1]));
    const client = createMockClient();
    vi.spyOn(client, "stopSubagent").mockResolvedValue({ status: "unknown" });

    const { queryClient } = renderWithClient(
      <SubagentCard item={child1} sessionId={session.id} />,
      client,
    );
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    fireEvent.click(screen.getByTestId("subagent-stop-button"));

    await waitFor(() => {
      expect(toast.warning).toHaveBeenCalledWith(
        "멈춤 요청 결과를 확정하지 못했습니다. 하위 작업 상태를 다시 확인해 주세요.",
      );
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["session", session.id] });
    expect(useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"]).toBe(
      "unknown",
    );
  });

  it("wires stop button in ChildThreadPanel when parent subagent is controllable", async () => {
    const child1 = makeSubagent();
    useTranscriptsStore.getState().load(makeSnapshot(session, [child1]));
    const client = createMockClient();
    const stopSpy = vi.spyOn(client, "stopSubagent").mockResolvedValue({ status: "requested" });

    renderWithClient(
      <ChildThreadPanel sessionId={session.id} threadId={child1.childThreadId} />,
      client,
      { withRouter: true },
    );

    const stopButton = await screen.findByTestId("child-thread-stop-button");
    fireEvent.click(stopButton);

    await waitFor(() => {
      expect(stopSpy).toHaveBeenCalledWith(session.id, {
        itemId: "sub-1",
        controlId: "ctrl-child-1",
      });
    });
  });

  it.each([
    ["an open chat", {}, true],
    ["an archived chat", { archivedAt: "2026-12-23T00:00:00.000Z" }, false],
    ["a chat in an archived project", { projectId: "p-gone" }, false],
  ] as const)("says where to talk instead only in %s", async (_name, change, shown) => {
    const child1 = makeSubagent();
    const client = createMockClient();
    const snapshot = await client.getSnapshot();
    const current = { ...session, projectId: snapshot.projects[0]?.id ?? null, ...change };
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      sessions: [...snapshot.sessions, current as Session],
    });
    useTranscriptsStore.getState().load(makeSnapshot(current as Session, [child1]));
    const { queryClient } = renderWithClient(
      <ChildThreadPanel sessionId={session.id} threadId={child1.childThreadId} />,
      client,
      { withRouter: true },
    );
    await screen.findByText("Worker child1");
    await waitFor(() => {
      expect(queryClient.getQueryData(snapshotKey)).toBeDefined();
      expect(screen.queryByTestId("child-thread-stop-button") !== null).toBe(shown);
      expect(screen.queryByText(/You can't message a helper directly/) !== null).toBe(shown);
    });
  });

  it.each([
    {
      name: "409 subagent_stale",
      error: new ApiRequestError(409, "subagent_stale", "stale"),
      toastMethod: "warning" as const,
      expectedMessage: "이미 끝났거나 만료된 하위 작업입니다. 최신 상태를 다시 확인합니다.",
      shouldClearControl: true,
      shouldInvalidateSession: true,
    },
    {
      name: "409 subagent_not_controllable",
      error: new ApiRequestError(409, "subagent_not_controllable", "not controllable"),
      toastMethod: "warning" as const,
      expectedMessage: "이 하위 작업은 개별 멈춤을 지원하지 않아 관찰 전용입니다.",
      shouldClearControl: true,
      shouldInvalidateSession: false,
    },
    {
      name: "503 runner_unavailable",
      error: new ApiRequestError(503, "runner_unavailable", "unavailable"),
      toastMethod: "error" as const,
      expectedMessage:
        "실행기 연결이 일시적으로 끊겨 멈춤을 보내지 못했습니다. 연결이 복구되면 다시 시도해 주세요.",
      shouldClearControl: false,
      shouldInvalidateSession: false,
    },
    {
      name: "403 forbidden",
      error: new ApiRequestError(403, "forbidden", "forbidden"),
      toastMethod: "error" as const,
      expectedMessage: "읽기 전용이거나 권한이 없어 하위 작업을 멈출 수 없습니다.",
      shouldClearControl: true,
      shouldInvalidateSession: false,
    },
    {
      name: "401 unauthorized",
      error: new ApiRequestError(401, "unauthorized", "unauthorized"),
      toastMethod: "error" as const,
      expectedMessage: "인증이 만료되어 하위 작업을 멈출 수 없습니다.",
      shouldClearControl: true,
      shouldInvalidateSession: false,
    },
    {
      name: "404 subagent_not_found",
      error: new ApiRequestError(404, "subagent_not_found", "not found"),
      toastMethod: "warning" as const,
      expectedMessage: "대상 하위 작업을 찾지 못했습니다.",
      shouldClearControl: true,
      shouldInvalidateSession: true,
    },
    {
      name: "400 invalid_request",
      error: new ApiRequestError(400, "invalid_request", "invalid"),
      toastMethod: "error" as const,
      expectedMessage: "하위 작업 멈춤 요청 형식이 올바르지 않습니다.",
      shouldClearControl: true,
      shouldInvalidateSession: false,
    },
  ])(
    "handles $name with Korean feedback",
    async ({
      error,
      toastMethod,
      expectedMessage,
      shouldClearControl,
      shouldInvalidateSession,
    }) => {
      const child1 = makeSubagent();
      useTranscriptsStore.getState().load(makeSnapshot(session, [child1]));
      const client = createMockClient();
      vi.spyOn(client, "stopSubagent").mockRejectedValue(error);

      const { queryClient } = renderWithClient(
        <SubagentCard item={child1} sessionId={session.id} />,
        client,
      );
      const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
      fireEvent.click(screen.getByTestId("subagent-stop-button"));

      await waitFor(() => {
        expect(toast[toastMethod]).toHaveBeenCalledWith(expectedMessage);
      });
      if (shouldInvalidateSession) {
        expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["session", session.id] });
      } else {
        expect(invalidateSpy).not.toHaveBeenCalled();
      }
      const stored = useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item;
      if (shouldClearControl) {
        expect(stored?.kind === "subagent" ? stored.controlId : "bad").toBeUndefined();
      } else {
        expect(stored?.kind === "subagent" ? stored.controlId : null).toBe("ctrl-child-1");
      }
      expect(
        useTranscriptsStore.getState().subagentStopStatus[session.id]?.["sub-1"],
      ).toBeUndefined();
    },
  );

  it("parses hello frames with and without connectionId and validates ASCII header values", () => {
    const withId = UiServerMessage.parse({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "0.2.0",
      seq: 5,
      connectionId: "wsc_0123456789abcdef0123456789abcdef",
    });
    expect(withId.type).toBe("hello");
    expect(withId.type === "hello" ? withId.connectionId : null).toBe(
      "wsc_0123456789abcdef0123456789abcdef",
    );

    const legacy = UiServerMessage.parse({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "0.1.0",
      seq: 5,
    });
    expect(legacy.type).toBe("hello");
    expect(legacy.type === "hello" ? legacy.connectionId : "bad").toBeUndefined();

    expect(normalizeConnectionId("wsc_0123456789abcdef0123456789abcdef")).toBe(
      "wsc_0123456789abcdef0123456789abcdef",
    );
    expect(normalizeConnectionId("")).toBeNull();
    expect(normalizeConnectionId(" wsc_padded ")).toBeNull();
    expect(normalizeConnectionId("wsc_bad\r\nid")).toBeNull();
    expect(normalizeConnectionId("wsc_한글")).toBeNull();
    expect(normalizeConnectionId(undefined)).toBeNull();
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

  it("refetches active session snapshot on new hello.connectionId and clears on disconnect/host-change/scope-change", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    let stateListener: ((s: "connecting" | "open" | "closed") => void) | undefined;
    let msgListener: ((msg: UiServerMessage) => void) | undefined;
    let activeConnectionId: string | null = null;

    const baseMock = createMockClient();
    const clearConnectionId = vi.fn(() => {
      activeConnectionId = null;
    });
    const fetchHeaders: Array<string | null> = [];
    const client = {
      ...baseMock,
      clearConnectionId,
      getSessionSnapshot: vi.fn(async (_id: string) => {
        fetchHeaders.push(activeConnectionId);
        return makeSnapshot(
          session,
          [
            makeSubagent({
              controllable: activeConnectionId !== null ? true : undefined,
              controlId: activeConnectionId ? `ctrl-for-${activeConnectionId}` : undefined,
            }),
          ],
          10,
        );
      }),
      subscribe: vi.fn((_fromSeq: number, listener: (msg: UiServerMessage) => void) => {
        msgListener = listener;
        return () => {
          msgListener = undefined;
        };
      }),
      onConnectionChange: vi.fn((listener: (s: "connecting" | "open" | "closed") => void) => {
        stateListener = listener;
        return () => {
          stateListener = undefined;
        };
      }),
    };

    const queryKey = ["session", session.id, 20, null] as const;
    const observer = new QueryObserver(queryClient, {
      queryKey,
      queryFn: () => client.getSessionSnapshot(session.id),
      staleTime: Infinity,
    });
    const unsubscribeObserver = observer.subscribe(() => {});
    await waitFor(() => {
      expect(fetchHeaders).toEqual([null]);
    });

    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const stopRealtime = startRealtime(client, queryClient);

    await waitFor(() => {
      expect(msgListener).toBeDefined();
    });

    activeConnectionId = "wsc_11111111111111111111111111111111";
    stateListener?.("open");
    msgListener?.({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "0.2.0",
      seq: 10,
      connectionId: activeConnectionId,
    });

    await waitFor(() => {
      expect(fetchHeaders).toEqual([null, "wsc_11111111111111111111111111111111"]);
    });

    clearConnectionId.mockClear();
    useTranscriptsStore
      .getState()
      .load(makeSnapshot(session, [makeSubagent({ controlId: "ctrl-1" })], 10));
    useConnectionStore.setState({ hostInstanceId: "host-a" });
    const countBeforeHostChange = fetchHeaders.length;
    useConnectionStore.setState({ hostInstanceId: "host-b" });
    expect(clearConnectionId).not.toHaveBeenCalled();
    expect(
      useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item,
    ).not.toHaveProperty("controlId");
    await waitFor(() => {
      expect(fetchHeaders.length).toBeGreaterThan(countBeforeHostChange);
    });
    expect(fetchHeaders.at(-1)).toBe("wsc_11111111111111111111111111111111");

    clearConnectionId.mockClear();
    useTranscriptsStore
      .getState()
      .load(makeSnapshot(session, [makeSubagent({ controlId: "ctrl-2" })], 10));
    useConnectionStore.setState({ accountScope: "acct-a" });
    useConnectionStore.setState({ accountScope: "acct-b" });
    expect(clearConnectionId).toHaveBeenCalled();
    expect(
      useTranscriptsStore.getState().byId[session.id]?.items["sub-1"]?.item,
    ).not.toHaveProperty("controlId");

    clearConnectionId.mockClear();
    invalidateSpy.mockClear();
    stateListener?.("closed");
    expect(clearConnectionId).toHaveBeenCalled();

    activeConnectionId = "wsc_22222222222222222222222222222222";
    stateListener?.("open");
    msgListener?.({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "0.2.0",
      seq: 10,
      connectionId: activeConnectionId,
    });
    const sessionOnlyInvalidations = invalidateSpy.mock.calls.filter(
      (call) =>
        Array.isArray((call[0] as { queryKey?: unknown[] } | undefined)?.queryKey) &&
        (call[0] as { queryKey: unknown[] }).queryKey[0] === "session",
    );
    expect(sessionOnlyInvalidations).toHaveLength(0);
    expect(invalidateSpy).toHaveBeenCalledTimes(1);
    await waitFor(() => {
      expect(fetchHeaders.at(-1)).toBe("wsc_22222222222222222222222222222222");
    });

    clearConnectionId.mockClear();
    const countBeforeResync = fetchHeaders.length;
    msgListener?.({
      type: "resync",
      reason: "server_restarted",
      seq: 1,
    });
    expect(clearConnectionId).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(fetchHeaders.length).toBeGreaterThan(countBeforeResync);
    });
    expect(fetchHeaders.at(-1)).toBe("wsc_22222222222222222222222222222222");

    stopRealtime();
    unsubscribeObserver();
  });
});
