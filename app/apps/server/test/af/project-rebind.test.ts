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

it("keeps a regular session and project settings on their AF UUIDv7 after same-path registration", () => {
  const app = openDatabase(":memory:");
  const projection = new ProjectionDb(":memory:");
  const path = join(tmpdir(), "af-uuidv7-reused-path");
  const firstId = "019aaf62-18c0-7ba3-ae5f-52fb218778f1";
  const secondId = "019aaf63-02a0-71cd-86be-9c7ace4f1bb2";
  const board = { cards: [], runs: [] };
  const store = new EventStore(app.db);
  const readStored = () => app.db.select().from(projectsTable).all().map(rowToProject);
  try {
    projection.applySnapshot({
      schema: "af-board/1",
      projects: [{ id: firstId, path, board }],
    });
    const project = {
      ...afProjectDefaults({ id: firstId, path, kit: null }, []),
      defaultBranch: "release",
    };
    const session = {
      ...sampleSession,
      projectId: firstId,
      scope: { projectId: firstId },
    };
    store.append([
      { type: "project.created", sessionId: null, payload: { project } },
      { type: "session.created", sessionId: session.id, payload: { session } },
    ]);
    const seq = store.headSeq();
    projection.applySnapshot({ schema: "af-board/1", projects: [] });
    afProjectView(readStored(), projection, app.db).saveLinks();
    projection.applySnapshot({
      schema: "af-board/1",
      projects: [{ id: secondId, path, board }],
    });

    const view = afProjectView(readStored(), projection, app.db);
    view.saveLinks();
    expect(store.headSeq()).toBe(seq);
    expect(view.storageIds(secondId)).toEqual([secondId]);
    expect(view.get(secondId)).toMatchObject({ id: secondId, defaultBranch: "main" });
    expect(readStored()).toMatchObject([{ id: firstId, defaultBranch: "release" }]);
    expect(snapshotSessions(app.db).map(view.publicSession)).toMatchObject([
      { id: session.id, projectId: firstId, scope: { projectId: firstId } },
    ]);
  } finally {
    projection.close();
    app.close();
  }
});

it("preserves session attribution and archive counts across rebind, projection.db rebuild, unregister, old-path reuse, and re-registration", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-rebind-"));
  const projPath = projectionDbPath(dir);
  const projection = new ProjectionDb(projPath);
  let rebuilt: ProjectionDb | undefined;
  const app = openDatabase(":memory:");
  const oldPath = join(dir, "old");
  const newPath = join(dir, "rebound");
  const thirdPath = join(dir, "reregistered");
  const afA = "019aaf65-18c0-7e00-8451-55b193543a15";
  const afB = "019aaf65-20a0-7341-a5f0-309b0e8c532e";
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
    projection.replaceProject({ id: afA, path: oldPath, board });
    afProjectView([project], projection, app.db).saveLinks();

    expect(
      app.db
        .select()
        .from(projectsTable)
        .all()
        .map((r) => r.id),
    ).toEqual([afA]);
    expect(app.db.select().from(sessionsTable).all()).toMatchObject([
      { id: archivedLegacy.id, projectId: afA, scope: { projectId: afA } },
    ]);

    const reboundSnapshot = {
      schema: "af-board/1" as const,
      projects: [
        { id: afB, path: oldPath, board },
        { id: afA, path: newPath, board },
      ],
    };
    projection.applySnapshot(reboundSnapshot);
    afProjectView(readStored(), projection, app.db).saveLinks();
    expect(readStored().find((p) => p.id === afA)?.path).toBe(newPath);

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
    expect(rebuiltCounts).toEqual({ [afA]: 1 });
    expect(snapshotSessions(app.db).map(rebuiltView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: afA, scope: { projectId: afA } },
    ]);
    expect(rebuiltView.storageIds(afB)).toEqual([afB]);
    expect(rebuiltView.storageIds(afA)).toEqual([afA]);
    expect(
      archivedSessionsPage(app.db, rebuiltView.storageIds(afB), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(
      archivedSessionsPage(app.db, rebuiltView.storageIds(afA), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id }]);
    expect(rebuiltView.get(afA)).toMatchObject({ id: afA, path: newPath });
    expect(rebuiltView.list().map((entry) => entry.id)).toEqual([afB, afA]);

    const reusedOldPathSnapshot = {
      schema: "af-board/1" as const,
      projects: [{ id: afB, path: oldPath, board }],
    };
    rebuilt.applySnapshot(reusedOldPathSnapshot);
    const reusedView = afProjectView(readStored(), rebuilt, app.db);
    reusedView.saveLinks();
    expect(reusedView.storageIds(afB)).toEqual([afB]);
    expect(reusedView.storageIds(afA)).toEqual([afA]);
    expect(
      archivedSessionsPage(app.db, reusedView.storageIds(afB), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(reusedView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: afA, scope: { projectId: afA } },
    ]);

    const reregisteredSnapshot = {
      schema: "af-board/1" as const,
      projects: [
        { id: afB, path: oldPath, board },
        { id: afA, path: thirdPath, board },
      ],
    };
    rebuilt.applySnapshot(reregisteredSnapshot);
    const restoredView = afProjectView(readStored(), rebuilt, app.db);
    restoredView.saveLinks();
    expect(readStored().find((p) => p.id === afA)?.path).toBe(thirdPath);
    expect(restoredView.get(afA)).toMatchObject({ id: afA, path: thirdPath });
    expect(
      archivedSessionsPage(app.db, restoredView.storageIds(afA), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id, projectId: afA }]);
    expect(
      archivedSessionsPage(app.db, restoredView.storageIds(afB), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(restoredView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: afA, scope: { projectId: afA } },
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
      ).toEqual([{ id: afA, path: thirdPath }]);
      expect(replayed.db.select().from(sessionsTable).all()).toMatchObject([
        { id: archivedLegacy.id, projectId: afA, scope: { projectId: afA } },
      ]);
      expect(archivedSessionCounts(replayed.db)).toEqual({ [afA]: 1 });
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
