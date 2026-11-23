import type { InboxDismissFilter, Session } from "@codeden/contracts";
import { ServiceError } from "../services/errors";
import { sessionWorkdir } from "../services/sessions/workdir";
import type { AfAttachLoop } from "./attach-loop";
import { type AfInboxState, computeAfInboxItems, isAfInboxId } from "./inbox";
import {
  type AfInboxOriginInfo,
  type AfLegacyGuardBacking,
  type AfLegacyRouteGuard,
  type AfRunDesired,
  type AfRunStatus,
  canonicalPath,
  createAfLegacyRouteGuard,
} from "./legacy-guard";
import type { AfProgressLoop } from "./progress-loop";
import { isValidWorktreePath, type ProjectionDb, runRequiresWorktree } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

export function createLiveAfLegacyGuard(
  projectionDb: ProjectionDb,
  afInvoker: AfInvokeFn,
  homeDir: string,
  workerIsHosted: (session: Session) => Promise<boolean> = async () => false,
  worktreesReady = () => projectionDb.isInitialized(),
  getAttachLoop: () => AfAttachLoop | undefined = () => undefined,
  inboxState?: AfInboxState,
  getProgressLoop: () => AfProgressLoop | undefined = () => undefined,
): AfLegacyRouteGuard {
  const sessionRun = (session: Session): string | null => {
    const s = session as { af_run?: string | null; afScope?: { run?: string | null } | null };
    return s.af_run ?? s.afScope?.run ?? null;
  };

  const runStatus = (runId: string, session?: Session): AfRunStatus | null => {
    for (const proj of projectionDb.getProjects()) {
      const run = projectionDb.getRun(proj.id, runId);
      if (!run) continue;
      const scope = session?.afScope;
      const attempt = run.row.attempt;
      const hasLiveWorker =
        !!session &&
        sessionRun(session) === runId &&
        !session.archivedAt &&
        (session.status === "idle" ||
          session.status === "running" ||
          session.status === "waiting" ||
          session.status === "interrupted") &&
        (scope?.role === undefined || scope.role === "worker") &&
        (!attempt || (scope?.attempt === attempt.n && scope.task === attempt.task)) &&
        run.desired === "live" &&
        run.row.intent_pending === false &&
        (run.card_state === "WORKING" || run.card_state === "NEEDS_YOU");
      return {
        run: run.run,
        projectId: run.project,
        desired: (run.desired as AfRunDesired) ?? "unknown",
        hasLiveWorker,
        worktree: run.row.worktree ?? null,
      };
    }
    return null;
  };

  const registeredWorktrees = (): readonly string[] | null => {
    if (!worktreesReady() || !projectionDb.isInitialized()) return null;
    const runs = projectionDb.getRuns();
    if (!projectionDb.isInitialized()) return null;
    const list: string[] = [];
    for (const { row } of runs) {
      if (row.worktree != null) {
        if (!isValidWorktreePath(row.worktree)) return null;
        list.push(row.worktree);
      } else if (runRequiresWorktree(row)) {
        return null;
      }
    }
    return list;
  };

  const isAfProject = (projectId: string, projectPath?: string | null): boolean => {
    const projects = projectionDb.getProjects();
    const canonTarget = projectPath ? canonicalPath(projectPath) : null;
    return projects.some(
      (p) => p.id === projectId || (canonTarget !== null && canonicalPath(p.path) === canonTarget),
    );
  };

  const inboxOrigin = (id: string): AfInboxOriginInfo => ({
    afOrigin: isAfInboxId(id),
  });

  const afInboxIdsForFilter = (filter: InboxDismissFilter): readonly string[] => {
    if (!worktreesReady()) return [];
    const items = computeAfInboxItems(projectionDb, filter, {
      state: inboxState,
      attachLoop: getAttachLoop(),
      progressLoop: getProgressLoop(),
    });
    return items
      .filter((item) => !filter.kinds || filter.kinds.includes(item.kind))
      .map((i) => i.id);
  };

  const resolveProjectCwd = (runId: string, session: Session): string => {
    for (const proj of projectionDb.getProjects()) {
      if (projectionDb.getRun(proj.id, runId)) {
        return proj.path;
      }
    }
    return sessionWorkdir(session) || homeDir;
  };

  const abortRun = async (runId: string, session: Session): Promise<boolean> => {
    const cwd = resolveProjectCwd(runId, session);
    const res = await afInvoker({
      argv: ["abort", "--run", runId],
      cwd,
      kind: "write",
      human: true,
    });
    if (res.timedOut) throw new Error(`af abort timed out for run ${runId}`);
    if (res.code !== 0 && res.code !== 4) {
      throw new Error(`af abort failed with code ${res.code}: ${res.stderr || res.stdout}`);
    }
    return res.code === 0;
  };

  const closeRun = async (runId: string, session: Session): Promise<void> => {
    const cwd = resolveProjectCwd(runId, session);
    const res = await afInvoker({
      argv: ["reconcile", "--run", runId, "--end-workers"],
      cwd,
      kind: "write",
      human: true,
    });
    if (res.timedOut) throw new Error(`af reconcile --end-workers timed out for run ${runId}`);
    if (res.code === 4) {
      throw new ServiceError(
        409,
        "af_cleanup_pending",
        "Cannot archive while af cleanup is pending",
      );
    }
    if (res.code !== 0) {
      throw new Error(
        `af reconcile --end-workers failed with code ${res.code}: ${res.stderr || res.stdout}`,
      );
    }
  };

  const backing: AfLegacyGuardBacking = {
    sessionRun,
    runStatus,
    registeredWorktrees,
    isAfProject,
    inboxOrigin,
    afInboxIdsForFilter,
    abortRun,
    closeRun,
    workerIsHosted,
  };

  return createAfLegacyRouteGuard(backing);
}
