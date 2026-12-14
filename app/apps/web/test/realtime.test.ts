import {
  EventEnvelope,
  type Project,
  type RunnerConnectionStatus,
  Session,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { snapshotQuery } from "@/lib/snapshot-query";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { liveClient } from "./support/realtime";

let stop: (() => void) | undefined;
afterEach(() => stop?.());

it.each([false, true])("unarchives once across a rekey (recent session=%s)", async (recent) => {
  const snapshot = await createMockClient().getSnapshot();
  const fromId = "legacy-project";
  const toId = "af-a";
  const archivedAt = "2026-11-07T10:00:00.000Z";
  const session = Session.parse({
    ...snapshot.sessions[0],
    role: "agent",
    projectId: fromId,
    archivedAt,
  });
  const initial: Snapshot = {
    ...snapshot,
    sessions: recent ? [session] : [],
    archivedSessionCounts: { [fromId]: 1, [toId]: 2 },
  };
  const unarchived = applyDomainEvent(
    initial,
    EventEnvelope.parse({
      seq: initial.seq + 1,
      ts: archivedAt,
      sessionId: session.id,
      type: "session.updated",
      payload: {
        session: { ...session, projectId: toId, archivedAt: null },
        originalProjectId: fromId,
      },
    }),
  );
  expect(unarchived.archivedSessionCounts).toEqual({ [toId]: 2 });
  const rekeyed = applyDomainEvent(
    unarchived,
    EventEnvelope.parse({
      seq: initial.seq + 2,
      ts: archivedAt,
      sessionId: null,
      type: "project.rekeyed",
      payload: { fromId, toId },
    }),
  );
  expect(rekeyed.archivedSessionCounts).toEqual({ [toId]: 2 });
  expect(rekeyed.sessions).toMatchObject([{ id: session.id, projectId: toId, archivedAt: null }]);
});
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

  it("invalidates session slash commands when commands are reported or session leaves starting", async () => {
    const { snapshot, client, push } = await liveClient();
    const queryClient = new QueryClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const first = snapshot.sessions[0];
    if (!first) throw new Error("Missing session in mock snapshot");
    const startingSession: Session = {
      ...first,
      id: "sess-cmd-refresh",
      status: "starting",
      rootThreadId: null,
    };

    stop = startRealtime(client, queryClient);
    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq)
      .toBe(snapshot.seq);

    push({
      type: "events",
      events: [
        {
          seq: snapshot.seq + 1,
          sessionId: startingSession.id,
          ts: new Date().toISOString(),
          type: "session.created",
          payload: { session: startingSession },
        },
        {
          seq: snapshot.seq + 2,
          sessionId: startingSession.id,
          ts: new Date().toISOString(),
          type: "session.updated",
          payload: {
            session: { ...startingSession, status: "running", rootThreadId: "thread-1" },
          },
        },
        {
          seq: snapshot.seq + 3,
          sessionId: startingSession.id,
          ts: new Date().toISOString(),
          type: "agent.session.updated",
          payload: {
            type: "session.updated",
            commands: [{ name: "compact", description: "Compact", builtin: true }],
          },
        },
      ],
    });

    await expect
      .poll(
        () =>
          invalidateSpy.mock.calls.filter(
            (args) =>
              JSON.stringify((args[0] as { queryKey?: unknown } | undefined)?.queryKey) ===
              JSON.stringify(["commands", "sess-cmd-refresh"]),
          ).length,
      )
      .toBeGreaterThanOrEqual(2);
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
});
