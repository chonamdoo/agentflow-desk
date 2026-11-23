import type { NewEvent, Project } from "@codeden/contracts";
import { and, asc, eq, inArray, isNotNull, sql } from "drizzle-orm";
import type { Db } from "../db/client";
import { events, projects, sessions } from "../db/schema";
import { canonicalizeProjectInTx, LEGACY_PROJECT_ID, readProjectRekeyMap } from "./project-rekey";
import type { Tx } from "./projection-db";
import type { EventStore } from "./store";

export function backfillLegacyProjectRekeys(db: Db, store: EventStore): void {
  const hasSortOrder = db
    .all<{ name: string }>(sql`PRAGMA table_info("projects")`)
    .some(({ name }) => name === "sort_order");
  const current = db
    .select({
      id: projects.id,
      path: projects.path,
      sortOrder: hasSortOrder ? projects.sortOrder : sql<null>`null`,
    })
    .from(projects)
    .all();
  const currentById = new Map(current.map((project) => [project.id, project]));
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
    .select({ id: loggedProjectId, path: loggedProjectPath, seq: events.seq, type: events.type })
    .from(events)
    .where(
      and(
        inArray(events.type, ["project.created", "project.updated", "project.rekeyed"]),
        isNotNull(loggedProjectPath),
      ),
    )
    .orderBy(asc(events.seq))
    .all();
  const lastLoggedProjects = new Map<string, (typeof projectHistory)[number]>();
  const pathMoves: Array<{ id: string; path: string; seq: number }> = [];
  for (const entry of projectHistory) {
    const previous = lastLoggedProjects.get(entry.id);
    if (entry.type === "project.updated" && previous && previous.path !== entry.path) {
      pathMoves.push(entry);
    }
    lastLoggedProjects.set(entry.id, entry);
  }
  const legacyProjectsByPath = new Map<string, Array<{ id: string; seq: number }>>();
  for (const entry of lastLoggedProjects.values()) {
    if (!LEGACY_PROJECT_ID.test(entry.id)) continue;
    const predecessors = legacyProjectsByPath.get(entry.path) ?? [];
    predecessors.push(entry);
    legacyProjectsByPath.set(entry.path, predecessors);
  }
  const livePathCounts = new Map<string, number>();
  for (const { id, path } of current) {
    livePathCounts.set(path, (livePathCounts.get(path) ?? 0) + 1);
    const previous = lastLoggedProjects.get(id);
    if (previous && previous.path !== path) {
      pathMoves.push({ id, path, seq: Number.POSITIVE_INFINITY });
    }
  }
  const matchingPathMoves = pathMoves.flatMap(({ id, path, seq }) => {
    const predecessors = legacyProjectsByPath.get(path);
    if (predecessors?.length !== 1 || (livePathCounts.get(path) ?? 0) > 1) return [];
    const [predecessor] = predecessors;
    if (!predecessor || predecessor.seq >= seq) return [];
    return [{ fromId: predecessor.id, toId: id }];
  });
  const targets = new Map<string, Set<string>>();
  for (const { fromId, toId } of [...matchingProjects, ...matchingSessions, ...matchingPathMoves]) {
    if (!LEGACY_PROJECT_ID.test(fromId) || LEGACY_PROJECT_ID.test(toId)) continue;
    if (logged.has(fromId) || currentById.has(fromId)) continue;
    const ids = targets.get(fromId) ?? new Set<string>();
    ids.add(toId);
    targets.set(fromId, ids);
  }
  const missing: NewEvent[] = [];
  for (const [fromId, ids] of targets) {
    if (ids.size !== 1) continue;
    const toId = ids.values().next().value;
    if (toId === undefined) continue;
    const target = currentById.get(toId);
    if (!target?.path) continue;
    const { path, sortOrder } = target;
    const last = lastLoggedProjects.get(toId);
    const payload = {
      fromId,
      toId,
      ...(last?.type === "project.updated" && last.path === path ? {} : { path }),
      ...(sortOrder === null ? {} : { sortOrder }),
    };
    missing.push({ type: "project.rekeyed", sessionId: null, payload });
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
