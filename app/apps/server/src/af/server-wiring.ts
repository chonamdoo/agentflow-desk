import { existsSync } from "node:fs";
import { isAbsolute } from "node:path";
import type { Session } from "@codeden/contracts";
import type { StartServerOptions } from "../server-types";
import { errorMessage } from "../services/errors";
import type { afProjectView } from "../services/projects/af-projects";
import type { RegisteredGithubDisplay } from "../services/projects/detect";
import { createContainmentReader } from "./containment";
import { createAfInvoker } from "./invoke";
import { canonicalPath, createAfLegacyRouteGuard } from "./legacy-guard";
import { createLiveAfLegacyGuard } from "./live-legacy-guard";
import { ProjectionDb, projectionDbPath } from "./projection-db";
import { projectionSnapshot } from "./projection-snapshot";
import { Projector } from "./projector";
import type { AfInvokeFn, AfInvokerLike } from "./routes-table";

async function resolveHostId(homeDir: string, invoke: AfInvokeFn): Promise<string | null> {
  const res = await invoke({ argv: ["host", "id"], cwd: homeDir, kind: "read", timeoutMs: 5000 });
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

type AfServerOptions = Pick<
  StartServerOptions,
  "afInvoker" | "projectionDb" | "afLegacyGuard" | "hostId" | "testMode"
>;

interface AfServerCallbacks {
  log: (message: string) => void;
  projectView: (projection: ProjectionDb) => ReturnType<typeof afProjectView>;
  detectRegisteredGithub: (path: string) => Promise<RegisteredGithubDisplay | undefined>;
  onProjectionUpdated: () => void;
  workerIsActive: (session: Session) => Promise<boolean>;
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

function githubDisplayRefresh(projection: ProjectionDb, callbacks: AfServerCallbacks) {
  const inFlight = new Map<string, Promise<void>>();
  return async () => {
    if (!projection.isInitialized()) return;
    await Promise.all(
      projection.getProjects().map((project) => {
        if (!isAbsolute(project.path)) return undefined;
        const path = canonicalPath(project.path);
        if (!projection.needsGithubDisplayRefresh(project.id, path)) return undefined;
        const key = JSON.stringify([project.id, project.path, path]);
        const pending = inFlight.get(key);
        if (pending) return pending;
        const probe = callbacks
          .detectRegisteredGithub(project.path)
          .then((display) => {
            if (canonicalPath(project.path) === path) {
              projection.rememberGithubDisplay(project, path, display);
            }
          })
          .catch((error) => {
            callbacks.log(`Failed to refresh registered GitHub display: ${errorMessage(error)}`);
          })
          .finally(() => inFlight.delete(key));
        inFlight.set(key, probe);
        return probe;
      }),
    );
  };
}

export function wireAfServer(opts: AfServerOptions, home: string, callbacks: AfServerCallbacks) {
  const scopedInvoker = createAfInvoker({ home });
  const afInvoker: AfInvokerLike = opts.afInvoker ?? scopedInvoker;
  const invoke: AfInvokeFn =
    typeof afInvoker === "function" ? afInvoker : (call) => afInvoker.af(call);
  const projectionDb = openProjection(home, opts.projectionDb, callbacks.log);
  const containment = createContainmentReader(invoke);
  const refreshGithubDisplay = projectionDb && githubDisplayRefresh(projectionDb, callbacks);
  const refreshProjectDisplay = async () => {
    if (projectionStatus() !== "ready") return;
    try {
      await refreshGithubDisplay?.();
    } catch (error) {
      callbacks.log(`Failed to refresh registered GitHub display: ${errorMessage(error)}`);
    }
  };
  const displayJson = (projection: ProjectionDb) =>
    JSON.stringify({
      github: callbacks.projectView(projection).githubDisplay(),
      containment: projection.getProjects().length > 0 ? containment.cached() : undefined,
    });
  let lastDisplayJson: string | undefined;
  let latestDisplayRefresh: Promise<unknown> | undefined;
  const refreshDisplay = (projection: ProjectionDb) => {
    const refresh = Promise.all([refreshProjectDisplay(), containment.read(projection)]);
    latestDisplayRefresh = refresh;
    void refresh
      .then(() => {
        if (refresh !== latestDisplayRefresh || projectionStatus() !== "ready") return;
        const json = displayJson(projection);
        if (json === lastDisplayJson) return;
        lastDisplayJson = json;
        callbacks.onProjectionUpdated();
      })
      .catch((error) =>
        callbacks.log(`Failed to refresh projection display: ${errorMessage(error)}`),
      );
  };
  let lastSnapshotJson: string | undefined;
  let lastRebuildCount: number | undefined;
  let lastProjectionStatus: ReturnType<Projector["projectionStatus"]> = "pending";
  const projector: Projector | undefined = projectionDb
    ? new Projector({
        db: projectionDb,
        invoke,
        cwd: home,
        onSnapshot: (snapshot) => {
          const json = JSON.stringify(snapshot);
          const status = projectionStatus();
          const { rebuildCount } = projectionDb.getStats();
          const boardChanged = json !== lastSnapshotJson || status !== lastProjectionStatus;
          if (boardChanged && status === "ready") {
            callbacks.projectView(projectionDb).saveLinks();
            lastDisplayJson = displayJson(projectionDb);
          }
          if (status === "ready") refreshDisplay(projectionDb);
          if (!boardChanged && rebuildCount === lastRebuildCount) return;
          lastSnapshotJson = json;
          lastProjectionStatus = status;
          lastRebuildCount = rebuildCount;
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
          () => projector?.isWorktreeProjectionReady() ?? false,
        )
      : createAfLegacyRouteGuard({ registeredWorktrees: () => null }));

  let resolvedHostId: string | null = null;
  const hostId =
    opts.hostId ??
    (async () => {
      resolvedHostId ??= await resolveHostId(home, invoke);
      return resolvedHostId ?? "";
    });

  const getMachineStateRoot = async (): Promise<string | null> => {
    try {
      return typeof afInvoker !== "function" && afInvoker.resolveStateRoot
        ? await afInvoker.resolveStateRoot()
        : await scopedInvoker.resolveStateRoot();
    } catch (error) {
      callbacks.log(`Failed to resolve machine state root: ${errorMessage(error)}`);
      return null;
    }
  };

  const projectionStatus = () => projector?.projectionStatus() ?? "unavailable";

  return {
    afInvoker,
    projectionDb,
    projector,
    afGuard,
    hostId,
    getMachineStateRoot,
    projectionStatus,
    refreshProjectDisplay,
    getContainment: containment.read,
    testMode: opts.testMode ?? process.env.AFDESK_TEST === "1",
    start() {
      if (projectionDb) callbacks.projectView(projectionDb).migrateLegacyLinks();
      void getMachineStateRoot();
      void projector?.start();
    },
    stop() {
      projector?.stop();
      containment.cancel();
      if (!opts.projectionDb) projectionDb?.close();
    },
    getProjectionSnapshot: () =>
      projectionSnapshot(projectionStatus() === "ready" ? projectionDb : null, callbacks.log),
  };
}
