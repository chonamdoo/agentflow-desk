import { homedir } from "node:os";
import {
  type AfBoardAllSnapshot,
  hasCompleteWorktreeProjection,
  type ProjectionDb,
  parseBoardSnapshot,
  SnapshotValidationError,
} from "./projection-db";

function isValidJsonWatchLine(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed.startsWith("{")) return false;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed);
  } catch {
    return false;
  }
}

export interface ProjectorCall {
  argv: string[];
  cwd: string;
  kind: "read" | "write";
  timeoutMs?: number;
  human?: boolean;
  onLine?: (line: string) => void;
  signal?: AbortSignal;
}

export interface ProjectorResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
}

export type ProjectorInvoker = (call: ProjectorCall) => Promise<ProjectorResult>;

export interface WatchProcess {
  result: Promise<ProjectorResult>;
  stop(): void;
}

export type WatchSpawner = (call: ProjectorCall) => WatchProcess;

export interface WatchErrorNotice {
  consecutiveErrors: number;
  code: number;
  stderr: string;
  timedOut: boolean;
  message: string;
  at: number;
}

export interface WatchState {
  status: "idle" | "watching" | "backoff" | "stopped";
  consecutiveErrors: number;
  inboxAlert: boolean;
  totalRestarts: number;
  exitOneRestarts: number;
  errorRestarts: number;
  lastError: WatchErrorNotice | null;
}

export interface ProjectorStats {
  refreshCount: number;
  reconcileCount: number;
  watchStartCount: number;
  watchExitOneRestarts: number;
  watchErrorRestarts: number;
  lastRefreshAt: number | null;
  lastReconcileAt: number | null;
}

type ProjectionStatus = "pending" | "unavailable" | "ready";

export type ProjectorSnapshotSource = "startup" | "watch" | "poll" | "manual";

export interface ProjectorSnapshotMeta {
  source: ProjectorSnapshotSource;
  watchNotifiedAtMono: number | null;
  boardObservedAtMono: number;
}

export interface ProjectorOptions {
  db: ProjectionDb;
  invoke: ProjectorInvoker;
  watch?: WatchSpawner;
  cwd?: string;
  monoNow?: () => number;
  pollIntervalMs?: number;
  reconcileIntervalMs?: number;
  reconcileTimeoutS?: number;
  watchTimeoutMs?: number;
  watchBackoffBaseMs?: number;
  watchBackoffMaxMs?: number;
  watchHealthyAfterMs?: number;
  onSnapshot?: (snapshot: AfBoardAllSnapshot, meta: ProjectorSnapshotMeta) => void;
  onWatchError?: (notice: WatchErrorNotice) => void;
  onWatchRecovered?: () => void;
  onError?: (error: unknown) => void;
}

const DEFAULT_POLL_INTERVAL_MS = 10_000;
const DEFAULT_RECONCILE_INTERVAL_MS = 10_000;
const DEFAULT_RECONCILE_TIMEOUT_S = 5;
const DEFAULT_WATCH_TIMEOUT_MS = 3_700_000;
const DEFAULT_WATCH_BACKOFF_BASE_MS = 2_000;
const DEFAULT_WATCH_BACKOFF_MAX_MS = 30_000;
const DEFAULT_WATCH_HEALTHY_AFTER_MS = 5_000;

export class Projector {
  private readonly db: ProjectionDb;
  private readonly invoke: ProjectorInvoker;
  private readonly watchSpawner: WatchSpawner | undefined;
  private readonly cwd: string;
  private readonly monoNow: () => number;
  private readonly pollIntervalMs: number;
  private readonly reconcileIntervalMs: number;
  private readonly reconcileTimeoutS: number;
  private readonly watchTimeoutMs: number;
  private readonly watchBackoffBaseMs: number;
  private readonly watchBackoffMaxMs: number;
  private readonly watchHealthyAfterMs: number;
  private readonly onSnapshot:
    | ((snapshot: AfBoardAllSnapshot, meta: ProjectorSnapshotMeta) => void)
    | undefined;
  private readonly onWatchError: ((notice: WatchErrorNotice) => void) | undefined;
  private readonly onWatchRecovered: (() => void) | undefined;
  private readonly onError: ((error: unknown) => void) | undefined;

