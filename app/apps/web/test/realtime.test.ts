import { FactoryLoop, type Project, Session, type Snapshot } from "@codeden/contracts";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { providerCliUpdateKey } from "@/components/setup/provider-cli-update-row";
import { usageKeys } from "@/components/usage/api";
import { sessionArtifactsKey, sessionFlowKey } from "@/components/workbench/overview-api";
import { archivedSessionsKey } from "@/lib/archived-sessions";
import { automationKeys } from "@/lib/automations";
import { setupKey, snapshotKey } from "@/lib/queries";
import {
  onChannelEvent,
  onLiveEvent,
  onRoomProgressEvent,
  onWorkflowLifecycleEvent,
  startRealtime,
} from "@/lib/realtime";
import { scheduleCalendarKey } from "@/lib/schedule-calendar";
import { snapshotQuery } from "@/lib/snapshot-query";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { liveClient } from "./support/realtime";

let stop: (() => void) | undefined;
afterEach(() => stop?.());

describe("realtime runner status", () => {
  it("keeps completed automation worker across duplicate, reversed, gap, and archive events", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const agent = snapshot.sessions.find((session) => session.role === "agent");
    if (!agent) throw new Error("Missing agent in mock snapshot");
    const worker = Session.parse({
      ...agent,
      id: "worker-1",
      role: "worker",
      status: "running",
      archivedAt: null,
    });
    const created = {
      seq: snapshot.seq + 1,
      sessionId: worker.id,
      ts: snapshot.generatedAt,
      type: "session.created",
      payload: { session: worker },
    } as const;
    const completed = {
      ...created,
      seq: snapshot.seq + 2,
      type: "session.updated",
      payload: { session: { ...worker, status: "completed" } },
    } as const;
    const current = () => queryClient.getQueryData<Snapshot>(snapshotKey);
    const subscribe = vi.spyOn(client, "subscribe");
    stop = startRealtime(client, queryClient);
    await expect.poll(() => subscribe.mock.calls.length).toBe(1);
    push({ type: "events", events: [created, completed, completed, created] });
    expect(current()?.sessions.filter((session) => session.id === worker.id)).toEqual([
      expect.objectContaining({ role: "worker", status: "completed" }),
    ]);
    const refreshed = {
      ...snapshot,
      seq: completed.seq + 1,
      sessions: [...snapshot.sessions, completed.payload.session],
    };
    client.getSnapshot = async () => refreshed;
    push({ type: "resync", reason: "gap", seq: refreshed.seq });
    await expect.poll(() => subscribe.mock.calls.length).toBe(2);
    expect(subscribe.mock.calls[1]?.[0]).toBe(refreshed.seq);
    push({ type: "events", events: [completed, created] });
    expect(current()?.sessions).toEqual(refreshed.sessions);
    expect(current()?.roleSessions).toEqual(snapshot.roleSessions);

    const beforeCount = worker.projectId
      ? (current()?.archivedSessionCounts[worker.projectId] ?? 0)
      : 0;
    const archived = {
      ...created,
      seq: refreshed.seq + 1,
      type: "session.updated",
      payload: { session: { ...worker, status: "archived", archivedAt: snapshot.generatedAt } },
    } as const;
    push({ type: "events", events: [archived] });
    if (worker.projectId) {
      expect(current()?.archivedSessionCounts[worker.projectId]).toBe(beforeCount + 1);
    }
  });

  it("refreshes snapshot and invalidates queries on projection_updated without reconnecting WebSocket", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    let subscribeCount = 0;
    let getSnapshotCount = 0;
    const origGetSnapshot = client.getSnapshot.bind(client);
    client.getSnapshot = async () => {
      getSnapshotCount += 1;
      return origGetSnapshot();
    };
    const origSubscribe = client.subscribe.bind(client);
    client.subscribe = (fromSeq, onMessage) => {
      subscribeCount += 1;
      return origSubscribe(fromSeq, onMessage);
    };

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    expect(subscribeCount).toBe(1);
    expect(getSnapshotCount).toBe(1);

    push({ type: "resync", reason: "projection_updated", seq: snapshot.seq });

    await expect.poll(() => getSnapshotCount).toBe(2);
    expect(subscribeCount).toBe(1);

    push({ type: "resync", reason: "gap", seq: snapshot.seq });
    await expect.poll(() => subscribeCount).toBe(2);
  });

  it("asks for setup and deployment again after the server or the login changes", async () => {
    const { client } = await liveClient();
    const queryClient = new QueryClient();
    const views = [setupKey, providerCliUpdateKey("brand-new-local"), ["server-deployment"]];
    const fill = () => {
      for (const key of views) queryClient.setQueryData(key, { old: true });
    };
    const stale = () => views.map((key) => queryClient.getQueryState(key)?.isInvalidated);
    useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a" });
    stop = startRealtime(client, queryClient);
    fill();
    useConnectionStore.setState({ hostInstanceId: "host-b" });
    expect(stale()).toEqual([true, true, true]);
    fill();
    useConnectionStore.setState({ auth: "unauthorized" });
    useConnectionStore.setState({ auth: "ok" });
    expect(stale()).toEqual([true, true, true]);
  });

  it("retries a failed projection_updated GET and applies the new card state", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const boardSnapshot = (card_state: "WORKING" | "CANCELLED"): Snapshot => ({
      ...snapshot,
      af: {
        projects: [],
        runs: [],
        cards: [
          {
            project: "p1",
            key: "card-1",
            origin: "card:card-1",
            title: "Run",
            provider: "codex",
            host: "host-1",
            request_id: "req-1",
            run: "run-1",
            card_state,
          },
        ],
      },
    });
    client.getSnapshot = vi
      .fn(client.getSnapshot)
      .mockResolvedValueOnce(boardSnapshot("WORKING"))
      .mockRejectedValueOnce(new Error("temporary snapshot failure"))
      .mockResolvedValueOnce(boardSnapshot("CANCELLED"));
    const subscribe = vi.spyOn(client, "subscribe");
    const state = () => queryClient.getQueryData<Snapshot>(snapshotKey)?.af?.cards[0]?.card_state;

    stop = startRealtime(client, queryClient);
    await expect.poll(state).toBe("WORKING");
    push({ type: "resync", reason: "projection_updated", seq: snapshot.seq });

    await expect.poll(state, { timeout: 2000 }).toBe("CANCELLED");
    expect(client.getSnapshot).toHaveBeenCalledTimes(3);
    expect(subscribe).toHaveBeenCalledTimes(1);
  });

  it("preserves newer live domain events when late snapshot arrives on projection_updated", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    let resolveSnapshot: ((snap: Snapshot) => void) | undefined;
    const origGetSnapshot = client.getSnapshot.bind(client);
    let calls = 0;
    client.getSnapshot = () => {
      calls += 1;
      if (calls === 1) return origGetSnapshot();
      return new Promise<Snapshot>((resolve) => {
        resolveSnapshot = resolve;
      });
    };

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    push({ type: "resync", reason: "projection_updated", seq: snapshot.seq });
    await expect.poll(() => Boolean(resolveSnapshot)).toBe(true);

    const nextSeq = snapshot.seq + 1;
    const session = {
      ...(snapshot.sessions[0] ?? {
        id: "sess-late-race",
        projectId: snapshot.projects[0]?.id ?? "p-1",
        role: "agent" as const,
        parentSessionId: null,
        title: "Late Session",
        provider: "codex",
        model: "gpt-6.1-sol",
        effort: "high" as const,
        autonomy: "autonomous" as const,
        status: "running" as const,
        cwd: "/repo",
        worktreePath: null,
        branch: null,
        baseBranch: null,
        issue: null,
        pr: null,
        resumeToken: null,
        runnerId: null,
        automationRunId: null,
        rootThreadId: null,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      }),
      id: "sess-late-race",
      title: "Late Session",
    };
    push({
      type: "events",
      events: [
        {
          seq: nextSeq,
          sessionId: null,
          ts: new Date().toISOString(),
          type: "session.created",
          payload: { session },
        },
      ],
    });

    await expect.poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(nextSeq);

    resolveSnapshot?.({
      ...snapshot,
      seq: snapshot.seq,
      af: {
        projects: [],
        cards: [],
        runs: [],
        state_root_warning: null,
      },
    });

    await expect.poll(() => calls).toBe(3);

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.seq).toBe(nextSeq);
    expect(cached?.af).toBe(snapshot.af);
    expect(cached?.sessions.some((s) => s.id === "sess-late-race")).toBe(true);
    expect(useConnectionStore.getState().seq).toBe(nextSeq);
  });

  it("retries an outdated projection response without mixing snapshot fields", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    let resolveSnapshot: ((snap: Snapshot) => void) | undefined;
    const origGetSnapshot = client.getSnapshot.bind(client);
    let calls = 0;
    client.getSnapshot = () => {
      calls += 1;
      if (calls === 1) return origGetSnapshot();
      return new Promise<Snapshot>((resolve) => {
        resolveSnapshot = resolve;
      });
    };

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    push({ type: "resync", reason: "projection_updated", seq: snapshot.seq });
    await expect.poll(() => Boolean(resolveSnapshot)).toBe(true);

    const nextSeq = snapshot.seq + 1;
    const firstProj = snapshot.projects[0];
    if (!firstProj) throw new Error("Missing first project in snapshot");
    const newProj: Project = {
      ...firstProj,
      id: "p-new-added",
      name: "Added Project",
    };
    push({
      type: "events",
      events: [
        {
          seq: nextSeq,
          sessionId: null,
          ts: new Date().toISOString(),
          type: "project.created",
          payload: { project: newProj },
        },
      ],
    });

    await expect.poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(nextSeq);
    expect(
      queryClient.getQueryData<Snapshot>(snapshotKey)?.projects.some((p) => p.id === "p-new-added"),
    ).toBe(true);

    resolveSnapshot?.({
      ...snapshot,
      seq: snapshot.seq,
      projects: snapshot.projects,
      af: {
        projects: [
          {
            id: "p-af-late",
            path: "/tmp/late",
            kit: null,
            cards: [],
            runs: [],
          },
        ],
        cards: [],
        runs: [],
        state_root_warning: null,
      },
    });

    await expect.poll(() => calls).toBe(3);
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.af).toBe(snapshot.af);
    resolveSnapshot?.({
      ...snapshot,
      seq: nextSeq,
      projects: [...snapshot.projects, newProj],
      af: { projects: [], cards: [], runs: [], state_root_warning: "Fresh projection" },
    });

    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.af?.state_root_warning)
      .toBe("Fresh projection");

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.seq).toBe(nextSeq);
    expect(cached?.projects.some((p) => p.id === "p-new-added")).toBe(true);
  });

  it("accepts lower seq on server_restarted resync reason", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    let currentSeq = snapshot.seq;
    let subscribeSeq: number | undefined;

    client.getSnapshot = async () => ({
      ...snapshot,
      seq: currentSeq,
    });
    const origSubscribe = client.subscribe.bind(client);
    client.subscribe = (fromSeq, onMessage) => {
      subscribeSeq = fromSeq;
      return origSubscribe(fromSeq, onMessage);
    };

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);
    expect(useConnectionStore.getState().seq).toBe(snapshot.seq);

    currentSeq = 1;
    push({ type: "resync", reason: "server_restarted", seq: 1 });

    await expect.poll(() => useConnectionStore.getState().seq).toBe(1);
    expect(subscribeSeq).toBe(1);
  });
  it("keeps the seq 11 event when TanStack commits the seq 10 GET", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const initial = {
      ...snapshot,
      seq: 10,
      af: {
        projects: snapshot.projects.map((project) => ({
          id: project.id,
          path: project.path,
          kit: null,
          cards: [],
          runs: [],
        })),
        cards: [],
        runs: [],
        state_root_warning: "Current AF",
      },
    };
    client.getSnapshot = async () => initial;
    stop = startRealtime(client, queryClient);
    await expect.poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(10);

    const project = initial.projects[0];
    const item = initial.inbox[0];
    if (!project || !item) throw new Error("Expected mock project and inbox item");
    let finishGet: ((value: Snapshot) => void) | undefined;
    client.getSnapshot = () =>
      new Promise((resolve) => {
        finishGet = resolve;
      });
    const http = queryClient.fetchQuery({ ...snapshotQuery(client), staleTime: 0 });
    finishGet?.({
      ...initial,
      projects: [],
      inbox: [],
      af: { ...initial.af, projects: [], state_root_warning: "Stale AF" },
    });
    queueMicrotask(() =>
      push({
        type: "events",
        events: [
          {
            seq: 11,
            ts: initial.generatedAt,
            sessionId: null,
            type: "inbox.updated",
            payload: { item: { ...item, title: "Live inbox" } },
          },
        ],
      }),
    );
    await http;

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.seq).toBe(11);
    expect(cached?.projects).toEqual(initial.projects);
    expect(cached?.inbox.find((entry) => entry.id === item.id)?.title).toBe("Live inbox");
    expect(cached?.af).toEqual(initial.af);
  });

  it("keeps the newest complete projection when HTTP snapshots share a domain seq", async () => {
    const { snapshot, client } = await liveClient();
    const queryClient = new QueryClient();
    const ts = "2026-11-23T00:00:00.000Z";
    const older = { ...snapshot, generatedAt: ts };
    let finishGet: ((value: Snapshot) => void) | undefined;
    client.getSnapshot = () =>
      new Promise((resolve) => {
        finishGet = resolve;
      });

    const http = queryClient.fetchQuery(snapshotQuery(client));
    const current = {
      ...older,
      generatedAt: "2026-11-23T00:00:00.001Z",
      projects: [],
      inbox: [],
      af: { projects: [], cards: [], runs: [] },
    };
    queryClient.setQueryData(snapshotKey, current);
    finishGet?.(older);
    await http;
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)).toEqual(current);
  });

  it("retries the restart snapshot after one GET failure and resubscribes", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const subscribe = client.subscribe;
    const subscriptions: number[] = [];
    let calls = 0;
    client.getSnapshot = async () => {
      calls += 1;
      if (calls === 2) throw new Error("Temporary snapshot failure");
      return { ...snapshot, seq: calls === 1 ? 100 : 1 };
    };
    client.subscribe = (seq, listener) => {
      subscriptions.push(seq);
      return subscribe(seq, listener);
    };

    vi.useFakeTimers();
    try {
      stop = startRealtime(client, queryClient);
      await vi.advanceTimersByTimeAsync(0);
      expect(subscriptions).toEqual([100]);
      push({ type: "resync", reason: "server_restarted", seq: 1 });
      await vi.advanceTimersByTimeAsync(0);
      expect(calls).toBe(2);
      expect(subscriptions).toEqual([100]);
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(100);
      await vi.advanceTimersByTimeAsync(500);
      expect(subscriptions).toEqual([100, 1]);
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(1);
      expect(useConnectionStore.getState().seq).toBe(1);
    } finally {
      stop?.();
      vi.useRealTimers();
    }
  });

  it("ignores stale project events matching old path and rekeys project references cleanly", async () => {
    const { snapshot } = await liveClient();
    const baseProject = snapshot.projects[0];
    if (!baseProject) throw new Error("Expected base project");
    const oldPath = "/repos/reused-old";
    const newPath = "/repos/af-a-moved";
    const legacyUuid = "11111111-1111-4111-8111-111111111111";
    const afB: Project = { ...baseProject, id: "af-b", name: "Repo B", path: oldPath };
    const baseSession = snapshot.sessions[0] ?? {
      id: "sess-rekey-1",
      projectId: legacyUuid,
      role: "agent" as const,
      parentSessionId: null,
      startedBy: { kind: "user" as const },
      purpose: "work",
      workKey: "wk-1",
      scope: { projectId: legacyUuid },
      progress: null,
      title: "Legacy Session",
      provider: "codex",
      model: "gpt-6.1-sol",
      effort: "high" as const,
      autonomy: "auto" as const,
      status: "running" as const,
      cwd: oldPath,
      worktreePath: null,
      branch: null,
      baseBranch: null,
      issue: null,
      pr: null,
      resumeToken: null,
      runnerId: null,
      automationRunId: null,
      rootThreadId: null,
      createdAt: "2026-11-23T00:00:00.000Z",
      updatedAt: "2026-11-23T00:00:00.000Z",
      endedAt: null,
      archivedAt: null,
    };

    const initial: Snapshot = {
      ...snapshot,
      seq: 10,
      projects: [afB],
      sessions: [
        {
          ...baseSession,
          id: "sess-rekey-1",
          projectId: legacyUuid,
          scope: { ...baseSession.scope, projectId: legacyUuid },
        },
      ],
      archivedSessionCounts: { [legacyUuid]: 2 },
      inbox: snapshot.inbox.slice(0, 1).map((item) => ({ ...item, projectId: legacyUuid })),
      af: {
        projects: [{ id: "af-b", path: oldPath, kit: null, cards: [], runs: [] }],
        cards: [],
        runs: [],
      },
    };

    const afterLegacyCreated = applyDomainEvent(initial, {
      seq: 11,
      sessionId: null,
      ts: "2026-11-23T00:00:01.000Z",
      type: "project.created",
      payload: { project: { ...baseProject, id: "af-a", name: "Legacy Alpha", path: oldPath } },
    });
    expect(afterLegacyCreated.projects).toEqual([afB]);

    const afterLegacyUuidUpdated = applyDomainEvent(afterLegacyCreated, {
      seq: 12,
      sessionId: null,
      ts: "2026-11-23T00:00:02.000Z",
      type: "project.updated",
      payload: { project: { ...baseProject, id: legacyUuid, name: "Legacy Alpha", path: oldPath } },
    });
    expect(afterLegacyUuidUpdated.projects).toEqual([afB]);

    const afterRekey = applyDomainEvent(afterLegacyUuidUpdated, {
      seq: 13,
      sessionId: null,
      ts: "2026-11-23T00:00:03.000Z",
      type: "project.rekeyed",
      payload: { fromId: legacyUuid, toId: "af-a", path: newPath },
    });
    expect(afterRekey.projects).toEqual([afB]);
    expect(afterRekey.sessions[0]).toMatchObject({
      projectId: "af-a",
      scope: { projectId: "af-a" },
    });
    expect(afterRekey.archivedSessionCounts).toEqual({ "af-a": 2 });
    if (afterRekey.inbox[0]) {
      expect(afterRekey.inbox[0].projectId).toBe("af-a");
    }
  });

  it("applies server-rs agent.* events without payload.type and invalidates session queries on session.updated", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const first = snapshot.sessions[0];
    if (!first) throw new Error("Missing session in mock snapshot");
    const sid = "sess-live-rs";
    const session: Session = { ...first, id: sid, status: "idle", rootThreadId: "th-rs" };

    useTranscriptsStore.getState().load(
      {
        session,
        seq: snapshot.seq,
        threads: [
          {
            id: "th-rs",
            sessionId: sid,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: session.createdAt,
          },
        ],
        turns: [],
        items: [],
        earlierTurns: 0,
      },
      { replace: true },
    );

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    const now = new Date().toISOString();
    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: sid,
          ts: now,
          type: "agent.turn.started",
          payload: {
            sessionId: sid,
            threadId: "th-rs",
            turn: { id: "turn-rs-1", sessionId: sid, threadId: "th-rs", status: "running" },
          },
        },
        {
          seq: snapshot.seq + 2,
          sessionId: sid,
          ts: now,
          type: "agent.item.completed",
          payload: {
            sessionId: sid,
            threadId: "th-rs",
            turnId: "turn-rs-1",
            item: {
              id: "item-rs-1",
              kind: "assistant_message",
              status: "completed",
              text: "live answer",
            },
          },
        },
        {
          seq: snapshot.seq + 3,
          sessionId: sid,
          ts: now,
          type: "agent.turn.completed",
          payload: {
            sessionId: sid,
            threadId: "th-rs",
            turnId: "turn-rs-1",
          },
        },
        {
          seq: snapshot.seq + 4,
          sessionId: sid,
          ts: now,
          type: "session.updated",
          payload: { session: { ...session, status: "running" } },
        },
        {
          seq: snapshot.seq + 5,
          sessionId: sid,
          ts: now,
          type: "session.updated",
          payload: { session: { ...session, status: "running", updatedAt: now } },
        },
        {
          seq: snapshot.seq + 6,
          sessionId: sid,
          ts: now,
          type: "session.updated",
          payload: { session: { ...session, status: "idle" } },
        },
      ],
    });

    await expect
      .poll(() => useTranscriptsStore.getState().byId[sid]?.turns["turn-rs-1"]?.status)
      .toBe("completed");
    expect(useTranscriptsStore.getState().byId[sid]?.items["item-rs-1"]?.item).toMatchObject({
      kind: "assistant_message",
      text: "live answer",
    });
    const sessionInvalidations = invalidateSpy.mock.calls.filter(
      (args) =>
        JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey) ===
        JSON.stringify(["session", sid]),
    );
    expect(sessionInvalidations).toHaveLength(2);
  });

  it("keeps the registered project id when archive and delete events carry the stored one", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const agent = snapshot.sessions.find((s) => s.role === "agent" && !s.archivedAt);
    const registered = agent?.projectId;
    if (!agent || !registered) throw new Error("Missing active agent session");
    const seedSnap: Snapshot = { ...snapshot, archivedSessionCounts: { [registered]: 2 } };
    client.getSnapshot = async () => seedSnap;
    const listKey = archivedSessionsKey(registered);
    const loadList = () => queryClient.setQueryData(listKey, { pages: [], pageParams: [] });
    const listStale = () => queryClient.getQueryState(listKey)?.isInvalidated;
    const current = () => queryClient.getQueryData<Snapshot>(snapshotKey);
    const deletedProjects: Array<string | null | undefined> = [];
    const offLive = onLiveEvent((e) => {
      if (e.type === "session.deleted") deletedProjects.push(e.payload.projectId);
    });
    const ts = seedSnap.generatedAt;
    const event = (offset: number, type: string, payload: object) => ({
      type: "events" as const,
      events: [{ seq: seedSnap.seq + offset, sessionId: null, ts, type, payload }],
    });
    const archived = { ...agent, status: "stopped", archivedAt: ts };
    const stored = { sessionId: agent.id, projectId: "stored" };

    try {
      stop = startRealtime(client, queryClient);
      await expect.poll(() => current()?.seq).toBe(seedSnap.seq);
      push(event(1, "session.updated", { session: archived }));
      push(
        event(2, "session.archived", { ...stored, session: { ...archived, projectId: "stored" } }),
      );
      await expect.poll(() => current()?.seq).toBe(seedSnap.seq + 2);
      expect(current()?.sessions.find((s) => s.id === agent.id)?.projectId).toBe(registered);
      expect(current()?.archivedSessionCounts).toEqual({ [registered]: 3 });

      loadList();
      push(event(3, "session.deleted", stored));
      await expect.poll(() => current()?.seq).toBe(seedSnap.seq + 3);
      expect(current()?.archivedSessionCounts).toEqual({ [registered]: 2 });
      expect(listStale()).toBe(true);

      loadList();
      push(
        event(4, "session.deleted", { sessionId: "sess-archived-long-ago", projectId: "stored" }),
      );
      await expect.poll(() => useConnectionStore.getState().seq).toBe(seedSnap.seq + 4);
      expect(listStale()).toBe(true);
      expect(queryClient.getQueryState(snapshotKey)?.isInvalidated).toBe(true);
      expect(deletedProjects).toEqual([registered, null]);
    } finally {
      offLive();
    }
  });

  it("handles session.deleted, session.archived, agent.turn.cancelled, settings/usage invalidations, workflow/channel/room/dashboard events", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const agent = snapshot.sessions.find((s) => s.role === "agent" && !s.archivedAt);
    if (!agent) throw new Error("Missing active agent session");
    const archivedAgent = Session.parse({
      ...agent,
      id: "sess-del-arch",
      archivedAt: snapshot.generatedAt,
    });
    const toArchive = Session.parse({
      ...agent,
      id: "sess-arch-ev",
      status: "idle",
      resumeToken: "rt-arch-1",
      archivedAt: null,
    });
    const seedSnap: Snapshot = {
      ...snapshot,
      sessions: [...snapshot.sessions, archivedAgent, toArchive],
      archivedSessionCounts: agent.projectId
        ? {
            ...snapshot.archivedSessionCounts,
            [agent.projectId]: (snapshot.archivedSessionCounts[agent.projectId] ?? 0) + 1,
          }
        : snapshot.archivedSessionCounts,
    };
    client.getSnapshot = async () => seedSnap;
    useTranscriptsStore.getState().load({
      seq: seedSnap.seq,
      session: agent,
      threads: [
        {
          id: "th-arch",
          sessionId: agent.id,
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: seedSnap.generatedAt,
        },
      ],
      turns: [
        {
          id: "turn-arch-1",
          sessionId: agent.id,
          threadId: "th-arch",
          status: "running",
          startedAt: seedSnap.generatedAt,
          completedAt: null,
          error: null,
        },
      ],
      items: [],
      earlierTurns: 0,
    });

    const workflowEvents: Array<{ type: string; workflowRunId?: string; workflowId?: string }> = [];
    const channelEvents: Array<{ type: string; connectorId?: string }> = [];
    const roomEvents: string[] = [];
    const roomProgressEvents: string[] = [];
    const offWf = onWorkflowLifecycleEvent((e) => workflowEvents.push(e));
    const offCh = onChannelEvent((e) => channelEvents.push(e));
    const offLive = onLiveEvent((e) => {
      if (e.type.startsWith("room.")) roomEvents.push(e.type);
    });
    const offRp = onRoomProgressEvent((e) => roomProgressEvents.push(e.payload.roomId));

    try {
      stop = startRealtime(client, queryClient);
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(seedSnap.seq);

      const beforeArchivedCount = agent.projectId
        ? (queryClient.getQueryData<Snapshot>(snapshotKey)?.archivedSessionCounts[
            agent.projectId
          ] ?? 0)
        : 0;
      const now = seedSnap.generatedAt;
      push({
        type: "events",
        events: [
          {
            seq: seedSnap.seq + 1,
            sessionId: null,
            ts: now,
            type: "session.deleted",
            payload: { sessionId: archivedAgent.id, projectId: archivedAgent.projectId },
          },
          {
            seq: seedSnap.seq + 2,
            sessionId: agent.id,
            ts: now,
            type: "agent.turn.cancelled",
            payload: {
              type: "turn.cancelled",
              sessionId: agent.id,
              threadId: "th-arch",
              turnId: "turn-arch-1",
              turn: {
                id: "turn-arch-1",
                sessionId: agent.id,
                threadId: "th-arch",
                status: "interrupted",
                completedAt: 1764057600000,
              },
            },
          },
          {
            seq: seedSnap.seq + 3,
            sessionId: null,
            ts: now,
            type: "settings.updated",
            payload: { settings: seedSnap.settings },
          },
          {
            seq: seedSnap.seq + 4,
            sessionId: null,
            ts: now,
            type: "workflow.definition.updated",
            payload: { workflowId: "wf-1", botId: "bot-1" },
          },
          {
            seq: seedSnap.seq + 5,
            sessionId: null,
            ts: now,
            type: "workflow.run.completed",
            payload: { workflowRunId: "wfr-1", workflowId: "wf-1", botId: "bot-1" },
          },
          {
            seq: seedSnap.seq + 6,
            sessionId: null,
            ts: now,
            type: "bot.dashboard.confirmed",
            payload: {
              botId: "bot-1",
              confirmedVersion: 1,
              layoutSha256: "a".repeat(64),
              requestId: "req-1",
              codingComplete: false,
            },
          },
          {
            seq: seedSnap.seq + 7,
            sessionId: null,
            ts: now,
            type: "connector.upserted",
            payload: { id: "slack", kind: "slack", state: "connected" },
          },
          {
            seq: seedSnap.seq + 8,
            sessionId: null,
            ts: now,
            type: "room.halted_loop",
            payload: { roomId: "room-1", chainId: "chain-1", reason: "loop", haltReason: "loop" },
          },
          {
            seq: 0,
            sessionId: null,
            ts: now,
            type: "room.progress",
            payload: {
              roomId: "room-1",
              chainId: "chain-1",
              botId: "bot-1",
              phase: "working",
              label: "Drafting",
              heartbeat: false,
              hasOutput: false,
            },
          },
          {
            seq: seedSnap.seq + 9,
            sessionId: toArchive.id,
            ts: now,
            type: "session.archived",
            payload: {
              sessionId: toArchive.id,
              projectId: toArchive.projectId,
              session: { ...toArchive, status: "stopped", archivedAt: now },
            },
          },
        ],
      });

      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(seedSnap.seq + 9);
      const after = queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(after?.sessions.some((s) => s.id === archivedAgent.id)).toBe(false);
      expect(after?.sessions.find((s) => s.id === toArchive.id)?.archivedAt).toBe(now);
      if (agent.projectId) {
        expect(after?.archivedSessionCounts[agent.projectId] ?? 0).toBe(beforeArchivedCount);
      }
      expect(useTranscriptsStore.getState().byId[agent.id]?.turns["turn-arch-1"]?.status).toBe(
        "interrupted",
      );
      expect(workflowEvents.map((e) => e.type)).toEqual([
        "workflow.definition.updated",
        "workflow.run.completed",
      ]);
      expect(channelEvents).toEqual([{ type: "connector.upserted", connectorId: "slack" }]);
      expect(roomEvents).toEqual(["room.halted_loop"]);
      expect(roomProgressEvents).toEqual(["room-1"]);
      expect(useConnectionStore.getState().seq).toBe(seedSnap.seq + 9);

      const invalidatedKeys = invalidateSpy.mock.calls.map((args) =>
        JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
      );
      expect(invalidatedKeys).toContain(JSON.stringify(usageKeys.sessions));
      expect(invalidatedKeys).toContain(JSON.stringify(["policy-autonomy-scope"]));
      expect(invalidatedKeys).toContain(JSON.stringify(["session-effective-autonomy-scope"]));
      expect(invalidatedKeys).toContain(JSON.stringify(usageKeys.session(toArchive.id)));
      expect(invalidatedKeys).toContain(JSON.stringify(["bot-dashboard", "bot-1"]));

      const usageKeyStr = JSON.stringify(usageKeys.session(agent.id));
      const countUsageInvalidations = () =>
        invalidateSpy.mock.calls.filter(
          (args) =>
            JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey) ===
            usageKeyStr,
        ).length;

      push({
        type: "events",
        events: [
          {
            seq: seedSnap.seq + 10,
            sessionId: null,
            ts: now,
            type: "session.updated",
            payload: { session: { ...agent, status: "running", updatedAt: now } },
          },
        ],
      });
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(seedSnap.seq + 10);
      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: seedSnap.seq + 11,
            sessionId: null,
            ts: now,
            type: "session.updated",
            payload: { session: { ...agent, status: "running", updatedAt: now } },
          },
        ],
      });
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(seedSnap.seq + 11);
      expect(countUsageInvalidations()).toBe(0);

      push({
        type: "events",
        events: [
          {
            seq: seedSnap.seq + 12,
            sessionId: null,
            ts: now,
            type: "session.updated",
            payload: {
              session: {
                ...agent,
                status: "idle",
                updatedAt: now,
              },
            },
          },
        ],
      });
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(seedSnap.seq + 12);
      expect(countUsageInvalidations()).toBe(1);

      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: seedSnap.seq + 13,
            sessionId: null,
            ts: now,
            type: "session.updated",
            payload: {
              session: {
                ...agent,
                status: "idle",
                updatedAt: now,
              },
            },
          },
        ],
      });
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(seedSnap.seq + 13);
      expect(countUsageInvalidations()).toBe(1);

      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: seedSnap.seq + 14,
            sessionId: agent.id,
            ts: now,
            type: "agent.turn.completed",
            payload: {
              type: "turn.completed",
              threadId: "th-arch",
              turnId: "turn-arch-2",
            },
          },
        ],
      });
      await expect.poll(() => useConnectionStore.getState().seq).toBe(seedSnap.seq + 14);
      expect(countUsageInvalidations()).toBe(1);
    } finally {
      offWf();
      offCh();
      offLive();
      offRp();
    }
  });

  it("invalidates schedule calendar on schedule.updated and bot.routine.updated without over-invalidating on automation.deleted", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    try {
      stop = startRealtime(client, queryClient);
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(snapshot.seq);
      const calendarKeyStr = JSON.stringify(scheduleCalendarKey());
      const automationKeyStr = JSON.stringify(automationKeys.all);
      const countKey = (keyStr: string) =>
        invalidateSpy.mock.calls.filter(
          (args) =>
            JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey) === keyStr,
        ).length;

      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 1,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "schedule.updated",
            payload: { action: "routine_updated", botId: "bot-1", routineId: "rt-1" },
          },
        ],
      });
      await expect.poll(() => useConnectionStore.getState().seq).toBe(snapshot.seq + 1);
      expect(countKey(calendarKeyStr)).toBe(1);

      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 2,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "bot.routine.updated",
            payload: { botId: "bot-1", routineId: "rt-1", paused: true },
          },
        ],
      });
      await expect.poll(() => useConnectionStore.getState().seq).toBe(snapshot.seq + 2);
      expect(countKey(calendarKeyStr)).toBe(1);
      expect(countKey(automationKeyStr)).toBe(0);

      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 3,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "automation.deleted",
            payload: { automationId: "auto-1" },
          },
        ],
      });
      await expect.poll(() => useConnectionStore.getState().seq).toBe(snapshot.seq + 3);
      expect(countKey(automationKeyStr)).toBe(1);
      expect(countKey(calendarKeyStr)).toBe(0);
    } finally {
      stop?.();
      stop = undefined;
    }
  });

  it("rejects legacy nested factory event payloads and invalidates factory queries on flat server payloads", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    const now = snapshot.generatedAt;
    const oldLoop = FactoryLoop.parse({
      projectId: "p1",
      state: "idle",
      pausedReason: null,
      consecutiveFailures: 0,
      day: "2026-12-25",
      mergesToday: 0,
      lastDigestDay: null,
      enabledAt: now,
      lastTickAt: null,
      updatedAt: now,
    });

    invalidateSpy.mockClear();
    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: null,
          ts: now,
          type: "factory.loop.updated",
          payload: { loop: oldLoop },
        },
      ],
    });
    expect(useConnectionStore.getState().seq).toBe(snapshot.seq);
    expect(invalidateSpy).not.toHaveBeenCalled();

    const serverEvents = [
      {
        type: "factory.loop.updated",
        payload: {
          projectId: "p1",
          state: "idle",
          action: "tick",
          executed: true,
          executedCount: 1,
          queuedCount: 2,
        },
      },
      {
        type: "factory.loop.updated",
        payload: { projectId: "p1", state: "idle", mode: "software_factory" },
      },
      {
        type: "factory.loop.updated",
        payload: { projectId: "p1", state: "stopped", killSwitch: true },
      },
      {
        type: "factory.loop.updated",
        payload: { projectId: "p1", state: "paused" },
      },
      {
        type: "factory.item.updated",
        payload: { projectId: "p1", itemId: "item-1", stage: "queued" },
      },
      {
        type: "factory.item.updated",
        payload: { projectId: "p1", itemId: "item-1", stage: "reviewing" },
      },
      {
        type: "factory.lesson.updated",
        payload: { projectId: "p1", lessonId: "lesson-1", removed: true },
      },
      {
        type: "factory.digest.created",
        payload: { projectId: "p1", digestId: "digest-1", day: "2026-12-25" },
      },
    ];

    let nextSeq = snapshot.seq + 1;
    for (const [index, event] of serverEvents.entries()) {
      nextSeq += 1;
      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [{ seq: nextSeq, sessionId: null, ts: now, ...event }],
      });
      expect(useConnectionStore.getState().seq).toBe(nextSeq);
      const keys = invalidateSpy.mock.calls.map((args) =>
        JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
      );
      expect(keys).toContain(JSON.stringify(["factory", "status"]));
      expect(keys).toContain(JSON.stringify(["factory", "item"]));
      if (index === 0) {
        expect(keys).toContain(JSON.stringify(["factory", "scorecard"]));
      }
    }
  });

  it("drops stale nested budget usd when project.updated arrives without canonical scalar fields", async () => {
    const { snapshot, client, push } = await liveClient();
    const firstProject = snapshot.projects[0];
    if (!firstProject) throw new Error("expected a seeded project");
    const queryClient = new QueryClient();
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: null,
          ts: snapshot.generatedAt,
          type: "project.updated",
          payload: {
            project: {
              ...firstProject,
              factoryLimits: {
                dailyBudget: { usd: 15, tokens: 50 },
                itemBudget: { usd: 4 },
              },
            },
          },
        },
      ],
    });
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq + 1);
    const updated = queryClient
      .getQueryData<Snapshot>(snapshotKey)
      ?.projects.find((p) => p.id === firstProject.id);
    expect(updated?.factoryLimits.dailyBudget).toEqual({ tokens: 50 });
    expect(updated?.factoryLimits.itemBudget).toEqual({});
  });

  it("invalidates pm-work-tasks on mismatched work_tasks revision and hello reconnect", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    queryClient.setQueryData(["pm-work-tasks", "session-pm", "list"], {
      schema: "desk-work-tasks/1",
      sessionId: "session-pm",
      projectId: "project-1",
      revision: "rev-old",
      pm: { answerCount: 1, latestAnswerAt: null },
      tasks: [],
    });

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    invalidateSpy.mockClear();
    push({
      type: "work_tasks",
      action: "updated",
      projectId: "project-1",
      sessionId: "session-pm",
      revision: "rev-old",
      at: "2026-12-23T05:00:00.000Z",
    });
    expect(invalidateSpy).not.toHaveBeenCalled();

    push({
      type: "work_tasks",
      action: "updated",
      projectId: "project-1",
      sessionId: "session-pm",
      revision: "rev-new",
      at: "2026-12-23T05:00:01.000Z",
    });
    expect(invalidateSpy).toHaveBeenCalledWith({
      queryKey: ["pm-work-tasks", "session-pm"],
    });

    invalidateSpy.mockClear();
    push({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "1",
      seq: snapshot.seq,
      connectionId: "conn-1",
    });
    push({
      type: "hello",
      protocolVersion: 1,
      serverVersion: "1",
      seq: snapshot.seq,
      connectionId: "conn-2",
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["pm-work-tasks"] });
  });

  it("invalidates session artifacts and flow queries on artifact.created and session.flow.updated", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const targetSessionId = snapshot.sessions[0]?.id ?? "session-1";

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    invalidateSpy.mockClear();
    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: targetSessionId,
          ts: snapshot.generatedAt,
          type: "artifact.created",
          payload: {
            artifact: {
              id: "art-live-1",
              kind: "file",
              name: "out.txt",
              mediaType: "text/plain",
              path: "artifacts/out.txt",
              sizeBytes: 128,
              sha256: null,
              projectId: "p-1",
              sessionId: targetSessionId,
              threadId: null,
              itemId: null,
              createdAt: snapshot.generatedAt,
              isExecutable: false,
            },
          },
        },
        {
          seq: snapshot.seq + 2,
          sessionId: targetSessionId,
          ts: snapshot.generatedAt,
          type: "session.flow.updated",
          payload: { sessionId: targetSessionId },
        },
      ],
    });

    await expect
      .poll(() =>
        invalidateSpy.mock.calls.some(
          (call) =>
            JSON.stringify(call[0]) ===
            JSON.stringify({ queryKey: sessionArtifactsKey(targetSessionId) }),
        ),
      )
      .toBe(true);
    expect(invalidateSpy).toHaveBeenCalledWith({
      queryKey: sessionFlowKey(targetSessionId),
    });
  });

  it("invalidates cached session query when a turn event arrives for an unretained session", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const targetSessionId = snapshot.sessions[0]?.id ?? "session-1";
    const threadId = snapshot.sessions[0]?.rootThreadId ?? `th-${targetSessionId}`;

    const cachedKey = ["session", targetSessionId, 20, null, null, null] as const;
    useTranscriptsStore.getState().clearAll();
    queryClient.setQueryData(cachedKey, {
      seq: snapshot.seq,
    });
    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    invalidateSpy.mockClear();
    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: targetSessionId,
          ts: snapshot.generatedAt,
          type: "agent.turn.completed",
          payload: {
            sessionId: targetSessionId,
            threadId,
            turnId: "turn-bg-1",
          },
        },
      ],
    });
    await expect.poll(() => queryClient.getQueryState(cachedKey)?.isInvalidated).toBe(true);

    const targetSession = snapshot.sessions[0];
    if (!targetSession) throw new Error("Missing session in snapshot");
    useTranscriptsStore.getState().load(
      {
        seq: snapshot.seq + 1,
        session: { ...targetSession, id: targetSessionId, rootThreadId: threadId },
        threads: [
          {
            id: threadId,
            sessionId: targetSessionId,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: snapshot.generatedAt,
          },
        ],
        turns: [],
        items: [],
        earlierTurns: 0,
      },
      { replace: true },
    );
    invalidateSpy.mockClear();
    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 2,
          sessionId: targetSessionId,
          ts: snapshot.generatedAt,
          type: "agent.turn.completed",
          payload: {
            sessionId: targetSessionId,
            threadId,
            turnId: "turn-live-2",
          },
        },
      ],
    });
    await expect
      .poll(() =>
        invalidateSpy.mock.calls.some(
          (call) =>
            JSON.stringify(call[0]) ===
            JSON.stringify({ queryKey: usageKeys.session(targetSessionId) }),
        ),
      )
      .toBe(true);
    expect(invalidateSpy).not.toHaveBeenCalledWith({
      queryKey: ["session", targetSessionId],
    });
  });

  it("cancels and invalidates policy scopes on host.mode_changed and providers.updated", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const cancelSpy = vi.spyOn(queryClient, "cancelQueries");
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    try {
      stop = startRealtime(client, queryClient);
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(snapshot.seq);

      cancelSpy.mockClear();
      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 1,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "host.mode_changed",
            payload: { mode: "boot-hold", instanceId: "host-a" },
          },
        ],
      });
      await expect
        .poll(() =>
          invalidateSpy.mock.calls.map((args) =>
            JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
          ),
        )
        .toEqual(
          expect.arrayContaining([
            JSON.stringify(["policy-autonomy-scope"]),
            JSON.stringify(["draft-policy"]),
            JSON.stringify(["draft-policy-options"]),
          ]),
        );
      expect(useConnectionStore.getState().hostMode).toBe("boot-hold");
      const cancelledOnMode = cancelSpy.mock.calls.map((args) =>
        JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
      );
      expect(cancelledOnMode).toContain(JSON.stringify(["policy-autonomy-scope"]));
      expect(cancelledOnMode).toContain(JSON.stringify(["draft-policy"]));
      expect(cancelledOnMode).toContain(JSON.stringify(["draft-policy-options"]));

      cancelSpy.mockClear();
      invalidateSpy.mockClear();
      push({
        type: "events",
        events: [
          {
            seq: snapshot.seq + 2,
            sessionId: null,
            ts: snapshot.generatedAt,
            type: "providers.updated",
            payload: { provider: "claude", reason: "account_changed" },
          },
        ],
      });
      await expect
        .poll(() =>
          invalidateSpy.mock.calls.map((args) =>
            JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
          ),
        )
        .toEqual(
          expect.arrayContaining([
            JSON.stringify(snapshotKey),
            JSON.stringify(setupKey),
            JSON.stringify(["policy-autonomy-scope"]),
            JSON.stringify(["draft-policy"]),
            JSON.stringify(["draft-policy-options"]),
          ]),
        );
    } finally {
      useConnectionStore.getState().resetHostConnection();
    }
  });

  it("cancels and removes old policy scopes on host switch and same-origin account swap without refetch loops", async () => {
    const { snapshot, client } = await liveClient();
    const getSnapshotSpy = vi.fn(client.getSnapshot);
    client.getSnapshot = getSnapshotSpy;
    const queryClient = new QueryClient();
    const cancelSpy = vi.spyOn(queryClient, "cancelQueries");
    const removeSpy = vi.spyOn(queryClient, "removeQueries");
    const seedPolicyQueries = () => {
      queryClient.setQueryData(["policy-autonomy-scope", "origin", "host-a"], { allowed: true });
      queryClient.setQueryData(["session-effective-autonomy-scope", "origin", "host-a"], {
        id: "s-1",
      });
      queryClient.setQueryData(["draft-policy", "origin", "host-a"], { allowed: true });
      queryClient.setQueryData(["draft-policy-options", "origin", "host-a"], []);
    };
    const policyQueriesCleared = () =>
      queryClient.getQueriesData({ queryKey: ["policy-autonomy-scope"] }).length === 0 &&
      queryClient.getQueriesData({ queryKey: ["session-effective-autonomy-scope"] }).length === 0 &&
      queryClient.getQueriesData({ queryKey: ["draft-policy"] }).length === 0 &&
      queryClient.getQueriesData({ queryKey: ["draft-policy-options"] }).length === 0;
    try {
      useConnectionStore.setState({ auth: "ok", hostInstanceId: "host-a", accountScope: "acct-a" });
      stop = startRealtime(client, queryClient);
      await expect
        .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
        .toBe(snapshot.seq);

      seedPolicyQueries();
      cancelSpy.mockClear();
      removeSpy.mockClear();
      const snapshotsBeforeAccountSwap = getSnapshotSpy.mock.calls.length;
      useConnectionStore.setState({ accountScope: "acct-b" });
      expect(policyQueriesCleared()).toBe(true);
      const removedOnAccountSwap = removeSpy.mock.calls.map((args) =>
        JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
      );
      expect(removedOnAccountSwap).toEqual(
        expect.arrayContaining([
          JSON.stringify(["policy-autonomy-scope"]),
          JSON.stringify(["session-effective-autonomy-scope"]),
          JSON.stringify(["draft-policy"]),
          JSON.stringify(["draft-policy-options"]),
        ]),
      );
      const cancelledOnAccountSwap = cancelSpy.mock.calls.map((args) =>
        JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey),
      );
      expect(cancelledOnAccountSwap).toEqual(
        expect.arrayContaining([
          JSON.stringify(["policy-autonomy-scope"]),
          JSON.stringify(["session-effective-autonomy-scope"]),
          JSON.stringify(["draft-policy"]),
          JSON.stringify(["draft-policy-options"]),
        ]),
      );
      await expect
        .poll(() => getSnapshotSpy.mock.calls.length)
        .toBe(snapshotsBeforeAccountSwap + 1);

      const scopeOne = {
        origin: "https://desk.local",
        hostEnvironmentId: "env-1",
        accountScope: '["u1","a1"]',
        deviceId: null,
      };
      const scopeTwo = {
        origin: "https://desk.local",
        hostEnvironmentId: "env-1",
        accountScope: '["u2","a2"]',
        deviceId: "dev-2",
      };
      seedPolicyQueries();
      const snapshotsBeforeInitialBind = getSnapshotSpy.mock.calls.length;
      useConnectionStore.setState({ draftScope: scopeOne });
      expect(policyQueriesCleared()).toBe(false);
      expect(getSnapshotSpy.mock.calls.length).toBe(snapshotsBeforeInitialBind);

      useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
      useConnectionStore.setState({ draftScope: scopeOne, checkingDrafts: false });
      expect(policyQueriesCleared()).toBe(false);
      expect(getSnapshotSpy.mock.calls.length).toBe(snapshotsBeforeInitialBind);

      useConnectionStore.setState({ draftScope: scopeTwo });
      expect(policyQueriesCleared()).toBe(true);
      await expect
        .poll(() => getSnapshotSpy.mock.calls.length)
        .toBe(snapshotsBeforeInitialBind + 1);
    } finally {
      useConnectionStore.getState().resetHostConnection();
    }
  });

  it.each([
    { scenario: "first-load", label: "first load without cached data" },
    { scenario: "re-entry-cached", label: "re-entry with cached data" },
    { scenario: "leave-during-load", label: "leave while loading and return" },
    {
      scenario: "miss-item-leave-complete",
      label: "miss item.completed while opening, leave, then turn.completed",
    },
    {
      scenario: "evicted-miss-item",
      label: "evicted inactive cached session misses item.completed before returning",
    },
    {
      scenario: "rapid-events",
      label: "rapid turn events faster than fetch response",
    },
    {
      scenario: "same-seq-missing-item",
      label: "same seq snapshot carries a missing reply item",
    },
    {
      scenario: "lower-seq-reread-after-new-turn",
      label: "lower seq reread completes t1 and recovers reply after t2 started",
    },
    {
      scenario: "lower-seq-missing-item-only",
      label: "lower seq reread recovers missing reply item even when t1 is still running",
    },
  ])(
    "keeps missed transcript events until a newer request succeeds ($label)",
    async ({ scenario }) => {
      const { snapshot, client, push } = await liveClient();
      const queryClient = new QueryClient();
      const targetSession = snapshot.sessions[0];
      if (!targetSession) throw new Error("Missing session in snapshot");
      const targetSessionId = targetSession.id;
      const threadId = targetSession.rootThreadId ?? `th-${targetSessionId}`;
      const queryKey = ["session", targetSessionId, 20, null, null, null] as const;
      const staleCachedSeq = snapshot.seq - 1;
      const inFlightStaleSeq = snapshot.seq;
      const completedSeq = snapshot.seq + 1;
      const lateCompletedSeq = snapshot.seq + 2;
      const sendItemCompleted = (seq: number) => {
        push({
          type: "events",
          events: [
            {
              seq,
              sessionId: targetSessionId,
              ts: snapshot.generatedAt,
              type: "agent.item.completed",
              payload: {
                sessionId: targetSessionId,
                threadId,
                turnId: "turn-race-1",
                item: {
                  id: `item-race-${seq}`,
                  kind: "assistant_message",
                  status: "completed",
                  text: "ok",
                },
              },
            },
          ],
        });
      };
      const sendTurnCompleted = (seq: number) => {
        push({
          type: "events",
          events: [
            {
              seq,
              sessionId: targetSessionId,
              ts: snapshot.generatedAt,
              type: "agent.turn.completed",
              payload: {
                sessionId: targetSessionId,
                threadId,
                turnId: "turn-race-1",
              },
            },
          ],
        });
      };
      if (scenario === "re-entry-cached" || scenario === "evicted-miss-item") {
        queryClient.setQueryData(queryKey, { seq: staleCachedSeq });
      }
      const resolvers: Array<(value: { seq: number }) => void> = [];
      let fetchCount = 0;
      const makeObserver = () =>
        new QueryObserver(queryClient, {
          queryKey,
          staleTime: Infinity,
          queryFn: () => {
            fetchCount += 1;
            return new Promise<{ seq: number }>((resolve) => {
              resolvers.push(resolve);
            });
          },
        });
      const seenSeqs: Array<number | undefined> = [];
      const seenLoading: boolean[] = [];
      const seenErrors: boolean[] = [];
      const track = (observer: ReturnType<typeof makeObserver>) =>
        observer.subscribe((result) => {
          seenSeqs.push(result.data?.seq);
          seenLoading.push(result.isLoading);
          seenErrors.push(result.status === "error");
        });
      let unsubscribe = () => {};
      try {
        useTranscriptsStore.getState().clearAll();
        stop = startRealtime(client, queryClient);
        await expect
          .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
          .toBe(snapshot.seq);

        if (
          scenario === "lower-seq-reread-after-new-turn" ||
          scenario === "lower-seq-missing-item-only"
        ) {
          const baseThread = {
            id: threadId,
            sessionId: targetSessionId,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: snapshot.generatedAt,
          };
          const turn1Running = {
            id: "turn-t1",
            sessionId: targetSessionId,
            threadId,
            status: "running" as const,
            startedAt: snapshot.generatedAt,
            completedAt: null,
            error: null,
          };
          const turn1Completed = {
            ...turn1Running,
            status: "completed" as const,
            completedAt: snapshot.generatedAt,
          };
          const replyItem = {
            sessionId: targetSessionId,
            turnId: "turn-t1",
            threadId,
            position: 1,
            createdAt: snapshot.generatedAt,
            updatedAt: snapshot.generatedAt,
            item: {
              id: "item-t1-reply",
              kind: "assistant_message" as const,
              status: "completed" as const,
              text: "t1 recovered reply",
            },
          };
          const firstSeq = snapshot.seq;
          const rereadSeq = snapshot.seq + 2;
          const nextTurnSeq = snapshot.seq + 3;
          const isTurnCompletedInReread = scenario === "lower-seq-reread-after-new-turn";

          unsubscribe = track(makeObserver());
          await expect.poll(() => fetchCount).toBe(1);

          sendItemCompleted(snapshot.seq + 1);
          if (isTurnCompletedInReread) {
            push({
              type: "events",
              events: [
                {
                  seq: rereadSeq,
                  sessionId: targetSessionId,
                  ts: snapshot.generatedAt,
                  type: "agent.turn.completed",
                  payload: {
                    sessionId: targetSessionId,
                    threadId,
                    turnId: "turn-t1",
                  },
                },
              ],
            });
          }

          resolvers[0]?.({ seq: firstSeq });
          useTranscriptsStore.getState().load(
            {
              seq: firstSeq,
              session: { ...targetSession, id: targetSessionId, rootThreadId: threadId },
              threads: [baseThread],
              turns: [turn1Running],
              items: [],
              earlierTurns: 0,
            },
            { replace: true },
          );
          await expect.poll(() => fetchCount).toBe(2);

          push({
            type: "events",
            events: [
              {
                seq: nextTurnSeq,
                sessionId: targetSessionId,
                ts: snapshot.generatedAt,
                type: "agent.turn.started",
                payload: {
                  sessionId: targetSessionId,
                  threadId,
                  turnId: "turn-t2",
                },
              },
            ],
          });
          expect(useTranscriptsStore.getState().byId[targetSessionId]?.seq).toBe(nextTurnSeq);

          resolvers[1]?.({ seq: rereadSeq });
          await expect
            .poll(() => queryClient.getQueryData<{ seq: number }>(queryKey)?.seq)
            .toBe(rereadSeq);
          useTranscriptsStore.getState().load(
            {
              seq: rereadSeq,
              session: { ...targetSession, id: targetSessionId, rootThreadId: threadId },
              threads: [baseThread],
              turns: [isTurnCompletedInReread ? turn1Completed : turn1Running],
              items: [replyItem],
              earlierTurns: 0,
            },
            { replace: false },
          );
          const loaded = useTranscriptsStore.getState().byId[targetSessionId];
          expect(loaded?.items["item-t1-reply"]).toMatchObject({
            item: { text: "t1 recovered reply" },
          });
          expect(loaded?.turns["turn-t1"]?.status).toBe(
            isTurnCompletedInReread ? "completed" : "running",
          );
          expect(loaded?.turns["turn-t2"]?.status).toBe("running");
          return;
        }

        if (scenario === "same-seq-missing-item") {
          const sameSeq = snapshot.seq + 2;
          const baseTurn = {
            id: "turn-same-seq-1",
            sessionId: targetSessionId,
            threadId,
            status: "completed" as const,
            startedAt: snapshot.generatedAt,
            completedAt: snapshot.generatedAt,
            error: null,
          };
          const baseThread = {
            id: threadId,
            sessionId: targetSessionId,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: snapshot.generatedAt,
          };
          useTranscriptsStore.getState().load(
            {
              seq: sameSeq,
              session: { ...targetSession, id: targetSessionId, rootThreadId: threadId },
              threads: [baseThread],
              turns: [baseTurn],
              items: [],
              earlierTurns: 0,
            },
            { replace: true },
          );
          useTranscriptsStore.getState().load(
            {
              seq: sameSeq,
              session: { ...targetSession, id: targetSessionId, rootThreadId: threadId },
              threads: [baseThread],
              turns: [baseTurn],
              items: [
                {
                  sessionId: targetSessionId,
                  turnId: baseTurn.id,
                  threadId,
                  position: 1,
                  createdAt: snapshot.generatedAt,
                  updatedAt: snapshot.generatedAt,
                  item: {
                    id: "item-missed-11",
                    kind: "assistant_message",
                    status: "completed",
                    text: "recovered reply",
                  },
                },
              ],
              earlierTurns: 0,
            },
            { replace: false },
          );
          expect(
            useTranscriptsStore.getState().byId[targetSessionId]?.items["item-missed-11"],
          ).toMatchObject({
            item: { text: "recovered reply" },
          });
          return;
        }

        if (scenario === "evicted-miss-item") {
          sendItemCompleted(completedSeq);
          unsubscribe = track(makeObserver());
          await expect.poll(() => fetchCount).toBe(1);
          resolvers[0]?.({ seq: completedSeq });
          await expect
            .poll(() => queryClient.getQueryData<{ seq: number }>(queryKey)?.seq)
            .toBe(completedSeq);
          return;
        }

        unsubscribe = track(makeObserver());
        if (scenario === "re-entry-cached") {
          void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
        }
        await expect.poll(() => fetchCount).toBe(1);
        seenSeqs.length = 0;
        seenLoading.length = 0;
        seenErrors.length = 0;

        if (scenario === "leave-during-load") {
          unsubscribe();
          sendTurnCompleted(completedSeq);
          resolvers[0]?.({ seq: inFlightStaleSeq });
          await new Promise((r) => setTimeout(r, 20));
          unsubscribe = track(makeObserver());
          await expect.poll(() => fetchCount).toBe(2);
          resolvers[1]?.({ seq: completedSeq });
          await expect
            .poll(() => queryClient.getQueryData<{ seq: number }>(queryKey)?.seq)
            .toBe(completedSeq);
          return;
        }

        if (scenario === "miss-item-leave-complete") {
          sendItemCompleted(completedSeq);
          unsubscribe();
          resolvers[0]?.({ seq: inFlightStaleSeq });
          useTranscriptsStore.getState().load(
            {
              seq: inFlightStaleSeq,
              session: { ...targetSession, id: targetSessionId, rootThreadId: threadId },
              threads: [
                {
                  id: threadId,
                  sessionId: targetSessionId,
                  parentThreadId: null,
                  parentItemId: null,
                  title: null,
                  agentType: null,
                  createdAt: snapshot.generatedAt,
                },
              ],
              turns: [],
              items: [],
              earlierTurns: 0,
            },
            { replace: true },
          );
          await new Promise((r) => setTimeout(r, 20));
          sendTurnCompleted(lateCompletedSeq);
          unsubscribe = track(makeObserver());
          await expect.poll(() => fetchCount).toBe(2);
          resolvers[1]?.({ seq: lateCompletedSeq });
          await expect
            .poll(() => queryClient.getQueryData<{ seq: number }>(queryKey)?.seq)
            .toBe(lateCompletedSeq);
          return;
        }

        if (scenario === "rapid-events") {
          for (let i = 1; i <= 5; i += 1) {
            sendTurnCompleted(snapshot.seq + i);
            await new Promise((r) => setTimeout(r, 10));
          }
          expect(fetchCount).toBe(1);
          resolvers[0]?.({ seq: inFlightStaleSeq });
          await expect.poll(() => fetchCount).toBe(2);
          resolvers[1]?.({ seq: snapshot.seq + 5 });
          await expect
            .poll(() => queryClient.getQueryData<{ seq: number }>(queryKey)?.seq)
            .toBe(snapshot.seq + 5);
          return;
        }

        sendTurnCompleted(completedSeq);
        resolvers[0]?.({ seq: inFlightStaleSeq });
        await expect.poll(() => fetchCount).toBe(2);
        if (scenario === "re-entry-cached") {
          expect(seenSeqs).not.toContain(undefined);
          expect(seenLoading).not.toContain(true);
        }
        expect(seenErrors).not.toContain(true);

        resolvers[1]?.({ seq: completedSeq });
        await expect
          .poll(() => queryClient.getQueryData<{ seq: number }>(queryKey)?.seq)
          .toBe(completedSeq);
      } finally {
        unsubscribe();
      }
    },
  );
});
