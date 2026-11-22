import { basename } from "node:path";
import {
  ArchivedSessionsQuery,
  CreateProjectRequest,
  checksOf,
  Project,
  type ProjectChecksResponse,
  ProjectCommandsQuery,
  ReorderProjectsRequest,
  type SessionFileList,
  type SlashCommandList,
  UpdateProjectRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import {
  type AfLegacyRouteGuard,
  canonicalPath,
  DEFAULT_AF_LEGACY_GUARD,
} from "../af/legacy-guard";
import type { ProjectionDb } from "../af/projection-db";
import { isAfdeskFeatureEnabled } from "../afdesk-flags";
import type { AppServices } from "../services/container";
import { listFolderFiles } from "../services/files/session-files";
import { readProjectConfig } from "../services/projects/project-config";
import { slugify } from "../services/projects/project-service";
import { archivedSessionsPage } from "../services/sessions/archived";
import { featureDisabledResponse } from "./feature-guard";
import { jsonBody, queryOf } from "./validate";

export function mergeProjectsWithAf(
  storedProjects: Project[],
  projectionDbInput: ProjectionDb | (() => ProjectionDb | null | undefined) | null | undefined,
): Project[] {
  const projectionDb =
    typeof projectionDbInput === "function" ? projectionDbInput() : projectionDbInput;
  if (!projectionDb) return storedProjects;
  const afProjects = projectionDb.getProjects();
  if (afProjects.length === 0) return storedProjects;
  const storedByPath = new Map<string, Project>();
  const storedById = new Map<string, Project>();
  for (const p of storedProjects) {
    storedByPath.set(canonicalPath(p.path), p);
    storedById.set(p.id, p);
  }

  const merged: Project[] = [];
  const now = new Date().toISOString();

  for (const afProj of afProjects) {
    const canonAfPath = canonicalPath(afProj.path);
    const existing = storedByPath.get(canonAfPath) ?? storedById.get(afProj.id);
    if (existing) {
      merged.push({
        ...existing,
        id: afProj.id,
        path: afProj.path,
      });
    } else {
      const name = basename(afProj.path) || afProj.id;
      merged.push(
        Project.parse({
          kind: "local",
          id: afProj.id,
          name,
          slug: slugify(name),
          path: afProj.path,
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
        }),
      );
    }
  }

  return merged;
}

/**
 * `/api/projects`: add from a folder or clone, list, reorder, update (and pin), archive, and
 * re-detect the folder's git checkout and GitHub remote (`refresh`, `disconnect-github`).
 * `sessions/archived` pages through the project's archived sessions (the snapshot carries only
 * the recent ones).
 * `commands` and `files` feed the composer's `/` and `@` menus in the New session draft, before
 * the session and its worktree exist: they read the project folder. `checks` lists the project's
 * checks a new session would freeze, for "Keep going until checks pass" (§9 Project checks).
 */
export function projectRoutes(
  s: AppServices,
  guard?: AfLegacyRouteGuard,
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined),
) {
  const afGuard = guard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  return new Hono()
    .get("/", queryOf(z.object({ archived: z.enum(["true", "false"]).optional() })), (c) => {
      const list = s.projects.list({ includeArchived: c.req.valid("query").archived === "true" });
      return c.json(mergeProjectsWithAf(list, projectionDb));
    })
    .post("/", jsonBody(CreateProjectRequest), async (c) =>
      c.json(await s.projects.create(c.req.valid("json")), 201),
    )
    .put("/order", jsonBody(ReorderProjectsRequest), (c) =>
      c.json({ projects: s.projects.reorder(c.req.valid("json").projectIds) }),
    )
    .get("/:id", (c) => {
      const id = c.req.param("id");
      const list = mergeProjectsWithAf(s.projects.list({ includeArchived: true }), projectionDb);
      const found =
        list.find((p) => p.id === id) ??
        list.find((p) => {
          const pdb = typeof projectionDb === "function" ? projectionDb() : projectionDb;
          const afProj = pdb?.getProjects().find((af) => af.id === id);
          return Boolean(afProj && canonicalPath(p.path) === canonicalPath(afProj.path));
        });
      if (found) return c.json(found);
      return c.json(s.projects.get(id));
    })
    .patch("/:id", jsonBody(UpdateProjectRequest), async (c) => {
      const patch = c.req.valid("json");
      if (patch.execution) {
        if (
          patch.execution.backend === "docker" &&
          !isAfdeskFeatureEnabled(s.flags, "dockerBackend")
        ) {
          return featureDisabledResponse(c, "dockerBackend", 409);
        }
        await s.sandboxes.assertUsable(s.projects.get(c.req.param("id")), patch.execution.backend);
      }
      return c.json(s.projects.update(c.req.param("id"), patch));
    })
    .get("/:id/commands", queryOf(ProjectCommandsQuery), (c) =>
      c.json<SlashCommandList>(
        s.agentConfig.projectSlashCommands(c.req.param("id"), c.req.valid("query").provider),
      ),
    )
    .get("/:id/sessions/archived", queryOf(ArchivedSessionsQuery), (c) => {
      const paramId = c.req.param("id");
      const project = s.projects.get(paramId);
      const canonPath = canonicalPath(project.path);
      const sqliteProj = s.projects
        .list({ includeArchived: true })
        .find((p) => p.id === paramId || canonicalPath(p.path) === canonPath);
      const queryId = sqliteProj?.id ?? project.id;
      return c.json(archivedSessionsPage(s.db, queryId, c.req.valid("query")));
    })
    .get("/:id/files", (c) =>
      c.json<SessionFileList>(
        listFolderFiles(s.projects.get(c.req.param("id")).path, s.paths.home),
      ),
    )
    .get("/:id/checks", (c) =>
      c.json<ProjectChecksResponse>({
        checks: checksOf(readProjectConfig(s.projects.get(c.req.param("id")).path)),
      }),
    )
    .post("/:id/refresh", async (c) => c.json(await s.redetector.refresh(c.req.param("id"))))
    .post("/:id/disconnect-github", async (c) =>
      c.json(await s.projects.disconnectGithub(c.req.param("id"))),
    )
    .delete("/:id", (c) => {
      const id = c.req.param("id");
      let projectPath: string | null = null;
      try {
        projectPath = s.projects.get(id).path;
      } catch {
        projectPath = null;
      }
      afGuard.assertProjectDeleteAllowed(id, projectPath);
      s.projects.archive(id);
      return c.json({ ok: true as const });
    });
}
