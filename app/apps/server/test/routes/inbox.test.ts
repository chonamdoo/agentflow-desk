import { mkdtempSync, renameSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { afterEach, expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import type { AfCall } from "../../src/af/routes-table";
import { inboxItems } from "../../src/db/schema";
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
    let boardCalls = 0;
    const invoker = vi.fn(async (call: AfCall) => {
      if (call.argv.includes("--watch")) return new Promise<never>(() => {});
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "doctor") {
        return { code: 0, stdout: '{"doctor":{"scope":{}}}', stderr: "", timedOut: false };
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        boardCalls += 1;
        return boardCalls === 1
          ? { code: 0, stdout: JSON.stringify(board), stderr: "", timedOut: false }
          : { code: 1, stdout: "", stderr: "unavailable", timedOut: false };
      }
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });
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
  const invoker = vi.fn(async (call: AfCall) => {
    if (call.argv.includes("--watch")) return new Promise<never>(() => {});
    if (call.argv[0] === "host" && call.argv[1] === "id") {
      return { code: 0, stdout: "host-1\n", stderr: "", timedOut: false };
    }
    if (call.argv[0] === "doctor") {
      return { code: 0, stdout: '{"doctor":{"scope":{}}}', stderr: "", timedOut: false };
    }
    if (call.argv[0] === "status" && call.argv.includes("--board")) {
      return {
        code: 0,
        stdout: JSON.stringify(projectionSnapshot(projectionDb, () => {})),
        stderr: "",
        timedOut: false,
      };
    }
    return { code: 0, stdout: "", stderr: "", timedOut: false };
  });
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
      expect(invoker.mock.calls.filter(([call]) => call.argv[0] === "merge")).toEqual([]);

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
