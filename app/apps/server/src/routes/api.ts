import {
  type ActivitySummary,
  type AfHoldState,
  type AfState,
  CODEDEN_VERSION,
  type HealthResponse,
  type Session,
  SessionSnapshotQuery,
  type SettingsPatch,
  type Snapshot,
  summarizeActivity,
} from "@codeden/contracts";
import { inArray } from "drizzle-orm";
import { Hono } from "hono";
import type { createContainmentReader } from "../af/containment";
import { type AfInboxState, getMergedInboxCounts, listMergedInbox } from "../af/inbox";
import { af } from "../af/invoke";
import {
  type AfLegacyRouteGuard,
  canonicalPath,
  DEFAULT_AF_LEGACY_GUARD,
} from "../af/legacy-guard";
import type { ProjectionDb, ProjectionProjectRecord } from "../af/projection-db";
import type { AfCall, AfInvokeFn, AfInvokerLike } from "../af/routes-table";
import { isAfdeskFeatureEnabled } from "../afdesk-flags";
import { rowToAutomation } from "../db/rows";
import { automations, sessions } from "../db/schema";
import type { InboxSnapshot } from "../realtime/hub";
import type { AppServices } from "../services/container";
import { badRequest } from "../services/errors";
import { afProjectView, type PrepareProjectGit } from "../services/projects/af-projects";
import { archivedSessionCounts, snapshotSessions } from "../services/sessions/archived";
import { sessionSnapshot } from "../services/sessions/snapshot";
import { type AfRouteDeps, afRoutes } from "./af";
import { agentConfigRoutes, sessionAgentConfigRoutes } from "./agent-config";
import { automationRoutes, projectAutomationRoutes } from "./automations";
import { browserRoutes, sessionBrowserRoutes } from "./browser";
import { executionRoutes } from "./execution";
import { factoryRoutes, projectFactoryRoutes } from "./factory";
import { githubRoutes, projectGithubRoutes, prRoutes, sessionGithubRoutes } from "./github";
import { imageRoutes } from "./images";
import { inboxRoutes } from "./inbox";
import { authRoutes, type NetworkRouteContext, networkRoutes } from "./network";
import { conflictRoutes, orchestrationRoutes } from "./orchestration";
import { projectRoutes } from "./projects";
import { remoteImageRoutes } from "./remote-image";
import { searchRoutes } from "./search";
import { sessionFileRoutes } from "./session-files";
import { sessionRoutes } from "./sessions";
import { artifactRoutes, fileRoutes, providerRoutes, secretRoutes, setupRoutes } from "./system";
import { updateRoutes } from "./updates";
import { usageRoutes } from "./usage";
import { errorResponse, queryOf } from "./validate";
import { speechRoutes, voiceRoutes } from "./voice";
import { utilityRoutes, workbenchRoutes } from "./workbench";

export interface ApiContext {
  services: AppServices;
  /** The home runner's connection and every runner (`RunnerHub.status`). */
  runnerStatus: () => Pick<Snapshot, "runner" | "runners">;
  inboxSnapshot?: () => InboxSnapshot;
  afInboxCount?: () => number;
  isInboxReady?: () => boolean;
  startedAt: number;
  /** Stop the server (and optionally the runner) after the response is sent. */
  shutdown: (opts: { stopRunner: boolean }) => void;
  /** Network access (§15.1). */
  network: NetworkRouteContext;
  afGuard?: AfLegacyRouteGuard;
  projectionDb?: ProjectionDb | (() => ProjectionDb | null | undefined);
  inboxState?: AfInboxState;
  projectionStatus?: () => "pending" | "unavailable" | "ready";
  refreshProjectDisplay?: (project?: ProjectionProjectRecord) => void;
  prepareProjectGit?: PrepareProjectGit;
  getContainment?: ReturnType<typeof createContainmentReader>["cached"];
  afInvoker?: AfInvokerLike;
  hostId?: string | (() => string | Promise<string>);
  getMachineStateRoot?: () => string | null | Promise<string | null>;
  onAfterOp?: (op: string) => void;
  testMode?: boolean;
  log?: (message: string) => void;
}

