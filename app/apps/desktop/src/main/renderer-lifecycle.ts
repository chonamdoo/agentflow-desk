import {
  DEFAULT_SCHEDULER,
  freezeWindowBounds,
  SAFE_GUARD_ID_RE,
  sanitizeInternalRoute,
  sanitizeSessionId,
  validateBoundedInt,
  validateLifecycleCallbacks,
} from "./renderer-lifecycle-helpers";
import {
  DEFAULT_ANTI_THRASH_COOLDOWN_MS,
  DEFAULT_IDLE_RECYCLE_MS,
  DEFAULT_RETRY_BACKOFF_MS,
  type LifecycleTimerScheduler,
  MAX_ANTI_THRASH_COOLDOWN_MS,
  MAX_IDLE_RECYCLE_MS,
  MIN_IDLE_RECYCLE_MS,
  type RecycleAttemptResult,
  type RecycleBlockedReason,
  type RecycleReason,
  type RendererLifecycleDiagnostics,
  RendererLifecycleError,
  type RendererLifecycleOptions,
  type RendererStateSnapshot,
  type RendererUiState,
  type RendererWindowHandle,
  type SnapshotReason,
  type WakeReason,
} from "./renderer-lifecycle-types";

export {
  DEFAULT_ANTI_THRASH_COOLDOWN_MS,
  DEFAULT_IDLE_RECYCLE_MS,
  DEFAULT_RETRY_BACKOFF_MS,
  type LifecycleTimerScheduler,
  MAX_ANTI_THRASH_COOLDOWN_MS,
  MAX_IDLE_RECYCLE_MS,
  MIN_IDLE_RECYCLE_MS,
  type RecycleAttemptResult,
  type RecycleBlockedReason,
  type RecycleReason,
  type RendererLifecycleDiagnostics,
  RendererLifecycleError,
  type RendererLifecycleOptions,
  type RendererStateSnapshot,
  type RendererUiState,
  type RendererWindowBounds,
  type RendererWindowHandle,
  type SnapshotReason,
  type WakeReason,
} from "./renderer-lifecycle-types";

export class RendererLifecycleController {
  private readonly idleRecycleMs: number;
  private readonly antiThrashCooldownMs: number;
  private readonly retryBackoffMs: number;
  private readonly scheduler: LifecycleTimerScheduler;
  private readonly opts: RendererLifecycleOptions;
  private window: RendererWindowHandle | null = null;
  private hiddenSinceMs: number | null = null;
  private lastWakeAtMs: number | null = null;
  private pendingTimer: unknown | null = null;
  private pendingRecycleAtMs: number | null = null;
  private lastSnapshot: RendererStateSnapshot | null = null;
  private lastKnownRoute: string | null = null;
  private lastKnownSessionId: string | null = null;
  private readonly activeGuardTokens = new Map<symbol, string>();
  private paused = false;
  private quitting = false;
  private disposed = false;
  private lifecycleGeneration = 0;
  private inFlightWake: Promise<RendererWindowHandle | null> | null = null;
  private inFlightRecycle: Promise<RecycleAttemptResult> | null = null;
  private pendingWakeOverride: RendererUiState | null = null;
  private recycleCount = 0;
  private wakeCount = 0;

  constructor(opts: RendererLifecycleOptions) {
    validateLifecycleCallbacks(opts);
    this.idleRecycleMs = validateBoundedInt(
      opts.idleRecycleMs,
      DEFAULT_IDLE_RECYCLE_MS,
      MIN_IDLE_RECYCLE_MS,
      MAX_IDLE_RECYCLE_MS,
      "idleRecycleMs",
    );
    this.antiThrashCooldownMs = validateBoundedInt(
      opts.antiThrashCooldownMs,
      DEFAULT_ANTI_THRASH_COOLDOWN_MS,
      0,
      MAX_ANTI_THRASH_COOLDOWN_MS,
      "antiThrashCooldownMs",
    );
    this.retryBackoffMs = validateBoundedInt(
      opts.retryBackoffMs,
      Math.min(this.idleRecycleMs, DEFAULT_RETRY_BACKOFF_MS),
      MIN_IDLE_RECYCLE_MS,
      MAX_IDLE_RECYCLE_MS,
      "retryBackoffMs",
    );
    this.scheduler = opts.scheduler ?? DEFAULT_SCHEDULER;
    this.opts = opts;
  }