  private started = false;
  private stopped = false;
  private lifecycleEpoch = 0;
  private startPromise: Promise<void> | null = null;
  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private reconcileTimer: ReturnType<typeof setInterval> | null = null;
  private backoffTimer: ReturnType<typeof setTimeout> | null = null;
  private backoffCancel: (() => void) | null = null;
  private healthyTimer: ReturnType<typeof setTimeout> | null = null;
  private activeWatch: WatchProcess | null = null;

  private inFlightRefresh: Promise<void> | null = null;
  private pendingRefresh = false;
  private pendingRefreshSource: ProjectorSnapshotSource = "manual";
  private pendingWatchNotifiedAtMono: number | null = null;
  private nextRefreshWaiters: Array<() => void> = [];
  private inFlightReconcile: Promise<void> | null = null;
  private refreshToken: symbol | null = null;
  private reconcileToken: symbol | null = null;

  private watchStatus: WatchState["status"] = "idle";
  private consecutiveErrors = 0;
  private inboxAlert = false;
  private exitOneRestarts = 0;
  private errorRestarts = 0;
  private lastError: WatchErrorNotice | null = null;

  private refreshCount = 0;
  private reconcileCount = 0;
  private watchStartCount = 0;
  private lastRefreshAt: number | null = null;
  private lastReconcileAt: number | null = null;
  private boardStatus: ProjectionStatus = "pending";

  constructor(options: ProjectorOptions) {
    this.db = options.db;
    this.invoke = options.invoke;
    this.watchSpawner = options.watch;
    this.cwd = options.cwd ?? homedir();
    this.monoNow = options.monoNow ?? (() => performance.now());
    this.pollIntervalMs = options.pollIntervalMs ?? DEFAULT_POLL_INTERVAL_MS;
    this.reconcileIntervalMs = options.reconcileIntervalMs ?? DEFAULT_RECONCILE_INTERVAL_MS;
    this.reconcileTimeoutS = options.reconcileTimeoutS ?? DEFAULT_RECONCILE_TIMEOUT_S;
    this.watchTimeoutMs = options.watchTimeoutMs ?? DEFAULT_WATCH_TIMEOUT_MS;
    this.watchBackoffBaseMs = options.watchBackoffBaseMs ?? DEFAULT_WATCH_BACKOFF_BASE_MS;
    this.watchBackoffMaxMs = options.watchBackoffMaxMs ?? DEFAULT_WATCH_BACKOFF_MAX_MS;
    this.watchHealthyAfterMs = options.watchHealthyAfterMs ?? DEFAULT_WATCH_HEALTHY_AFTER_MS;
    this.onSnapshot = options.onSnapshot;
    this.onWatchError = options.onWatchError;
    this.onWatchRecovered = options.onWatchRecovered;
    this.onError = options.onError;
  }

  start(): Promise<void> {
    if (this.startPromise !== null && !this.stopped) {
      return this.startPromise;
    }
    if (this.started && !this.stopped) {
      return Promise.resolve();
    }
    this.lifecycleEpoch += 1;
    const epoch = this.lifecycleEpoch;
    this.started = true;
    this.stopped = false;
    this.boardStatus = "pending";
    this.lastRefreshAt = null;
    this.watchStatus = "idle";
    this.consecutiveErrors = 0;
    this.inboxAlert = false;
    this.lastError = null;

    const startup = (async () => {
      await this.refresh(epoch, undefined, { source: "startup", watchNotifiedAtMono: null });
      if (this.stopped || this.lifecycleEpoch !== epoch) return;

      void this.runWatchLoopSafely(epoch);
      if (this.stopped || this.lifecycleEpoch !== epoch) return;

      this.pollTimer = setInterval(() => {
        if (this.stopped || this.lifecycleEpoch !== epoch) return;
        void this.refresh(epoch, undefined, { source: "poll", watchNotifiedAtMono: null });
      }, this.pollIntervalMs);

      this.reconcileTimer = setInterval(() => {
        if (this.stopped || this.lifecycleEpoch !== epoch) return;
        void this.reconcile(epoch);
      }, this.reconcileIntervalMs);
    })();
    this.startPromise = startup;
    return startup;
  }

