import { renameSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { Snapshot } from "@codeden/contracts";
import { expect, it } from "vitest";
import { computeAfInboxItems, createAfInboxState, resetAfInboxState } from "../../src/af/inbox";
import { AfPrObserver } from "../../src/af/pr-observer";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectEntry,
  ProjectionDb,
  SnapshotValidationError,
} from "../../src/af/projection-db";
import { Projector } from "../../src/af/projector";
import { startInProcessServer } from "../support/in-process-server";
import { TestWsClient } from "../support/ws-client";
import { createPrObserverFixture, PR_SERVER_TOKEN } from "./pr-observer-fixture";

type Fixture = ReturnType<typeof createPrObserverFixture>;

const transports = ["TCP", "in-process"] as const;

async function startInboxServer(
  transport: (typeof transports)[number],
  fx: Fixture,
  db: ProjectionDb,
) {
  const prObserver = new AfPrObserver(
    { db, invoker: fx.fakeAf, fetch: fx.fakeFetch },
    { now: () => fx.simulatedTime },
  );
  const options = {
    port: 0,
    dataDir: fx.tempDir,
    token: PR_SERVER_TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    github: { sync: false },
    projectionDb: db,
    prObserver,
    invoker: fx.fakeAf,
  } as const;
  const inProcess = transport === "in-process" ? await startInProcessServer(options) : null;
  const server = inProcess ?? (await (await import("../../src/server")).startServer(options));
  const headers = { authorization: `Bearer ${PR_SERVER_TOKEN}` };
  const request = (path: string) =>
    inProcess
      ? inProcess.request(path, { headers })
      : fetch(new URL(path, server.url), { headers });
  return {
    prObserver,
    close: server.close,
    connect: async () => {
      const client = inProcess
        ? await inProcess.connectWs()
        : await TestWsClient.connect(server.url, PR_SERVER_TOKEN);
      let pingId = 0;
      return {
        close: () => client.close(),
        inboxes: async () => {
          if ("waitFor" in client) {
            const id = String(++pingId);
            client.send({ type: "ping", id });
            await client.waitFor((message) => message.type === "pong" && message.id === id, 10_000);
          }
          return client.messages.filter((message) => message.type === "inbox");
        },
      };
    },
    snapshot: async () => {
      const response = await request("/api/snapshot");
      expect(response.status).toBe(200);
      return Snapshot.parse(await response.json());
    },
    expectCount: async (count: number) => {
      const response = await request("/api/activity");
      expect(response.status).toBe(200);
      expect(await response.json()).toMatchObject({ inbox: count });
    },
  };
}

function project(fx: Fixture, state: string, id?: string): AfBoardProjectEntry {
  const [entry] = fx.boardSnapshot(state).projects;
  if (!entry) throw new Error("Expected a project board");
  return id === undefined ? entry : { ...entry, id };
}

function apply(db: ProjectionDb, ...projects: AfBoardProjectEntry[]): void {
  db.applySnapshot({ schema: "af-board/1", projects });
}

type InboxServer = Awaited<ReturnType<typeof startInboxServer>>;
type InboxClient = Awaited<ReturnType<InboxServer["connect"]>>;

