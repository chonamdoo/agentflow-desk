import { existsSync } from "node:fs";
import type { Session } from "@codeden/contracts";
import type { StartServerOptions } from "../server-types";
import { errorMessage } from "../services/errors";
import type { afProjectView } from "../services/projects/af-projects";
import { createAfInvoker } from "./invoke";
import { createAfLegacyRouteGuard } from "./legacy-guard";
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

export function wireAfServer(opts: AfServerOptions, home: string, callbacks: AfServerCallbacks) {
  const scopedInvoker = createAfInvoker({ home });
  const afInvoker: AfInvokerLike = opts.afInvoker ?? scopedInvoker;
  const invoke: AfInvokeFn =
    typeof afInvoker === "function" ? afInvoker : (call) => afInvoker.af(call);
  const projectionDb = openProjection(home, opts.projectionDb, callbacks.log);
  let lastSnapshotJson: string | undefined;
  let lastSnapshotClean = false;
  const projector: Projector | undefined = projectionDb
    ? new Projector({
        db: projectionDb,
        invoke,
        cwd: home,
        onSnapshot: (snapshot) => {
          const json = JSON.stringify(snapshot);
          const clean = projector?.isWorktreeProjectionReady() === true;
          if (json === lastSnapshotJson && clean === lastSnapshotClean) return;
          if (clean) callbacks.projectView(projectionDb).saveLinks();
          lastSnapshotJson = json;
          lastSnapshotClean = clean;
          callbacks.onProjectionUpdated();
        },
        onError: (error) => {
          callbacks.log(`Projector error: ${errorMessage(error)}`);
          if (lastSnapshotClean && !projector?.isWorktreeProjectionReady()) {
            lastSnapshotClean = false;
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

  const projectionStatus = (): "pending" | "unavailable" | "ready" => {
    if (projector?.isWorktreeProjectionReady()) return "ready";
    return projector?.getStats().lastRefreshAt === null ? "pending" : "unavailable";
  };

  return {
    afInvoker,
    projectionDb,
    projector,
    afGuard,
    hostId,
    getMachineStateRoot,
    projectionStatus,
    testMode: opts.testMode ?? process.env.AFDESK_TEST === "1",
    start() {
      if (projectionDb) callbacks.projectView(projectionDb).migrateLegacyLinks();
      void getMachineStateRoot();
      void projector?.start();
    },
    stop() {
      projector?.stop();
      if (!opts.projectionDb) projectionDb?.close();
    },
    getProjectionSnapshot: () =>
      projectionSnapshot(projectionStatus() === "ready" ? projectionDb : null, callbacks.log),
  };
}
