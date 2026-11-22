import type {
  Project,
  RunnerConnectionStatus,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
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

    await expect
      .poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.af?.projects)
      .toEqual([]);

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.seq).toBe(nextSeq);
    expect(cached?.sessions.some((s) => s.id === "sess-late-race")).toBe(true);
    expect(useConnectionStore.getState().seq).toBe(nextSeq);
  });

  it("preserves projects and inbox updates when merging late snapshot", async () => {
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
    push({
      type: "events",
      events: [
        {
          seq: nextSeq,
          sessionId: null,
          ts: new Date().toISOString(),
          type: "session.created",
          payload: {
            session: {
              ...(snapshot.sessions[0] ?? {
                id: "sess-p-race",
                projectId: snapshot.projects[0]?.id ?? "p-1",
                role: "agent" as const,
                parentSessionId: null,
                title: "Race Session",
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
              id: "sess-p-race",
            },
          },
        },
      ],
    });

    await expect.poll(() => queryClient.getQueryData<Snapshot>(snapshotKey)?.seq).toBe(nextSeq);

    const firstProj = snapshot.projects[0];
    if (!firstProj) throw new Error("Missing first project in snapshot");
    const newProj: Project = {
      ...firstProj,
      id: "p-new-added",
      name: "Added Project",
    };
    const newInbox = [
      {
        id: "inbox-1",
        title: "Test Inbox",
        body: "Test Body",
        type: "review" as const,
        projectId: "p-new-added",
        status: "open" as const,
        createdAt: new Date().toISOString(),
      },
    ];

    resolveSnapshot?.({
      ...snapshot,
      seq: snapshot.seq,
      projects: [...snapshot.projects, newProj],
      inbox: newInbox as never,
    });

    await expect
      .poll(() =>
        queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.projects.some((p) => p.id === "p-new-added"),
      )
      .toBe(true);

    const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cached?.seq).toBe(nextSeq);
    expect(cached?.inbox).toEqual(newInbox);
    expect(cached?.sessions.some((s) => s.id === "sess-p-race")).toBe(true);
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
});
