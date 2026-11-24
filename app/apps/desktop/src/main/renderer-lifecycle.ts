import {
  DEFAULT_ANTI_THRASH_COOLDOWN_MS,
  DEFAULT_IDLE_RECYCLE_MS,
  DEFAULT_SCHEDULER,
  freezeWindowBounds,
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
  SAFE_GUARD_ID_RE,
  sanitizeInternalRoute,
  sanitizeSessionId,
  validateBoundedInt,
  type WakeReason,
} from "./renderer-lifecycle-types";

export {
  DEFAULT_ANTI_THRASH_COOLDOWN_MS,
  DEFAULT_IDLE_RECYCLE_MS,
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
  type WakeReason,
} from "./renderer-lifecycle-types";

export class RendererLifecycleController {
  private readonly idleRecycleMs: number;
  private readonly antiThrashCooldownMs: number;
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
  private readonly activeGuards = new Set<string>();
  private paused = false;
  private quitting = false;
  private disposed = false;
  private lifecycleGeneration = 0;
  private inFlightWake: Promise<RendererWindowHandle | null> | null = null;
  private pendingWakeOverride: RendererUiState | null = null;
  private recycleCount = 0;
  private wakeCount = 0;

  constructor(opts: RendererLifecycleOptions) {
    if (typeof opts.createWindow !== "function") {
      throw new RendererLifecycleError(
        "invalid_lifecycle_config",
        "createWindow must be a function",
      );
    }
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
    const trimmed = guardId.trim();
    if (!SAFE_GUARD_ID_RE.test(trimmed)) {
      throw new RendererLifecycleError(
        "invalid_guard_id",
        `Guard identifier must match ${SAFE_GUARD_ID_RE.source}`,
      );
    }
    this.activeGuards.add(trimmed);
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.activeGuards.delete(trimmed);
      if (this.activeGuards.size === 0 && this.hiddenSinceMs !== null) {
        this.scheduleIdleRecycle();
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
      this.scheduleIdleRecycle();
    }
  }

  onWindowHidden(): void {
    if (this.disposed || this.quitting) return;
    if (!this.window || this.window.isDestroyed()) return;
    if (this.hiddenSinceMs === null) {
      this.hiddenSinceMs = this.scheduler.nowMs();
    }
    if (!this.paused) {
      this.scheduleIdleRecycle();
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

  forceRecycleIfHidden(): RecycleAttemptResult {
    return this.attemptRecycle("force_hidden");
  }

  async wake(reason: WakeReason, override?: RendererUiState): Promise<RendererWindowHandle | null> {
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();

    if (this.disposed || this.quitting) return null;

    if (override) {
      this.mergePendingOverride(override);
    }

    if (this.window && !this.window.isDestroyed()) {
      const live = this.window;
      const effectiveOverride = this.consumePendingOverride();
      this.lastWakeAtMs = this.scheduler.nowMs();
      this.wakeCount += 1;
      if (effectiveOverride && this.opts.restoreUiState) {
        const currentSnapshot = this.buildSnapshot(live, "force_hidden", effectiveOverride);
        await this.opts.restoreUiState(live, currentSnapshot);
      }
      if (!live.isDestroyed()) {
        if (live.isMinimized()) live.restore();
        live.show();
        live.focus();
        this.opts.onRestored?.(live, this.lastSnapshot, reason);
      }
      return live.isDestroyed() ? null : live;
    }

    if (this.inFlightWake !== null) {
      return this.inFlightWake;
    }

    const generation = this.lifecycleGeneration;
    const wakePromise = this.recreateWindowSingleFlight(reason, generation);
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
    this.activeGuards.clear();
  }

  dispose(): void {
    this.disposed = true;
    this.quitting = true;
    this.lifecycleGeneration += 1;
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
    this.activeGuards.clear();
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
      activeGuards: Object.freeze([...this.activeGuards].sort()),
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

  private consumePendingOverride(): RendererUiState | null {
    const current = this.pendingWakeOverride;
    this.pendingWakeOverride = null;
    return current;
  }

  private async recreateWindowSingleFlight(
    reason: WakeReason,
    generation: number,
  ): Promise<RendererWindowHandle | null> {
    const initialSnapshot = this.buildEffectiveRestoreSnapshot(this.consumePendingOverride());
    const created = await this.opts.createWindow(initialSnapshot, reason);

    if (this.disposed || this.quitting || this.lifecycleGeneration !== generation) {
      if (!created.isDestroyed()) {
        created.destroy();
      }
      return null;
    }

    this.window = created;
    this.lastWakeAtMs = this.scheduler.nowMs();
    this.hiddenSinceMs = null;
    this.wakeCount += 1;

    const lateOverride = this.consumePendingOverride();
    const restoreSnapshot = lateOverride
      ? this.buildEffectiveRestoreSnapshot(lateOverride)
      : initialSnapshot;

    if (restoreSnapshot && this.opts.restoreUiState) {
      await this.opts.restoreUiState(created, restoreSnapshot);
      if (this.disposed || this.quitting || this.lifecycleGeneration !== generation) {
        if (!created.isDestroyed()) {
          created.destroy();
        }
        this.window = null;
        return null;
      }
    }

    if (!created.isDestroyed()) {
      if (created.isMinimized()) created.restore();
      created.show();
      created.focus();
      this.opts.onRestored?.(created, restoreSnapshot, reason);
      return created;
    }
    this.window = null;
    return null;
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
        bounds: Object.freeze({ x: 0, y: 0, width: 1440, height: 900, maximized: false }),
        capturedAtMs: this.scheduler.nowMs(),
        reason: "force_hidden",
      });
    }
    return Object.freeze({
      ...base,
      route,
      activeSessionId,
    });
  }

