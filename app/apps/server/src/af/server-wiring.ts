import { existsSync } from "node:fs";
import { isAbsolute } from "node:path";
import type { Session } from "@codeden/contracts";
import type { StartServerOptions } from "../server-types";
import { FileDiagnosticDraftStore } from "../services/diagnostics/draft-store";
import { errorMessage } from "../services/errors";
import type {
  afProjectView,
  PrepareProjectGit,
  ProjectGitProbe,
} from "../services/projects/af-projects";
import type { RegisteredProjectGit } from "../services/projects/detect";
import type { AfAttachLoop } from "./attach-loop";
import { createContainmentReader } from "./containment";
import { AfDiagnosticsTracker } from "./diagnostics";
import { computeAfInboxItems, createAfInboxState } from "./inbox";
import { createAfInvoker, raceWithAbort } from "./invoke";
import { canonicalPath, createAfLegacyRouteGuard } from "./legacy-guard";
import { createLiveAfLegacyGuard } from "./live-legacy-guard";
import type { AfProgressLoop } from "./progress-loop";
import { ProjectionDb, type ProjectionProjectRecord, projectionDbPath } from "./projection-db";
import { projectionSnapshot } from "./projection-snapshot";
import { Projector } from "./projector";
import type { PublishCredentialHandle } from "./publish-credential";
import type { AfInvokeFn, AfInvokerLike } from "./routes-table";

const HOST_ID_TIMEOUT_MS = 5_000;
const HOST_ID_RETRY_MS = 5_000;

async function resolveHostId(homeDir: string, invoke: AfInvokeFn, signal: AbortSignal) {
  const res = await invoke({
    argv: ["host", "id"],
    cwd: homeDir,
    kind: "read",
    timeoutMs: HOST_ID_TIMEOUT_MS,
    signal,
  });
  if (res.timedOut || res.code !== 0) {
    return null;
  }
  const trimmed = res.stdout.trim();
  if (
    !trimmed ||
    trimmed.startsWith("-") ||
    trimmed.startsWith("{") ||
    /[\s\0\p{Cc}]/u.test(trimmed)
  ) {
    return null;
  }
  return trimmed;
}

function hostReadiness(
  configured: StartServerOptions["hostId"],
  home: string,
  invoke: AfInvokeFn,
  shutdown: AbortSignal,
  log: (message: string) => void,
) {
  let hostId = typeof configured === "string" ? configured : "";
  let retry: ReturnType<typeof setTimeout> | undefined;
  const load = async () => {
    if (typeof configured === "string" || shutdown.aborted || hostId) return;
    const deadline = new AbortController();
    const signal = AbortSignal.any([shutdown, deadline.signal]);
    const timer = setTimeout(() => deadline.abort(), HOST_ID_TIMEOUT_MS);
    timer.unref();
    try {
      const result = await raceWithAbort(
        typeof configured === "function"
          ? Promise.resolve(configured())
          : resolveHostId(home, invoke, signal),
        signal,
      );
      if (!result.aborted) hostId = result.value ?? "";
    } catch (error) {
      log(`Failed to resolve AF host ID: ${errorMessage(error)}`);
    } finally {
      clearTimeout(timer);
    }
    if (!hostId && !shutdown.aborted) {
      retry = setTimeout(() => void load(), HOST_ID_RETRY_MS);
      retry.unref();
    }
  };
  let initial: Promise<void> | undefined;
  shutdown.addEventListener("abort", () => clearTimeout(retry), { once: true });
  return { get: () => hostId, start: () => (initial ??= load()) };
}

type AfServerOptions = Pick<
  StartServerOptions,
  "afInvoker" | "invoker" | "projectionDb" | "afLegacyGuard" | "hostId" | "testMode" | "userHome"
> & {
  afDiagnostics?: boolean;
  publishCredential?: PublishCredentialHandle;
};

interface AfServerCallbacks {
  log: (message: string) => void;
  projectView: (projection: ProjectionDb) => ReturnType<typeof afProjectView>;
  detectRegisteredProjectGit: (path: string) => Promise<RegisteredProjectGit | undefined>;
  onProjectionUpdated: () => void;
  onInboxReady?: () => void;
  workerIsActive: (session: Session) => Promise<boolean>;
  getAttachLoop?: () => AfAttachLoop | undefined;
  getProgressLoop?: () => AfProgressLoop | undefined;
}