it.each(transports)("%s publishes a new PR outage through a full rebuild", async (transport) => {
  const fx = createPrObserverFixture();
  const pr = project(fx, "PR_OPEN");
  const approval = project(fx, "NEEDS_YOU", "existing-approval");
  const unverified = project(fx, "NEEDS_YOU");
  const outageId = `af:${pr.id}:c1:run-1:pr_unreachable`;
  const approvalId = `af:${approval.id}:c1:approval`;
  const startedAt = fx.simulatedTime;
  let server: InboxServer | undefined;
  const clients: InboxClient[] = [];

  try {
    apply(fx.projDb, pr, approval);
    server = await startInboxServer(transport, fx, fx.projDb);
    const client = await server.connect();
    clients.push(client);
    fx.httpConfig = { status: 503 };
    await server.prObserver.tick();
    expect(server.prObserver.getPollState(pr.id, "run-1")?.firstFailureAt).toBe(startedAt);
    const initial = await server.snapshot();
    expect(initial.inbox.map(({ id }) => id)).toEqual([approvalId]);

    renameSync(fx.projDb.dbPath, `${fx.projDb.dbPath}.before-rebuild`);
    expect(() => apply(fx.projDb, unverified, pr, { ...approval, id: "" })).toThrow(
      /duplicate project id/,
    );
    expect(fx.projDb.getStats().rebuildCount).toBe(1);
    expect(fx.projDb.needsRebuildSnapshot()).toBe(true);
    expect(fx.projDb.getCard(pr.id, "c1")?.card_state).toBe("NEEDS_YOU");
    expect(fx.projDb.canReadProjectSnapshot(pr.id)).toBe(false);
    const pending = await server.connect();
    clients.push(pending);

    fx.simulatedTime = startedAt + 600_000;
    await server.prObserver.tick();
    const atThreshold = await server.snapshot();
    expect(atThreshold.inbox).toEqual(initial.inbox);
    expect(atThreshold.afInboxVersion).toBeUndefined();
    expect(await client.inboxes()).toHaveLength(1);
    expect(await pending.inboxes()).toEqual([]);
    await server.expectCount(1);

    fx.simulatedTime += 1;
    const beyondThreshold = await server.snapshot();
    expect(beyondThreshold.inbox.map(({ id }) => id).sort()).toEqual([approvalId, outageId]);
    expect(beyondThreshold.afInboxVersion).toMatchObject({
      serverId: initial.afInboxVersion?.serverId,
    });
    await server.expectCount(2);
    await server.prObserver.tick();
    const messages = await client.inboxes();
    expect(messages).toHaveLength(2);
    expect(await pending.inboxes()).toEqual([messages[1]]);
    expect(messages[1]?.items).toEqual(beyondThreshold.inbox);
    expect(messages[1]?.afInboxVersion?.revision).toBeGreaterThan(
      beyondThreshold.afInboxVersion?.revision ?? 0,
    );
    expect(fx.projDb.needsRebuildSnapshot()).toBe(true);
    expect(fx.httpRequests).toHaveLength(1);
    expect(fx.invokerCalls).toEqual([]);

    apply(fx.projDb);
    const removed = await server.snapshot();
    expect(removed.inbox).toEqual([]);
    expect((await client.inboxes()).at(-1)?.items).toEqual(removed.inbox);
    await server.expectCount(0);
  } finally {
    for (const client of clients) client.close();
    await server?.close();
    fx.close();
  }
});

it.each(transports)("%s keeps incomplete stored rows unverified on restart", async (transport) => {
  const fx = createPrObserverFixture();
  const verified = project(fx, "NEEDS_YOU", "verified");
  const candidate = project(fx, "NEEDS_YOU");
  const unverified: AfBoardProjectEntry = {
    ...candidate,
    board: {
      ...candidate.board,
      runs: [
        {
          run: "run-1",
          desired: "live",
          intent_pending: false,
          origin: "card:c1",
          request_id: "req-1",
          attempt: null,
          waiting_on: "human_approval",
          scope: { frozen: false, leaves: [] },
          cleanup: { pending: [], recovery: [] },
          lock: { held: false },
          card_state: "NEEDS_YOU",
          actions: [
            { op: "approve", label: "Approve change", argv: ["continue", "--run", "run-1"] },
          ],
        },
      ],
    },
  };
  const conflicting = project(fx, "PR_OPEN");
  const verifiedId = `af:${verified.id}:c1:approval`;
  const unverifiedId = `af:${unverified.id}:c1:approval:0`;
  let reopened: ProjectionDb | undefined;
  let server: InboxServer | undefined;
  let client: InboxClient | undefined;

  try {
    apply(fx.projDb, verified);
    server = await startInboxServer(transport, fx, fx.projDb);
    expect(() => apply(fx.projDb, verified, unverified, conflicting)).toThrow(
      /duplicate project id/,
    );
    expect(fx.projDb.canReadProjectSnapshot(unverified.id)).toBe(false);
    expect((await server.snapshot()).inbox.map(({ id }) => id)).toEqual([verifiedId]);
    const stored = fx.projDb.dumpSnapshot();
    await server.close();
    server = undefined;
    resetAfInboxState();
    const db = new ProjectionDb(fx.projDbPath);
    reopened = db;
    expect(db.dumpSnapshot()).toEqual(stored);
    expect(db.getCard(unverified.id, "c1")?.card_state).toBe("NEEDS_YOU");
    const running = await startInboxServer(transport, fx, db);
    server = running;
    const ws = await running.connect();
    client = ws;
    const assertInbox = async (ids: string[], broadcasts: number) => {
      const snapshot = await running.snapshot();
      expect(snapshot.inbox.map(({ id }) => id).sort()).toEqual(ids);
      const messages = await ws.inboxes();
      expect(messages).toHaveLength(broadcasts);
      expect(messages.at(-1)?.items).toEqual(snapshot.inbox);
      await running.expectCount(ids.length);
    };
    await assertInbox([verifiedId], 1);

    expect(() => apply(db, verified, unverified, conflicting)).toThrow(/duplicate project id/);
    await assertInbox([verifiedId], 1);

    apply(db, verified, unverified);
    await assertInbox([unverifiedId, verifiedId], 2);
    apply(db, unverified);
    await assertInbox([unverifiedId], 3);
  } finally {
    client?.close();
    await server?.close();
    reopened?.close();
    fx.close();
  }
});