  attachWindow(window: RendererWindowHandle): void {
    if (this.disposed || this.quitting) {
      throw new RendererLifecycleError(
        "lifecycle_inactive",
        "Cannot attach window after quit or disposal",
      );
    }
    if (this.inFlightWake !== null) {
      throw new RendererLifecycleError(
        "wake_in_flight",
        "Cannot attach window while wake is in flight",
      );
    }
    if (this.inFlightRecycle !== null) {
      throw new RendererLifecycleError(
        "recycle_in_flight",
        "Cannot attach window while recycle is in flight",
      );
    }
    if (this.window && this.window !== window && !this.window.isDestroyed()) {
      throw new RendererLifecycleError(
        "window_already_attached",
        "A live window is already attached; close or recycle it first",
      );
    }
    this.window = window;
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
  }

  updateUiState(state: RendererUiState): void {
    if (state.route !== undefined) {
      this.lastKnownRoute = sanitizeInternalRoute(state.route);
    }
    if (state.activeSessionId !== undefined) {
      this.lastKnownSessionId = sanitizeSessionId(state.activeSessionId);
    }
  }

  acquireGuard(guardId: string): () => void {
    if (typeof guardId !== "string") {
      throw new RendererLifecycleError("invalid_guard_id", "Guard identifier must be a string");
    }
    const trimmed = guardId.trim();
    if (!SAFE_GUARD_ID_RE.test(trimmed)) {
      throw new RendererLifecycleError(
        "invalid_guard_id",
        `Guard identifier must match ${SAFE_GUARD_ID_RE.source}`,
      );
    }
    const token = Symbol(trimmed);
    this.activeGuardTokens.set(token, trimmed);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (!this.activeGuardTokens.delete(token)) return;
      if (this.activeGuardTokens.size === 0 && this.hiddenSinceMs !== null) {
        this.scheduleIdleRecycle(0);
      }
    };
  }

  pause(): void {
    this.paused = true;
    this.cancelPendingTimer();
  }

  resume(): void {
    if (this.disposed || this.quitting) return;
    this.paused = false;
    if (this.hiddenSinceMs !== null) {
      this.scheduleIdleRecycle(0);
    }
  }

  onWindowHidden(): void {
    if (this.disposed || this.quitting) return;
    if (!this.window || this.window.isDestroyed()) return;
    if (this.hiddenSinceMs === null) {
      this.hiddenSinceMs = this.scheduler.nowMs();
    }
    if (!this.paused && this.activeGuardTokens.size === 0) {
      this.scheduleIdleRecycle(0);
    }
  }

  onWindowShown(): void {
    this.hiddenSinceMs = null;
    this.lastWakeAtMs = this.scheduler.nowMs();
    this.cancelPendingTimer();
  }

  onWindowFocused(): void {
    this.hiddenSinceMs = null;
    this.lastWakeAtMs = this.scheduler.nowMs();
    this.cancelPendingTimer();
  }

  onWindowClosedExternally(): void {
    this.window = null;
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
  }

  async forceRecycleIfHidden(): Promise<RecycleAttemptResult> {
    return this.attemptRecycle("force_hidden");
  }

  async wake(reason: WakeReason, override?: RendererUiState): Promise<RendererWindowHandle | null> {
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
    if (this.disposed || this.quitting) return null;
    if (override) {
      this.mergePendingOverride(override);
    }
    if (this.inFlightRecycle !== null) {
      this.lifecycleGeneration += 1;
      try {
        await this.inFlightRecycle;
      } catch {}
      if (this.disposed || this.quitting) return null;
    }
    if (this.inFlightWake !== null) {
      return this.inFlightWake;
    }

    const generation = this.lifecycleGeneration;
    const wakePromise =
      this.window && !this.window.isDestroyed()
        ? this.wakeLiveWindow(this.window, reason, generation)
        : this.recreateWindowSingleFlight(reason, generation);
    this.inFlightWake = wakePromise;
    try {
      return await wakePromise;
    } finally {
      if (this.inFlightWake === wakePromise) {
        this.inFlightWake = null;
      }
    }
  }

  onAppQuit(): void {
    this.quitting = true;
    this.lifecycleGeneration += 1;
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
    this.activeGuardTokens.clear();
  }

  dispose(): void {
    this.disposed = true;
    this.quitting = true;
    this.lifecycleGeneration += 1;
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
    this.activeGuardTokens.clear();
  }

  getDiagnostics(): RendererLifecycleDiagnostics {
    const hasLiveWindow = this.window !== null && !this.window.isDestroyed();
    const phase =
      this.disposed || this.quitting
        ? "disposed"
        : this.inFlightWake !== null
          ? "waking"
          : hasLiveWindow
            ? this.pendingTimer !== null
              ? "hidden_armed"
              : "live"
            : this.recycleCount > 0
              ? "recycled"
              : "idle_no_window";

    return Object.freeze({
      phase,
      hasLiveWindow,
      isHidden: this.hiddenSinceMs !== null,
      isPaused: this.paused,
      isQuitting: this.quitting,
      isDisposed: this.disposed,
      activeGuards: Object.freeze(Array.from(new Set(this.activeGuardTokens.values())).sort()),
      activeGuardHolders: this.activeGuardTokens.size,
      recycleCount: this.recycleCount,
      wakeCount: this.wakeCount,
      pendingRecycleAtMs: this.pendingRecycleAtMs,
      lastSnapshot: this.lastSnapshot,
    });
  }

  private mergePendingOverride(override: RendererUiState): void {
    const route =
      override.route !== undefined
        ? sanitizeInternalRoute(override.route)
        : this.pendingWakeOverride?.route;
    const activeSessionId =
      override.activeSessionId !== undefined
        ? sanitizeSessionId(override.activeSessionId)
        : this.pendingWakeOverride?.activeSessionId;
    this.pendingWakeOverride = {
      ...(route !== undefined ? { route } : {}),
      ...(activeSessionId !== undefined ? { activeSessionId } : {}),
    };
  }

  private isGenerationStale(generation: number): boolean {
    return this.disposed || this.quitting || this.lifecycleGeneration !== generation;
  }

  private async wakeLiveWindow(
    live: RendererWindowHandle,
    reason: WakeReason,
    generation: number,
  ): Promise<RendererWindowHandle | null> {
    let appliedSnapshot: RendererStateSnapshot | null = null;
    while (this.pendingWakeOverride !== null) {
      const batchOverride = this.pendingWakeOverride;
      const nextSnapshot = this.buildSnapshot(live, "live_wake", batchOverride);
      if (this.opts.restoreUiState) {
        await this.opts.restoreUiState(live, nextSnapshot);
        if (this.isGenerationStale(generation) || live.isDestroyed()) {
          return null;
        }
      }
      appliedSnapshot = nextSnapshot;
      if (this.pendingWakeOverride === batchOverride) {
        this.pendingWakeOverride = null;
      }
    }
    this.lastWakeAtMs = this.scheduler.nowMs();
    this.wakeCount += 1;
    if (!live.isDestroyed()) {
      if (live.isMinimized()) live.restore();
      live.show();
      live.focus();
      this.notifyRestoredSafely(live, appliedSnapshot, reason);
      return live;
    }
    return null;
  }

  private async recreateWindowSingleFlight(
    reason: WakeReason,
    generation: number,
  ): Promise<RendererWindowHandle | null> {
    const initialSnapshot = this.buildEffectiveRestoreSnapshot(this.pendingWakeOverride);
    const created = await this.opts.createWindow(initialSnapshot, reason);

    if (this.isGenerationStale(generation)) {
      if (!created.isDestroyed()) created.destroy();
      return null;
    }

    let appliedSnapshot = initialSnapshot;
    let appliedInitialRestore = false;
    while (!appliedInitialRestore || this.pendingWakeOverride !== null) {
      appliedInitialRestore = true;
      const batchOverride = this.pendingWakeOverride;
      const restoreSnapshot = this.buildEffectiveRestoreSnapshot(batchOverride);
      if (restoreSnapshot && this.opts.restoreUiState) {
        try {
          await this.opts.restoreUiState(created, restoreSnapshot);
        } catch (err) {
          if (!created.isDestroyed()) created.destroy();
          if (this.isGenerationStale(generation)) return null;
          throw err;
        }
        if (this.isGenerationStale(generation)) {
          if (!created.isDestroyed()) created.destroy();
          return null;
        }
      }
      appliedSnapshot = restoreSnapshot;
      if (this.pendingWakeOverride === batchOverride) {
        this.pendingWakeOverride = null;
      }
    }

    if (created.isDestroyed()) return null;
    this.window = created;
    this.lastWakeAtMs = this.scheduler.nowMs();
    this.hiddenSinceMs = null;
    this.wakeCount += 1;
    if (created.isMinimized()) created.restore();
    created.show();
    created.focus();
    this.notifyRestoredSafely(created, appliedSnapshot, reason);
    return created;
  }

  private buildEffectiveRestoreSnapshot(
    override: RendererUiState | null,
  ): RendererStateSnapshot | null {
    if (!this.lastSnapshot && !override) return null;
    const base = this.lastSnapshot;
    const route =
      override?.route !== undefined
        ? sanitizeInternalRoute(override.route)
        : (base?.route ?? this.lastKnownRoute);
    const activeSessionId =
      override?.activeSessionId !== undefined
        ? sanitizeSessionId(override.activeSessionId)
        : (base?.activeSessionId ?? this.lastKnownSessionId);
    if (!base) {
      return Object.freeze({
        route,
        activeSessionId,
        bounds: null,
        capturedAtMs: this.scheduler.nowMs(),
        reason: "cold_wake_override",
      });
    }
    return Object.freeze({ ...base, route, activeSessionId });
  }

  private evaluateRecycleSafety(reason: RecycleReason): RecycleBlockedReason | null {
    if (this.disposed) return "disposed";
    if (this.quitting) return "quitting";
    if (this.paused) return "paused";
    if (this.inFlightWake !== null) return "wake_in_flight";
    if (this.inFlightRecycle !== null) return "recycle_in_flight";
    if (!this.window) return "no_window";
    if (this.window.isDestroyed()) return "already_destroyed";
    if (this.window.isVisible()) return "window_visible";
    if (this.window.isFocused()) return "window_focused";
    if (this.window.isDevToolsOpened()) return "devtools_open";
    if (this.activeGuardTokens.size > 0) return "active_guard";
    if (this.opts.canRecycle) {
      let allowed = false;
      try {
        allowed = this.opts.canRecycle() === true;
      } catch {
        allowed = false;
      }
      if (!allowed) return "external_guard_active";
    }
    if (reason === "idle_timeout") {
      const nowMs = this.scheduler.nowMs();
      if (this.hiddenSinceMs === null || nowMs - this.hiddenSinceMs < this.idleRecycleMs) {
        return "idle_threshold_not_met";
      }
      if (this.lastWakeAtMs !== null && nowMs - this.lastWakeAtMs < this.antiThrashCooldownMs) {
        return "anti_thrash_cooldown";
      }
    }
    return null;
  }

  private attemptRecycle(reason: RecycleReason): Promise<RecycleAttemptResult> {
    const blockedBy = this.evaluateRecycleSafety(reason);
    if (blockedBy !== null) {
      if (reason === "idle_timeout" && this.hiddenSinceMs !== null) {
        if (blockedBy === "devtools_open" || blockedBy === "external_guard_active") {
          this.scheduleIdleRecycle(this.retryBackoffMs);
        } else if (blockedBy === "idle_threshold_not_met" || blockedBy === "anti_thrash_cooldown") {
          this.scheduleIdleRecycle(0);
        }
      }
      return Promise.resolve({ recycled: false, blockedBy });
    }

    const target = this.window;
    if (!target) return Promise.resolve({ recycled: false, blockedBy: "no_window" });

    const snapshot = this.buildSnapshot(target, reason, null);
    if (!this.opts.flushState) {
      return Promise.resolve(this.completeDestroyAndCommit(target, snapshot, reason));
    }

    const generation = this.lifecycleGeneration;
    const flushFn = this.opts.flushState;
    const recyclePromise = (async (): Promise<RecycleAttemptResult> => {
      try {
        await flushFn(target, snapshot);
      } catch (err) {
        this.safeLog(`renderer-lifecycle: flushState threw: ${String(err)}`);
        if (reason === "idle_timeout" && this.hiddenSinceMs !== null && !target.isDestroyed()) {
          this.scheduleIdleRecycle(this.retryBackoffMs);
        }
        return { recycled: false, blockedBy: "flush_failed" };
      }

      if (this.isGenerationStale(generation)) {
        const postBlock = this.disposed
          ? "disposed"
          : this.quitting
            ? "quitting"
            : "wake_in_flight";
        return { recycled: false, blockedBy: postBlock };
      }
      if (this.window !== target) {
        return { recycled: false, blockedBy: "no_window" };
      }

      const recheckBlocked = this.evaluateRecycleSafetyIgnoringInFlightRecycle(reason);
      if (recheckBlocked !== null) {
        if (reason === "idle_timeout" && this.hiddenSinceMs !== null) {
          if (recheckBlocked === "devtools_open" || recheckBlocked === "external_guard_active") {
            this.scheduleIdleRecycle(this.retryBackoffMs);
          } else if (
            recheckBlocked === "idle_threshold_not_met" ||
            recheckBlocked === "anti_thrash_cooldown"
          ) {
            this.scheduleIdleRecycle(0);
          }
        }
        return { recycled: false, blockedBy: recheckBlocked };
      }

      return this.completeDestroyAndCommit(target, snapshot, reason);
    })();

    this.inFlightRecycle = recyclePromise;
    void recyclePromise.finally(() => {
      if (this.inFlightRecycle === recyclePromise) {
        this.inFlightRecycle = null;
      }
    });
    return recyclePromise;
  }

  private evaluateRecycleSafetyIgnoringInFlightRecycle(
    reason: RecycleReason,
  ): RecycleBlockedReason | null {
    const saved = this.inFlightRecycle;
    this.inFlightRecycle = null;
    try {
      return this.evaluateRecycleSafety(reason);
    } finally {
      this.inFlightRecycle = saved;
    }
  }

  private completeDestroyAndCommit(
    target: RendererWindowHandle,
    snapshot: RendererStateSnapshot,
    reason: RecycleReason,
  ): RecycleAttemptResult {
    this.cancelPendingTimer();
    try {
      target.destroy();
    } catch (err) {
      this.safeLog(`renderer-lifecycle: destroy threw: ${String(err)}`);
      if (reason === "idle_timeout" && this.hiddenSinceMs !== null && !target.isDestroyed()) {
        this.scheduleIdleRecycle(this.retryBackoffMs);
      }
      return { recycled: false, blockedBy: "destroy_failed" };
    }

    this.lastSnapshot = snapshot;
    this.lastKnownRoute = snapshot.route;
    this.lastKnownSessionId = snapshot.activeSessionId;
    this.window = null;
    this.hiddenSinceMs = null;
    this.recycleCount += 1;
    this.safeLog(`renderer-lifecycle: recycled hidden renderer (${reason})`);
    try {
      this.opts.onRecycled?.(snapshot);
    } catch (err) {
      this.safeLog(`renderer-lifecycle: onRecycled threw: ${String(err)}`);
    }
    return { recycled: true, snapshot };
  }

  private buildSnapshot(
    win: RendererWindowHandle,
    reason: SnapshotReason,
    override: RendererUiState | null,
  ): RendererStateSnapshot {
    let captured: RendererUiState | null | undefined;
    if (this.opts.captureUiState) {
      try {
        captured = this.opts.captureUiState();
      } catch (err) {
        this.safeLog(`renderer-lifecycle: captureUiState failed: ${String(err)}`);
      }
    }
    const route =
      override?.route !== undefined
        ? sanitizeInternalRoute(override.route)
        : captured?.route !== undefined
          ? sanitizeInternalRoute(captured.route)
          : this.lastKnownRoute;
    const activeSessionId =
      override?.activeSessionId !== undefined
        ? sanitizeSessionId(override.activeSessionId)
        : captured?.activeSessionId !== undefined
          ? sanitizeSessionId(captured.activeSessionId)
          : this.lastKnownSessionId;

    return Object.freeze({
      route,
      activeSessionId,
      bounds: freezeWindowBounds(win),
      capturedAtMs: this.scheduler.nowMs(),
      reason,
    });
  }

  private scheduleIdleRecycle(minDelayMs: number): void {
    this.cancelPendingTimer();
    if (this.disposed || this.quitting || this.paused) return;
    if (!this.window || this.window.isDestroyed() || this.hiddenSinceMs === null) return;

    const nowMs = this.scheduler.nowMs();
    const idleRemainingMs = Math.max(0, this.hiddenSinceMs + this.idleRecycleMs - nowMs);
    const cooldownRemainingMs =
      this.lastWakeAtMs !== null
        ? Math.max(0, this.lastWakeAtMs + this.antiThrashCooldownMs - nowMs)
        : 0;
    const delayMs = Math.max(1, minDelayMs, idleRemainingMs, cooldownRemainingMs);

    this.pendingRecycleAtMs = nowMs + delayMs;
    const generation = this.lifecycleGeneration;
    this.pendingTimer = this.scheduler.setTimeout(() => {
      this.pendingTimer = null;
      this.pendingRecycleAtMs = null;
      if (this.lifecycleGeneration !== generation) return;
      try {
        void this.attemptRecycle("idle_timeout").catch((err) => {
          this.safeLog(`renderer-lifecycle: idle timer recycle error: ${String(err)}`);
        });
      } catch (err) {
        this.safeLog(`renderer-lifecycle: idle timer recycle error: ${String(err)}`);
      }
    }, delayMs);
  }

  private cancelPendingTimer(): void {
    if (this.pendingTimer !== null) {
      this.scheduler.clearTimeout(this.pendingTimer);
      this.pendingTimer = null;
    }
    this.pendingRecycleAtMs = null;
  }

  private notifyRestoredSafely(
    win: RendererWindowHandle,
    snapshot: RendererStateSnapshot | null,
    reason: WakeReason,
  ): void {
    try {
      this.opts.onRestored?.(win, snapshot, reason);
    } catch (err) {
      this.safeLog(`renderer-lifecycle: onRestored threw: ${String(err)}`);
    }
  }

  private safeLog(message: string): void {
    try {
      this.opts.log?.(message);
    } catch {}
  }
}
