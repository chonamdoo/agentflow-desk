import { mkdtempSync, renameSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Snapshot, UiServerMessage } from "@codeden/contracts";
import { afterEach, expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { inboxItems } from "../../src/db/schema";
import type { Exec } from "../../src/services/exec";
import { startInProcessServer } from "../support/in-process-server";

afterEach(() => {
  vi.useRealTimers();
});

it.each(["server_restarted", "too_far_behind"] as const)(
  "preserves a pending inbox through %s until a successful read",
  async (reason) => {
    const dir = mkdtempSync(join(tmpdir(), "af-inbox-resync-"));
    const projectionDb = ProjectionDb.forHome(dir);
    const token = "s".repeat(64);
    const project = "project-af";
    const afId = `af:${project}:feature:approval`;
    const regularId = "regular-inbox";
    const invoker = vi.fn(async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }));
    const board: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [
        {
          id: project,
          path: dir,
          board: {
            runs: [],
            cards: [
              {
                key: "feature",
                title: "Feature",
                origin: "card:feature",
                provider: null,
                host: null,
                request_id: null,
                run: "run-1",
                card_state: "NEEDS_YOU",
              },
            ],
          },
        },
      ],
    };
    projectionDb.applySnapshot(board);
    const server = await startInProcessServer({
      port: 0,
      dataDir: dir,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false },
      projectionDb,
      invoker,
    });
    const headers = { authorization: `Bearer ${token}` };
    try {
      const healthy = await server.connectWs();
      const inboxes = (ws: typeof healthy) => ws.messages.filter((msg) => msg.type === "inbox");
      const healthyInboxes = inboxes(healthy);
      expect(healthyInboxes).toMatchObject([{ items: [{ id: afId }] }]);

      const readCards = vi.spyOn(projectionDb, "getCards").mockImplementation(() => {
        throw Object.assign(new Error("inbox projection read denied"), { code: "EACCES" });
      });
      const reconnect = await server.connectWs();
      const seq = server.store.headSeq();
      const head = reason === "server_restarted" ? seq : 50_001;
      vi.spyOn(server.store, "headSeq").mockReturnValueOnce(head);
      reconnect.send({
        type: "subscribe",
        fromSeq: reason === "server_restarted" ? seq + 1 : 0,
        agentEvents: false,
      });
      expect(reconnect.messages.at(-1)).toEqual({ type: "resync", reason, seq: head });
      expect(inboxes(reconnect)).toEqual([]);

      const timestamp = new Date().toISOString();
      server.services.inbox.put({
        id: regularId,
        kind: "run_failed",
        status: "open",
        priority: "normal",
        notify: "failure",
        title: "Regular inbox item",
        body: null,
        projectId: null,
        sessionId: null,
        threadId: null,
        itemId: null,
        requestId: null,
        issue: null,
        pr: null,
        automationRunId: null,
        attempts: 1,
        createdAt: timestamp,
        updatedAt: timestamp,
        resolvedAt: null,
        resolution: null,
      });
      const snapshot = await server.request("/api/snapshot", { headers });
      const activity = await server.request("/api/activity", { headers });
      expect(snapshot.status).toBe(200);
      expect(activity.status).toBe(200);
      const degraded = Snapshot.parse(await snapshot.json());
      expect(degraded.seq).toBeGreaterThan(seq);
      expect(degraded.inbox.map(({ id }) => id).sort()).toEqual([afId, regularId]);
      expect(degraded.afInboxVersion).toBeUndefined();
      expect(await activity.json()).toMatchObject({ inbox: 2 });
      expect(inboxes(reconnect)).toEqual([]);

      readCards.mockRestore();
      if (reason === "too_far_behind") {
        renameSync(projectionDb.dbPath, `${projectionDb.dbPath}.before-rebuild`);
        await server.services.prObserver.tick();
        expect(projectionDb.getStats().rebuildCount).toBe(1);
        expect(inboxes(reconnect)).toEqual([]);
        expect(inboxes(healthy)).toEqual(healthyInboxes);
        const rebuilding = await server.request("/api/snapshot", { headers });
        expect(rebuilding.status).toBe(200);
        expect(Snapshot.parse(await rebuilding.json())).toMatchObject({ inbox: degraded.inbox });
        projectionDb.applySnapshot(board);
      }
      await server.services.prObserver.tick();
      const recovered = inboxes(reconnect);
      expect(recovered).toMatchObject([{ afInboxVersion: expect.any(Object) }]);
      expect(recovered[0]?.items.map(({ id }) => id).sort()).toEqual([afId, regularId]);
      await server.services.prObserver.tick();
      expect(inboxes(reconnect)).toEqual(recovered);
      expect(inboxes(healthy)).toEqual(healthyInboxes);

      reconnect.send({ type: "subscribe", fromSeq: seq, agentEvents: false });
      expect(reconnect.messages).toContainEqual({
        type: "events",
        events: [
          expect.objectContaining({
            seq: degraded.seq,
            type: "inbox.created",
            payload: { item: expect.objectContaining({ id: regularId }) },
          }),
        ],
      });
    } finally {
      await server.close();
      projectionDb.close();
      rmSync(dir, { recursive: true, force: true });
    }
  },
);

