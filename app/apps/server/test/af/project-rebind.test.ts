import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { EventEnvelope } from "@codeden/contracts";
import { expect, it } from "vitest";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import { openDatabase } from "../../src/db/client";
import { rowToProject } from "../../src/db/rows";
import { projects as projectsTable, sessions as sessionsTable } from "../../src/db/schema";
import { applyProjection } from "../../src/events/projector";
import { EventStore } from "../../src/events/store";
import { afProjectDefaults, afProjectView } from "../../src/services/projects/af-projects";
import {
  archivedSessionCounts,
  archivedSessionsPage,
  snapshotSessions,
} from "../../src/services/sessions/archived";
import { sampleSession } from "../helpers";
import { removeTree } from "../support/remove-tree";

it("preserves session attribution and archive counts across rebind, projection.db rebuild, unregister, old-path reuse, and re-registration", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-rebind-"));
  const projPath = projectionDbPath(dir);
  const projection = new ProjectionDb(projPath);
  let rebuilt: ProjectionDb | undefined;
  const app = openDatabase(":memory:");
  const oldPath = join(dir, "old");
  const newPath = join(dir, "rebound");
  const thirdPath = join(dir, "reregistered");
  const board = { cards: [], runs: [] };
  const readStored = () => app.db.select().from(projectsTable).all().map(rowToProject);
  try {
    expect(
      app.client
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();

    const legacyUuid = "11111111-1111-4111-8111-111111111111";
    const project = afProjectDefaults({ id: legacyUuid, path: oldPath, kit: null }, []);
    const archivedLegacy = {
      ...sampleSession,
      id: "sess-legacy-1",
      projectId: project.id,
      scope: { projectId: project.id },
      archivedAt: new Date().toISOString(),
    };
    new EventStore(app.db).append([
      { type: "project.created", sessionId: null, payload: { project } },
      {
        type: "session.created",
        sessionId: archivedLegacy.id,
        payload: { session: archivedLegacy },
      },
    ]);
    projection.replaceProject({ id: "af-a", path: oldPath, board });
    afProjectView([project], projection, app.db).saveLinks();

    expect(
      app.db
        .select()
        .from(projectsTable)
        .all()
        .map((r) => r.id),
    ).toEqual(["af-a"]);
    expect(app.db.select().from(sessionsTable).all()).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const reboundSnapshot = {
      schema: "af-board/1" as const,
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: newPath, board },
      ],
    };
    projection.applySnapshot(reboundSnapshot);
    afProjectView(readStored(), projection, app.db).saveLinks();
    expect(readStored().find((p) => p.id === "af-a")?.path).toBe(newPath);

    projection.close();
    await removeTree(projPath);
    rebuilt = new ProjectionDb(projPath);
    rebuilt.applySnapshot(reboundSnapshot);

    const rebuiltView = afProjectView(readStored(), rebuilt, app.db);
    const rebuiltCounts = Object.fromEntries(
      Object.entries(archivedSessionCounts(app.db)).map(([id, count]) => [
        rebuiltView.publicId(id),
        count,
      ]),
    );
    expect(rebuiltCounts).toEqual({ "af-a": 1 });
    expect(snapshotSessions(app.db).map(rebuiltView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);
    expect(rebuiltView.storageIds("af-b")).toEqual(["af-b"]);
    expect(rebuiltView.storageIds("af-a")).toEqual(["af-a"]);
    expect(
      archivedSessionsPage(app.db, rebuiltView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(
      archivedSessionsPage(app.db, rebuiltView.storageIds("af-a"), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id }]);
    expect(rebuiltView.get("af-a")).toMatchObject({ id: "af-a", path: newPath });
    expect(rebuiltView.list().map((entry) => entry.id)).toEqual(["af-b", "af-a"]);

    const reusedOldPathSnapshot = {
      schema: "af-board/1" as const,
      projects: [{ id: "af-b", path: oldPath, board }],
    };
    rebuilt.applySnapshot(reusedOldPathSnapshot);
    const reusedView = afProjectView(readStored(), rebuilt, app.db);
    reusedView.saveLinks();
    expect(reusedView.storageIds("af-b")).toEqual(["af-b"]);
    expect(reusedView.storageIds("af-a")).toEqual(["af-a"]);
    expect(
      archivedSessionsPage(app.db, reusedView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(reusedView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const reregisteredSnapshot = {
      schema: "af-board/1" as const,
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: thirdPath, board },
      ],
    };
    rebuilt.applySnapshot(reregisteredSnapshot);
    const restoredView = afProjectView(readStored(), rebuilt, app.db);
    restoredView.saveLinks();
    expect(readStored().find((p) => p.id === "af-a")?.path).toBe(thirdPath);
    expect(restoredView.get("af-a")).toMatchObject({ id: "af-a", path: thirdPath });
    expect(
      archivedSessionsPage(app.db, restoredView.storageIds("af-a"), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id, projectId: "af-a" }]);
    expect(
      archivedSessionsPage(app.db, restoredView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(restoredView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const replayed = openDatabase(":memory:");
    try {
      const log = new EventStore(app.db).listAfter(0, 10_000);
      replayed.db.transaction((tx) => {
        for (const raw of log) applyProjection(tx, EventEnvelope.parse(raw));
      });
      expect(
        replayed.db
          .select()
          .from(projectsTable)
          .all()
          .map((r) => ({ id: r.id, path: r.path })),
      ).toEqual([{ id: "af-a", path: thirdPath }]);
      expect(replayed.db.select().from(sessionsTable).all()).toMatchObject([
        { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
      ]);
      expect(archivedSessionCounts(replayed.db)).toEqual({ "af-a": 1 });
    } finally {
      replayed.close();
    }
  } finally {
    app.close();
    rebuilt?.close();
    projection.close();
    await removeTree(dir);
  }
});