function openProjection(
  home: string,
  provided: AfServerOptions["projectionDb"],
  log: AfServerCallbacks["log"],
): ProjectionDb | null {
  if (provided) return typeof provided === "function" ? (provided() ?? null) : provided;
  if (!existsSync(home)) return null;
  try {
    return new ProjectionDb(projectionDbPath(home));
  } catch (error) {
    log(`Failed to open projection db: ${errorMessage(error)}`);
    return null;
  }
}

function projectGitRefresh(
  projection: ProjectionDb,
  callbacks: AfServerCallbacks,
  notifyDisplayUpdated: () => void,
  signal: AbortSignal,
) {
  const inFlight = new Map<string, Promise<ProjectGitProbe | undefined>>();
  return (project: ProjectionProjectRecord) => {
    if (signal.aborted || !isAbsolute(project.path)) return;
    const path = canonicalPath(project.path);
    const key = JSON.stringify([project.id, project.path, path]);
    const pending = inFlight.get(key);
    if (pending) return pending;
    const probe = callbacks
      .detectRegisteredProjectGit(project.path)
      .then((display) => {
        if (signal.aborted || canonicalPath(project.path) !== path) return;
        projection.rememberProjectGit(project, path, display);
        notifyDisplayUpdated();
        if (display?.github !== undefined && display.defaultBranch !== undefined) {
          return { path, github: display.github, defaultBranch: display.defaultBranch };
        }
      })
      .catch((error) => {
        callbacks.log(`Failed to refresh registered project Git metadata: ${errorMessage(error)}`);
        return undefined;
      })
      .finally(() => inFlight.delete(key));
    inFlight.set(key, probe);
    return probe;
  };
}

