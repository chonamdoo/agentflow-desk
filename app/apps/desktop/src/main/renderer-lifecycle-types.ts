import type { Rect } from "./window-state";

export type RecycleReason = "idle_timeout" | "force_hidden";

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

export interface RendererStateSnapshot {
  readonly route: string | null;
  readonly activeSessionId: string | null;
  readonly bounds: Rect & {
    readonly maximized: boolean;
    readonly zoomFactor?: number;
  };
  readonly capturedAtMs: number;
  readonly reason: RecycleReason;
}

export interface LifecycleTimerScheduler {
  nowMs(): number;
  setTimeout(callback: () => void, delayMs: number): unknown;
  clearTimeout(handle: unknown): void;
}

export interface RendererLifecycleOptions {
  readonly idleRecycleMs?: number;
  readonly antiThrashCooldownMs?: number;
  readonly scheduler?: LifecycleTimerScheduler;
  readonly createWindow: (
    snapshot: RendererStateSnapshot | null,
    reason: WakeReason,
  ) => Promise<RendererWindowHandle> | RendererWindowHandle;
  readonly captureUiState?: () => RendererUiState | null | undefined;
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

export const SAFE_GUARD_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/;
const CONTROL_CHAR_RE = /[\0\r\n\u2028\u2029\p{Cc}\p{Cf}]/u;
const PROTOCOL_RELATIVE_RE = /^\/\//;

export const DEFAULT_SCHEDULER: LifecycleTimerScheduler = {
  nowMs: () => Date.now(),
  setTimeout: (callback, delayMs) => {
    const handle = globalThis.setTimeout(callback, delayMs);
    if (typeof handle === "object" && handle !== null && "unref" in handle) {
      (handle as NodeJS.Timeout).unref?.();
    }
    return handle;
  },
  clearTimeout: (handle) => {
    globalThis.clearTimeout(handle as ReturnType<typeof globalThis.setTimeout>);
  },
};

export function validateBoundedInt(
  raw: number | undefined,
  defaultValue: number,
  minValue: number,
  maxValue: number,
  name: string,
): number {
  const value = raw === undefined ? defaultValue : raw;
  if (
    typeof value !== "number" ||
    !Number.isInteger(value) ||
    value < minValue ||
    value > maxValue
  ) {
    throw new RendererLifecycleError(
      "invalid_lifecycle_config",
      `${name} must be an integer between ${minValue} and ${maxValue}`,
    );
  }
  return value;
}

export function sanitizeInternalRoute(raw: string | null | undefined): string | null {
  if (raw === null || raw === undefined || typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (
    trimmed.length === 0 ||
    trimmed.length > 512 ||
    !trimmed.startsWith("/") ||
    PROTOCOL_RELATIVE_RE.test(trimmed) ||
    trimmed.includes("\\") ||
    CONTROL_CHAR_RE.test(trimmed)
  ) {
    return null;
  }
  return trimmed;
}

export function sanitizeSessionId(raw: string | null | undefined): string | null {
  if (raw === null || raw === undefined || typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (trimmed.length === 0 || trimmed.length > 128 || CONTROL_CHAR_RE.test(trimmed)) {
    return null;
  }
  return trimmed;
}

export function freezeWindowBounds(win: RendererWindowHandle): RendererStateSnapshot["bounds"] {
  const maximized = win.isMaximized();
  const rect = maximized ? win.getNormalBounds() : win.getBounds();
  const zoomFactor = win.getZoomFactor?.();
  return Object.freeze({
    x: Number.isFinite(rect.x) ? Math.round(rect.x) : 0,
    y: Number.isFinite(rect.y) ? Math.round(rect.y) : 0,
    width: Number.isFinite(rect.width) ? Math.max(1, Math.round(rect.width)) : 1440,
    height: Number.isFinite(rect.height) ? Math.max(1, Math.round(rect.height)) : 900,
    maximized,
    ...(typeof zoomFactor === "number" && Number.isFinite(zoomFactor) ? { zoomFactor } : {}),
  });
}
