import { basename } from "node:path";
import { Project, type Session } from "@codeden/contracts";
import { and, eq, isNotNull, or, sql } from "drizzle-orm";
import { canonicalPath } from "../../af/legacy-guard";
import type { ProjectionDb, ProjectionProjectRecord } from "../../af/projection-db";
import type { Db } from "../../db/client";
import {
  artifacts,
  automationProjects,
  automationRuns,
  automationSchedules,
  automations,
  conflicts,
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
} from "../../db/schema";
import { slugify } from "./project-service";

const CODEDEN_UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

type DbTx = Parameters<Parameters<Db["transaction"]>[0]>[0];

function replaceJsonProjectId<T extends object>(value: T, oldId: string, newId: string): T {
  return "projectId" in value && (value as { projectId?: unknown }).projectId === oldId
    ? { ...value, projectId: newId }
    : value;
}

function canonicalizeProjectInTx(
  tx: DbTx,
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
    .where(
      or(
        eq(sessions.projectId, oldId),
        sql`json_extract(${sessions.scope}, '$.projectId') = ${oldId}`,
      ),
    )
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
    .where(
      or(
        eq(automationRuns.projectId, oldId),
        sql`json_extract(${automationRuns.scope}, '$.projectId') = ${oldId}`,
      ),
    )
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

export function afProjectDefaults(af: ProjectionProjectRecord, storedProjects: Project[]): Project {
  const name = basename(af.path) || af.id;
  const baseSlug = slugify(name);
  const taken = new Set(storedProjects.map((project) => project.slug));
  let slug = baseSlug;
  for (let n = 2; taken.has(slug); n += 1) {
    const suffix = `-${n}`;
    slug = `${baseSlug.slice(0, 40 - suffix.length)}${suffix}`;
  }
  const now = new Date().toISOString();
  return Project.parse({
    kind: "local",
    id: af.id,
    name,
    slug,
    path: af.path,
    isGitRepo: true,
    defaultBranch: "main",
    defaultProvider: null,
    defaultModel: null,
    defaultEffort: null,
    autonomy: null,
    timezone: null,
    archivedAt: null,
    createdAt: now,
    updatedAt: now,
  });
}

export function afProjectView(stored: Project[], db: ProjectionDb | null | undefined, appDb: Db) {
  const active = db?.isInitialized() ?? false;
  const projected = db?.getProjects() ?? [];
  const byId = new Map(projected.map((project) => [project.id, project]));
  const byPath = new Map(projected.map((project) => [canonicalPath(project.path), project]));
  const afSessionProjectIds = new Set(
    active
      ? appDb
          .select({ projectId: sessions.projectId, startMeta: sessions.startMeta })
          .from(sessions)
          .where(isNotNull(sessions.projectId))
          .all()
          .filter((row) => Boolean(row.startMeta?.af_run || row.startMeta?.afScope))
          .map((row) => row.projectId as string)
      : [],
  );
  const canLinkByPath = (project: Project): boolean =>
    CODEDEN_UUID_RE.test(project.id) && !afSessionProjectIds.has(project.id);
  const storedById = new Map(stored.map((project) => [project.id, project]));
  const storedByPath = new Map<string, Project>();
  const byStoredId = new Map<string, ProjectionProjectRecord>();
  const storedForAf = new Map<string, { project: Project; priority: number }>();
  for (const project of stored) {
    const path = canonicalPath(project.path);
    storedByPath.set(path, project);
    const exact = byId.get(project.id);
    const af = exact ?? (canLinkByPath(project) ? byPath.get(path) : undefined);
    if (!af) continue;
    byStoredId.set(project.id, af);
    const priority = exact ? 2 : 1;
    if (priority > (storedForAf.get(af.id)?.priority ?? 0)) {
      storedForAf.set(af.id, { project, priority });
    }
  }

  const find = (id: string) => byId.get(id) ?? byStoredId.get(id) ?? byPath.get(canonicalPath(id));
  const publicId = (id: string): string => byStoredId.get(id)?.id ?? id;
  const publicSession = (session: Session): Session => {
    if (session.projectId === null) return session;
    const projectId = publicId(session.projectId);
    if (projectId === session.projectId) return session;
    const scope =
      session.scope?.projectId === session.projectId
        ? { ...session.scope, projectId }
        : session.scope;
    return { ...session, projectId, scope };
  };

  const publicProject = (project: Project): Project => {
    const af = byStoredId.get(project.id);
    return af ? { ...project, id: af.id, path: af.path, archivedAt: null } : project;
  };
  const asPublicProject = (af: ProjectionProjectRecord) => {
    const existing = storedForAf.get(af.id)?.project;
    return existing
      ? { ...existing, id: af.id, path: af.path, archivedAt: null }
      : afProjectDefaults(af, stored);
  };

  return {
    active,
    list: () => projected.map(asPublicProject),
    publicProject,
    get(id: string) {
      const af = find(id);
      return af ? asPublicProject(af) : (storedById.get(id) ?? storedByPath.get(canonicalPath(id)));
    },
    storageProject(id: string) {
      return storedById.get(id) ?? storedForAf.get(id)?.project;
    },
    storageIds(id: string) {
      const publicProjectId = publicId(id);
      return [
        ...new Set([
          publicProjectId,
          ...stored.filter((p) => publicId(p.id) === publicProjectId).map((p) => p.id),
        ]),
      ];
    },
    projected: find,
    publicId,
    publicSession,
    saveLinks() {
      if (!active) return;
      const rekeys: Array<{ oldId: string; af: ProjectionProjectRecord }> = [];
      const pathUpdates: Array<{ id: string; path: string }> = [];
      for (const project of stored) {
        const linked = byStoredId.get(project.id);
        if (linked && linked.id !== project.id) {
          rekeys.push({ oldId: project.id, af: linked });
          continue;
        }
        const exact = byId.get(project.id);
        if (exact && project.path !== exact.path) {
          pathUpdates.push({ id: exact.id, path: exact.path });
        }
      }
      if (rekeys.length === 0 && pathUpdates.length === 0) return;
      const now = new Date().toISOString();
      appDb.transaction((tx) => {
        for (const { oldId, af } of rekeys) {
          canonicalizeProjectInTx(tx, oldId, af.id, af.path, now);
        }
        for (const { id, path } of pathUpdates) {
          tx.update(projects).set({ path, updatedAt: now }).where(eq(projects.id, id)).run();
        }
      });
    },
    migrateLegacyLinks() {
      if (!active || !db) return;
      const legacy = db.getLegacyProjectDisplayLinks();
      const rekeys: Array<{ oldId: string; afId: string }> = [];
      for (const [oldId, afId] of legacy) {
        if (afId && afId !== oldId && storedById.has(oldId)) {
          rekeys.push({ oldId, afId });
        }
      }
      if (rekeys.length === 0) return;
      const now = new Date().toISOString();
      appDb.transaction((tx) => {
        for (const { oldId, afId } of rekeys) {
          canonicalizeProjectInTx(tx, oldId, afId, byId.get(afId)?.path, now);
        }
      });
    },
  };
}