  stop(): void {
    this.lifecycleEpoch += 1;
    this.stopped = true;
    this.started = false;
    this.boardStatus = "unavailable";
    this.startPromise = null;
    this.watchStatus = "stopped";
    this.pendingRefresh = false;
    this.inFlightRefresh = null;
    this.inFlightReconcile = null;
    this.refreshToken = null;
    this.reconcileToken = null;

    if (this.pollTimer !== null) {
      clearInterval(this.pollTimer);
      this.pollTimer = null;
    }
    if (this.reconcileTimer !== null) {
      clearInterval(this.reconcileTimer);
      this.reconcileTimer = null;
    }
    if (this.healthyTimer !== null) {
      clearTimeout(this.healthyTimer);
      this.healthyTimer = null;
    }
    if (this.backoffTimer !== null) {
      clearTimeout(this.backoffTimer);
      this.backoffTimer = null;
    }
    if (this.backoffCancel !== null) {
      const cancel = this.backoffCancel;
      this.backoffCancel = null;
      cancel();
    }
    if (this.activeWatch !== null) {
      const current = this.activeWatch;
      this.activeWatch = null;
      void current.result.catch(() => {});
      current.stop();
    }

    const waiters = this.nextRefreshWaiters.splice(0);
    for (const resolve of waiters) {
      resolve();
    }
  }

  refresh(
    expectedEpoch?: number,
    signal?: AbortSignal,
    meta?: { source?: ProjectorSnapshotSource; watchNotifiedAtMono?: number | null },
  ): Promise<void> {
    const epoch = expectedEpoch ?? this.lifecycleEpoch;
    if (signal?.aborted || this.stopped || this.lifecycleEpoch !== epoch) {
      return Promise.resolve();
    }
    const source = meta?.source ?? "manual";
    const watchNotifiedAtMono =
      source === "watch" ? (meta?.watchNotifiedAtMono ?? this.monoNow()) : null;
    if (this.inFlightRefresh !== null) {
      this.pendingRefresh = true;
      if (
        source === "watch" ||
        this.pendingRefreshSource === "poll" ||
        this.pendingRefreshSource === "manual"
      ) {
        this.pendingRefreshSource = source;
        if (source === "watch") {
          this.pendingWatchNotifiedAtMono = this.pendingWatchNotifiedAtMono ?? watchNotifiedAtMono;
        }
      }
      return new Promise<void>((resolve) => {
        this.nextRefreshWaiters.push(resolve);
      });
    }

    const token = Symbol("refresh");
    this.refreshToken = token;
    const loopPromise = this.executeRefreshLoop(epoch, token, source, watchNotifiedAtMono, signal);
    if (this.refreshToken === token) {
      this.inFlightRefresh = loopPromise;
    }
    return loopPromise;
  }

  reconcile(expectedEpoch?: number): Promise<void> {
    const epoch = expectedEpoch ?? this.lifecycleEpoch;
    if (this.stopped || this.lifecycleEpoch !== epoch) {
      return Promise.resolve();
    }
    if (this.inFlightReconcile !== null) {
      return this.inFlightReconcile;
    }

    const token = Symbol("reconcile");
    this.reconcileToken = token;
    const reconcilePromise = this.executeReconcile(epoch, token);
    if (this.reconcileToken === token) {
      this.inFlightReconcile = reconcilePromise;
    }
    return reconcilePromise;
  }

  isWorktreeProjectionReady(): boolean {
    return this.boardStatus === "ready";
  }

  projectionStatus(): ProjectionStatus {
    return this.boardStatus;
  }

