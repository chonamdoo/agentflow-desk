import { basename } from "node:path";
import { type GitHubRepo, type NewEvent, Project, type Session } from "@codeden/contracts";
import { and, isNotNull } from "drizzle-orm";
import { canonicalPath } from "../../af/legacy-guard";
import type { ProjectionDb, ProjectionProjectRecord } from "../../af/projection-db";
import type { Db } from "../../db/client";
import { rowToProject } from "../../db/rows";
import { projects, sessions } from "../../db/schema";
import {
  LEGACY_PROJECT_ID,
  migrateLegacyAfProjectBindings,
  readLegacyAppDbProjectBindings,
  readProjectRekeyMap,
  resolveRekeyId,
} from "../../events/project-rekey";
import { EventStore } from "../../events/store";
import { notFound, ServiceError } from "../errors";
import { slugify } from "./project-service";

export interface ProjectGitProbe {
  path: string;
  github: GitHubRepo | null;
  defaultBranch: string | null;
}

export type PrepareProjectGit = (
  project: ProjectionProjectRecord,
) => Promise<ProjectGitProbe | undefined>;

export function afProjectDefaults(
  af: ProjectionProjectRecord,
  storedProjects: Project[],
  git?: { github?: GitHubRepo | null; defaultBranch?: string | null },
): Project {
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
    ...(git?.github ? { kind: "github", github: git.github } : { kind: "local" }),
    id: af.id,
    name,
    slug,
    path: af.path,
    isGitRepo: true,
    defaultBranch: git?.defaultBranch ?? null,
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

function readAfSessionProjectIds(appDb: Db): Set<string> {
  return new Set(
    appDb
      .select({ projectId: sessions.projectId })
      .from(sessions)
      .where(and(isNotNull(sessions.projectId), isNotNull(sessions.afRun)))
      .all()
      .map((row) => row.projectId as string),
  );
}

export function afProjectView(
  stored: Project[],
  db: ProjectionDb | null | undefined,
  appDb: Db,
  store?: EventStore,
) {
  const active = db?.isInitialized() ?? false;
  const projected = active && db ? db.getProjects() : [];
  const byId = new Map(projected.map((project) => [project.id, project]));
  const byPath = new Map(projected.map((project) => [canonicalPath(project.path), project]));
  const afSessionProjectIds = active ? readAfSessionProjectIds(appDb) : new Set<string>();
  const rekeyMap = readProjectRekeyMap(appDb);
  const rekeyedSourceIds = new Set(rekeyMap.keys());
  const rekeyedTargetIds = new Set(rekeyMap.values());
  const legacyAppBindings = readLegacyAppDbProjectBindings(appDb);
  const legacyAppTargetIds = new Set(legacyAppBindings.values());
  const legacyProjectionLinks =
    active && db ? db.getLegacyProjectDisplayLinks() : new Map<string, string>();
  const legacyProjectionTargetIds = new Set(legacyProjectionLinks.values());
  const resolveId = (id: string): string => resolveRekeyId(rekeyMap, id);

  const canLinkByPath = (project: Project): boolean =>
    LEGACY_PROJECT_ID.test(project.id) &&
    !afSessionProjectIds.has(project.id) &&
    !legacyAppBindings.has(project.id) &&
    !legacyAppTargetIds.has(project.id) &&
    !legacyProjectionLinks.has(project.id) &&
    !legacyProjectionTargetIds.has(project.id) &&
    !rekeyedSourceIds.has(project.id) &&
    !rekeyedTargetIds.has(project.id);

  const storedById = new Map(stored.map((project) => [project.id, project]));
  const storedByPath = new Map<string, Project>();
  const byStoredId = new Map<string, ProjectionProjectRecord>();
  const storedForAf = new Map<string, { project: Project; priority: number }>();
  for (const project of stored) {
    const path = canonicalPath(project.path);
    storedByPath.set(path, project);
    const exact = byId.get(project.id);
    const boundId = legacyAppBindings.get(project.id) ?? legacyProjectionLinks.get(project.id);
    const af =
      boundId !== undefined
        ? byId.get(resolveId(boundId))
        : (exact ?? (canLinkByPath(project) ? byPath.get(path) : undefined));
    if (!af) continue;
    byStoredId.set(project.id, af);
    const priority = exact ? 3 : boundId !== undefined ? 2 : 1;
    if (priority > (storedForAf.get(af.id)?.priority ?? 0)) {
      storedForAf.set(af.id, { project, priority });
    }
  }

  const find = (id: string) => byId.get(id) ?? byStoredId.get(id) ?? byPath.get(canonicalPath(id));
  const publicId = (id: string): string => {
    const resolved = resolveId(id);
    const bound = legacyAppBindings.get(resolved) ?? legacyProjectionLinks.get(resolved);
    if (bound) return resolveId(bound);
    return byStoredId.get(resolved)?.id ?? resolved;
  };
  const publicSession = (session: Session): Session => {
    const nextProjectId = session.projectId === null ? null : publicId(session.projectId);
    const scopeProjectId = session.scope?.projectId;
    const nextScopeProjectId = scopeProjectId ? publicId(scopeProjectId) : scopeProjectId;
    if (nextProjectId === session.projectId && nextScopeProjectId === scopeProjectId) {
      return session;
    }
    const scope =
      session.scope && nextScopeProjectId !== scopeProjectId
        ? { ...session.scope, projectId: nextScopeProjectId }
        : session.scope;
    return { ...session, projectId: nextProjectId, scope };
  };

  const publicProject = (project: Project): Project => {
    const resolved = resolveId(project.id);
    const bound = legacyAppBindings.get(resolved) ?? legacyProjectionLinks.get(resolved);
    if (bound) {
      const targetId = resolveId(bound);
      const af = byId.get(targetId);
      return af
        ? { ...project, id: af.id, path: af.path, archivedAt: null }
        : { ...project, id: targetId };
    }
    if (resolved !== project.id) {
      const af = byId.get(resolved);
      if (af) return { ...project, id: af.id, path: af.path, archivedAt: null };
      const current = storedById.get(resolved);
      return current
        ? { ...project, id: resolved, path: current.path }
        : { ...project, id: resolved };
    }
    const af = byStoredId.get(project.id);
    return af ? { ...project, id: af.id, path: af.path, archivedAt: null } : project;
  };
  const cachedGit = (af: ProjectionProjectRecord) =>
    db?.getProjectGit(af.id, canonicalPath(af.path));
  const asPublicProject = (af: ProjectionProjectRecord) => {
    const existing = storedForAf.get(af.id)?.project;
    return existing
      ? { ...existing, id: af.id, path: af.path, archivedAt: null }
      : afProjectDefaults(af, stored, cachedGit(af));
  };

  return {
    active,
    list: () => projected.map(asPublicProject),
    gitDisplay: () =>
      projected.flatMap((af) => {
        if (storedForAf.has(af.id)) return [];
        const git = cachedGit(af);
        return git?.github || git?.defaultBranch
          ? [{ id: af.id, github: git.github ?? null, defaultBranch: git.defaultBranch ?? null }]
          : [];
      }),
    projectForStorage(
      id: string,
      git: ProjectGitProbe | undefined,
      assertAllowed?: (path: string) => void,
    ) {
      const af = byId.get(id);
      if (active && !af) throw notFound(`No project ${id}`, "project_not_found");
      if (af) {
        assertAllowed?.(af.path);
        const existing = storedForAf.get(af.id)?.project;
        if (existing) return { project: { ...existing, path: af.path }, materialize: false };
      }
      if (!af || !git || git.path !== canonicalPath(af.path)) {
        throw new ServiceError(
          503,
          "project_git_unavailable",
          "Project Git metadata is unavailable",
        );
      }
      return { project: afProjectDefaults(af, stored, git), materialize: true };
    },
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
      const eventStore = store ?? new EventStore(appDb);
      migrateLegacyAfProjectBindings(appDb, eventStore, byId);
      if (!active) return;
      const currentStored = appDb.select().from(projects).all().map(rowToProject);
      const currentRekeys = readProjectRekeyMap(appDb);
      const currentRekeySources = new Set(currentRekeys.keys());
      const currentRekeyTargets = new Set(currentRekeys.values());
      const currentAfSessionIds = readAfSessionProjectIds(appDb);
      const currentLegacyProjectionLinks = db
        ? db.getLegacyProjectDisplayLinks()
        : new Map<string, string>();
      const currentLegacyProjectionTargets = new Set(currentLegacyProjectionLinks.values());

      const rekeys: Array<{ oldId: string; afId: string; afPath?: string }> = [];
      const rekeyTargetSet = new Set<string>();
      const pathUpdates: Array<{ project: Project; path: string }> = [];
      for (const project of currentStored) {
        const exact = byId.get(project.id);
        if (exact) {
          if (project.path !== exact.path) {
            pathUpdates.push({ project, path: exact.path });
          }
          continue;
        }
        const boundId = currentLegacyProjectionLinks.get(project.id);
        if (boundId) {
          if (boundId !== project.id) {
            rekeys.push({ oldId: project.id, afId: boundId, afPath: byId.get(boundId)?.path });
            rekeyTargetSet.add(boundId);
          }
          continue;
        }
        const canLinkCurrent =
          LEGACY_PROJECT_ID.test(project.id) &&
          !currentAfSessionIds.has(project.id) &&
          !currentRekeySources.has(project.id) &&
          !currentRekeyTargets.has(project.id) &&
          !currentLegacyProjectionTargets.has(project.id);
        if (!canLinkCurrent) continue;
        const linked = byPath.get(canonicalPath(project.path));
        if (linked && linked.id !== project.id) {
          rekeys.push({ oldId: project.id, afId: linked.id, afPath: linked.path });
          rekeyTargetSet.add(linked.id);
        }
      }
      const now = new Date().toISOString();
      const newEvents: NewEvent[] = [];
      for (const { oldId, afId, afPath } of rekeys) {
        newEvents.push({
          type: "project.rekeyed",
          sessionId: null,
          payload: afPath
            ? { fromId: oldId, toId: afId, path: afPath }
            : { fromId: oldId, toId: afId },
        });
      }
      for (const { project, path } of pathUpdates) {
        if (rekeyTargetSet.has(project.id)) continue;
        newEvents.push({
          type: "project.updated",
          sessionId: null,
          payload: { project: { ...project, path, updatedAt: now } },
        });
      }
      if (newEvents.length > 0) {
        eventStore.append(newEvents);
      }
    },
    migrateLegacyLinks() {
      const eventStore = store ?? new EventStore(appDb);
      migrateLegacyAfProjectBindings(appDb, eventStore, byId);
      if (!active || !db) return;
      const legacy = db.getLegacyProjectDisplayLinks();
      const existingIds = new Set(
        appDb
          .select({ id: projects.id })
          .from(projects)
          .all()
          .map((row) => row.id),
      );
      const rekeyEvents: NewEvent[] = [];
      for (const [oldId, afId] of legacy) {
        if (afId && afId !== oldId && existingIds.has(oldId)) {
          const path = byId.get(afId)?.path;
          rekeyEvents.push({
            type: "project.rekeyed",
            sessionId: null,
            payload: path ? { fromId: oldId, toId: afId, path } : { fromId: oldId, toId: afId },
          });
        }
      }
      if (rekeyEvents.length > 0) {
        eventStore.append(rekeyEvents);
      }
    },
  };
}
