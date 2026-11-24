import {
  ArchivedSessionsQuery,
  CloneProjectRequest,
  CreateProjectRequest,
  checksOf,
  type ProjectChecksResponse,
  ProjectCommandsQuery,
  ReorderProjectsRequest,
  type SessionFileList,
  type SlashCommandList,
  UpdateProjectRequest,
} from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import { type AfLegacyRouteGuard, DEFAULT_AF_LEGACY_GUARD } from "../af/legacy-guard";
import type { ProjectionDb, ProjectionProjectRecord } from "../af/projection-db";
import { isAfdeskFeatureEnabled } from "../afdesk-flags";
import type { AppServices } from "../services/container";
import { notFound } from "../services/errors";
import { listFolderFiles } from "../services/files/session-files";
import { afProjectView, type PrepareProjectGit } from "../services/projects/af-projects";
import { readProjectConfigAsync } from "../services/projects/project-config";
import { archivedSessionsPage } from "../services/sessions/archived";
import { featureDisabledResponse } from "./feature-guard";
import { jsonBody, queryOf } from "./validate";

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
  refreshProjectDisplay?: (project?: ProjectionProjectRecord) => void,
  prepareProjectGit?: PrepareProjectGit,
) {
  const afGuard = guard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  const view = () =>
    afProjectView(
      s.projects.list({ includeArchived: true }),
      typeof projectionDb === "function" ? projectionDb() : projectionDb,
      s.db,
      s.store,
    );
  return new Hono()
    .get("/", queryOf(z.object({ archived: z.enum(["true", "false"]).optional() })), (c) => {
      refreshProjectDisplay?.();
      const projects = view();
      const list = projects.active
        ? projects.list()
        : s.projects.list({ includeArchived: c.req.valid("query").archived === "true" });
      return c.json(list);
    })
    .post("/", jsonBody(CreateProjectRequest), async (c) => {
      const created = await s.projects.create(c.req.valid("json"));
      view().saveLinks();
      const current = view();
      const project =
        current.active && current.projected(created.project.path)
          ? (current.get(created.project.path) ?? created.project)
          : created.project;
      return c.json({ ...created, project }, 201);
    })
    .post("/clone", jsonBody(CloneProjectRequest), async (c) =>
      c.json({ path: await s.projects.clone(c.req.valid("json"), { reuseExisting: true }) }, 201),
    )
    .put("/order", jsonBody(ReorderProjectsRequest), (c) =>
      c.json({ projects: s.projects.reorder(c.req.valid("json").projectIds) }),
    )
    .get("/:id", (c) => {
      const id = c.req.param("id");
      const projects = view();
      const projected = projects.projected(id);
      if (projected) refreshProjectDisplay?.(projected);
      return c.json(projects.get(id) ?? s.projects.get(id));
    })
    .patch("/:id", jsonBody(UpdateProjectRequest), async (c) => {
      const patch = c.req.valid("json");
      if (
        patch.execution?.backend === "docker" &&
        !isAfdeskFeatureEnabled(s.flags, "dockerBackend")
      ) {
        return featureDisabledResponse(c, "dockerBackend", 409);
      }
      const id = c.req.param("id");
      const projects = view();
      const af = projects.projected(id);
      const stored = projects.storageProject(id) ?? (af && projects.storageProject(af.id));
      const projectToMaterialize = stored ? undefined : af;
      const git = projectToMaterialize
        ? await prepareProjectGit?.(projectToMaterialize)
        : undefined;
      const projectForUpdate = () => {
        const current = view();
        if (projectToMaterialize) {
          return current.projectForStorage(projectToMaterialize.id, git).project;
        }
        const existing =
          current.storageProject(af?.id ?? id) ?? (stored && current.storageProject(stored.id));
        if (!existing) throw notFound(`No project ${id}`, "project_not_found");
        const projected = current.projected(existing.id);
        return projected ? { ...existing, path: projected.path } : existing;
      };
      if (patch.execution) {
        await s.sandboxes.assertUsable(projectForUpdate(), patch.execution.backend);
      }
      const updated = s.projects.update(projectForUpdate(), patch);
      return c.json(view().get(af?.id ?? id) ?? updated);
    })
    .get("/:id/commands", queryOf(ProjectCommandsQuery), (c) =>
      c.json<SlashCommandList>(
        s.agentConfig.projectSlashCommands(c.req.param("id"), c.req.valid("query").provider),
      ),
    )
    .get("/:id/sessions/archived", queryOf(ArchivedSessionsQuery), (c) => {
      const id = c.req.param("id");
      const projects = view();
      s.projects.get(id);
      const page = archivedSessionsPage(s.db, projects.storageIds(id), c.req.valid("query"));
      return c.json({ ...page, sessions: page.sessions.map(projects.publicSession) });
    })
    .get("/:id/files", (c) =>
      c.json<SessionFileList>(
        listFolderFiles(s.projects.get(c.req.param("id")).path, s.paths.home),
      ),
    )
    .get("/:id/checks", async (c) =>
      c.json<ProjectChecksResponse>({
        checks: checksOf(await readProjectConfigAsync(s.projects.get(c.req.param("id")).path)),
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