export function wireAfServer(opts: AfServerOptions, home: string, callbacks: AfServerCallbacks) {
  const scopedInvoker = createAfInvoker({
    home,
    userHome: opts.userHome,
    publishCredential: opts.publishCredential,
  });
  const afInvoker: AfInvokerLike = opts.afInvoker ?? opts.invoker ?? scopedInvoker;
  const invoke: AfInvokeFn =
    typeof afInvoker === "function" ? afInvoker : (call) => afInvoker.af(call);
  const projectionDb = openProjection(home, opts.projectionDb, callbacks.log);
  const inboxState = createAfInboxState();
  const diagnostics = new AfDiagnosticsTracker({
    enabled: opts.afDiagnostics ?? true,
    draftSink: existsSync(home) ? new FileDiagnosticDraftStore(home) : undefined,
  });
  const shutdown = new AbortController();
  let hasEverBeenReady = false;
  const containment = createContainmentReader(invoke, { fallbackCwd: home });
  const displayJson = (projection: ProjectionDb) =>
    JSON.stringify({
      git: callbacks.projectView(projection).gitDisplay(),
      containment: containment.cached(),
      doctorScope: containment.diagnostics(),
    });
  let lastDisplayJson: string | undefined;
  const notifyDisplayUpdated = () => {
    if (!projectionDb || projectionStatus() !== "ready") return;
    const json = displayJson(projectionDb);
    if (json === lastDisplayJson) return;
    lastDisplayJson = json;
    callbacks.onProjectionUpdated();
  };
  const refreshProjectGit =
    projectionDb &&
    projectGitRefresh(projectionDb, callbacks, notifyDisplayUpdated, shutdown.signal);
  const refreshProjectDisplay = (project?: ProjectionProjectRecord) => {
    if (!projectionDb || !refreshProjectGit || projectionStatus() !== "ready") return;
    for (const entry of project ? [project] : projectionDb.getProjects()) {
      if (projectionDb.needsProjectGitRefresh(entry.id, canonicalPath(entry.path))) {
        void refreshProjectGit(entry);
      }
    }
  };
  const prepareProjectGit: PrepareProjectGit = async (project) => {
    if (projectionStatus() !== "ready") return;
    const git = await refreshProjectGit?.(project);
    return projectionStatus() === "ready" ? git : undefined;
  };
  let lastSnapshotJson: string | undefined;
  let lastCleanupFailedJson: string | undefined;
  let lastRebuildCount: number | undefined;
  let lastProjectionStatus: ReturnType<Projector["projectionStatus"]> = "pending";
  const projector: Projector | undefined = projectionDb
    ? new Projector({
        db: projectionDb,
        invoke: (call) => invoke({ ...call, signal: call.signal ?? shutdown.signal }),
        cwd: home,
        onSnapshot: (snapshot, meta) => {
          diagnostics.onProjectorSnapshot(snapshot, meta);
          const json = JSON.stringify(snapshot);
          const status = projectionStatus();
          const { rebuildCount } = projectionDb.getStats();
          const boardChanged = json !== lastSnapshotJson || status !== lastProjectionStatus;
          const projectionChanged = boardChanged || rebuildCount !== lastRebuildCount;
          let cleanupFailedChanged = false;
          const becameReady = status === "ready" && !hasEverBeenReady;
          if (status === "ready") {
            hasEverBeenReady = true;
            if (boardChanged) callbacks.projectView(projectionDb).saveLinks();
            if (projectionChanged) lastDisplayJson = displayJson(projectionDb);
            const cleanupFailedJson = JSON.stringify(
              computeAfInboxItems(projectionDb, undefined, { state: inboxState })
                .filter((item) => item.kind === "cleanup_failed")
                .map((item) => item.id),
            );
            cleanupFailedChanged = cleanupFailedJson !== lastCleanupFailedJson;
            lastCleanupFailedJson = cleanupFailedJson;
            refreshProjectDisplay();
            void containment
              .refresh(projectionDb)
              .then(notifyDisplayUpdated)
              .catch((error) =>
                callbacks.log(`Failed to refresh containment display: ${errorMessage(error)}`),
              );
          }
          if (!projectionChanged && !cleanupFailedChanged && !becameReady) return;
          lastSnapshotJson = json;
          lastProjectionStatus = status;
          lastRebuildCount = rebuildCount;
          if (becameReady) callbacks.onInboxReady?.();
          callbacks.onProjectionUpdated();
        },
        onError: (error) => {
          callbacks.log(`Projector error: ${errorMessage(error)}`);
          const status = projectionStatus();
          if (status !== lastProjectionStatus) {
            lastProjectionStatus = status;
            callbacks.onProjectionUpdated();
          }
        },
      })
    : undefined;

  const afGuard =
    opts.afLegacyGuard ??
    (projectionDb
      ? createLiveAfLegacyGuard(
          projectionDb,
          invoke,
          home,
          callbacks.workerIsActive,
          () => projectionStatus() === "ready",
          callbacks.getAttachLoop,
          inboxState,
          callbacks.getProgressLoop,
        )
      : createAfLegacyRouteGuard({ registeredWorktrees: () => null }));

  const host = hostReadiness(opts.hostId, home, invoke, shutdown.signal, callbacks.log);

  const resolveStateRoot = () =>
    typeof afInvoker !== "function" && afInvoker.resolveStateRoot
      ? afInvoker.resolveStateRoot()
      : scopedInvoker.resolveStateRoot();
  const getMachineStateRoot = async (): Promise<string | null> => {
    try {
      return await resolveStateRoot();
    } catch (error) {
      callbacks.log(`Failed to resolve machine state root: ${errorMessage(error)}`);
      return null;
    }
  };

  const projectionStatus = () => projector?.projectionStatus() ?? "unavailable";

  return {
    afInvoker,
    attachInvoker: { af: invoke, resolveStateRoot },
    projectionDb,
    inboxState,
    diagnostics,
    projector,
    afGuard,
    hostId: host.get,
    prepareHost: host.start,
    getMachineStateRoot,
    projectionStatus,
    isInboxReady: () => hasEverBeenReady,
    refreshProjectDisplay,
    prepareProjectGit,
    getContainment: containment.cached,
    getDoctorScope: containment.diagnostics,
    invalidateDoctorScope: () => {
      containment.invalidate();
      if (projectionDb) {
        void containment
          .refresh(projectionDb)
          .then(notifyDisplayUpdated)
          .catch((error) =>
            callbacks.log(`Failed to refresh containment display: ${errorMessage(error)}`),
          );
      }
    },
    testMode: opts.testMode ?? process.env.AFDESK_TEST === "1",
    start() {
      if (projectionDb) callbacks.projectView(projectionDb).migrateLegacyLinks();
      void getMachineStateRoot();
      void host.start();
      return projector?.start();
    },
    stop() {
      projector?.stop();
      shutdown.abort();
      containment.cancel();
    },
    close() {
      if (!opts.projectionDb) projectionDb?.close();
    },
    getProjectionSnapshot: () =>
      projectionSnapshot(projectionStatus() === "ready" ? projectionDb : null, callbacks.log),
  };
}