  private evaluateRecycleSafety(reason: RecycleReason): RecycleBlockedReason | null {
    if (this.disposed) return "disposed";
    if (this.quitting) return "quitting";
    if (this.paused) return "paused";
    if (this.inFlightWake !== null) return "wake_in_flight";
    if (!this.window) return "no_window";
    if (this.window.isDestroyed()) return "already_destroyed";
    if (this.window.isVisible()) return "window_visible";
    if (this.window.isFocused()) return "window_focused";
    if (this.window.isDevToolsOpened()) return "devtools_open";
    if (this.activeGuards.size > 0) return "active_guard";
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

  private attemptRecycle(reason: RecycleReason): RecycleAttemptResult {
    const blockedBy = this.evaluateRecycleSafety(reason);
    if (blockedBy !== null) {
      if (
        reason === "idle_timeout" &&
        this.hiddenSinceMs !== null &&
        (blockedBy === "devtools_open" ||
          blockedBy === "active_guard" ||
          blockedBy === "external_guard_active" ||
          blockedBy === "idle_threshold_not_met" ||
          blockedBy === "anti_thrash_cooldown")
      ) {
        this.scheduleIdleRecycle();
      }
      return { recycled: false, blockedBy };
    }

    const target = this.window;
    if (!target) {
      return { recycled: false, blockedBy: "no_window" };
    }

    const snapshot = this.buildSnapshot(target, reason, null);
    this.lastSnapshot = snapshot;
    this.lastKnownRoute = snapshot.route;
    this.lastKnownSessionId = snapshot.activeSessionId;
    this.window = null;
    this.hiddenSinceMs = null;
    this.cancelPendingTimer();
    this.recycleCount += 1;

    target.destroy();
    this.opts.log?.(`renderer-lifecycle: recycled hidden renderer (${reason})`);
    this.opts.onRecycled?.(snapshot);
    return { recycled: true, snapshot };
  }

  private buildSnapshot(
    win: RendererWindowHandle,
    reason: RecycleReason,
    override: RendererUiState | null,
  ): RendererStateSnapshot {
    let captured: RendererUiState | null | undefined;
    if (this.opts.captureUiState) {
      try {
        captured = this.opts.captureUiState();
      } catch (err) {
        this.opts.log?.(`renderer-lifecycle: captureUiState failed: ${String(err)}`);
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

  private scheduleIdleRecycle(): void {
    this.cancelPendingTimer();
    if (this.disposed || this.quitting || this.paused) return;
    if (!this.window || this.window.isDestroyed() || this.hiddenSinceMs === null) return;

    const nowMs = this.scheduler.nowMs();
    const idleRemainingMs = Math.max(0, this.hiddenSinceMs + this.idleRecycleMs - nowMs);
    const cooldownRemainingMs =
      this.lastWakeAtMs !== null
        ? Math.max(0, this.lastWakeAtMs + this.antiThrashCooldownMs - nowMs)
        : 0;
    const delayMs = Math.max(1, idleRemainingMs, cooldownRemainingMs);

    this.pendingRecycleAtMs = nowMs + delayMs;
    const generation = this.lifecycleGeneration;
    this.pendingTimer = this.scheduler.setTimeout(() => {
      this.pendingTimer = null;
      this.pendingRecycleAtMs = null;
      if (this.lifecycleGeneration !== generation) return;
      this.attemptRecycle("idle_timeout");
    }, delayMs);
  }

  private cancelPendingTimer(): void {
    if (this.pendingTimer !== null) {
      this.scheduler.clearTimeout(this.pendingTimer);
      this.pendingTimer = null;
    }
    this.pendingRecycleAtMs = null;
  }
}