  getWatchState(): WatchState {
    return {
      status: this.watchStatus,
      consecutiveErrors: this.consecutiveErrors,
      inboxAlert: this.inboxAlert,
      totalRestarts: this.exitOneRestarts + this.errorRestarts,
      exitOneRestarts: this.exitOneRestarts,
      errorRestarts: this.errorRestarts,
      lastError: this.lastError,
    };
  }

  getStats(): ProjectorStats {
    return {
      refreshCount: this.refreshCount,
      reconcileCount: this.reconcileCount,
      watchStartCount: this.watchStartCount,
      watchExitOneRestarts: this.exitOneRestarts,
      watchErrorRestarts: this.errorRestarts,
      lastRefreshAt: this.lastRefreshAt,
      lastReconcileAt: this.lastReconcileAt,
    };
  }

  private safeReportError(err: unknown): void {
    try {
      this.onError?.(err);
    } catch {
      return;
    }
  }

  private safeNotifySnapshot(snapshot: AfBoardAllSnapshot, meta: ProjectorSnapshotMeta): void {
    try {
      this.onSnapshot?.(snapshot, meta);
    } catch (err) {
      this.safeReportError(err);
    }
  }

  private safeNotifyWatchError(notice: WatchErrorNotice): void {
    try {
      this.onWatchError?.(notice);
    } catch (err) {
      this.safeReportError(err);
    }
  }

  private safeNotifyWatchRecovered(): void {
    try {
      this.onWatchRecovered?.();
    } catch (err) {
      this.safeReportError(err);
    }
  }

  private async executeRefreshLoop(
    epoch: number,
    token: symbol,
    initialSource: ProjectorSnapshotSource,
    initialWatchNotifiedAtMono: number | null,
    signal?: AbortSignal,
  ): Promise<void> {
    let currentSource = initialSource;
    let currentWatchNotifiedAtMono = initialWatchNotifiedAtMono;
    let firstPass = true;
    try {
      while (!this.stopped && this.lifecycleEpoch === epoch) {
        const passSignal = firstPass ? signal : undefined;
        firstPass = false;
        this.pendingRefresh = false;
        this.pendingRefreshSource = "manual";
        this.pendingWatchNotifiedAtMono = null;
        const waitersForThisPass = this.nextRefreshWaiters.splice(0);
        try {
          await this.executeSingleBoardRefresh(
            epoch,
            currentSource,
            currentWatchNotifiedAtMono,
            passSignal,
          );
        } finally {
          for (const resolve of waitersForThisPass) {
            resolve();
          }
        }
        if (!this.pendingRefresh || this.stopped || this.lifecycleEpoch !== epoch) {
          break;
        }
        currentSource = this.pendingRefreshSource;
        currentWatchNotifiedAtMono = this.pendingWatchNotifiedAtMono;
      }
    } finally {
      if (this.refreshToken === token) {
        this.refreshToken = null;
        this.inFlightRefresh = null;
        this.pendingRefreshSource = "manual";
        this.pendingWatchNotifiedAtMono = null;
        const remainingWaiters = this.nextRefreshWaiters.splice(0);
        for (const resolve of remainingWaiters) {
          resolve();
        }
      }
    }
  }

