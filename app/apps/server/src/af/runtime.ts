import { type Exec, runTool } from "../services/exec";
import type { SettingsStore } from "../settings-store";
import { AfAttachLoop, type AfAttachLoopDeps, type AfAttachLoopOptions } from "./attach-loop";
import { AfConflictTracker } from "./conflict";
import {
  AfProgressLoop,
  type AfProgressLoopDeps,
  type AfProgressLoopOptions,
} from "./progress-loop";
import { AfQueueLoop } from "./queue-loop";

export type CreateAfRuntimeOptions = AfAttachLoopDeps &
  AfAttachLoopOptions & {
    readonly settings?: Pick<SettingsStore, "get">;
    readonly exec?: Exec;
    readonly localHostId?: string;
    readonly queueIntervalMs?: number;
    readonly progressIntervalMs?: number;
    readonly controllerTimeoutMs?: number;
    readonly progressOptions?: Omit<
      AfProgressLoopOptions,
      "pollIntervalMs" | "controllerTimeoutMs"
    >;
    readonly getRunningWorkerTurnStartedAt?: (project: string, run: string) => number | null;
    readonly onProgressCompleted?: () => void;
    readonly onDeadlineChanged?: () => void;
    readonly onProviderBackoffHint?: AfProgressLoopDeps["onProviderBackoffHint"];
    readonly conflictIntervalMs?: number;
    readonly onConflictsUpdated?: () => void;
    readonly userHome?: string;
  };

export function createAfRuntime(options: CreateAfRuntimeOptions) {
  const {
    settings,
    exec,
    queueIntervalMs,
    progressIntervalMs,
    controllerTimeoutMs,
    progressOptions,
    getRunningWorkerTurnStartedAt,
    onProgressCompleted,
    onDeadlineChanged,
    onProviderBackoffHint,
    conflictIntervalMs,
    onConflictsUpdated,
    localHostId,
    userHome: _userHome,
    ...attachArgs
  } = options;
  const getBackoffSettings =
    attachArgs.getBackoffSettings ?? (settings ? () => settings.get().af.attach : undefined);
  const attachLoop = new AfAttachLoop({ ...attachArgs, getBackoffSettings }, attachArgs);
  const queueLoop = new AfQueueLoop({
    db: options.db,
    invoker: options.invoker,
    getHostId: options.getHostId ? async () => options.getHostId?.() ?? "" : undefined,
    localHostId,
    intervalMs: queueIntervalMs,
    log: options.log,
  });
  const progressLoop = new AfProgressLoop(
    {
      db: options.db,
      invoker: options.invoker,
      getHostId: options.getHostId,
      localHostId,
      isProjectionReady: options.isProjectionReady,
      getProgressSettings: settings ? () => settings.get().af.progress : undefined,
      getRunningWorkerTurnStartedAt,
      onProgressCompleted,
      onDeadlineChanged: onDeadlineChanged ?? options.onBackoffChanged,
      onProviderBackoffHint,
      log: options.log,
    },
    {
      ...progressOptions,
      ...(progressIntervalMs !== undefined ? { pollIntervalMs: progressIntervalMs } : {}),
      ...(controllerTimeoutMs !== undefined ? { controllerTimeoutMs } : {}),
      ...(options.now && !progressOptions?.now ? { now: options.now } : {}),
    },
  );
  const conflictTracker = new AfConflictTracker({
    db: options.db,
    exec: exec ?? runTool,
    intervalMs: conflictIntervalMs,
    onUpdated: onConflictsUpdated ?? options.onBackoffChanged,
    log: options.log,
  });

  return {
    projectionDb: options.db,
    attachLoop,
    queueLoop,
    progressLoop,
    conflictTracker,
    async start(projectionStarted?: Promise<void>) {
      await projectionStarted;
      attachLoop.start();
      queueLoop.start();
      progressLoop.start();
      conflictTracker.start();
    },
    async stop() {
      await Promise.allSettled([
        queueLoop.stop(),
        progressLoop.stop(),
        conflictTracker.stop(),
        attachLoop.stop(),
      ]);
    },
  };
}