it("does not reuse verification after a project-only replacement", () => {
  const fx = createPrObserverFixture();
  const original = project(fx, "PR_OPEN");
  const replacement = project(fx, "NEEDS_YOU");
  let reopened: ProjectionDb | undefined;

  try {
    apply(fx.projDb, original);
    fx.projDb.replaceProject(replacement);
    fx.projDb.close();
    reopened = new ProjectionDb(fx.projDbPath);
    expect(reopened.getCard(original.id, "c1")?.card_state).toBe("NEEDS_YOU");
    expect(reopened.canReadProjectSnapshot(original.id)).toBe(false);
  } finally {
    reopened?.close();
    fx.close();
  }
});

it.each(["SQLite rollback", "duplicate project id"])(
  "keeps the exact verified approval across a restart after %s",
  (failure) => {
    const fx = createPrObserverFixture();
    const db = fx.projDb;
    const a = project(fx, "WORKING", "a");
    const b = project(fx, "NEEDS_YOU", "b");
    const retired = project(fx, "NEEDS_YOU", "retired");
    const originalRun = {
      run: "run-1",
      desired: "live",
      intent_pending: false,
      origin: "card:c1",
      request_id: "req-1",
      attempt: null,
      waiting_on: "human_approval",
      scope: { frozen: false, leaves: [] },
      cleanup: { pending: [], recovery: [] },
      lock: { held: false },
      card_state: "NEEDS_YOU",
      actions: [{ op: "approve", label: "Approve original", argv: ["continue", "--run", "run-1"] }],
    } satisfies AfBoardProjectEntry["board"]["runs"][number];
    b.board.runs = [originalRun];
    const replacement = project(fx, "NEEDS_YOU", b.id);
    replacement.path = `${b.path}-replacement`;
    replacement.board.cards = replacement.board.cards.map((card) => ({
      ...card,
      title: "Replacement card",
    }));
    replacement.board.runs = [
      {
        ...originalRun,
        actions: [
          {
            op: "approve",
            label: "Approve replacement",
            argv: ["continue", "--run", "replacement"],
          },
        ],
      },
    ];
    replacement.board.prs = [];
    const inbox = (projection: ProjectionDb) =>
      computeAfInboxItems(projection, undefined, {
        now: fx.simulatedTime,
        state: createAfInboxState(),
      });
    const bRows = (projection: ProjectionDb) => ({
      project: projection.getProjects().find(({ id }) => id === b.id),
      runs: projection.getRuns(b.id),
      cards: projection.getCards(b.id),
      meta: projection.getBoardMeta(b.id),
    });
    let reopened: ProjectionDb | undefined;

    try {
      apply(db, a, b, retired);
      const originalRows = bRows(db);
      const [originalApproval] = inbox(db).filter(({ projectId }) => projectId === b.id);
      expect(originalApproval).toMatchObject({
        id: "af:b:c1:approval:0",
        title: "Approve original",
        resolution: { af: { argv: originalRun.actions[0]?.argv } },
      });
      const nextA = project(fx, "NEEDS_YOU", a.id);
      const c = project(fx, "WORKING", "c");
      const changes = [nextA, replacement];
      if (failure === "SQLite rollback") {
        const sqlite = new DatabaseSync(db.dbPath);
        try {
          sqlite.exec(`CREATE TRIGGER reject_b_metadata BEFORE INSERT ON meta
            WHEN NEW.k = 'project_board:b' AND EXISTS (
              SELECT 1 FROM cards WHERE project = 'b' AND title = 'Replacement card'
            ) BEGIN
              SELECT RAISE(ABORT, 'B refresh rejected by trigger');
            END;`);
        } finally {
          sqlite.close();
        }
      } else {
        changes.push(b);
      }

      changes.push(c);
      expect(() => apply(db, ...changes)).toThrow(
        expect.objectContaining({
          name: SnapshotValidationError.name,
          message: expect.stringMatching(
            failure === "SQLite rollback"
              ? /B refresh rejected by trigger/
              : /duplicate project id/,
          ),
          committedSnapshot: expect.objectContaining({ projects: [nextA, c] }),
        }),
      );
      expect(bRows(db)).toEqual(originalRows);
      expect(db.getCard(a.id, "c1")?.card_state).toBe("NEEDS_YOU");
      expect(db.canReadProjectSnapshot(a.id)).toBe(true);
      expect(db.getCard(c.id, "c1")?.card_state).toBe("WORKING");
      expect(db.canReadProjectSnapshot(c.id)).toBe(true);
      expect(db.hasAuthoritativeProject(retired.id)).toBe(true);
      expect(db.getCard(retired.id, "c1")).toBeNull();
      db.close();

      reopened = new ProjectionDb(db.dbPath);
      expect(bRows(reopened)).toEqual(originalRows);
      expect(reopened.canReadProjectSnapshot(b.id)).toBe(true);
      expect(inbox(reopened)).toEqual([
        expect.objectContaining({ id: "af:a:c1:approval" }),
        originalApproval,
      ]);
    } finally {
      reopened?.close();
      fx.close();
    }
  },
);