it("serves the current run's PR outage in inbox list, counts, detail, snapshot and tray", async () => {
  const dir = mkdtempSync(join(tmpdir(), "af-pr-inbox-"));
  const projectionDb = ProjectionDb.forHome(dir);
  const token = "s".repeat(64);
  const projectId = "project-pr";
  const run1ItemId = `af:${projectId}:feature:run-1:pr_unreachable`;
  const run2ItemId = `af:${projectId}:feature:run-2:pr_unreachable`;
  const run1DetailPath = `/inbox/${encodeURIComponent(run1ItemId)}`;
  const run2DetailPath = `/inbox/${encodeURIComponent(run2ItemId)}`;
  let now = 0;
  const readPr = vi.fn(async () => new Response(null, { status: 503 }));
  const invoker = vi.fn(async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }));
  const prObserver = new AfPrObserver(
    { invoker, db: projectionDb, fetch: readPr },
    { now: () => now },
  );

  function publishBoard(run: string) {
    projectionDb.applySnapshot({
      schema: "af-board/1",
      projects: [
        {
          id: projectId,
          path: dir,
          board: {
            runs: [],
            cards: [
              {
                key: "feature",
                title: "Feature",
                origin: "card:feature",
                host: null,
                provider: null,
                request_id: null,
                run,
                card_state: "PR_OPEN",
              },
            ],
            prs: [
              { run, sha: "abc123", url: "https://github.com/acme/widgets/pull/42", merged: false },
            ],
          },
        },
      ],
    });
  }

  try {
    publishBoard("run-1");
    const server = await startInProcessServer({
      dataDir: dir,
      port: 0,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false },
      projectionDb,
      prObserver,
      invoker,
    });

    try {
      async function get(path: string, status = 200): Promise<unknown> {
        const res = await server.request(`/api${path}`, {
          headers: { authorization: `Bearer ${token}` },
        });
        expect(res.status).toBe(status);
        return res.json();
      }

      for (const retryAt of [0, 60_000, 180_000, 420_000]) {
        now = retryAt;
        await prObserver.tick();
      }
      expect(readPr).toHaveBeenCalledTimes(4);
      expect(prObserver.getPollState(projectId, "run-1")?.githubBackoffUntil).toBe(900_000);

      now = 600_000;
      expect(await get("/inbox")).toEqual([]);
      expect(await get("/inbox/counts")).toMatchObject({ open: 0 });
      await get(run1DetailPath, 404);

      now += 1;
      const run1Item = {
        id: run1ItemId,
        kind: "run_failed",
        projectId,
        status: "open",
        attempts: 4,
        resolution: { af: { run: "run-1" } },
      };
      expect(await get(`/inbox?status=open&projectId=${projectId}`)).toMatchObject([run1Item]);
      expect(await get("/inbox?status=dismissed")).toEqual([]);
      expect(await get("/inbox?projectId=other")).toEqual([]);
      expect(await get("/inbox/counts")).toMatchObject({
        open: 1,
        byKind: { run_failed: 1 },
        byProject: { [projectId]: 1 },
      });
      expect(await get(run1DetailPath)).toMatchObject(run1Item);
      expect(await get("/activity")).toMatchObject({ inbox: 1 });
      expect(await get("/snapshot")).toMatchObject({ inbox: [run1Item] });
      expect(readPr).toHaveBeenCalledTimes(4);

      publishBoard("run-2");
      expect(await get("/inbox")).toEqual([]);
      expect(await get("/inbox/counts")).toMatchObject({ open: 0 });
      expect(await get("/activity")).toMatchObject({ inbox: 0 });
      await get(run1DetailPath, 404);

      const run2Base = now;
      for (const offset of [0, 60_000, 180_000, 420_000]) {
        now = run2Base + offset;
        await prObserver.tick();
      }
      now = run2Base + 600_001;
      const run2Item = {
        id: run2ItemId,
        kind: "run_failed",
        projectId,
        status: "open",
        attempts: 4,
        resolution: { af: { run: "run-2" } },
      };
      expect(run2ItemId).not.toBe(run1ItemId);
      expect(await get("/inbox")).toMatchObject([run2Item]);
      await get(run1DetailPath, 404);
      expect(await get(run2DetailPath)).toMatchObject(run2Item);
      expect(invoker).not.toHaveBeenCalled();

      const timestamp = new Date(now).toISOString();
      server.services.db.transaction((tx) => {
        for (let index = 0; index < 1002; index++) {
          tx.insert(inboxItems)
            .values({
              id: `inbox-${index}`,
              kind: "run_failed",
              status: index === 1001 ? "resolved" : "open",
              title: "Run failed",
              createdAt: timestamp,
              updatedAt: timestamp,
            })
            .run();
        }
      });
      expect(await get("/activity")).toMatchObject({ inbox: 1002 });
    } finally {
      await server.close();
    }
  } finally {
    projectionDb.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

it.each([
  { state: "NEEDS_YOU", kind: "approval", delay: 0 },
  { state: "ABORTING", kind: "cleanup_failed", delay: 31_000 },
])(
  "removes a $kind from connected inboxes on the first CLI refresh",
  async ({ state, kind, delay }) => {
    vi.useFakeTimers({
      toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"],
    });
    const dir = mkdtempSync(join(tmpdir(), "af-startup-inbox-"));
    const token = "s".repeat(64);
    const projectId = "project-cli";
    const card = {
      key: "run:run-1",
      title: "CLI run",
      origin: null,
      host: null,
      provider: null,
      request_id: null,
      run: "run-1",
    };
    const board = (cardState: string): AfBoardAllSnapshot => ({
      schema: "af-board/1",
      projects: [
        {
          id: projectId,
          path: dir,
          board: { runs: [], cards: [{ ...card, card_state: cardState }] },
        },
      ],
    });
    const invoker = vi.fn<(call: AfCall) => Promise<AfResult>>().mockResolvedValue({
      code: 0,
      stdout: JSON.stringify(board("WORKING")),
      stderr: "",
      timedOut: false,
    });

    try {
      const projectionDb = ProjectionDb.forHome(dir);
      try {
        projectionDb.applySnapshot(board(state));
      } finally {
        projectionDb.close();
      }
      const server = await startInProcessServer({
        dataDir: dir,
        port: 0,
        token,
        runner: false,
        secrets: "memory",
        checkSetupOnStart: false,
        github: { sync: false },
        invoker,
      });

      try {
        const readSnapshot = async () => {
          const res = await server.request("/api/snapshot", {
            headers: { authorization: `Bearer ${token}` },
          });
          expect(res.status).toBe(200);
          return Snapshot.parse(await res.json());
        };
        if (delay) await vi.advanceTimersByTimeAsync(delay);
        const ws = await server.connectWs();
        const item = { id: `af:${projectId}:${card.key}:${kind}`, kind };
        const hello = ws.messages.find((msg) => msg.type === "hello");
        const initial = ws.messages.find((msg) => msg.type === "inbox");
        expect(hello).toBeDefined();
        expect(initial?.afInboxVersion).toEqual({
          serverId: expect.any(String),
          revision: expect.any(Number),
        });
        expect(ws.messages.filter((msg) => msg.type === "inbox")).toMatchObject([
          { items: [item] },
        ]);
        expect(invoker).not.toHaveBeenCalled();

        await vi.advanceTimersByTimeAsync(60_000 - delay);

        expect(invoker).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining({ argv: ["status", "--all", "--board"], kind: "read" }),
        );
        expect(ws.messages.filter((msg) => msg.type === "inbox")).toMatchObject([
          { items: [item] },
          {
            items: [],
            afInboxVersion: {
              serverId: initial?.afInboxVersion?.serverId,
              revision: (initial?.afInboxVersion?.revision ?? 0) + 1,
            },
          },
        ]);
        expect(await readSnapshot()).toMatchObject({ inbox: [], seq: hello?.seq });
        ws.close();
      } finally {
        await server.close();
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  },
);

it("broadcasts live inbox updates for PR outages and CLI projection changes in default server startup", async () => {
  vi.useFakeTimers({
    toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"],
  });
  vi.setSystemTime(1_700_000_000_000);

  const dir = mkdtempSync(join(tmpdir(), "af-pr-live-inbox-"));
  const token = "s".repeat(64);
  const projectId = "project-pr";
  let currentRun = "run-1";
  let githubHealthy = false;
  let approvalPending = false;
  let boardUnavailable = false;
  const log = vi.fn();

  const snapshot = (run: string): AfBoardAllSnapshot => ({
    schema: "af-board/1",
    projects: [
      {
        id: projectId,
        path: dir,
        board: {
          runs: [],
          cards: [
            {
              key: "feature",
              title: "Feature",
              origin: "card:feature",
              host: null,
              provider: null,
              request_id: null,
              run,
              card_state: approvalPending ? "NEEDS_YOU" : "PR_OPEN",
            },
          ],
          prs: [
            {
              run,
              sha: "abc123",
              url: "https://github.com/acme/widgets/pull/42",
              merged: false,
            },
          ],
        },
      },
    ],
  });

  const invoker = vi.fn(async (call: AfCall): Promise<AfResult> => {
    if (call.argv[0] === "status") {
      if (boardUnavailable) return { code: 1, stdout: "", stderr: "busy", timedOut: false };
      return { code: 0, stdout: JSON.stringify(snapshot(currentRun)), stderr: "", timedOut: false };
    }
    return { code: 0, stdout: "", stderr: "", timedOut: false };
  });
  const fetchPr = vi.fn(async () =>
    githubHealthy
      ? Response.json({ number: 42, state: "open", merged: false })
      : new Response(null, { status: 503 }),
  ) as unknown as typeof fetch;
  const exec: Exec = async () => ({
    code: 1,
    stdout: "",
    stderr: "",
    notFound: false,
    timedOut: false,
    path: null,
  });

  try {
    const server = await startInProcessServer({
      dataDir: dir,
      port: 0,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false, fetch: fetchPr },
      invoker,
      exec,
      log,
    });

    try {
      const ws = await server.connectWs();
      const inboxBroadcasts = () =>
        ws.messages.filter(
          (msg): msg is Extract<(typeof ws.messages)[number], { type: "inbox" }> =>
            msg.type === "inbox",
        );

      const captureHttp = async () => {
        const res = await server.request("/api/snapshot", {
          headers: { authorization: `Bearer ${token}` },
        });
        expect(res.status).toBe(200);
        return Snapshot.parse(await res.json());
      };
      const firstMessage = UiServerMessage.parse(inboxBroadcasts().at(-1));
      expect(firstMessage).toMatchObject({ type: "inbox", items: [] });
      if (firstMessage.type !== "inbox" || !firstMessage.afInboxVersion) {
        throw new Error("Expected a versioned WS inbox");
      }
      const { serverId, revision } = firstMessage.afInboxVersion;
      const firstHttp = await captureHttp();
      expect(firstHttp.afInboxVersion).toEqual({ serverId, revision: revision + 1 });

      await vi.advanceTimersByTimeAsync(60_000);
      expect(inboxBroadcasts().at(-1)?.items).toEqual([]);

      await vi.advanceTimersByTimeAsync(600_000);
      expect(inboxBroadcasts().at(-1)?.items).toEqual([]);

      const beforeOutage = inboxBroadcasts().length;
      const changed = vi.fn();
      const unsubscribe = server.services.prObserver.onInboxChange(changed);
      const cancelled = vi.fn(() => {
        throw new Error("inbox subscription failed");
      });
      const unsubscribeCancelled = server.services.prObserver.onInboxChange(cancelled);
      const projectionDb = server.services.projectionDb;
      const applySnapshot = vi.spyOn(projectionDb, "applySnapshot");
      boardUnavailable = true;
      vi.spyOn(projectionDb, "getCards").mockImplementationOnce(() => {
        throw Object.assign(new Error("inbox projection read denied"), { code: "EACCES" });
      });
      await vi.advanceTimersByTimeAsync(1);
      expect(log).toHaveBeenCalledWith(expect.stringContaining("inbox projection read denied"));
      expect(changed).toHaveBeenCalledTimes(1);
      expect(cancelled).toHaveBeenCalledTimes(1);
      unsubscribeCancelled();
      expect(inboxBroadcasts()).toHaveLength(beforeOutage);
      const outage = {
        id: `af:${projectId}:feature:run-1:pr_unreachable`,
        kind: "run_failed",
        createdAt: new Date(1_700_000_060_000).toISOString(),
        updatedAt: new Date(1_700_000_480_000).toISOString(),
        resolution: { af: { run: "run-1" } },
      };
      expect((await captureHttp()).inbox).toMatchObject([outage]);

      await vi.advanceTimersByTimeAsync(59_999);
      expect(inboxBroadcasts().slice(beforeOutage)).toMatchObject([{ items: [outage] }]);
      expect(changed).toHaveBeenCalledTimes(1);

      githubHealthy = true;
      await vi.advanceTimersByTimeAsync(240_000);
      const recovery = inboxBroadcasts().at(-1);
      expect(inboxBroadcasts().slice(beforeOutage + 1)).toMatchObject([{ items: [] }]);
      expect(applySnapshot).not.toHaveBeenCalled();
      expect(changed).toHaveBeenCalledTimes(2);
      expect(cancelled).toHaveBeenCalledTimes(1);
      unsubscribe();
      boardUnavailable = false;
      const afterRecovery = await captureHttp();
      expect(afterRecovery.seq).toBe(firstHttp.seq);
      expect(recovery?.afInboxVersion?.serverId).toBe(serverId);
      expect(recovery?.afInboxVersion?.revision).toBeGreaterThan(revision + 1);
      expect(afterRecovery.afInboxVersion).toEqual({
        serverId,
        revision: (recovery?.afInboxVersion?.revision ?? 0) + 1,
      });
      const broadcastsBeforeSubscribe = inboxBroadcasts().length;
      await ws.send({ type: "subscribe", fromSeq: server.store.headSeq(), agentEvents: false });
      expect(inboxBroadcasts().slice(broadcastsBeforeSubscribe)).toEqual([
        {
          type: "inbox",
          items: [],
          afInboxVersion: { serverId, revision: (afterRecovery.afInboxVersion?.revision ?? 0) + 1 },
        },
      ]);

      githubHealthy = false;
      await vi.advanceTimersByTimeAsync(60_000);
      await vi.advanceTimersByTimeAsync(600_001);
      expect(inboxBroadcasts().at(-1)?.items).toMatchObject([
        {
          id: `af:${projectId}:feature:run-1:pr_unreachable`,
          resolution: { af: { run: "run-1" } },
        },
      ]);

      const broadcastsBeforeReplace = inboxBroadcasts().length;
      currentRun = "run-2";
      server.services.projectionDb.applySnapshot(snapshot("run-2"));
      expect(inboxBroadcasts().length).toBe(broadcastsBeforeReplace + 1);
      expect(inboxBroadcasts().at(-1)?.items).toEqual([]);

      githubHealthy = true;
      approvalPending = true;
      const beforeApproval = inboxBroadcasts().length;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(inboxBroadcasts().slice(beforeApproval)).toMatchObject([
        {
          items: [{ id: `af:${projectId}:feature:approval`, kind: "approval" }],
          afInboxVersion: { serverId },
        },
      ]);
      const approval = await captureHttp();
      expect(approval.inbox).toEqual(inboxBroadcasts().at(-1)?.items);
      expect(approval.seq).toBe(firstHttp.seq);

      await vi.advanceTimersByTimeAsync(60_000);
      expect(inboxBroadcasts()).toHaveLength(beforeApproval + 1);

      approvalPending = false;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(inboxBroadcasts().slice(beforeApproval + 1)).toMatchObject([
        { items: [], afInboxVersion: { serverId } },
      ]);
      expect(await captureHttp()).toMatchObject({ seq: firstHttp.seq, inbox: [] });

      ws.close();
    } finally {
      await server.close();
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
