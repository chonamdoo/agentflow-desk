import type { Rect } from "./window-state";

export type RecycleReason = "idle_timeout" | "force_hidden";

export type SnapshotReason = RecycleReason | "live_wake" | "cold_wake_override";

export type WakeReason =
  | "tray_activate"
  | "dock_click"
  | "global_shortcut"
  | "urgent_needs_you"
  | "deep_link"
  | "manual";

export type RecycleBlockedReason =
  | "disposed"
  | "quitting"
  | "paused"
  | "no_window"
  | "already_destroyed"
  | "wake_in_flight"
  | "recycle_in_flight"
  | "flush_failed"
  | "destroy_failed"
  | "window_visible"
  | "window_focused"
  | "devtools_open"
  | "active_guard"
  | "external_guard_active"
  | "idle_threshold_not_met"
  | "anti_thrash_cooldown";

export class RendererLifecycleError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "RendererLifecycleError";
  }
}

export interface RendererWindowHandle {
  isDestroyed(): boolean;
  isVisible(): boolean;
  isFocused(): boolean;
  isMinimized(): boolean;
  isMaximized(): boolean;
  isDevToolsOpened(): boolean;
  getBounds(): Rect;
  getNormalBounds(): Rect;
  getZoomFactor?(): number;
  show(): void;
  focus(): void;
  restore(): void;
  destroy(): void;
}

export interface RendererUiState {
  readonly route?: string | null;
  readonly activeSessionId?: string | null;
}

export interface RendererWindowBounds extends Rect {
  readonly maximized: boolean;
  readonly zoomFactor?: number;
}

export interface RendererStateSnapshot {
  readonly route: string | null;
  readonly activeSessionId: string | null;
  readonly bounds: RendererWindowBounds | null;
  readonly capturedAtMs: number;
  readonly reason: SnapshotReason;
}

export interface LifecycleTimerScheduler {
  nowMs(): number;
  setTimeout(callback: () => void, delayMs: number): unknown;
  clearTimeout(handle: unknown): void;
}

export interface RendererLifecycleOptions {
  readonly idleRecycleMs?: number;
  readonly antiThrashCooldownMs?: number;
  readonly retryBackoffMs?: number;
  readonly scheduler?: LifecycleTimerScheduler;
  readonly createWindow: (
    snapshot: RendererStateSnapshot | null,
    reason: WakeReason,
  ) => Promise<RendererWindowHandle> | RendererWindowHandle;
  readonly captureUiState?: () => RendererUiState | null | undefined;
  readonly flushState?: (
    window: RendererWindowHandle,
    snapshot: RendererStateSnapshot,
  ) => Promise<void> | void;
  readonly restoreUiState?: (
    window: RendererWindowHandle,
    snapshot: RendererStateSnapshot,
  ) => Promise<void> | void;
  readonly canRecycle?: () => boolean;
  readonly onRecycled?: (snapshot: RendererStateSnapshot) => void;
  readonly onRestored?: (
    window: RendererWindowHandle,
    snapshot: RendererStateSnapshot | null,
    reason: WakeReason,
  ) => void;
  readonly log?: (message: string) => void;
}

export type RecycleAttemptResult =
  | { readonly recycled: true; readonly snapshot: RendererStateSnapshot }
  | { readonly recycled: false; readonly blockedBy: RecycleBlockedReason };

export interface RendererLifecycleDiagnostics {
  readonly phase: "idle_no_window" | "live" | "hidden_armed" | "recycled" | "waking" | "disposed";
  readonly hasLiveWindow: boolean;
  readonly isHidden: boolean;
  readonly isPaused: boolean;
  readonly isQuitting: boolean;
  readonly isDisposed: boolean;
  readonly activeGuards: readonly string[];
  readonly activeGuardHolders: number;
  readonly recycleCount: number;
  readonly wakeCount: number;
  readonly pendingRecycleAtMs: number | null;
  readonly lastSnapshot: RendererStateSnapshot | null;
}

export const DEFAULT_IDLE_RECYCLE_MS = 30 * 60_000;
export const MIN_IDLE_RECYCLE_MS = 1_000;
export const MAX_IDLE_RECYCLE_MS = 24 * 60 * 60_000;
export const DEFAULT_ANTI_THRASH_COOLDOWN_MS = 60_000;
export const MAX_ANTI_THRASH_COOLDOWN_MS = 60 * 60_000;
export const DEFAULT_RETRY_BACKOFF_MS = 60_000;
