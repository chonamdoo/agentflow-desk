import type { NewEvent } from "@codeden/contracts";
import { and, asc, eq, sql } from "drizzle-orm";
import type { Db } from "../db/client";
import {
  artifacts,
  automationProjects,
  automationRuns,
  automationSchedules,
  automations,
  conflicts,
  events,
  factoryDigests,
  factoryItems,
  factoryLessons,
  factoryLoops,
  githubIssues,
  githubPrs,
  githubSyncState,
  inboxItems,
  mcpTokens,
  notices,
  projects,
  runners,
  sessions,
  usageLedger,
} from "../db/schema";
import type { Tx } from "./projection-db";
import type { EventStore } from "./store";

export const LEGACY_PROJECT_ID =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;

function replaceJsonProjectId<T extends object>(value: T, oldId: string, newId: string): T {
  return "projectId" in value && (value as { projectId?: unknown }).projectId === oldId
    ? { ...value, projectId: newId }
    : value;
}

export function canonicalizeProjectInTx(
  tx: Tx,
  oldId: string,
  newId: string,
  afPath: string | undefined,
  now: string,
): void {
  if (oldId === newId) return;

  for (const table of [inboxItems, artifacts, mcpTokens, runners, usageLedger] as const) {
    tx.update(table).set({ projectId: newId }).where(eq(table.projectId, oldId)).run();
  }

  for (const row of tx
    .select({ id: sessions.id, projectId: sessions.projectId, scope: sessions.scope })
    .from(sessions)
    .where(orProjectRef(sessions.projectId, sessions.scope, oldId))
    .all()) {
    tx.update(sessions)
      .set({
        projectId: row.projectId === oldId ? newId : row.projectId,
        scope: replaceJsonProjectId(row.scope, oldId, newId),
      })
      .where(eq(sessions.id, row.id))
      .run();
  }

  for (const row of tx
    .select({
      id: automationRuns.id,
      projectId: automationRuns.projectId,
      scope: automationRuns.scope,
    })
    .from(automationRuns)
    .where(orProjectRef(automationRuns.projectId, automationRuns.scope, oldId))
    .all()) {
    tx.update(automationRuns)
      .set({
        projectId: row.projectId === oldId ? newId : row.projectId,
        scope: replaceJsonProjectId(row.scope, oldId, newId),
      })
      .where(eq(automationRuns.id, row.id))
      .run();
  }

  for (const row of tx
    .select({ id: automations.id, target: automations.target })
    .from(automations)
    .where(sql`json_extract(${automations.target}, '$.projectId') = ${oldId}`)
    .all()) {
    if (row.target.type === "project" && row.target.projectId === oldId) {
      tx.update(automations)
        .set({ target: { ...row.target, projectId: newId } })
        .where(eq(automations.id, row.id))
        .run();
    }
  }

  for (const row of tx
    .select({ id: factoryItems.id, item: factoryItems.item })
    .from(factoryItems)
    .where(eq(factoryItems.projectId, oldId))
    .all()) {
    tx.update(factoryItems)
      .set({ projectId: newId, item: replaceJsonProjectId(row.item, oldId, newId) })
      .where(eq(factoryItems.id, row.id))
      .run();
  }

  for (const row of tx
    .select({ id: factoryDigests.id, digest: factoryDigests.digest })
    .from(factoryDigests)
    .where(eq(factoryDigests.projectId, oldId))
    .all()) {
    tx.update(factoryDigests)
      .set({ projectId: newId, digest: replaceJsonProjectId(row.digest, oldId, newId) })
      .where(eq(factoryDigests.id, row.id))
      .run();
  }

  for (const row of tx
    .select({ id: factoryLessons.id, lesson: factoryLessons.lesson })
    .from(factoryLessons)
    .where(eq(factoryLessons.projectId, oldId))
    .all()) {
    tx.update(factoryLessons)
      .set({ projectId: newId, lesson: replaceJsonProjectId(row.lesson, oldId, newId) })
      .where(eq(factoryLessons.id, row.id))
      .run();
  }

  for (const row of tx
    .select({ id: notices.id, notice: notices.notice })
    .from(notices)
    .where(eq(notices.projectId, oldId))
    .all()) {
    tx.update(notices)
      .set({ projectId: newId, notice: replaceJsonProjectId(row.notice, oldId, newId) })
      .where(eq(notices.id, row.id))
      .run();
  }

  for (const row of tx
    .select({ id: conflicts.id, record: conflicts.record })
    .from(conflicts)
    .where(eq(conflicts.projectId, oldId))
    .all()) {
    tx.update(conflicts)
      .set({ projectId: newId, record: replaceJsonProjectId(row.record, oldId, newId) })
      .where(eq(conflicts.id, row.id))
      .run();
  }

  for (const table of [automationProjects, githubSyncState] as const) {
    const existingTarget = tx
      .select({ projectId: table.projectId })
      .from(table)
      .where(eq(table.projectId, newId))
      .get();
    if (existingTarget) {
      tx.delete(table).where(eq(table.projectId, oldId)).run();
    } else {
      tx.update(table).set({ projectId: newId }).where(eq(table.projectId, oldId)).run();
    }
  }

  const oldLoop = tx
    .select({ loop: factoryLoops.loop })
    .from(factoryLoops)
    .where(eq(factoryLoops.projectId, oldId))
    .get();
  if (oldLoop) {
    const existingLoop = tx
      .select({ projectId: factoryLoops.projectId })
      .from(factoryLoops)
      .where(eq(factoryLoops.projectId, newId))
      .get();
    if (existingLoop) {
      tx.delete(factoryLoops).where(eq(factoryLoops.projectId, oldId)).run();
    } else {
      tx.update(factoryLoops)
        .set({ projectId: newId, loop: replaceJsonProjectId(oldLoop.loop, oldId, newId) })
        .where(eq(factoryLoops.projectId, oldId))
        .run();
    }
  }

  for (const row of tx
    .select({ automationId: automationSchedules.automationId })
    .from(automationSchedules)
    .where(eq(automationSchedules.projectId, oldId))
    .all()) {
    const conflictTarget = tx
      .select({ projectId: automationSchedules.projectId })
      .from(automationSchedules)
      .where(
        and(
          eq(automationSchedules.automationId, row.automationId),
          eq(automationSchedules.projectId, newId),
        ),
      )
      .get();
    const oldCond = and(
      eq(automationSchedules.automationId, row.automationId),
      eq(automationSchedules.projectId, oldId),
    );
    if (conflictTarget) {
      tx.delete(automationSchedules).where(oldCond).run();
    } else {
      tx.update(automationSchedules).set({ projectId: newId }).where(oldCond).run();
    }
  }

  for (const table of [githubIssues, githubPrs] as const) {
    for (const row of tx
      .select({ number: table.number })
      .from(table)
      .where(eq(table.projectId, oldId))
      .all()) {
      const conflictTarget = tx
        .select({ projectId: table.projectId })
        .from(table)
        .where(and(eq(table.projectId, newId), eq(table.number, row.number)))
        .get();
      const oldCond = and(eq(table.projectId, oldId), eq(table.number, row.number));
      if (conflictTarget) {
        tx.delete(table).where(oldCond).run();
      } else {
        tx.update(table).set({ projectId: newId }).where(oldCond).run();
      }
    }
  }

  const targetProject = tx
    .select({ id: projects.id })
    .from(projects)
    .where(eq(projects.id, newId))
    .get();
  if (targetProject) {
    if (afPath !== undefined) {
      tx.update(projects).set({ path: afPath, updatedAt: now }).where(eq(projects.id, newId)).run();
    }
    tx.delete(projects).where(eq(projects.id, oldId)).run();
  } else {
    tx.update(projects)
      .set({
        id: newId,
        ...(afPath !== undefined ? { path: afPath } : {}),
        updatedAt: now,
      })
      .where(eq(projects.id, oldId))
      .run();
  }
}

