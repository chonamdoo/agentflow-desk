import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { EventEnvelope, UiServerMessage } from "@codeden/contracts";
import type { WSContext } from "hono/ws";
import { expect, it } from "vitest";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import { presentAfDomainEvents } from "../../src/af/realtime";
import { type Db, openDatabase } from "../../src/db/client";
import { rowToProject } from "../../src/db/rows";
import { projects as projectsTable, sessions as sessionsTable } from "../../src/db/schema";
import { applyProjection } from "../../src/events/projector";
import { EventStore } from "../../src/events/store";
import { WsHub } from "../../src/realtime/hub";
import { afProjectDefaults, afProjectView } from "../../src/services/projects/af-projects";
import {
  archivedSessionCounts,
  archivedSessionsPage,
  snapshotSessions,
} from "../../src/services/sessions/archived";
import { sampleSession } from "../helpers";
import { removeTree } from "../support/remove-tree";

it("upgrades R11 af_project_bindings without schema drift, preserves af-a across empty rebuild/unregister/replay, and canonicalizes WS replay", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-r11-upgrade-"));
  const projPath = projectionDbPath(dir);
  const emptyProjection = new ProjectionDb(projPath);
  let rebuilt: ProjectionDb | undefined;
  let rebuiltEmpty: ProjectionDb | undefined;
  const app = openDatabase(":memory:");
  const directSaveApp = openDatabase(":memory:");
  const replayed = openDatabase(":memory:");
  const oldPath = join(dir, "old");
  const newPath = join(dir, "moved");
  const thirdPath = join(dir, "restored");
  const board = { cards: [], runs: [] };
  const legacyUuid = "22222222-2222-4222-8222-222222222222";
  const readStored = (db: Db) => db.select().from(projectsTable).all().map(rowToProject);

  try {
    const project = afProjectDefaults({ id: legacyUuid, path: oldPath, kit: null }, []);
    const legacyNamed = { ...project, name: "Legacy Alpha" };
    const archivedLegacy = {
      ...sampleSession,
      id: "sess-r11-1",
      projectId: legacyUuid,
      scope: { projectId: legacyUuid },
      archivedAt: new Date().toISOString(),
    };
    const store = new EventStore(app.db);
    store.append([
      { type: "project.created", sessionId: null, payload: { project: legacyNamed } },
      {
        type: "session.created",
        sessionId: archivedLegacy.id,
        payload: { session: archivedLegacy },
      },
    ]);

    app.client.exec(
      "CREATE TABLE `af_project_bindings` (`stored_project_id` text PRIMARY KEY, `af_project_id` text NOT NULL);",
    );
    app.client
      .prepare("INSERT INTO af_project_bindings (stored_project_id, af_project_id) VALUES (?, ?)")
      .run(legacyUuid, "af-a");
    app.client
      .prepare(
        "INSERT INTO __drizzle_migrations (hash, created_at, name) VALUES ('r11-hash', 1, '20261122163108_af_project_bindings')",
      )
      .run();

    const preMigrationMoved = new ProjectionDb(":memory:");
    try {
      preMigrationMoved.applySnapshot({
        schema: "af-board/1",
        projects: [
          { id: "af-b", path: oldPath, board },
          { id: "af-a", path: newPath, board },
        ],
      });
      const preView = afProjectView(readStored(app.db), preMigrationMoved, app.db, store);
      expect(preView.publicId(legacyUuid)).toBe("af-a");
      expect(preView.storageIds("af-b")).toEqual(["af-b"]);
      expect(preView.storageIds("af-a")).toContain(legacyUuid);
    } finally {
      preMigrationMoved.close();
    }

    afProjectView(readStored(app.db), emptyProjection, app.db, store).migrateLegacyLinks();
    expect(
      app.client
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();
    expect(
      app.client
        .prepare(
          "SELECT name FROM __drizzle_migrations WHERE name = '20261122163108_af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();
    expect(readStored(app.db).map((p) => p.id)).toEqual(["af-a"]);
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });

    new EventStore(directSaveApp.db).append([
      { type: "project.created", sessionId: null, payload: { project: legacyNamed } },
      {
        type: "session.created",
        sessionId: archivedLegacy.id,
        payload: { session: archivedLegacy },
      },
    ]);
    directSaveApp.client.exec(
      "CREATE TABLE `af_project_bindings` (`stored_project_id` text PRIMARY KEY, `af_project_id` text NOT NULL);",
    );
    directSaveApp.client
      .prepare("INSERT INTO af_project_bindings (stored_project_id, af_project_id) VALUES (?, ?)")
      .run(legacyUuid, "af-a");
    afProjectView(readStored(directSaveApp.db), emptyProjection, directSaveApp.db).saveLinks();
    expect(
      directSaveApp.client
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();
    expect(readStored(directSaveApp.db).map((p) => p.id)).toEqual(["af-a"]);

    emptyProjection.close();
    await removeTree(projPath);
    rebuilt = new ProjectionDb(projPath);
    rebuilt.applySnapshot({
      schema: "af-board/1",
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: newPath, board },
      ],
    });
    const movedView = afProjectView(readStored(app.db), rebuilt, app.db, store);
    movedView.saveLinks();
    expect(readStored(app.db).find((p) => p.id === "af-a")?.path).toBe(newPath);
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });
    expect(
      archivedSessionsPage(app.db, movedView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(
      archivedSessionsPage(app.db, movedView.storageIds("af-a"), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id, projectId: "af-a" }]);

    rebuilt.close();
    await removeTree(projPath);
    rebuiltEmpty = new ProjectionDb(projPath);
    rebuiltEmpty.applySnapshot({
      schema: "af-board/1",
      projects: [{ id: "af-b", path: oldPath, board }],
    });
    const unregisteredView = afProjectView(readStored(app.db), rebuiltEmpty, app.db, store);
    unregisteredView.saveLinks();
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });
    expect(
      archivedSessionsPage(app.db, unregisteredView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(unregisteredView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const presentedReplay = presentAfDomainEvents(store.listAfter(0, 10_000), rebuiltEmpty, {
      db: app.db,
      store,
      projects: { list: () => readStored(app.db) },
    } as never);
    const replayedCreated = presentedReplay.find((e) => e.type === "project.created");
    const replayedSession = presentedReplay.find((e) => e.type === "session.created");
    expect(replayedCreated).toMatchObject({
      payload: { project: { id: "af-a", path: newPath } },
    });
    expect(replayedSession).toMatchObject({
      payload: {
        session: { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
      },
    });

    const replayHub = new WsHub(
      store,
      app.db,
      () => ({
        runner: {
          state: "disconnected",
          runnerId: null,
          version: null,
          providers: [],
          lastError: null,
        },
        runners: [],
      }),
      {
        presentDomainEvents: (evts) =>
          presentAfDomainEvents(evts, rebuiltEmpty ?? null, {
            db: app.db,
            store,
            projects: { list: () => readStored(app.db) },
          } as never),
      },
    );
    const wsSent: string[] = [];
    const replayWs = {
      readyState: 1,
      send: (data: string) => wsSent.push(data),
      close: () => {},
    } as unknown as WSContext;
    const replayHandlers = replayHub.handlers();
    replayHandlers.onOpen?.({} as never, replayWs);
    replayHandlers.onMessage?.(
      { data: JSON.stringify({ type: "subscribe", fromSeq: 0 }) } as never,
      replayWs,
    );
    replayHub.close();
    const wsCatchupEvents = wsSent
      .map((raw) => UiServerMessage.parse(JSON.parse(raw)))
      .filter((m): m is Extract<UiServerMessage, { type: "events" }> => m.type === "events")
      .flatMap((m) => m.events);
    expect(wsCatchupEvents.find((e) => e.type === "project.created")).toMatchObject({
      payload: { project: { id: "af-a", path: newPath } },
    });
    expect(wsCatchupEvents.find((e) => e.type === "session.created")).toMatchObject({
      payload: {
        session: { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
      },
    });

    rebuiltEmpty.applySnapshot({
      schema: "af-board/1",
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: thirdPath, board },
      ],
    });
    const restoredView = afProjectView(readStored(app.db), rebuiltEmpty, app.db, store);
    restoredView.saveLinks();
    expect(readStored(app.db).find((p) => p.id === "af-a")?.path).toBe(thirdPath);
    expect(restoredView.get("af-a")).toMatchObject({ id: "af-a", path: thirdPath });
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });

    const log = store.listAfter(0, 10_000);
    replayed.db.transaction((tx) => {
      for (const raw of log) applyProjection(tx, EventEnvelope.parse(raw));
    });
    expect(readStored(replayed.db).map((p) => ({ id: p.id, path: p.path }))).toEqual([
      { id: "af-a", path: thirdPath },
    ]);
    expect(replayed.db.select().from(sessionsTable).all()).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);
    expect(archivedSessionCounts(replayed.db)).toEqual({ "af-a": 1 });
  } finally {
    app.close();
    directSaveApp.close();
    replayed.close();
    rebuilt?.close();
    rebuiltEmpty?.close();
    emptyProjection.close();
    await removeTree(dir);
  }
});
