import { DatabaseSync } from "node:sqlite";
import { expect, it } from "vitest";
import { computeAfInboxItems, createAfInboxState } from "../../src/af/inbox";
import { AfPrObserver } from "../../src/af/pr-observer";
import {
  type AfBoardAllSnapshot,
  type AfBoardProjectEntry,
  ProjectionDb,
  SnapshotValidationError,
} from "../../src/af/projection-db";
import { Projector } from "../../src/af/projector";
import { createPrObserverFixture } from "./pr-observer-fixture";
import { applyProjects, boardProjectEntry } from "./pr-observer-rebuild-support";

it.each(["SQLite rollback", "duplicate project id"])(
  "keeps the exact verified approval across a restart after %s",
  (failure) => {
    const fx = createPrObserverFixture();
    const db = fx.projDb;
    const a = boardProjectEntry(fx, "WORKING", "a");
    const b = boardProjectEntry(fx, "NEEDS_YOU", "b");
    const retired = boardProjectEntry(fx, "NEEDS_YOU", "retired");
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
    const replacement = boardProjectEntry(fx, "NEEDS_YOU", b.id);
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
      applyProjects(db, a, b, retired);
      const originalRows = bRows(db);
      const [originalApproval] = inbox(db).filter(({ projectId }) => projectId === b.id);
      expect(originalApproval).toMatchObject({
        id: "af:b:c1:approval:0",
        title: "Approve original",
        resolution: { af: { argv: originalRun.actions[0]?.argv } },
      });
      const nextA = boardProjectEntry(fx, "NEEDS_YOU", a.id);
      const c = boardProjectEntry(fx, "WORKING", "c");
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
      expect(() => applyProjects(db, ...changes)).toThrow(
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
    const retired = boardProjectEntry(fx, "PR_OPEN", "retired");
    const a = boardProjectEntry(fx, "PR_OPEN", "a");
    const c = boardProjectEntry(fx, "PR_OPEN", "c");
    const cPr = c.board.prs?.[0];
    if (!cPr) throw new Error("Expected a PR row");
    cPr.url = "https://github.com/acme/widgets/pull/43";
    const initial: AfBoardAllSnapshot = {
      schema: "af-board/1",
      projects: [boardProjectEntry(fx, "WORKING", a.id), retired],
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