  private async executeSingleBoardRefresh(
    epoch: number,
    source: ProjectorSnapshotSource,
    watchNotifiedAtMono: number | null,
    signal?: AbortSignal,
  ): Promise<void> {
    if (signal?.aborted || this.stopped || this.lifecycleEpoch !== epoch) return;
    this.refreshCount += 1;
    try {
      const result = await this.invoke({
        argv: ["status", "--all", "--board"],
        cwd: this.cwd,
        kind: "read",
        human: false,
        ...(signal ? { signal } : {}),
      });
      if (signal?.aborted || this.stopped || this.lifecycleEpoch !== epoch) return;
      if (result.timedOut || result.code !== 0) {
        this.boardStatus = "unavailable";
        this.safeReportError(
          new Error(
            `af status --all --board failed (code=${result.code}, timedOut=${result.timedOut}): ${result.stderr}`,
          ),
        );
        return;
      }
      const snapshot = parseBoardSnapshot(result.stdout);
      if (this.stopped || this.lifecycleEpoch !== epoch) return;
      const meta: ProjectorSnapshotMeta = {
        source,
        watchNotifiedAtMono: source === "watch" ? watchNotifiedAtMono : null,
        boardObservedAtMono: this.monoNow(),
      };
      try {
        this.db.applySnapshot(snapshot);
        this.boardStatus = hasCompleteWorktreeProjection(snapshot) ? "ready" : "unavailable";
        this.lastRefreshAt = Date.now();
        this.safeNotifySnapshot(snapshot, meta);
      } catch (applyErr) {
        this.boardStatus = "unavailable";
        if (applyErr instanceof SnapshotValidationError) {
          this.lastRefreshAt = Date.now();
          this.safeNotifySnapshot(applyErr.committedSnapshot, meta);
        }
        this.safeReportError(applyErr);
      }
    } catch (err) {
      if (!signal?.aborted && !this.stopped && this.lifecycleEpoch === epoch) {
        this.boardStatus = "unavailable";
        this.safeReportError(err);
      }
    }
  }

  private async executeReconcile(epoch: number, token: symbol): Promise<void> {
    try {
      if (this.stopped || this.lifecycleEpoch !== epoch) return;
      this.reconcileCount += 1;
      try {
        const result = await this.invoke({
          argv: ["reconcile", "--all", "--timeout", String(this.reconcileTimeoutS)],
          cwd: this.cwd,
          kind: "write",
          human: false,
        });
        if (this.stopped || this.lifecycleEpoch !== epoch) return;
        this.lastReconcileAt = Date.now();
        if (result.timedOut || (result.code !== 0 && result.code !== 4 && result.code !== 3)) {
          this.safeReportError(
            new Error(
              `af reconcile --all failed (code=${result.code}, timedOut=${result.timedOut}): ${result.stderr}`,
            ),
          );
        }
      } catch (err) {
        if (!this.stopped && this.lifecycleEpoch === epoch) {
          this.safeReportError(err);
        }
      }
    } finally {
      if (this.reconcileToken === token) {
        this.reconcileToken = null;
        this.inFlightReconcile = null;
      }
    }
  }

  private startWatchProcess(call: ProjectorCall): WatchProcess {
    if (this.watchSpawner) {
      return this.watchSpawner(call);
    }
    const controller = new AbortController();
    let stoppedLocally = false;
    const wrappedCall: ProjectorCall = {
      ...call,
      signal: controller.signal,
      onLine: (line) => {
        if (!stoppedLocally) {
          call.onLine?.(line);
        }
      },
    };
    const result = this.invoke(wrappedCall);
    return {
      result,
      stop: () => {
        stoppedLocally = true;
        controller.abort();
      },
    };
  }

  private resetWatchHealth(epoch: number): void {
    if (this.stopped || this.lifecycleEpoch !== epoch) return;
    const wasAlerting = this.inboxAlert;
    this.consecutiveErrors = 0;
    this.inboxAlert = false;
    this.lastError = null;
    this.watchStatus = "watching";
    if (wasAlerting) {
      this.safeNotifyWatchRecovered();
    }
  }

  private async runWatchLoopSafely(epoch: number): Promise<void> {
    try {
      await this.runWatchLoop(epoch);
    } catch (err) {
      if (!this.stopped && this.lifecycleEpoch === epoch) {
        this.safeReportError(err);
      }
    }
  }

