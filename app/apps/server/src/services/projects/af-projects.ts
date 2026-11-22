import { basename } from "node:path";
import { Project, type Session } from "@codeden/contracts";
import { canonicalPath } from "../../af/legacy-guard";
import type { ProjectionDb, ProjectionProjectRecord } from "../../af/projection-db";
import type { Db } from "../../db/client";
import { afProjectBindings } from "../../db/schema";
import { slugify } from "./project-service";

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
  const links = new Map(
    active
      ? appDb
          .select()
          .from(afProjectBindings)
          .all()
          .map((row) => [row.storedProjectId, row.afProjectId])
      : [],
  );
  const storedById = new Map(stored.map((project) => [project.id, project]));
  const storedByPath = new Map<string, Project>();
  const byStoredId = new Map<string, ProjectionProjectRecord>();
  const storedForAf = new Map<string, { project: Project; priority: number }>();
  for (const project of stored) {
    const path = canonicalPath(project.path);
    storedByPath.set(path, project);
    const exact = byId.get(project.id);
    const linkedId = links.get(project.id);
    const af = linkedId ? byId.get(linkedId) : (exact ?? byPath.get(path));
    if (!af) continue;
    byStoredId.set(project.id, af);
    const priority = exact ? 3 : linkedId ? 2 : 1;
    if (priority > (storedForAf.get(af.id)?.priority ?? 0)) {
      storedForAf.set(af.id, { project, priority });
    }
  }

  const find = (id: string) => byId.get(id) ?? byStoredId.get(id) ?? byPath.get(canonicalPath(id));
  const publicId = (id: string): string => links.get(id) ?? byStoredId.get(id)?.id ?? id;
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

  const persistLinks = (resolveAfId: (storedId: string) => string | undefined) => {
    const missing = stored.flatMap(({ id }) => {
      if (links.has(id)) return [];
      const afProjectId = resolveAfId(id);
      return afProjectId && afProjectId !== id ? [{ storedProjectId: id, afProjectId }] : [];
    });
    if (missing.length === 0) return;
    appDb.transaction((tx) => {
      for (const binding of missing) {
        tx.insert(afProjectBindings).values(binding).onConflictDoNothing().run();
      }
    });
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
      persistLinks((id) => byStoredId.get(id)?.id);
    },
    migrateLegacyLinks() {
      if (!active || !db) return;
      const legacy = db.getLegacyProjectDisplayLinks();
      persistLinks((id) => legacy.get(id));
    },
  };
}
