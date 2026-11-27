import {
  HomeProjectRequest,
  type HomeProjectResponse,
  ListConflictsQuery,
  ListNoticesQuery,
  ResolveConflictRequest,
  RoleMessageRequest,
  type RoleMessageResponse,
  type RoleSessionResponse,
  StartFreshRoleRequest,
  type StartFreshRoleResponse,
} from "@codeden/contracts";
import { Hono } from "hono";
import type { ProjectionDb } from "../af/projection-db";
import type { AppServices } from "../services/container";
import { notFound, ServiceError } from "../services/errors";
import { afProjectView, type PrepareProjectGit } from "../services/projects/af-projects";
import { jsonBody, queryOf } from "./validate";

export interface OrchestrationRouteDeps {
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  prepareProjectGit?: PrepareProjectGit;
  refreshProjection?: () => Promise<void>;
}

/**
 * `/api/orchestration`: the orchestrator and PM chats (§8.1) and their "Start fresh", notices,
 * digests. Messages go through the same path as wakes, so every one carries a fresh status digest.
 */
export function orchestrationRoutes(s: AppServices, deps?: OrchestrationRouteDeps) {
  const o = s.orchestration;
  const getProjectionDb = () =>
    deps && "projectionDb" in deps
      ? typeof deps.projectionDb === "function"
        ? deps.projectionDb()
        : deps.projectionDb
      : s.projectionDb;
  const view = () =>
    afProjectView(s.projects.list({ includeArchived: true }), getProjectionDb(), s.db, s.store);
  const findProject = (projectId: string) => {
    const v = view();
    const af = v.projected(projectId);
    if (af) {
      const stored = v.storageProject(projectId) ?? v.storageProject(af.id);
      return { af, stored };
    }
    try {
      return { af: undefined, stored: s.projects.get(projectId) };
    } catch (err) {
      if (!(err instanceof ServiceError && err.status === 404)) throw err;
      return { af: undefined, stored: undefined };
    }
  };
  const resolveProject = async (projectId: string) => {
    let found = findProject(projectId);
    if (!found.af && !found.stored && deps?.refreshProjection) {
      await deps.refreshProjection();
      found = findProject(projectId);
    }
    if (!found.af && !found.stored) {
      throw notFound(`No project ${projectId}`, "project_not_found");
    }
    return found;
  };
  const materializeProjectId = async (projectId: string): Promise<string> => {
    const { af, stored } = await resolveProject(projectId);
    if (stored) return stored.id;
    if (!af) throw notFound(`No project ${projectId}`, "project_not_found");
    const git = await deps?.prepareProjectGit?.(af);
    const { project, materialize } = view().projectForStorage(af.id, git);
    if (materialize) {
      s.store.append([{ type: "project.created", sessionId: null, payload: { project } }]);
    }
    return project.id;
  };
  // "Start fresh" (§8.1): the person's action only; no MCP tool reaches it.
  const startFresh = async (
    role: "orchestrator" | "pm",
    projectId: string | null,
    sessionId: string,
  ): Promise<StartFreshRoleResponse> => {
    const { session, archived } = await o.roles.startFresh(role, projectId, sessionId);
    return { session, archivedSessionId: archived.id };
  };
  return new Hono()
    .get("/orchestrator", (c) =>
      c.json<RoleSessionResponse>({ session: o.roles.find("orchestrator", null) ?? null }),
    )
    .post("/orchestrator", async (c) =>
      c.json<RoleSessionResponse>({ session: await o.roles.ensure("orchestrator", null) }),
    )
    .post("/orchestrator/messages", jsonBody(RoleMessageRequest), async (c) => {
      const { input, whenBusy, targetProjectId, requestId } = c.req.valid("json");
      if (targetProjectId) {
        const { workCard } = await o.sendDirectUserProjectRequest(targetProjectId, input, {
          whenBusy,
          requestId,
        });
        const body: RoleMessageResponse = {
          sessionId: workCard.sessionId,
          status: workCard.status,
          workCard,
        };
        return c.json(body);
      }
      const body: RoleMessageResponse = await o.sendToRole("orchestrator", null, input, whenBusy);
      return c.json(body);
    })
    .post("/home/project-request", jsonBody(HomeProjectRequest), async (c) => {
      const { projectId, input, whenBusy, requestId } = c.req.valid("json");
      const body: HomeProjectResponse = await o.sendDirectUserProjectRequest(projectId, input, {
        whenBusy,
        requestId,
      });
      return c.json(body);
    })
    .post("/orchestrator/start-fresh", jsonBody(StartFreshRoleRequest), async (c) =>
      c.json(await startFresh("orchestrator", null, c.req.valid("json").sessionId)),
    )
    .get("/projects/:projectId/pm", async (c) => {
      const projectId = c.req.param("projectId");
      const { af, stored } = await resolveProject(projectId);
      const resolvedId = stored?.id ?? af?.id ?? projectId;
      const session = o.roles.find("pm", resolvedId);
      return c.json<RoleSessionResponse>({
        session: session ? view().publicSession(session) : null,
      });
    })
    .post("/projects/:projectId/pm", async (c) => {
      const resolvedId = await materializeProjectId(c.req.param("projectId"));
      const session = await o.roles.ensure("pm", resolvedId);
      return c.json<RoleSessionResponse>({ session: view().publicSession(session) });
    })
    .post("/projects/:projectId/pm/messages", jsonBody(RoleMessageRequest), async (c) => {
      const resolvedId = await materializeProjectId(c.req.param("projectId"));
      const { input, whenBusy } = c.req.valid("json");
      const body: RoleMessageResponse = await o.sendToRole("pm", resolvedId, input, whenBusy);
      return c.json(body);
    })
    .post("/projects/:projectId/pm/start-fresh", jsonBody(StartFreshRoleRequest), async (c) => {
      const resolvedId = await materializeProjectId(c.req.param("projectId"));
      const result = await startFresh("pm", resolvedId, c.req.valid("json").sessionId);
      return c.json({ ...result, session: view().publicSession(result.session) });
    })
    .get("/projects/:projectId/status", (c) => c.json(o.projectStatus(c.req.param("projectId"))))
    .get("/overview", (c) => c.json(o.overview()))
    .get("/roles", (c) => c.json(o.roles.refs()))
    .get("/notices", queryOf(ListNoticesQuery), (c) =>
      c.json(o.notices.list(c.req.valid("query"))),
    );
}

/** `/api/conflicts`: persisted conflicts (§8.4) and their wait/skip/join/force resolution. */
export function conflictRoutes(s: AppServices) {
  const conflicts = s.orchestration.conflicts;
  return new Hono()
    .get("/", queryOf(ListConflictsQuery), (c) => c.json(conflicts.list(c.req.valid("query"))))
    .get("/:id", (c) => c.json(conflicts.get(c.req.param("id"))))
    .post("/:id/resolve", jsonBody(ResolveConflictRequest), async (c) =>
      c.json(await conflicts.resolve(c.req.param("id"), c.req.valid("json"))),
    );
}
