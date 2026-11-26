import { existsSync, realpathSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import type { InboxDismissFilter, Session, StartSessionRequest } from "@codeden/contracts";
import { badRequest, conflict, ServiceError } from "../services/errors";

export type AfRunDesired = "live" | "paused" | "held" | "aborted" | "done" | "unknown";

export interface AfRunStatus {
  run: string;
  projectId?: string | null;
  desired: AfRunDesired;
  hasLiveWorker?: boolean;
  worktree?: string | null;
}

export interface AfInboxOriginInfo {
  afOrigin: boolean;
  hint?: string;
}

export interface AfLegacyGuardBacking {
  sessionRun?(session: Session): string | null | undefined;
  runStatus?(runId: string, session?: Session): AfRunStatus | null | undefined;
  registeredWorktrees?(): readonly string[] | null;
  isAfProject?(projectId: string, projectPath?: string | null): boolean;
  inboxOrigin?(id: string): AfInboxOriginInfo | null | undefined;
  afInboxIdsForFilter?(filter: InboxDismissFilter): readonly string[];
  workerIsHosted?(session: Session): Promise<boolean>;
  abortRun?(runId: string, session: Session): Promise<boolean> | boolean;
  closeRun?(runId: string, session: Session): Promise<void> | void;
}

export type AfGuardedSessionAction =
  | "fork"
  | "handoff"
  | "review"
  | "promote"
  | "restore"
  | "commit"
  | "push";

export interface AfLegacyRouteGuard {
  sessionRun(session: Session): string | null;
  runStatus(runId: string, session?: Session): AfRunStatus | null;
  isAfWorktreePath(targetPath: string): boolean;
  assertCreateSessionAllowed(req: StartSessionRequest, projectPath: string | null): void;
  assertTerminalOpenAllowed(cwd: string | null): void;
  assertNotAfSession(session: Session, action: AfGuardedSessionAction): void;
  assertAfSessionLive(session: Session, action: "messages" | "steer" | "compact"): void;
  assertAfSendNowAllowed(session: Session): Promise<void>;
  canAutoDeliverQueue(session: Session): Promise<boolean>;
  assertAfArchiveAllowed(session: Session): string | null;
  abortRun(runId: string, session: Session): Promise<boolean>;
  closeRun(runId: string, session: Session): Promise<void>;
  assertInboxActionAllowed(id: string, action: "resolve" | "retry"): void;
  partitionInboxIds(ids: readonly string[]): { nonAfIds: string[]; skippedAfIds: string[] };
  afInboxIdsForFilter(filter: InboxDismissFilter): string[];
  assertProjectDeleteAllowed(projectId: string, projectPath?: string | null): void;
}

type SessionWithAfRun = Session & { af_run?: string | null };

const ACTIVE_TURN_STATUSES = new Set<string>(["running", "waiting"]);
const ENDED_DESIRED = new Set<AfRunDesired>(["done", "aborted"]);
const SLASH_COMMAND_NAME = /^[A-Za-z0-9][A-Za-z0-9:_-]*$/;
const FILESYSTEM_ROOT_SEGMENTS = new Set([
  "tmp",
  "var",
  "etc",
  "usr",
  "home",
  "Users",
  "opt",
  "bin",
  "dev",
  "private",
  "Volumes",
  "Library",
  "root",
]);

export function isPureSlashCommand(text: string): boolean {
  const trimmed = text.trim();
  if (!trimmed.startsWith("/") || /[\r\n]/.test(trimmed)) return false;
  const spaceIdx = trimmed.search(/\s/);
  const token = spaceIdx === -1 ? trimmed : trimmed.slice(0, spaceIdx);
  const name = token.slice(1);
  return SLASH_COMMAND_NAME.test(name) && !FILESYSTEM_ROOT_SEGMENTS.has(name);
}

export function isSessionTurnActive(
  session: Pick<Session, "status">,
  isDelivering: boolean,
): boolean {
  return isDelivering || ACTIVE_TURN_STATUSES.has(session.status);
}

export function canonicalPath(target: string): string {
  const resolved = resolve(target);
  const tail: string[] = [];
  let current = resolved;
  while (!existsSync(current)) {
    const parent = dirname(current);
    if (parent === current) break;
    tail.unshift(basename(current));
    current = parent;
  }
  let realBase = current;
  try {
    realBase = realpathSync.native(current);
  } catch {
    realBase = current;
  }
  const joined = tail.length > 0 ? join(realBase, ...tail) : realBase;
  return process.platform === "win32" ? joined.toLowerCase() : joined;
}

export function isPathInside(root: string, candidate: string): boolean {
  if (!root.trim() || !candidate.trim()) return false;
  const rel = relative(canonicalPath(root), canonicalPath(candidate));
  return (
    rel === "" ||
    (rel !== ".." && !rel.startsWith(`..${sep}`) && !rel.startsWith("../") && !isAbsolute(rel))
  );
}

function normalizeRunId(raw: string | null | undefined): string | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

export function createAfLegacyRouteGuard(backing: AfLegacyGuardBacking = {}): AfLegacyRouteGuard {
  const sessionRun = (session: Session): string | null =>
    normalizeRunId(backing.sessionRun?.(session)) ??
    normalizeRunId((session as SessionWithAfRun).af_run);

  const runStatus = (runId: string, session?: Session): AfRunStatus | null =>
    backing.runStatus?.(runId, session) ?? null;

  const registeredWorktrees = (): readonly string[] => {
    if (!backing.registeredWorktrees) return [];
    try {
      const worktrees = backing.registeredWorktrees();
      if (worktrees?.every((path) => typeof path === "string")) return worktrees;
    } catch (error) {
      throw new ServiceError(503, "projection_unavailable", "Cannot read af worktrees", {
        cause: error,
      });
    }
    throw new ServiceError(503, "projection_unavailable", "af worktree projection is unavailable");
  };

  const containsWorktreePath = (worktrees: readonly string[], targetPath: string): boolean => {
    return worktrees.some((wt) => wt.trim().length > 0 && isPathInside(wt, targetPath));
  };

  const isAfWorktreePath = (targetPath: string): boolean =>
    containsWorktreePath(registeredWorktrees(), targetPath);

  const assertAfRunLive = (session: Session, action: string): AfRunStatus | null => {
    const runId = sessionRun(session);
    if (!runId) return null;
    const status = runStatus(runId, session);
    if (status?.desired !== "live") {
      throw conflict(
        `Cannot ${action} af session while run desired state is ${status?.desired ?? "unknown"}`,
        "af_run_not_live",
      );
    }
    return status;
  };

  const hasLiveWorker = async (runId: string, session: Session): Promise<boolean> => {
    const eligible = () => {
      const status = runStatus(runId, session);
      return status?.desired === "live" && status.hasLiveWorker === true;
    };
    if (!eligible()) return false;
    if (!backing.workerIsHosted) return true;
    return (await backing.workerIsHosted(session)) && eligible();
  };

  return Object.freeze({
    sessionRun,
    runStatus,
    isAfWorktreePath,
    assertCreateSessionAllowed(req: StartSessionRequest, projectPath: string | null): void {
      const candidates: string[] = [];
      if (req.workspace?.path?.trim()) {
        candidates.push(
          projectPath ? resolve(projectPath, req.workspace.path) : resolve(req.workspace.path),
        );
      }
      if (projectPath?.trim()) {
        candidates.push(projectPath);
      }
      const worktrees = registeredWorktrees();
      if (candidates.some((candidate) => containsWorktreePath(worktrees, candidate))) {
        throw conflict(
          "Cannot create an AgentFlow session inside a registered af run worktree",
          "af_worktree_forbidden",
        );
      }
    },
    assertTerminalOpenAllowed(cwd: string | null): void {
      const worktrees = registeredWorktrees();
      if (cwd === null) {
        if (worktrees.length > 0) {
          throw new ServiceError(503, "projection_unavailable", "Cannot verify terminal path");
        }
        return;
      }
      if (containsWorktreePath(worktrees, cwd)) {
        throw conflict(
          "Cannot open a terminal inside a registered af run worktree",
          "af_worktree_forbidden",
        );
      }
    },
    assertNotAfSession(session: Session, action: AfGuardedSessionAction): void {
      if (sessionRun(session)) {
        throw conflict(
          `Cannot ${action} an af session through legacy AgentFlow routes`,
          "af_session_unsupported",
        );
      }
    },
    assertAfSessionLive(session: Session, action: "messages" | "steer" | "compact"): void {
      assertAfRunLive(session, action);
    },
    async assertAfSendNowAllowed(session: Session): Promise<void> {
      const status = assertAfRunLive(session, "send-now on");
      if (!status) return;
      if (!(await hasLiveWorker(status.run, session))) {
        throw conflict(
          "Cannot send queued message: af session has no live worker",
          "af_no_live_worker",
        );
      }
    },
    async canAutoDeliverQueue(session: Session): Promise<boolean> {
      const runId = sessionRun(session);
      return !runId || hasLiveWorker(runId, session);
    },
    assertAfArchiveAllowed(session: Session): string | null {
      const runId = sessionRun(session);
      if (!runId) return null;
      if (session.role !== "agent") {
        throw badRequest("Only agent sessions can be archived", "not_archivable");
      }
      const status = runStatus(runId, session);
      if (!status || !ENDED_DESIRED.has(status.desired)) {
        throw conflict(
          `Cannot archive af session while run desired state is ${status?.desired ?? "unknown"}`,
          "af_run_not_ended",
        );
      }
      return runId;
    },
    async abortRun(runId: string, session: Session): Promise<boolean> {
      if (!backing.abortRun) {
        throw conflict("af abort-run handler is not configured", "af_guard_unconfigured");
      }
      return backing.abortRun(runId, session);
    },
    async closeRun(runId: string, session: Session): Promise<void> {
      if (!backing.closeRun) {
        throw conflict("af close handler is not configured", "af_guard_unconfigured");
      }
      await backing.closeRun(runId, session);
    },
    assertInboxActionAllowed(id: string, action: "resolve" | "retry"): void {
      const info = backing.inboxOrigin?.(id);
      if (!info?.afOrigin) return;
      const fallbackHint =
        action === "resolve"
          ? "POST /api/af/act, POST /api/af/publish, or POST /api/af/reconcile"
          : "POST /api/af/resume, POST /api/af/abort, or POST /api/af/start";
      throw conflict(
        `af-origin inbox items are computed; use ${info.hint ?? fallbackHint}`,
        "af_inbox_readonly",
      );
    },
    partitionInboxIds(ids: readonly string[]): { nonAfIds: string[]; skippedAfIds: string[] } {
      const nonAfIds: string[] = [];
      const skippedAfIds: string[] = [];
      const seenSkipped = new Set<string>();
      for (const id of ids) {
        if (backing.inboxOrigin?.(id)?.afOrigin) {
          if (!seenSkipped.has(id)) {
            seenSkipped.add(id);
            skippedAfIds.push(id);
          }
        } else {
          nonAfIds.push(id);
        }
      }
      return { nonAfIds, skippedAfIds };
    },
    afInboxIdsForFilter(filter: InboxDismissFilter): string[] {
      return [...new Set(backing.afInboxIdsForFilter?.(filter) ?? [])];
    },
    assertProjectDeleteAllowed(projectId: string, projectPath?: string | null): void {
      const normalizedPath =
        typeof projectPath === "string" && projectPath.trim().length > 0
          ? canonicalPath(projectPath)
          : projectPath;
      if (backing.isAfProject?.(projectId, normalizedPath)) {
        throw conflict(
          "af-managed projects cannot be archived via DELETE /api/projects/:id; use POST /api/af/project-remove",
          "af_project_managed",
        );
      }
    },
  });
}

export const DEFAULT_AF_LEGACY_GUARD: AfLegacyRouteGuard = createAfLegacyRouteGuard();