/**
 * HTTP API mounted at `/api`. Routes are chained so `AppType` carries their types for the
 * Hono RPC client used by the web app. Request and response shapes live in
 * `@codeden/contracts` (`api.ts`).
 */
export function createApi(ctx: ApiContext) {
  const s = ctx.services;
  const afGuard = ctx.afGuard ?? s.afLegacyGuard ?? DEFAULT_AF_LEGACY_GUARD;
  const getConfiguredProjectionDb = (): ProjectionDb | null | undefined => {
    if (typeof ctx.projectionDb === "function") return ctx.projectionDb();
    if (ctx.projectionDb !== undefined) return ctx.projectionDb;
    return s.projectionDb;
  };
  const getProjectionDb = (): ProjectionDb | null | undefined =>
    ctx.projectionStatus && ctx.projectionStatus() !== "ready" ? null : getConfiguredProjectionDb();
  const inboxProjectionDb = (): ProjectionDb | null | undefined =>
    ctx.isInboxReady
      ? ctx.isInboxReady()
        ? getConfiguredProjectionDb()
        : null
      : getProjectionDb();
  const projectView = () =>
    afProjectView(s.projects.list({ includeArchived: true }), getProjectionDb(), s.db, s.store);
  let lastSnapshotTime = Number.NEGATIVE_INFINITY;
  const afInvoker = ctx.afInvoker ?? s.afInvoker ?? ((call: AfCall) => af(call));
  const afInvokeFn: AfInvokeFn =
    typeof afInvoker === "function"
      ? afInvoker
      : (call) => (afInvoker as { readonly af: AfInvokeFn }).af(call);
  const getMachineStateRoot = async (): Promise<string | null> => {
    if (ctx.getMachineStateRoot) return ctx.getMachineStateRoot();
    return process.env.AGENT_FLOW_STATE_ROOT?.trim() || null;
  };

  const afDeps: AfRouteDeps = {
    af: afInvokeFn,
    projection: {
      isReady: () =>
        ctx.projectionStatus?.() === "pending"
          ? "pending"
          : Boolean(getProjectionDb()?.isInitialized()),
      getProjects: async () => {
        const pdb = getProjectionDb();
        return pdb?.isInitialized() ? pdb.getProjects() : [];
      },
      getRun: async (project, run) => {
        const pdb = getProjectionDb();
        return pdb?.isInitialized() ? pdb.getRun(project, run) : null;
      },
    },
    resolveProjectPath: async (idOrPath: string) => {
      const view = projectView();
      return view.active ? view.projected(idOrPath)?.path : undefined;
    },
    hostId: ctx.hostId ?? "",
    homeDir: s.paths.home,
    testMode: ctx.testMode ?? process.env.AFDESK_TEST === "1",
    onAfterOp: ctx.onAfterOp,
    log: ctx.log,
  };

  return (
    new Hono()
      .onError((error, c) => errorResponse(error, c, ctx.log))
      .get("/health", (c) => {
        const body: HealthResponse = {
          ok: true,
          name: "codeden",
          version: CODEDEN_VERSION,
          uptimeSec: (Date.now() - ctx.startedAt) / 1000,
        };
        return c.json(body);
      })
      .get("/snapshot", async (c) => {
        const projection = getProjectionDb();
        const showStateRoot =
          projection?.isInitialized() || ctx.projectionStatus?.() === "unavailable";
        const machineStateRoot = showStateRoot ? await getMachineStateRoot() : null;
        lastSnapshotTime = Math.max(lastSnapshotTime + 1, Date.now());
        return c.json(
          buildSnapshot(
            ctx,
            getProjectionDb(),
            new Date(lastSnapshotTime).toISOString(),
            machineStateRoot,
            ctx.getContainment?.(),
            inboxProjectionDb,
          ),
        );
      })
      .get("/activity", (c) => c.json(buildActivity(ctx, inboxProjectionDb)))
      .route("/", afRoutes(afDeps))
      .get("/af/state", async (c) => {
        const machineStateRoot = await getMachineStateRoot();
        return c.json(
          buildAfState(getProjectionDb(), machineStateRoot, ctx.getContainment?.(), ctx.log),
        );
      })
      // A session's transcript: whole, or its latest root turns a page at a time (`?turns=`).
      .get("/sessions/:id/snapshot", queryOf(SessionSnapshotQuery), (c) => {
        const snapshot = sessionSnapshot(s, c.req.param("id"), c.req.valid("query"));
        return c.json({ ...snapshot, session: projectView().publicSession(snapshot.session) });
      })
      .route(
        "/projects",
        projectRoutes(
          s,
          afGuard,
          getProjectionDb,
          ctx.refreshProjectDisplay,
          ctx.prepareProjectGit,
        ),
      )
      .route("/execution", executionRoutes(s))
      .route("/projects", projectGithubRoutes(s))
      .route("/projects", projectFactoryRoutes(s))
      .route("/factory", factoryRoutes(s))
      .route("/prs", prRoutes(s))
      .route("/github", githubRoutes(s))
      .route("/sessions", sessionGithubRoutes(s))
      .route("/sessions", sessionRoutes(s, ctx.network.token, afGuard, ctx.prepareProjectGit))
      .route("/sessions", workbenchRoutes(s, afGuard))
      .route("/sessions", sessionBrowserRoutes(s))
      .route("/browser", browserRoutes(s))
      .route("/images", imageRoutes(s))
      .route("/agent-config", agentConfigRoutes(s))
      .route("/voice", voiceRoutes(s))
      .route("/", speechRoutes(s))
      .route("/sessions", sessionAgentConfigRoutes(s))
      .route("/sessions", sessionFileRoutes(s))
      .route("/utility", utilityRoutes(s))
      .route(
        "/inbox",
        inboxRoutes(s, afGuard, {
          projectionDb: () => inboxProjectionDb() ?? undefined,
          computeOptions: { state: ctx.inboxState },
        }),
      )
      .route("/orchestration", orchestrationRoutes(s))
      .route("/conflicts", conflictRoutes(s))
      .route("/automations", automationRoutes(s))
      .route("/projects", projectAutomationRoutes(s))
      .route("/usage", usageRoutes(s))
      .route("/search", searchRoutes(s))
      .route("/setup", setupRoutes(s))
      .route("/providers", providerRoutes(s))
      .route("/updates", updateRoutes(s))
      .route("/artifacts", artifactRoutes(s))
      .route("/remote-image", remoteImageRoutes())
      .route("/secrets", secretRoutes(s))
      .route("/network", networkRoutes({ ...ctx.network, flags: s.flags }))
      .route("/auth", authRoutes({ ...ctx.network, flags: s.flags }))
      .route("/", fileRoutes(s))
      .get("/settings", (c) => c.json(s.settings.get()))
      .patch("/settings", async (c) => {
        const patch = (await c.req.json().catch(() => undefined)) as SettingsPatch | undefined;
        if (!patch || typeof patch !== "object" || Array.isArray(patch)) {
          throw badRequest("Expected a JSON object");
        }
        let settings: ReturnType<typeof s.settings.update>;
        try {
          settings = s.settings.update(patch);
        } catch (error) {
          return c.json({ error: { code: "invalid_settings", message: String(error) } }, 400);
        }
        s.store.append([{ type: "settings.updated", sessionId: null, payload: { settings } }]);
        if (patch.imageGeneration) s.images.invalidate();
        return c.json(settings);
      })
      .post("/shutdown", async (c) => {
        const body = (await c.req.json().catch(() => ({}))) as { stopRunner?: boolean };
        ctx.shutdown({ stopRunner: body.stopRunner === true });
        return c.json({ ok: true as const });
      })
  );
}

