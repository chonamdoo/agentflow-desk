import { homedir } from "node:os";
import { type AfBoardAllSnapshot, type ProjectionDb, parseBoardSnapshot } from "./projection-db";

export interface ProjectorCall {
  argv: string[];
  cwd: string;
  kind: "read" | "write";
  timeoutMs?: number;
  human?: boolean;
  onLine?: (line: string) => void;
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

export interface ProjectorOptions {
  db: ProjectionDb;
  invoke: ProjectorInvoker;
  watch?: WatchSpawner;
  cwd?: string;
  pollIntervalMs?: number;
  reconcileIntervalMs?: number;
  reconcileTimeoutS?: number;
  watchTimeoutMs?: number;
  watchBackoffBaseMs?: number;
  watchBackoffMaxMs?: number;
  watchHealthyAfterMs?: number;
  onSnapshot?: (snapshot: AfBoardAllSnapshot) => void;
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
  private readonly pollIntervalMs: number;
  private readonly reconcileIntervalMs: number;
  private readonly reconcileTimeoutS: number;
  private readonly watchTimeoutMs: number;
  private readonly watchBackoffBaseMs: number;
  private readonly watchBackoffMaxMs: number;
  private readonly watchHealthyAfterMs: number;
  private readonly onSnapshot: ((snapshot: AfBoardAllSnapshot) => void) | undefined;
  private readonly onWatchError: ((notice: WatchErrorNotice) => void) | undefined;
  private readonly onWatchRecovered: (() => void) | undefined;
  private readonly onError: ((error: unknown) => void) | undefined;

  private started = false;
  private stopped = false;
  private startPromise: Promise<void> | null = null;
  private pollTimer: ReturnType<typeof setInterval> | null = null;
  private reconcileTimer: ReturnType<typeof setInterval> | null = null;
  private backoffTimer: ReturnType<typeof setTimeout> | null = null;
  private backoffCancel: (() => void) | null = null;
  private healthyTimer: ReturnType<typeof setTimeout> | null = null;
  private activeWatch: WatchProcess | null = null;

  private inFlightRefresh: Promise<void> | null = null;
  private pendingRefresh = false;
  private nextRefreshWaiters: Array<() => void> = [];
  private inFlightReconcile: Promise<void> | null = null;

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

  constructor(options: ProjectorOptions) {
    this.db = options.db;
    this.invoke = options.invoke;
    this.watchSpawner = options.watch;
    this.cwd = options.cwd ?? homedir();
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
    this.started = true;
    this.stopped = false;

    const startup = (async () => {
      await this.refresh();
      if (this.stopped) return;

      void this.runWatchLoop();

      this.pollTimer = setInterval(() => {
        if (this.stopped) return;
        void this.refresh();
      }, this.pollIntervalMs);

      this.reconcileTimer = setInterval(() => {
        if (this.stopped) return;
        void this.reconcile();
      }, this.reconcileIntervalMs);
    })();
    this.startPromise = startup;
    return startup;
  }

  stop(): void {
    this.stopped = true;
    this.started = false;
    this.startPromise = null;
    this.watchStatus = "stopped";
    this.pendingRefresh = false;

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
      current.stop();
    }

    const waiters = this.nextRefreshWaiters.splice(0);
    for (const resolve of waiters) {
      resolve();
    }
  }

  refresh(): Promise<void> {
    if (this.stopped) {
      return Promise.resolve();
    }
    if (this.inFlightRefresh !== null) {
      this.pendingRefresh = true;
      return new Promise<void>((resolve) => {
        this.nextRefreshWaiters.push(resolve);
      });
    }

    const run = this.executeRefreshLoop().finally(() => {
      this.inFlightRefresh = null;
      const waiters = this.nextRefreshWaiters.splice(0);
      for (const resolve of waiters) {
        resolve();
      }
    });
    this.inFlightRefresh = run;
    return run;
  }

