import type { ItemRecord, SessionSnapshot, Turn } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { MockWorld } from "@/lib/api/mock/world";
import {
  resolveClientMessageId,
  shouldPreserveClientMessageIdOnError,
} from "@/lib/client-message-id";
import { useTranscript } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { getSnapshotHost, setSnapshotHost, snapshotKey } from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";
import {
  isSessionUnread,
  resolveSessionReadScope,
  useSessionReadStore,
} from "@/stores/session-read";
import { useTranscriptsStore } from "@/stores/transcripts";
import { liveClient, snapshotHookWrapper } from "./support/realtime";

const ROOT_THREAD = "thread-root";
const BASE_SNAPSHOT = new MockWorld().sessionSnapshot("s-checkout");
const at = (minute: number) => `2026-12-29T10:${String(minute).padStart(2, "0")}:00.000Z`;

function makeTurn(sessionId: string, n: number, status: Turn["status"] = "completed"): Turn {
  return {
    id: `turn-${n}`,
    sessionId,
    threadId: ROOT_THREAD,
    status,
    startedAt: at(n),
    completedAt: status === "running" ? null : at(n),
    error: null,
  };
}

function makeItems(sessionId: string, n: number, textPrefix: string): ItemRecord[] {
  return [
    {
      sessionId,
      threadId: ROOT_THREAD,
      turnId: `turn-${n}`,
      position: n * 2,
      item: {
        id: `item-user-${n}`,
        kind: "user_message",
        status: "completed",
        input: { text: `${textPrefix} user ${n}`, attachments: [] },
      },
      createdAt: at(n),
      updatedAt: at(n),
    },
    {
      sessionId,
      threadId: ROOT_THREAD,
      turnId: `turn-${n}`,
      position: n * 2 + 1,
      item: {
        id: `item-assistant-${n}`,
        kind: "assistant_message",
        status: "completed",
        text: `${textPrefix} assistant ${n}`,
      },
      createdAt: at(n),
      updatedAt: at(n),
    },
  ];
}

function makeSnapshot(opts: {
  sessionId: string;
  projectId: string | null;
  seq: number;
  title: string;
  textPrefix: string;
  turns: number[];
}): SessionSnapshot {
  return {
    seq: opts.seq,
    session: {
      ...BASE_SNAPSHOT.session,
      id: opts.sessionId,
      projectId: opts.projectId,
      title: opts.title,
      rootThreadId: ROOT_THREAD,
    },
    threads: [
      {
        id: ROOT_THREAD,
        sessionId: opts.sessionId,
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: at(0),
      },
    ],
    turns: opts.turns.map((n) => makeTurn(opts.sessionId, n)),
    items: opts.turns.flatMap((n) => makeItems(opts.sessionId, n, opts.textPrefix)),
    earlierTurns: 0,
    hasMoreTurns: false,
  };
}

let stopRealtime: (() => void) | undefined;

beforeEach(() => {
  useTranscriptsStore.setState({
    byId: {},
    subagentStopStatus: {},
    lruOrder: [],
    activeSessionId: null,
    hostInstanceId: null,
    pinnedIds: {},
  });
  useSessionReadStore.getState().resetForTests();
  useConnectionStore.getState().resetHostConnection();
  useConnectionStore.setState({ auth: "ok", hostInstanceId: null });
});

afterEach(() => {
  stopRealtime?.();
  stopRealtime = undefined;
  vi.restoreAllMocks();
});