export type ApiRoutes = ReturnType<typeof createApi>;

function buildAfState(
  projectionDb: ProjectionDb | null | undefined,
  machineStateRoot: string | null,
  containment: string | undefined,
  log?: ApiContext["log"],
): AfState {
  if (!projectionDb?.isInitialized()) {
    return {
      state_root: null,
      host_state_root: machineStateRoot,
      state_root_mismatch: false,
      state_root_warning: null,
      hold: null,
      projects: [],
      cards: [],
      runs: [],
    };
  }
  const dump = projectionDb.dumpSnapshot();
  const globalMetaRaw = projectionDb.getMeta("global_json");
  let globalHold: AfHoldState | null = null;
  if (globalMetaRaw) {
    try {
      const parsed = JSON.parse(globalMetaRaw);
      globalHold = parsed?.hold ?? null;
    } catch (err) {
      log?.(`Failed to parse global_json: ${err instanceof Error ? err.message : String(err)}`);
    }
  }
  const stateRootFromMeta = projectionDb.getMeta("state_root") || null;
  const canonMachineRoot = machineStateRoot ? canonicalPath(machineStateRoot) : null;

  let anyProjectMismatch = false;
  const projects = dump.projects.map((p) => {
    const boardMeta = projectionDb.getBoardMeta(p.id);
    const hold = boardMeta?.control?.hold ?? null;
    const scope =
      boardMeta?.scope || containment !== undefined
        ? {
            grade: boardMeta?.scope?.grade,
            containment,
            root: boardMeta?.scope?.root ?? null,
          }
        : null;
    const projectStateRoot = boardMeta?.project?.state_root;
    const projectMismatch = Boolean(
      canonMachineRoot && projectStateRoot && canonicalPath(projectStateRoot) !== canonMachineRoot,
    );
    if (projectMismatch) {
      anyProjectMismatch = true;
    }
    const cards = dump.cards
      .filter((c) => c.project === p.id)
      .map((c) => {
        const req = c.request_id
          ? boardMeta?.requests?.find((r) => (r.request_id ?? r.id) === c.request_id)
          : undefined;
        return {
          ...c,
          cleanup: req?.cleanup ?? undefined,
          refused: req?.refused,
        };
      });
    const runs = dump.runs.filter((r) => r.project === p.id).map((r) => r.row);
    return {
      id: p.id,
      path: p.path,
      kit: p.kit,
      cards,
      runs,
      hold,
      scope,
      state_root: projectStateRoot ?? stateRootFromMeta ?? undefined,
      state_root_mismatch: projectMismatch,
    };
  });

  let mismatchedPath: string | null = null;
  const globalMismatch = Boolean(
    canonMachineRoot && stateRootFromMeta && canonicalPath(stateRootFromMeta) !== canonMachineRoot,
  );
  if (globalMismatch) {
    mismatchedPath = stateRootFromMeta;
  } else if (anyProjectMismatch) {
    const projMismatch = dump.projects.find((p) => {
      const bm = projectionDb.getBoardMeta(p.id);
      const sr = bm?.project?.state_root;
      return canonMachineRoot && sr && canonicalPath(sr) !== canonMachineRoot;
    });
    if (projMismatch) {
      const bm = projectionDb.getBoardMeta(projMismatch.id);
      mismatchedPath = bm?.project?.state_root ?? stateRootFromMeta;
    }
  }
  const stateRootMismatch = globalMismatch || anyProjectMismatch;
  const stateRootWarning = stateRootMismatch
    ? `Host state root (${machineStateRoot}) differs from af state root (${mismatchedPath ?? stateRootFromMeta}). Run \`af doctor\` to resolve.`
    : null;

  const allCards = dump.cards.map((c) => {
    const boardMeta = projectionDb.getBoardMeta(c.project);
    const req = c.request_id
      ? boardMeta?.requests?.find((r) => (r.request_id ?? r.id) === c.request_id)
      : undefined;
    return {
      ...c,
      cleanup: req?.cleanup ?? undefined,
      refused: req?.refused,
    };
  });
  const allRuns = dump.runs.map((r) => ({ ...r.row, project: r.project }));

  return {
    state_root: stateRootFromMeta,
    host_state_root: machineStateRoot,
    state_root_mismatch: stateRootMismatch,
    state_root_warning: stateRootWarning,
    hold: globalHold,
    projects,
    cards: allCards,
    runs: allRuns,
  };
}