  reconcile(): Promise<void> {
    if (this.stopped) {
      return Promise.resolve();
    }
    if (this.inFlightReconcile !== null) {
      return this.inFlightReconcile;
    }

    const run = this.executeReconcile().finally(() => {
      this.inFlightReconcile = null;
    });
    this.inFlightReconcile = run;
    return run;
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

  private async executeRefreshLoop(): Promise<void> {
    while (!this.stopped) {
      this.pendingRefresh = false;
      const waitersForThisPass = this.nextRefreshWaiters.splice(0);
      try {
        await this.executeSingleBoardRefresh();
      } finally {
        for (const resolve of waitersForThisPass) {
          resolve();
        }
      }
      if (!this.pendingRefresh || this.stopped) {
        break;
      }
    }
  }

  private async executeSingleBoardRefresh(): Promise<void> {
    if (this.stopped) return;
    this.refreshCount += 1;
    try {
      const result = await this.invoke({
        argv: ["status", "--all", "--board"],
        cwd: this.cwd,
        kind: "read",
        human: false,
      });
      if (this.stopped) return;
      if (result.timedOut || result.code !== 0) {
        this.onError?.(
          new Error(
            `af status --all --board failed (code=${result.code}, timedOut=${result.timedOut}): ${result.stderr}`,
          ),
        );
        return;
      }
      const snapshot = parseBoardSnapshot(result.stdout);
      if (this.stopped) return;
      this.db.applySnapshot(snapshot);
      this.lastRefreshAt = Date.now();
      this.onSnapshot?.(snapshot);
    } catch (err) {
      if (!this.stopped) {
        this.onError?.(err);
      }
    }
  }

  private async executeReconcile(): Promise<void> {
    if (this.stopped) return;
    this.reconcileCount += 1;
    try {
      const result = await this.invoke({
        argv: ["reconcile", "--all", "--timeout", String(this.reconcileTimeoutS)],
        cwd: this.cwd,
        kind: "write",
        human: false,
      });
      if (this.stopped) return;
      this.lastReconcileAt = Date.now();
      if (result.timedOut || (result.code !== 0 && result.code !== 4)) {
        this.onError?.(
          new Error(
            `af reconcile --all failed (code=${result.code}, timedOut=${result.timedOut}): ${result.stderr}`,
          ),
        );
      }
    } catch (err) {
      if (!this.stopped) {
        this.onError?.(err);
      }
    }
  }

  private startWatchProcess(call: ProjectorCall): WatchProcess {
    if (this.watchSpawner) {
      return this.watchSpawner(call);
    }
    let stoppedLocally = false;
    const wrappedCall: ProjectorCall = {
      ...call,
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
      },
    };
  }

  private resetWatchHealth(): void {
    const wasAlerting = this.inboxAlert;
    this.consecutiveErrors = 0;
    this.inboxAlert = false;
    this.lastError = null;
    if (!this.stopped) {
      this.watchStatus = "watching";
    }
    if (wasAlerting) {
      this.onWatchRecovered?.();
    }
  }

  private async runWatchLoop(): Promise<void> {
    while (!this.stopped) {
      this.watchStartCount += 1;
      this.watchStatus = "watching";

      if (this.healthyTimer !== null) {
        clearTimeout(this.healthyTimer);
      }
      this.healthyTimer = setTimeout(() => {
        this.healthyTimer = null;
        if (!this.stopped && this.consecutiveErrors > 0) {
          this.resetWatchHealth();
        }
      }, this.watchHealthyAfterMs);

      const processHandle = this.startWatchProcess({
        argv: ["status", "--all", "--watch", "--events"],
        cwd: this.cwd,
        kind: "read",
        timeoutMs: this.watchTimeoutMs,
        human: false,
        onLine: (line) => {
          if (this.stopped || line.trim().length === 0) return;
          if (this.consecutiveErrors > 0 || this.inboxAlert) {
            this.resetWatchHealth();
          }
          void this.refresh();
        },
      });
      this.activeWatch = processHandle;

      let exitResult: ProjectorResult | null = null;
      let thrownError: unknown = null;
      try {
        exitResult = await processHandle.result;
      } catch (err) {
        thrownError = err;
      } finally {
        if (this.healthyTimer !== null) {
          clearTimeout(this.healthyTimer);
          this.healthyTimer = null;
        }
        if (this.activeWatch === processHandle) {
          this.activeWatch = null;
        }
      }

      if (this.stopped) break;

      if (
        thrownError === null &&
        exitResult !== null &&
        exitResult.code === 1 &&
        !exitResult.timedOut
      ) {
        this.exitOneRestarts += 1;
        this.resetWatchHealth();
        void this.refresh();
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

      if (this.consecutiveErrors >= 2) {
        this.inboxAlert = true;
        this.onWatchError?.(notice);
      }

      const exponent = Math.min(this.consecutiveErrors - 1, 10);
      const delayMs = Math.min(this.watchBackoffBaseMs * 2 ** exponent, this.watchBackoffMaxMs);
      await this.sleepWithCancel(delayMs);
    }
  }

  private sleepWithCancel(delayMs: number): Promise<void> {
    if (this.stopped) return Promise.resolve();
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