  private async runWatchLoop(epoch: number): Promise<void> {
    while (!this.stopped && this.lifecycleEpoch === epoch) {
      this.watchStartCount += 1;
      this.watchStatus = "watching";
      const watchStartedAt = Date.now();
      let validJsonLinesReceived = 0;

      if (this.healthyTimer !== null) {
        clearTimeout(this.healthyTimer);
        this.healthyTimer = null;
      }
      const localHealthyTimer = setTimeout(() => {
        if (this.healthyTimer === localHealthyTimer) {
          this.healthyTimer = null;
        }
        if (
          !this.stopped &&
          this.lifecycleEpoch === epoch &&
          (this.consecutiveErrors > 0 || this.inboxAlert)
        ) {
          this.resetWatchHealth(epoch);
        }
      }, this.watchHealthyAfterMs);
      this.healthyTimer = localHealthyTimer;

      let processHandle: WatchProcess | null = null;
      let exitResult: ProjectorResult | null = null;
      let thrownError: unknown = null;

      try {
        processHandle = this.startWatchProcess({
          argv: ["status", "--all", "--watch", "--events"],
          cwd: this.cwd,
          kind: "read",
          timeoutMs: this.watchTimeoutMs,
          human: false,
          onLine: (line) => {
            if (this.stopped || this.lifecycleEpoch !== epoch || line.trim().length === 0) return;
            const watchNotifiedAtMono = this.monoNow();
            if (isValidJsonWatchLine(line)) {
              validJsonLinesReceived += 1;
              if (this.consecutiveErrors > 0 || this.inboxAlert) {
                this.resetWatchHealth(epoch);
              }
            }
            void this.refresh(epoch, undefined, { source: "watch", watchNotifiedAtMono });
          },
        });
        if (this.stopped || this.lifecycleEpoch !== epoch) {
          void processHandle.result.catch(() => {});
          processHandle.stop();
          break;
        }
        this.activeWatch = processHandle;
        exitResult = await processHandle.result;
      } catch (err) {
        thrownError = err;
      } finally {
        clearTimeout(localHealthyTimer);
        if (this.healthyTimer === localHealthyTimer) {
          this.healthyTimer = null;
        }
        if (processHandle !== null && this.activeWatch === processHandle) {
          this.activeWatch = null;
        }
      }

      if (this.stopped || this.lifecycleEpoch !== epoch) break;

      const elapsedMs = Date.now() - watchStartedAt;
      const isQualifiedExitOne =
        thrownError === null &&
        exitResult !== null &&
        exitResult.code === 1 &&
        !exitResult.timedOut &&
        (validJsonLinesReceived >= 1 || elapsedMs >= this.watchHealthyAfterMs);

      if (isQualifiedExitOne) {
        this.exitOneRestarts += 1;
        this.resetWatchHealth(epoch);
        void this.refresh(epoch, undefined, {
          source: "watch",
          watchNotifiedAtMono: this.monoNow(),
        });
        continue;
      }

      this.errorRestarts += 1;
      this.consecutiveErrors += 1;
      this.watchStatus = "backoff";

      const code = exitResult ? exitResult.code : -1;
      const timedOut = exitResult ? exitResult.timedOut : false;
      const stderr =
        exitResult?.stderr ??
        (thrownError instanceof Error ? thrownError.message : String(thrownError ?? "unknown"));
      const notice: WatchErrorNotice = {
        consecutiveErrors: this.consecutiveErrors,
        code,
        stderr,
        timedOut,
        message: `af status --all --watch --events exited unexpectedly (code=${code}, timedOut=${timedOut}): ${stderr}`,
        at: Date.now(),
      };
      this.lastError = notice;

      if (this.consecutiveErrors >= 2 && !this.inboxAlert) {
        this.inboxAlert = true;
        this.safeNotifyWatchError(notice);
      }

      const exponent = Math.min(this.consecutiveErrors - 1, 10);
      const delayMs = Math.min(this.watchBackoffBaseMs * 2 ** exponent, this.watchBackoffMaxMs);
      await this.sleepWithCancel(delayMs, epoch);
    }
  }

  private sleepWithCancel(delayMs: number, epoch: number): Promise<void> {
    if (this.stopped || this.lifecycleEpoch !== epoch) return Promise.resolve();
    return new Promise<void>((resolve) => {
      let settled = false;
      const finish = () => {
        if (settled) return;
        settled = true;
        this.backoffTimer = null;
        this.backoffCancel = null;
        resolve();
      };
      this.backoffCancel = finish;
      this.backoffTimer = setTimeout(finish, delayMs);
    });
  }
}