function orProjectRef(
  projectIdCol: typeof sessions.projectId | typeof automationRuns.projectId,
  scopeCol: typeof sessions.scope | typeof automationRuns.scope,
  oldId: string,
) {
  return sql`(${projectIdCol} = ${oldId} OR json_extract(${scopeCol}, '$.projectId') = ${oldId})`;
}

export function resolveRekeyId(rekeyMap: ReadonlyMap<string, string>, id: string): string {
  let current = id;
  const visited = new Set<string>([current]);
  while (true) {
    const next = rekeyMap.get(current);
    if (!next || visited.has(next)) return current;
    visited.add(next);
    current = next;
  }
}

export function readProjectRekeyMap(appDb: Db): Map<string, string> {
  const rows = appDb
    .select({ payload: events.payload })
    .from(events)
    .where(eq(events.type, "project.rekeyed"))
    .orderBy(asc(events.seq))
    .all();
  const rekeyMap = new Map<string, string>();
  for (const row of rows) {
    if (!row.payload || typeof row.payload !== "object") continue;
    const { fromId, toId } = row.payload as { fromId?: unknown; toId?: unknown };
    if (
      typeof fromId === "string" &&
      fromId.length > 0 &&
      typeof toId === "string" &&
      toId.length > 0
    ) {
      rekeyMap.set(fromId, toId);
    }
  }
  return rekeyMap;
}

export function readLegacyAppDbProjectBindings(appDb: Db): Map<string, string> {
  const exists = appDb.get<{ name: string }>(
    sql`SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'`,
  );
  if (!exists) return new Map();
  const rows = appDb.all<{ stored_project_id: string; af_project_id: string }>(
    sql`SELECT stored_project_id, af_project_id FROM af_project_bindings`,
  );
  const bindings = new Map<string, string>();
  for (const row of rows) {
    if (
      typeof row.stored_project_id === "string" &&
      row.stored_project_id.length > 0 &&
      typeof row.af_project_id === "string" &&
      row.af_project_id.length > 0
    ) {
      bindings.set(row.stored_project_id, row.af_project_id);
    }
  }
  return bindings;
}

export function migrateLegacyAfProjectBindings(
  appDb: Db,
  store: EventStore,
  projectedById?: ReadonlyMap<string, { path: string }>,
): boolean {
  const exists = appDb.get<{ name: string }>(
    sql`SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'`,
  );
  if (!exists) return false;
  const bindings = readLegacyAppDbProjectBindings(appDb);
  const rekeyEvents: NewEvent[] = [];
  for (const [oldId, afId] of bindings) {
    if (oldId === afId) continue;
    const path = projectedById?.get(afId)?.path;
    rekeyEvents.push({
      type: "project.rekeyed",
      sessionId: null,
      payload: path ? { fromId: oldId, toId: afId, path } : { fromId: oldId, toId: afId },
    });
  }
  store.append(rekeyEvents, (tx) => {
    tx.run(sql`DROP TABLE IF EXISTS af_project_bindings`);
    const migrationsTable = tx.get<{ name: string }>(
      sql`SELECT name FROM sqlite_master WHERE type = 'table' AND name = '__drizzle_migrations'`,
    );
    if (!migrationsTable) return;
    const cols = tx.all<{ name: string }>(sql`PRAGMA table_info("__drizzle_migrations")`);
    if (cols.some((col) => col.name === "name")) {
      tx.run(
        sql`DELETE FROM __drizzle_migrations WHERE name = '20261122163108_af_project_bindings'`,
      );
    }
  });
  return true;
}