function buildSnapshot(
  ctx: ApiContext,
  projectionDb: ProjectionDb | null | undefined,
  generatedAt: string,
  machineStateRoot: string | null,
  containment: string | undefined,
  inboxProjectionDb: () => ProjectionDb | null | undefined,
): Snapshot {
  const s = ctx.services;
  // Read the head first: anything appended later arrives through the WebSocket.
  const seq = s.store.headSeq();
  const liveInbox = ctx.inboxSnapshot?.();
  const projects = afProjectView(
    s.projects.list({ includeArchived: true }),
    projectionDb,
    s.db,
    s.store,
  );
  const mappedArchivedCounts: Record<string, number> = {};
  for (const [id, count] of Object.entries(archivedSessionCounts(s.db))) {
    const projectId = projects.publicId(id);
    mappedArchivedCounts[projectId] = (mappedArchivedCounts[projectId] ?? 0) + count;
  }
  return {
    seq,
    serverVersion: CODEDEN_VERSION,
    generatedAt,
    settings: s.settings.get(),
    projects: projects.active ? projects.list() : s.projects.list(),
    sessions: snapshotSessions(s.db).map(projects.publicSession),
    archivedSessionCounts: mappedArchivedCounts,
    inbox:
      liveInbox?.items ??
      listMergedInbox(s, { status: "open" }, inboxProjectionDb, {
        state: ctx.inboxState,
        attachLoop: s.afRuntime?.attachLoop,
      }),
    ...(liveInbox?.afInboxVersion ? { afInboxVersion: liveInbox.afInboxVersion } : {}),
    automations: isAfdeskFeatureEnabled(s.flags, "automations")
      ? s.db.select().from(automations).all().map(rowToAutomation)
      : [],
    scheduled: isAfdeskFeatureEnabled(s.flags, "automations")
      ? s.orchestration.automation.listScheduledRuns(null, 20)
      : [],
    roleSessions: s.orchestration.roles.refs(),
    af:
      projects.active || machineStateRoot !== null
        ? buildAfState(projectionDb, machineStateRoot, containment, ctx.log)
        : undefined,
    ...ctx.runnerStatus(),
  };
}

/** Running and waiting sessions and open inbox items, for the desktop tray and badge (§17). */
function buildActivity(
  ctx: ApiContext,
  inboxProjectionDb: () => ProjectionDb | null | undefined,
): ActivitySummary {
  const s = ctx.services;
  const active = s.db
    .select({ status: sessions.status })
    .from(sessions)
    .where(inArray(sessions.status, ["starting", "running", "waiting"]))
    .all() as Array<{ status: Session["status"] }>;
  if (ctx.afInboxCount) {
    return { ...summarizeActivity(active, []), inbox: s.inbox.countOpen() + ctx.afInboxCount() };
  }
  const mergedCounts = getMergedInboxCounts(s, inboxProjectionDb, {
    state: ctx.inboxState,
    attachLoop: s.afRuntime?.attachLoop,
  });
  const open = Array.from({ length: mergedCounts.open }, () => ({
    status: "open" as const,
  }));
  return summarizeActivity(active, open);
}