describe("cross-device and multi-server session continuity (#4293)", () => {
  it("catches up missed events and drops duplicates on the same canonical host and project", () => {
    const store = useTranscriptsStore.getState();
    store.setHostScope("host-a");
    store.load(
      makeSnapshot({
        sessionId: "s-shared",
        projectId: "proj-1",
        seq: 10,
        title: "공유 대화",
        textPrefix: "hostA",
        turns: [1],
      }),
      { hostInstanceId: "host-a" },
    );

    const turn2 = makeTurn("s-shared", 2, "running");
    store.apply(
      "s-shared",
      { type: "turn.started", threadId: ROOT_THREAD, turnId: turn2.id },
      11,
      at(2),
      { hostInstanceId: "host-a", projectId: "proj-1" },
    );
    store.apply(
      "s-shared",
      {
        type: "item.completed",
        threadId: ROOT_THREAD,
        turnId: turn2.id,
        item: {
          id: "item-assistant-2",
          kind: "assistant_message",
          status: "completed",
          text: "이어받은 응답",
        },
      },
      12,
      at(3),
      { hostInstanceId: "host-a", projectId: "proj-1" },
    );
    store.apply(
      "s-shared",
      {
        type: "item.completed",
        threadId: ROOT_THREAD,
        turnId: turn2.id,
        item: {
          id: "item-assistant-2",
          kind: "assistant_message",
          status: "completed",
          text: "중복 응답 무시",
        },
      },
      12,
      at(4),
      { hostInstanceId: "host-a", projectId: "proj-1" },
    );
    store.apply(
      "s-shared",
      {
        type: "turn.completed",
        turnId: turn2.id,
        threadId: ROOT_THREAD,
      },
      11,
      at(5),
      { hostInstanceId: "host-a", projectId: "proj-1" },
    );

    const loaded = useTranscriptsStore.getState().byId["s-shared"];
    expect(loaded?.hostInstanceId).toBe("host-a");
    expect(loaded?.projectId).toBe("proj-1");
    expect(loaded?.seq).toBe(12);
    expect(loaded?.items["item-assistant-2"]?.item).toMatchObject({
      kind: "assistant_message",
      text: "이어받은 응답",
    });
  });

  it("blocks merging and late events when two servers share the same session id", () => {
    const store = useTranscriptsStore.getState();
    store.setHostScope("host-a");
    store.load(
      makeSnapshot({
        sessionId: "s-collision",
        projectId: "proj-1",
        seq: 50,
        title: "서버 A 대화",
        textPrefix: "serverA",
        turns: [1, 2],
      }),
      { hostInstanceId: "host-a" },
    );

    store.load(
      makeSnapshot({
        sessionId: "s-collision",
        projectId: "proj-1",
        seq: 5,
        title: "서버 B 대화",
        textPrefix: "serverB",
        turns: [1],
      }),
      { hostInstanceId: "host-b" },
    );

    const afterCollision = useTranscriptsStore.getState().byId["s-collision"];
    expect(afterCollision?.hostInstanceId).toBe("host-b");
    expect(afterCollision?.seq).toBe(5);
    expect(Object.keys(afterCollision?.turns ?? {})).toEqual(["turn-1"]);
    expect(afterCollision?.items["item-assistant-1"]?.item).toMatchObject({
      kind: "assistant_message",
      text: "serverB assistant 1",
    });

    store.apply(
      "s-collision",
      {
        type: "item.completed",
        threadId: ROOT_THREAD,
        turnId: "turn-1",
        item: {
          id: "item-from-host-a",
          kind: "assistant_message",
          status: "completed",
          text: "stale from A",
        },
      },
      99,
      at(9),
      { hostInstanceId: "host-a", projectId: "proj-1" },
    );
    expect(
      useTranscriptsStore.getState().byId["s-collision"]?.items["item-from-host-a"],
    ).toBeUndefined();
    expect(useTranscriptsStore.getState().byId["s-collision"]?.seq).toBe(5);
  });

  it("blocks merging and cross-project events when projectId mismatches for the same session id", () => {
    const store = useTranscriptsStore.getState();
    store.setHostScope("host-a");
    store.load(
      makeSnapshot({
        sessionId: "s-proj-collision",
        projectId: "proj-alpha",
        seq: 20,
        title: "알파",
        textPrefix: "alpha",
        turns: [1, 2],
      }),
      { hostInstanceId: "host-a" },
    );

    store.load(
      makeSnapshot({
        sessionId: "s-proj-collision",
        projectId: "proj-beta",
        seq: 3,
        title: "베타",
        textPrefix: "beta",
        turns: [1],
      }),
      { hostInstanceId: "host-a" },
    );

    const replaced = useTranscriptsStore.getState().byId["s-proj-collision"];
    expect(replaced?.projectId).toBe("proj-beta");
    expect(replaced?.seq).toBe(3);
    expect(Object.keys(replaced?.turns ?? {})).toEqual(["turn-1"]);

    store.apply(
      "s-proj-collision",
      {
        type: "item.completed",
        threadId: ROOT_THREAD,
        turnId: "turn-1",
        item: {
          id: "item-from-alpha",
          kind: "assistant_message",
          status: "completed",
          text: "wrong project",
        },
      },
      40,
      at(9),
      { hostInstanceId: "host-a", projectId: "proj-alpha" },
    );
    expect(
      useTranscriptsStore.getState().byId["s-proj-collision"]?.items["item-from-alpha"],
    ).toBeUndefined();
  });

  it("isolates persisted read state per host and wipes it on auth loss", () => {
    const readStore = useSessionReadStore.getState();
    const sessionA = { ...BASE_SNAPSHOT.session, id: "s-same", updatedAt: at(10) };
    const sessionB = { ...BASE_SNAPSHOT.session, id: "s-same", updatedAt: at(12) };

    readStore.syncSnapshot([sessionA], "s-same", "host-a");
    expect(isSessionUnread(sessionA, undefined, useSessionReadStore.getState())).toBe(false);

    readStore.setHostScope("host-b");
    expect(useSessionReadStore.getState().seenUpdatedAt).toEqual({});
    expect(useSessionReadStore.getState().baselineMs).toBeNull();
    readStore.syncSnapshot(
      [{ ...BASE_SNAPSHOT.session, id: "s-other", updatedAt: at(1) }],
      undefined,
      "host-b",
    );
    expect(isSessionUnread(sessionB, undefined, useSessionReadStore.getState())).toBe(true);

    readStore.setHostScope("host-a");
    expect(useSessionReadStore.getState().seenUpdatedAt["s-same"]).toBe(at(10));

    readStore.clearForAuthLoss();
    expect(useSessionReadStore.getState().seenUpdatedAt).toEqual({});
    expect(useSessionReadStore.getState().byHost["host-a"]).toBeUndefined();
    expect(useSessionReadStore.getState().byHost["host-b"]?.seenUpdatedAt["s-other"]).toBe(at(1));
    expect(window.localStorage.getItem("nara-session-read-v2")).not.toBeNull();
  });

  it("keeps cached transcript while offline and clears caches on host switch or auth revocation in realtime", async () => {
    const { client, push } = await liveClient();
    const queryClient = new QueryClient();
    const subscribe = vi.spyOn(client, "subscribe");
    stopRealtime = startRealtime(client, queryClient);
    await expect.poll(() => subscribe.mock.calls.length).toBe(1);

    const scopeA = {
      origin: "http://host-a.local:4317",
      hostEnvironmentId: "env-a",
      accountScope: null,
      deviceId: "dev-1",
    };
    const scopeB = {
      origin: "http://host-b.local:4317",
      hostEnvironmentId: "env-b",
      accountScope: null,
      deviceId: "dev-1",
    };
    const keyA = resolveSessionReadScope({ draftScope: scopeA, accountScope: null }) ?? "";
    const keyB = resolveSessionReadScope({ draftScope: scopeB, accountScope: null }) ?? "";
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", draftScope: scopeA });
    useTranscriptsStore.getState().load(
      makeSnapshot({
        sessionId: "s-live",
        projectId: "proj-1",
        seq: 10,
        title: "실시간",
        textPrefix: "liveA",
        turns: [1],
      }),
      { hostInstanceId: "host-a" },
    );
    useSessionReadStore
      .getState()
      .syncSnapshot(
        [{ ...BASE_SNAPSHOT.session, id: "s-live", updatedAt: at(10) }],
        "s-live",
        keyA,
      );

    useConnectionStore.getState().markDisconnected(1_000);
    expect(useTranscriptsStore.getState().byId["s-live"]?.seq).toBe(10);

    useConnectionStore.setState({
      hostInstanceId: "host-b",
      draftScope: scopeB,
      disconnected: false,
    });
    expect(useTranscriptsStore.getState().byId["s-live"]).toBeUndefined();
    expect(useSessionReadStore.getState().seenUpdatedAt).toEqual({});

    useTranscriptsStore.getState().load(
      makeSnapshot({
        sessionId: "s-live",
        projectId: "proj-1",
        seq: 1,
        title: "서버 B",
        textPrefix: "liveB",
        turns: [1],
      }),
      { hostInstanceId: "host-b" },
    );
    push({
      type: "events",
      events: [
        {
          seq: 99,
          sessionId: "s-live",
          ts: at(11),
          type: "agent.item.completed",
          payload: {
            type: "item.completed",
            threadId: ROOT_THREAD,
            turnId: "turn-1",
            item: {
              id: "item-ok-b",
              kind: "assistant_message",
              status: "completed",
              text: "server B event",
            },
          },
        },
      ],
    });
    expect(useTranscriptsStore.getState().byId["s-live"]?.items["item-ok-b"]).toBeDefined();

    useConnectionStore.getState().setAuth("unauthorized");
    expect(useTranscriptsStore.getState().byId).toEqual({});
    expect(useSessionReadStore.getState().byHost[keyB]).toBeUndefined();
    expect(useSessionReadStore.getState().byHost[keyA]?.seenUpdatedAt["s-live"]).toBe(at(10));
  });

  it("preserves clientMessageId on lost response and rejects reuse on conflict or unauthorized", () => {
    const firstId = resolveClientMessageId("device1-msg-001");
    expect(firstId).toBe("device1-msg-001");
    expect(shouldPreserveClientMessageIdOnError(new TypeError("network lost"))).toBe(true);
    expect(
      shouldPreserveClientMessageIdOnError(new ApiRequestError(503, "unavailable", "retry")),
    ).toBe(true);
    expect(
      shouldPreserveClientMessageIdOnError(
        new ApiRequestError(409, "idempotency_key_conflict", "payload mismatch"),
      ),
    ).toBe(false);
    expect(
      shouldPreserveClientMessageIdOnError(new ApiRequestError(401, "unauthorized", "revoked")),
    ).toBe(false);
  });

  it("does not re-tag stale host-a React Query data as host-b when useTranscript switches hosts", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const hostASnap = makeSnapshot({
      sessionId: "s-shared",
      projectId: "proj-1",
      seq: 50,
      title: "서버 A",
      textPrefix: "hostA",
      turns: [1, 2],
    });
    const hostBSnap = makeSnapshot({
      sessionId: "s-shared",
      projectId: "proj-1",
      seq: 5,
      title: "서버 B",
      textPrefix: "hostB",
      turns: [1],
    });
    let currentHost = "host-a";
    const client = {
      getSessionSnapshot: vi.fn(async () => (currentHost === "host-a" ? hostASnap : hostBSnap)),
      subscribe: () => () => {},
      onConnectionChange: () => () => {},
    } as unknown as CodeDenClient;

    const wrapper = snapshotHookWrapper(client, queryClient);

    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a" });
    useTranscriptsStore.getState().setHostScope("host-a");
    const { result } = renderHook(() => useTranscript("s-shared"), { wrapper });

    await waitFor(() => {
      expect(result.current.transcript?.hostInstanceId).toBe("host-a");
      expect(result.current.transcript?.seq).toBe(50);
    });

    await act(async () => {
      currentHost = "host-b";
      useConnectionStore.setState({ hostInstanceId: "host-b" });
      useTranscriptsStore.getState().setHostScope("host-b");
    });

    await waitFor(() => {
      expect(result.current.transcript?.hostInstanceId).toBe("host-b");
      expect(result.current.transcript?.seq).toBe(5);
    });
    expect(result.current.transcript?.items["item-assistant-1"]?.item).toMatchObject({
      kind: "assistant_message",
      text: "hostB assistant 1",
    });
    expect(Object.keys(result.current.transcript?.turns ?? {})).toEqual(["turn-1"]);
  });

  it("replaces unscoped transcripts when scoped host snapshot arrives and drops mismatched scoped events", () => {
    const store = useTranscriptsStore.getState();
    store.load(
      makeSnapshot({
        sessionId: "s-unscoped",
        projectId: "proj-1",
        seq: 30,
        title: "미확인",
        textPrefix: "unknown",
        turns: [1, 2],
      }),
    );

    store.apply(
      "s-unscoped",
      {
        type: "item.completed",
        threadId: ROOT_THREAD,
        turnId: "turn-1",
        item: {
          id: "item-scoped-late",
          kind: "assistant_message",
          status: "completed",
          text: "should drop",
        },
      },
      40,
      at(4),
      { hostInstanceId: "host-a", projectId: "proj-1" },
    );
    expect(
      useTranscriptsStore.getState().byId["s-unscoped"]?.items["item-scoped-late"],
    ).toBeUndefined();

    store.load(
      makeSnapshot({
        sessionId: "s-unscoped",
        projectId: "proj-1",
        seq: 2,
        title: "확정",
        textPrefix: "hostA",
        turns: [1],
      }),
      { hostInstanceId: "host-a" },
    );
    const loaded = useTranscriptsStore.getState().byId["s-unscoped"];
    expect(loaded?.hostInstanceId).toBe("host-a");
    expect(loaded?.seq).toBe(2);
    expect(Object.keys(loaded?.turns ?? {})).toEqual(["turn-1"]);
  });

  it("keeps read state across server restarts, migrates v1 once, and clears only active host on 401", () => {
    expect(
      resolveSessionReadScope({
        draftScope: null,
        accountScope: null,
        identitySettled: false,
      }),
    ).toBeNull();

    const settledOriginScope = resolveSessionReadScope({
      draftScope: null,
      accountScope: null,
      identitySettled: true,
    });
    expect(settledOriginScope).toBe(window.location.origin);

    const scopeBoot1 = resolveSessionReadScope({
      draftScope: {
        origin: "http://127.0.0.1:4317",
        hostEnvironmentId: "env-a",
        accountScope: null,
      },
      accountScope: null,
      identitySettled: true,
    });
    const scopeBoot2 = resolveSessionReadScope({
      draftScope: {
        origin: "http://127.0.0.1:4317",
        hostEnvironmentId: "env-a",
        accountScope: null,
      },
      accountScope: null,
      identitySettled: true,
    });
    const scopeHostB = resolveSessionReadScope({
      draftScope: {
        origin: "http://127.0.0.1:4318",
        hostEnvironmentId: "env-a",
        accountScope: null,
      },
      accountScope: null,
      identitySettled: true,
    });
    expect(scopeBoot1).toBe(scopeBoot2);
    expect(scopeBoot1).not.toBe(scopeHostB);

    window.localStorage.setItem(
      "nara-session-read-v1",
      JSON.stringify({ baselineMs: Date.parse(at(5)), seenUpdatedAt: { "s-legacy": at(5) } }),
    );
    useSessionReadStore.setState({
      hostInstanceId: null,
      legacyMigrated: false,
      byHost: {
        __default__: { baselineMs: Date.parse(at(5)), seenUpdatedAt: { "s-legacy": at(5) } },
      },
      baselineMs: Date.parse(at(5)),
      seenUpdatedAt: { "s-legacy": at(5) },
    });

    useSessionReadStore.getState().setHostScope(scopeBoot1);
    expect(useSessionReadStore.getState().seenUpdatedAt["s-legacy"]).toBe(at(5));
    expect(window.localStorage.getItem("nara-session-read-v1")).toBeNull();

    useSessionReadStore.getState().setHostScope(scopeHostB);
    expect(useSessionReadStore.getState().seenUpdatedAt).toEqual({});
    useSessionReadStore.getState().markSeen("s-b-only", at(8));

    useSessionReadStore.getState().setHostScope(scopeBoot1);
    useSessionReadStore.getState().clearForAuthLoss();
    expect(useSessionReadStore.getState().seenUpdatedAt).toEqual({});
    expect(useSessionReadStore.getState().byHost[scopeHostB ?? ""]?.seenUpdatedAt["s-b-only"]).toBe(
      at(8),
    );
  });

  it("evicts cached snapshot and session queries on host switch and clears active read bucket on account change", async () => {
    const { snapshot, client } = await liveClient();
    const queryClient = new QueryClient();
    const subscribe = vi.spyOn(client, "subscribe");
    stopRealtime = startRealtime(client, queryClient);
    await expect.poll(() => subscribe.mock.calls.length).toBe(1);

    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "host-a",
      accountScope: "acct-1",
      draftScope: {
        origin: "http://127.0.0.1:4317",
        hostEnvironmentId: "env-1",
        accountScope: "acct-1",
        deviceId: "dev-1",
      },
    });
    const scopeA1 = resolveSessionReadScope(useConnectionStore.getState()) ?? "";
    useSessionReadStore.getState().markSeen("s-a1", at(10));
    setSnapshotHost(queryClient, "host-a");
    queryClient.setQueryData(snapshotKey, snapshot);
    queryClient.setQueryData(
      ["session", "s-live", 20, null, "host-a"],
      makeSnapshot({
        sessionId: "s-live",
        projectId: "proj-1",
        seq: 10,
        title: "A",
        textPrefix: "a",
        turns: [1],
      }),
    );

    useConnectionStore.setState({
      accountScope: "acct-2",
      draftScope: {
        origin: "http://127.0.0.1:4317",
        hostEnvironmentId: "env-1",
        accountScope: "acct-2",
        deviceId: "dev-1",
      },
    });
    expect(useSessionReadStore.getState().byHost[scopeA1]).toBeUndefined();

    useConnectionStore.setState({ hostInstanceId: "host-b" });
    expect(getSnapshotHost(queryClient)).toBeNull();
    expect(queryClient.getQueryData(snapshotKey)).toBeUndefined();
    expect(queryClient.getQueryData(["session", "s-live", 20, null, "host-a"])).toBeUndefined();
  });

  it("evicts query caches on 401 and null-mediated resetHostConnection, then refetches on ok recovery", async () => {
    const { snapshot, client } = await liveClient();
    const queryClient = new QueryClient();
    const subscribe = vi.spyOn(client, "subscribe");
    stopRealtime = startRealtime(client, queryClient);
    await expect.poll(() => subscribe.mock.calls.length).toBe(1);

    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a" });
    setSnapshotHost(queryClient, "host-a");
    queryClient.setQueryData(snapshotKey, snapshot);
    queryClient.setQueryData(
      ["session", "s-live", 20, null, "host-a"],
      makeSnapshot({
        sessionId: "s-live",
        projectId: "proj-1",
        seq: 1,
        title: "Old",
        textPrefix: "old",
        turns: [1],
      }),
    );
    queryClient.setQueryData(["session-record", "s-live"], BASE_SNAPSHOT.session);

    useConnectionStore.getState().setAuth("unauthorized");
    expect(getSnapshotHost(queryClient)).toBeNull();
    expect(queryClient.getQueryData(snapshotKey)).toBeUndefined();
    expect(queryClient.getQueryData(["session", "s-live", 20, null, "host-a"])).toBeUndefined();
    expect(queryClient.getQueryData(["session-record", "s-live"])).toBeUndefined();

    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a" });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["session"] });

    setSnapshotHost(queryClient, "host-a");
    queryClient.setQueryData(snapshotKey, snapshot);
    queryClient.setQueryData(
      ["session", "s-live", 20, null, "host-a"],
      makeSnapshot({
        sessionId: "s-live",
        projectId: "proj-1",
        seq: 2,
        title: "BeforeReset",
        textPrefix: "before",
        turns: [1],
      }),
    );
    queryClient.setQueryData(["session-record", "s-live"], BASE_SNAPSHOT.session);

    useConnectionStore.getState().resetHostConnection();
    expect(useConnectionStore.getState().hostInstanceId).toBeNull();
    expect(getSnapshotHost(queryClient)).toBeNull();
    expect(queryClient.getQueryData(snapshotKey)).toBeUndefined();
    expect(queryClient.getQueryData(["session", "s-live", 20, null, "host-a"])).toBeUndefined();
    expect(queryClient.getQueryData(["session-record", "s-live"])).toBeUndefined();
  });

  it("guards recoverRestart against host switches mid-flight and updates snapshotHost when host matches", async () => {
    const { snapshot, client, push } = await liveClient();
    let resolveRestartSnapshot: ((value: typeof snapshot) => void) | undefined;
    let calls = 0;
    client.getSnapshot = vi.fn(async () => {
      calls += 1;
      if (calls === 1) return snapshot;
      return new Promise<typeof snapshot>((resolve) => {
        resolveRestartSnapshot = resolve;
      });
    });
    const queryClient = new QueryClient();
    const subscribe = vi.spyOn(client, "subscribe");
    stopRealtime = startRealtime(client, queryClient);
    await expect.poll(() => subscribe.mock.calls.length).toBe(1);

    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a" });
    setSnapshotHost(queryClient, null);
    push({ type: "resync", reason: "server_restarted", seq: snapshot.seq + 1 });
    await expect.poll(() => resolveRestartSnapshot).toBeDefined();

    useConnectionStore.setState({ hostInstanceId: "host-b" });
    resolveRestartSnapshot?.({ ...snapshot, seq: snapshot.seq + 50 });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(queryClient.getQueryData(snapshotKey)).toBeUndefined();
    expect(getSnapshotHost(queryClient)).toBeNull();

    stopRealtime();
    stopRealtime = undefined;

    let resolveMatchingSnapshot: ((value: typeof snapshot) => void) | undefined;
    calls = 0;
    client.getSnapshot = vi.fn(async () => {
      calls += 1;
      if (calls === 1) return snapshot;
      return new Promise<typeof snapshot>((resolve) => {
        resolveMatchingSnapshot = resolve;
      });
    });
    const queryClient2 = new QueryClient();
    const subscribe2 = vi.spyOn(client, "subscribe");
    stopRealtime = startRealtime(client, queryClient2);
    await expect.poll(() => subscribe2.mock.calls.length).toBe(2);

    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-c" });
    setSnapshotHost(queryClient2, null);
    push({ type: "resync", reason: "server_restarted", seq: snapshot.seq + 1 });
    await expect.poll(() => resolveMatchingSnapshot).toBeDefined();

    resolveMatchingSnapshot?.({ ...snapshot, seq: snapshot.seq + 5 });
    await expect.poll(() => getSnapshotHost(queryClient2)).toBe("host-c");
    expect(queryClient2.getQueryData<typeof snapshot>(snapshotKey)?.seq).toBe(snapshot.seq + 5);
  });

  it("clears transcript and active read state when diagnostics probe receives 401", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify({ error: { code: "unauthorized", message: "revoked" } }), {
            status: 401,
            headers: { "content-type": "application/json" },
          }),
      ),
    );
    const httpClient = createHttpClient("http://127.0.0.1:4317");
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a" });
    useTranscriptsStore.getState().load(
      makeSnapshot({
        sessionId: "s-diag",
        projectId: "proj-1",
        seq: 5,
        title: "Diag",
        textPrefix: "diag",
        turns: [1],
      }),
      { hostInstanceId: "host-a" },
    );
    useSessionReadStore.getState().setHostScope("host-a");
    useSessionReadStore.getState().markSeen("s-diag", at(10));

    await expect(httpClient.diagnostics.getRunnerStatus()).rejects.toMatchObject({ status: 401 });
    expect(useTranscriptsStore.getState().byId).toEqual({});
    expect(useSessionReadStore.getState().byHost["host-a"]).toBeUndefined();
    vi.unstubAllGlobals();
  });
});