it.each(["global_json", "self_json"])(
  "observes committed projects when SQLite rejects %s",
  async (metaKey) => {
    const fx = createPrObserverFixture();
    const db = fx.projDb;
    const snapshots: AfBoardAllSnapshot[] = [];
    const errors: unknown[] = [];
    const retired = project(fx, "PR_OPEN", "retired");
    const a = project(fx, "PR_OPEN", "a");
    const c = project(fx, "PR_OPEN", "c");
    const cPr = c.board.prs?.[0];
    if (!cPr) throw new Error("Expected a PR row");
    cPr.url = "https://github.com/acme/widgets/pull/43";
    const initial: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [project(fx, "WORKING", a.id), retired],
      state_root: "/tmp/old-state",
      global: { hold: null },
      self: { exe: "/tmp/old-af", sha256: "old", version: "old" },
    };
    const next: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [a, c],
      state_root: "/tmp/new-state",
      global: { hold: { gen: 1, mode: "pause" } },
      self: { exe: "/tmp/new-af", sha256: "new", version: "new" },
    };
    const projector = new Projector({
      db,
      invoke: async () => ({ code: 0, stdout: JSON.stringify(next), stderr: "", timedOut: false }),
      onSnapshot: (snapshot) => snapshots.push(snapshot),
      onError: (error) => errors.push(error),
    });
    const observer = new AfPrObserver({
      db,
      invoker: fx.fakeAf,
      fetch: fx.fakeFetch,
      refreshBoard: (signal) => projector.refresh(undefined, signal),
    });
    const sqlite = new DatabaseSync(db.dbPath);

    try {
      db.applySnapshot(initial);
      sqlite.exec(`CREATE TRIGGER reject_shared_metadata BEFORE INSERT ON meta
        WHEN NEW.k = '${metaKey}' BEGIN
          SELECT RAISE(ABORT, 'Shared metadata rejected by trigger');
        END;`);
      fx.httpConfig = {
        handler: ({ url }) =>
          Response.json({ merged: false, state: "open", number: Number(url.split("/").at(-1)) }),
      };

      const tick = await observer.tick();

      expect(tick.polledCards).toEqual(["a:run-1", "c:run-1"]);
      expect(fx.httpRequests.map(({ method, url }) => [method, url])).toEqual([
        ["GET", "https://api.github.com/repos/acme/widgets/pulls/42"],
        ["GET", "https://api.github.com/repos/acme/widgets/pulls/43"],
      ]);
      expect(errors).toEqual([
        expect.objectContaining({
          cause: expect.objectContaining({ code: "ERR_SQLITE_ERROR", errcode: 1811 }),
          message: expect.stringContaining("Shared metadata rejected by trigger"),
        }),
      ]);
      expect(snapshots).toEqual([{ schema: "af-board/1", projects: [a, c] }]);
      expect(db.canReadProjectSnapshot(a.id)).toBe(true);
      expect(db.canReadProjectSnapshot(c.id)).toBe(true);
      expect(db.getCard(a.id, "c1")?.card_state).toBe("PR_OPEN");
      expect(db.getCard(c.id, "c1")?.card_state).toBe("PR_OPEN");
      expect(db.hasAuthoritativeProject(retired.id)).toBe(false);
      expect(db.getCard(retired.id, "c1")?.card_state).toBe("PR_OPEN");
      expect(db.getMeta("global_json")).toBe(JSON.stringify(initial.global));
      expect(db.getMeta("self_json")).toBe(JSON.stringify(initial.self));
      expect(db.getMeta("state_root")).toBe(initial.state_root);
      expect(fx.invokerCalls).toEqual([]);

      sqlite.exec("DROP TRIGGER reject_shared_metadata;");
      await projector.refresh();
      expect(snapshots.at(-1)).toEqual(next);
      expect(db.getMeta("global_json")).toBe(JSON.stringify(next.global));
      expect(db.getMeta("self_json")).toBe(JSON.stringify(next.self));
      expect(db.getMeta("state_root")).toBe(next.state_root);
      expect(db.hasAuthoritativeProject(retired.id)).toBe(true);
      expect(db.getCard(retired.id, "c1")).toBeNull();
    } finally {
      sqlite.close();
      projector.stop();
      await observer.stop();
      fx.close();
    }
  },
);

