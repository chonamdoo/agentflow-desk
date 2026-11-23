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
import { canonicalizeProjectInTx } from "../../src/events/project-rekey";
import { applyProjection } from "../../src/events/projector";
import { EventStore } from "../../src/events/store";
import { afProjectDefaults, afProjectView } from "../../src/services/projects/af-projects";
import { archivedSessionCounts } from "../../src/services/sessions/archived";
import { sampleSession } from "../helpers";
import { removeTree } from "../support/remove-tree";

it.each([
  { updated: false, targetExists: false },
  { updated: true, targetExists: false },
  { updated: false, targetExists: true },
  { updated: true, targetExists: true },
])(
  "recovers R12 project succession (R13 update=$updated, existing target=$targetExists)",
  async ({ updated, targetExists }) => {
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
      previousStore.append([
        { type: "project.created", sessionId: null, payload: { project } },
        { type: "session.created", sessionId: session.id, payload: { session } },
      ]);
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
      if (updated) {
        const row = previous.db.select().from(projects).get();
        if (!row) throw new Error("Missing R12 project after succession");
        previousStore.append([
          {
            type: "project.updated",
            sessionId: null,
            payload: { project: { ...rowToProject(row), path: newPath } },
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
          { id: "af-b", path: oldPath, board },
          { id: toId, path: newPath, board },
        ],
      });
      const view = () =>
        afProjectView(db.select().from(projects).all().map(rowToProject), projection, db, store);
      view().saveLinks();
      view().saveLinks();
      expect(view().publicSession(session)).toMatchObject({
        projectId: toId,
        scope: { projectId: toId },
      });
      const history = store.listAfter(0).map((event) => EventEnvelope.parse(event));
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
        payload: { project: { id: toId, path: newPath } },
      });
      replay.db.transaction((tx) => {
        for (const event of history) applyProjection(tx, event);
      });
      for (const target of [db, replay.db]) {
        expect(target.select().from(projects).all()).toMatchObject([{ id: toId, path: newPath }]);
        expect(target.select().from(sessions).all()).toMatchObject([
          { projectId: toId, scope: { projectId: toId } },
        ]);
        expect(archivedSessionCounts(target)).toEqual({ [toId]: 1 });
      }
    } finally {
      previous.close();
      current?.close();
      projection.close();
      replay.close();
      await removeTree(dir);
    }
  },
);
