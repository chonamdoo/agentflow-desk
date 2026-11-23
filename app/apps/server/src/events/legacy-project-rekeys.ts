import type { NewEvent, Project } from "@codeden/contracts";
import { and, asc, eq, inArray, isNotNull, sql } from "drizzle-orm";
import type { Db } from "../db/client";
import { events, projects, sessions } from "../db/schema";
import { canonicalizeProjectInTx, LEGACY_PROJECT_ID, readProjectRekeyMap } from "./project-rekey";
import type { Tx } from "./projection-db";
import type { EventStore } from "./store";

export function backfillLegacyProjectRekeys(db: Db, store: EventStore): void {
  const current = db.select({ id: projects.id, path: projects.path }).from(projects).all();
  const paths = new Map(current.map(({ id, path }) => [id, path]));
  if (current.every(({ id }) => LEGACY_PROJECT_ID.test(id))) return;
  const logged = readProjectRekeyMap(db);
  const originalId = sql<string>`json_extract(${events.payload}, '$.project.id')`;
  const originalSessionProjectId = sql<string>`json_extract(${events.payload}, '$.session.projectId')`;
  const matchingProjects = db
    .select({ fromId: originalId, toId: projects.id })
    .from(events)
    .innerJoin(
      projects,
      and(
        eq(projects.slug, sql`json_extract(${events.payload}, '$.project.slug')`),
        eq(projects.createdAt, sql`json_extract(${events.payload}, '$.project.createdAt')`),
      ),
    )
    .where(and(eq(events.type, "project.created"), sql`${originalId} <> ${projects.id}`))
    .all();
  const matchingSessions = db
    .selectDistinct({ fromId: originalSessionProjectId, toId: projects.id })
    .from(events)
    .innerJoin(sessions, eq(sessions.id, events.sessionId))
    .innerJoin(projects, eq(projects.id, sessions.projectId))
    .where(
      and(eq(events.type, "session.created"), sql`${originalSessionProjectId} <> ${projects.id}`),
    )
    .all();
  const loggedProjectId = sql<string>`coalesce(${originalId}, json_extract(${events.payload}, '$.toId'))`;
  const loggedProjectPath = sql<string>`coalesce(json_extract(${events.payload}, '$.project.path'), json_extract(${events.payload}, '$.path'))`;
  const projectHistory = db
    .select({ id: loggedProjectId, path: loggedProjectPath })
    .from(events)
    .where(
      and(
        inArray(events.type, ["project.created", "project.updated", "project.rekeyed"]),
        isNotNull(loggedProjectPath),
      ),
    )
    .orderBy(asc(events.seq))
    .all();
  const lastLoggedPaths = new Map(projectHistory.map(({ id, path }) => [id, path]));
  const legacyIdsByPath = new Map<string, string[]>();
  for (const [id, path] of lastLoggedPaths) {
    if (!LEGACY_PROJECT_ID.test(id)) continue;
    const ids = legacyIdsByPath.get(path) ?? [];
    ids.push(id);
    legacyIdsByPath.set(path, ids);
  }
  const livePathCounts = new Map<string, number>();
  for (const { path } of current) {
    livePathCounts.set(path, (livePathCounts.get(path) ?? 0) + 1);
  }
  const matchingUnloggedMoves = current.flatMap(({ id, path }) => {
    const [fromId, ...otherIds] = legacyIdsByPath.get(path) ?? [];
    const loggedPath = lastLoggedPaths.get(id);
    if (!fromId || otherIds.length > 0 || livePathCounts.get(path) !== 1) return [];
    if (loggedPath === undefined || loggedPath === path) return [];
    return [{ fromId, toId: id }];
  });
  const targets = new Map<string, Set<string>>();
  for (const { fromId, toId } of [
    ...matchingProjects,
    ...matchingSessions,
    ...matchingUnloggedMoves,
  ]) {
    if (!LEGACY_PROJECT_ID.test(fromId) || LEGACY_PROJECT_ID.test(toId)) continue;
    if (logged.has(fromId) || paths.has(fromId)) continue;
    const ids = targets.get(fromId) ?? new Set<string>();
    ids.add(toId);
    targets.set(fromId, ids);
  }
  const missing: NewEvent[] = [];
  for (const [fromId, ids] of targets) {
    if (ids.size !== 1) continue;
    const toId = ids.values().next().value;
    if (toId === undefined) continue;
    const path = paths.get(toId);
    if (!path) continue;
    missing.push({ type: "project.rekeyed", sessionId: null, payload: { fromId, toId, path } });
  }
  store.append(missing);
}

export function replayLegacyProjectUpdate(tx: Tx, project: Project, ts: string) {
  if (LEGACY_PROJECT_ID.test(project.id)) return;
  const predecessor = tx
    .select({ id: projects.id, github: projects.github })
    .from(projects)
    .where(and(eq(projects.slug, project.slug), eq(projects.createdAt, project.createdAt)))
    .get();
  if (!predecessor || !LEGACY_PROJECT_ID.test(predecessor.id)) return;
  canonicalizeProjectInTx(tx, predecessor.id, project.id, project.path, ts);
  return predecessor;
}