it("does not publish a refresh when shared metadata fails with no verified project commits", async () => {
  const fx = createPrObserverFixture();
  const db = fx.projDb;
  const snapshot: AfBoardAllSnapshot = { schema: "af-board/1", projects: [] };
  const snapshots: AfBoardAllSnapshot[] = [];
  const errors: unknown[] = [];
  const projector = new Projector({
    db,
    invoke: async () => ({
      code: 0,
      stdout: JSON.stringify(snapshot),
      stderr: "",
      timedOut: false,
    }),
    onSnapshot: (committed) => snapshots.push(committed),
    onError: (error) => errors.push(error),
  });
  const sqlite = new DatabaseSync(db.dbPath);
  let changes = 0;
  const unsubscribe = db.onChange(() => {
    changes += 1;
  });

  try {
    await projector.refresh();
    const lastRefreshAt = projector.getStats().lastRefreshAt;
    sqlite.exec(`CREATE TRIGGER reject_global_metadata BEFORE INSERT ON meta
      WHEN NEW.k = 'global_json' BEGIN
        SELECT RAISE(ABORT, 'Shared metadata rejected by trigger');
      END;`);

    await projector.refresh();

    expect(errors).toEqual([expect.objectContaining({ code: "ERR_SQLITE_ERROR", errcode: 1811 })]);
    expect(snapshots).toEqual([snapshot]);
    expect(changes).toBe(1);
    expect(projector.getStats().lastRefreshAt).toBe(lastRefreshAt);
  } finally {
    unsubscribe();
    sqlite.close();
    projector.stop();
    fx.close();
  }
});
