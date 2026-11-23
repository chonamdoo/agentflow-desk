import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { EventEnvelope } from "@codeden/contracts";
import { expect, it } from "vitest";
import { ProjectionDb } from "../../src/af/projection-db";
import { presentAfDomainEvents } from "../../src/af/realtime";
import { openDatabase } from "../../src/db/client";
import { rowToProject } from "../../src/db/rows";
import { projects, sessions } from "../../src/db/schema";
import { backfillLegacyProjectRekeys } from "../../src/events/legacy-project-rekeys";
import { canonicalizeProjectInTx } from "../../src/events/project-rekey";
import { applyProjection } from "../../src/events/projector";
import { EventStore } from "../../src/events/store";
import { afProjectDefaults, afProjectView } from "../../src/services/projects/af-projects";
import { archivedSessionCounts } from "../../src/services/sessions/archived";
import { sampleSession } from "../helpers";
import { removeTree } from "../support/remove-tree";

it("replays order recorded after R12 changed the project ID without logging the rekey", () => {
  const live = openDatabase(":memory:");
  const replay = openDatabase(":memory:");
  try {
    const oldId = "33333333-3333-4333-8333-333333333333";
    const path = "/repo/old";
    const legacy = { ...afProjectDefaults({ id: oldId, path, kit: null }, []), sortOrder: 2 };
    const other = afProjectDefaults({ id: "af-b", path: "/repo/b", kit: null }, [legacy]);
    const store = new EventStore(live.db);
    store.append([
      { type: "project.created", sessionId: null, payload: { project: legacy } },
      { type: "project.created", sessionId: null, payload: { project: other } },
    ]);
    live.db.transaction((tx) => canonicalizeProjectInTx(tx, oldId, "af-a", path, legacy.updatedAt));
    store.append([
      { type: "projects.reordered", sessionId: null, payload: { projectIds: ["af-a", "af-b"] } },
    ]);

    backfillLegacyProjectRekeys(live.db, store);
    backfillLegacyProjectRekeys(live.db, store);
    const history = store.listAfter(0).map((event) => EventEnvelope.parse(event));
    expect(history.filter((event) => event.type === "project.rekeyed")).toMatchObject([
      { payload: { fromId: oldId, toId: "af-a", sortOrder: 0 } },
    ]);
    replay.db.transaction((tx) => {
      for (const event of history) applyProjection(tx, event);
    });
    for (const db of [live.db, replay.db]) {
      expect(
        db.select({ id: projects.id, sortOrder: projects.sortOrder }).from(projects).all(),
      ).toEqual(
        expect.arrayContaining([
          { id: "af-a", sortOrder: 0 },
          { id: "af-b", sortOrder: 1 },
        ]),
      );
    }
  } finally {
    replay.close();
    live.close();
  }
});

