import {
  type LifecycleTimerScheduler,
  RendererLifecycleError,
  type RendererLifecycleOptions,
  type RendererWindowBounds,
  type RendererWindowHandle,
} from "./renderer-lifecycle-types";

export const SAFE_GUARD_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$/;
const SAFE_SESSION_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const CONTROL_CHAR_RE = /[\0\r\n\u2028\u2029\p{Cc}\p{Cf}]/u;
const PROTOCOL_RELATIVE_RE = /^\/\//;
const MAX_COORD_ABS = 100_000;
const MAX_DIMENSION = 32_768;
const MAX_ZOOM_FACTOR = 5;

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

export function validateLifecycleCallbacks(opts: RendererLifecycleOptions): void {
  if (typeof opts.createWindow !== "function") {
    throw new RendererLifecycleError("invalid_lifecycle_config", "createWindow must be a function");
  }
  const optionalFns: ReadonlyArray<readonly [string, unknown]> = [
    ["captureUiState", opts.captureUiState],
    ["restoreUiState", opts.restoreUiState],
    ["canRecycle", opts.canRecycle],
    ["onRecycled", opts.onRecycled],
    ["onRestored", opts.onRestored],
    ["log", opts.log],
  ];
  for (const [name, fn] of optionalFns) {
    if (fn !== undefined && typeof fn !== "function") {
      throw new RendererLifecycleError("invalid_lifecycle_config", `${name} must be a function`);
    }
  }
  if (opts.scheduler !== undefined) {
    const s = opts.scheduler;
    if (
      typeof s !== "object" ||
      s === null ||
      typeof s.nowMs !== "function" ||
      typeof s.setTimeout !== "function" ||
      typeof s.clearTimeout !== "function"
    ) {
      throw new RendererLifecycleError(
        "invalid_lifecycle_config",
        "scheduler must implement nowMs, setTimeout, and clearTimeout",
      );
    }
  }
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
  const pathPart = trimmed.split(/[?#]/, 1)[0] ?? "";
  const segments = pathPart.split("/");
  for (let i = 1; i < segments.length; i += 1) {
    const seg = segments[i] ?? "";
    let decodedSeg = seg;
    try {
      decodedSeg = decodeURIComponent(seg);
    } catch {
      return null;
    }
    if (seg === "." || seg === ".." || decodedSeg === "." || decodedSeg === "..") return null;
    if (decodedSeg.includes("/") || decodedSeg.includes("\\")) return null;
    if (seg === "" && i < segments.length - 1) return null;
  }
  return trimmed;
}

export function sanitizeSessionId(raw: string | null | undefined): string | null {
  if (raw === null || raw === undefined || typeof raw !== "string") return null;
  const trimmed = raw.trim();
  if (!SAFE_SESSION_ID_RE.test(trimmed) || trimmed.includes("..")) {
    return null;
  }
  return trimmed;
}

function clampCoordinate(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.max(-MAX_COORD_ABS, Math.min(MAX_COORD_ABS, Math.round(value)));
}

function clampDimension(value: number, fallback: number): number {
  if (!Number.isFinite(value)) return fallback;
  return Math.max(1, Math.min(MAX_DIMENSION, Math.round(value)));
}

export function freezeWindowBounds(win: RendererWindowHandle): RendererWindowBounds {
  const maximized = win.isMaximized();
  const rect = maximized ? win.getNormalBounds() : win.getBounds();
  const zoomFactor = win.getZoomFactor?.();
  const validZoom =
    typeof zoomFactor === "number" &&
    Number.isFinite(zoomFactor) &&
    zoomFactor > 0 &&
    zoomFactor <= MAX_ZOOM_FACTOR;
  return Object.freeze({
    x: clampCoordinate(rect.x),
    y: clampCoordinate(rect.y),
    width: clampDimension(rect.width, 1440),
    height: clampDimension(rect.height, 900),
    maximized,
    ...(validZoom ? { zoomFactor } : {}),
  });
}