it.each([
  { update: "none", targetExists: false, hasSession: true },
  { update: "move", targetExists: false, hasSession: true },
  { update: "none", targetExists: true, hasSession: true },
  { update: "move", targetExists: true, hasSession: true },
  { update: "none", targetExists: true, hasSession: false },
  { update: "rename", targetExists: true, hasSession: false },
])(
  "recovers R12 project succession (R13 update=$update, existing target=$targetExists, session=$hasSession)",
  async ({ update, targetExists, hasSession }) => {
    const dir = mkdtempSync(join(tmpdir(), "codeden-af-r12-upgrade-"));
    const file = join(dir, "app.db");
    const fromId = "33333333-3333-4333-8333-333333333333";
    const toId = "af-a";
    const oldPath = join(dir, "old");
    const newPath = join(dir, "moved");
    const project = afProjectDefaults({ id: fromId, path: oldPath, kit: null }, []);
    const session = {
      ...sampleSession,
      projectId: fromId,
      scope: { projectId: fromId },
      archivedAt: sampleSession.updatedAt,
    };
    const previous = openDatabase(file);
    const projection = new ProjectionDb(":memory:");
    const replay = openDatabase(":memory:");
    let current: ReturnType<typeof openDatabase> | undefined;
    try {
      const previousStore = new EventStore(previous.db);
      previousStore.append([{ type: "project.created", sessionId: null, payload: { project } }]);
      if (hasSession) {
        previousStore.append([
          { type: "session.created", sessionId: session.id, payload: { session } },
        ]);
      }
      if (targetExists) {
        const target = afProjectDefaults(
          { id: toId, path: join(dir, "original-target"), kit: null },
          [project],
        );
        previousStore.append([
          { type: "project.created", sessionId: null, payload: { project: target } },
        ]);
      }
      previous.db.transaction((tx) => {
        canonicalizeProjectInTx(tx, fromId, toId, oldPath, project.updatedAt);
      });
      expect(previousStore.listAfter(0).map((event) => event.type)).not.toContain(
        "project.rekeyed",
      );
      const rename =
        update === "rename"
          ? { name: "Renamed AF project", updatedAt: "2026-11-21T12:00:00.000Z" }
          : undefined;
      const finalPath = rename ? oldPath : newPath;
      if (update !== "none") {
        const row = previous.db.select().from(projects).get();
        if (!row) throw new Error("Missing R12 project after succession");
        previousStore.append([
          {
            type: "project.updated",
            sessionId: null,
            payload: {
              project: { ...rowToProject(row), ...rename, path: finalPath },
            },
          },
        ]);
      }
      previous.close();

      current = openDatabase(file);
      const db = current.db;
      const store = new EventStore(db);
      const board = { cards: [], runs: [] };
      projection.applySnapshot({
        schema: "af-board/1",
        projects: [
          ...(finalPath === oldPath ? [] : [{ id: "af-b", path: oldPath, board }]),
          { id: toId, path: finalPath, board },
        ],
      });
      const view = () =>
        afProjectView(db.select().from(projects).all().map(rowToProject), projection, db, store);
      view().saveLinks();
      view().saveLinks();
      const history = store.listAfter(0).map((event) => EventEnvelope.parse(event));
      replay.db.transaction((tx) => {
        for (const event of history) applyProjection(tx, event);
      });
      for (const target of [db, replay.db]) {
        expect(target.select().from(projects).all()).toMatchObject([
          { id: toId, path: finalPath, ...rename },
        ]);
        expect(target.select().from(sessions).all()).toMatchObject(
          hasSession ? [{ projectId: toId, scope: { projectId: toId } }] : [],
        );
        expect(archivedSessionCounts(target)).toEqual(hasSession ? { [toId]: 1 } : {});
      }
      expect(view().publicSession(session)).toMatchObject({
        projectId: toId,
        scope: { projectId: toId },
      });
      expect(history.filter((event) => event.type === "project.rekeyed")).toMatchObject([
        { payload: { fromId, toId } },
      ]);
      expect(
        presentAfDomainEvents(history, projection, {
          db,
          store,
          projects: { list: () => db.select().from(projects).all().map(rowToProject) },
        }).find((event) => event.type === "project.created"),
      ).toMatchObject({
        payload: { project: { id: toId, path: finalPath } },
      });
    } finally {
      previous.close();
      current?.close();
      projection.close();
      replay.close();
      await removeTree(dir);
    }
  },
);

it.each([
  "duplicate historical paths",
  "duplicate current paths",
  "no unlogged path change",
  "a recorded rekey to the same path",
  "conflicting historical target updates",
])("leaves an R12 rekey unresolved with %s", async (evidence) => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-r12-ambiguous-"));
  const file = join(dir, "app.db");
  const previous = openDatabase(file);
  let current: ReturnType<typeof openDatabase> | undefined;
  try {
    const path = join(dir, "legacy");
    const source = afProjectDefaults(
      { id: "33333333-3333-4333-8333-333333333333", path, kit: null },
      [],
    );
    const target = afProjectDefaults({ id: "af-a", path: join(dir, "target"), kit: null }, [
      source,
    ]);
    const entries = [source, target];
    if (evidence === "duplicate historical paths") {
      entries.push(
        afProjectDefaults({ id: "44444444-4444-4444-8444-444444444444", path, kit: null }, entries),
      );
    }
    if (evidence === "duplicate current paths") {
      entries.push(afProjectDefaults({ id: "af-b", path, kit: null }, entries));
    }
    const other = afProjectDefaults({ id: "af-b", path: join(dir, "other"), kit: null }, entries);
    if (evidence === "conflicting historical target updates") entries.push(other);
    const store = new EventStore(previous.db);
    store.append(
      entries.map((project) => ({
        type: "project.created",
        sessionId: null,
        payload: { project },
      })),
    );
    previous.db.transaction((tx) => {
      canonicalizeProjectInTx(tx, source.id, target.id, path, source.updatedAt);
    });
    if (evidence === "no unlogged path change") {
      store.append([
        {
          type: "project.updated",
          sessionId: null,
          payload: { project: { ...target, path: join(dir, "moved") } },
        },
      ]);
    }
    if (evidence === "a recorded rekey to the same path") {
      store.append([
        {
          type: "project.rekeyed",
          sessionId: null,
          payload: { fromId: "af-previous", toId: target.id, path },
        },
      ]);
    }
    if (evidence === "conflicting historical target updates") {
      store.append(
        [{ ...target, path }, { ...other, path }, other].map((project) => ({
          type: "project.updated",
          sessionId: null,
          payload: { project },
        })),
      );
    }
    const seq = store.headSeq();
    previous.close();

    current = openDatabase(file);
    expect(new EventStore(current.db).headSeq()).toBe(seq);
    expect(
      current.db
        .select()
        .from(projects)
        .all()
        .map(({ id }) => id),
    ).not.toContain(source.id);
  } finally {
    previous.close();
    current?.close();
    await removeTree(dir);
  }
});
