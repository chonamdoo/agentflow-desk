import { z } from "zod";

export const LIVE_SURFACE_CONTRACT_SCHEMA = 1;
export const LIVE_SURFACE_FRAME_MAGIC = "AFLS";
export const LIVE_SURFACE_FRAME_VERSION = 1;
export const LIVE_SURFACE_FRAME_HEADER_LEN = 36;
export const LIVE_SURFACE_MAX_FRAME_BYTES = 8 * 1024 * 1024;
export const LIVE_SURFACE_MAX_ID_LEN = 128;
export const LIVE_SURFACE_MAX_TEXT_BYTES = 4096;
export const LIVE_SURFACE_MAX_URL_LEN = 2048;
export const LIVE_SURFACE_MIN_FPS = 1;
export const LIVE_SURFACE_MAX_FPS = 30;
export const LIVE_SURFACE_IDLE_CAPTURE_STOP_MS = 2000;
export const LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS = 30;
export const LIVE_SURFACE_MAX_IN_FLIGHT_FRAMES_PER_VIEWER = 1;
export const LIVE_SURFACE_MOBILE_MAX_OPEN_DEVICES = 1;

export const LIVE_SURFACE_WS_PATH = "/ws/live-surface";
export const LEGACY_BROWSER_WS_PATH = "/ws/browser";
export const LIVE_SURFACE_TICKET_SCOPE = "live_surface";

export const LIVE_SURFACE_CAPABILITY_KEYS = [
  "live.surface",
  "live.android",
  "live.ios",
  "live.chrome",
  "live.remote_control",
] as const;

export const LiveSurfaceCapabilityKey = z.enum(LIVE_SURFACE_CAPABILITY_KEYS);
export type LiveSurfaceCapabilityKey = z.infer<typeof LiveSurfaceCapabilityKey>;

export const LiveSurfaceKind = z.enum(["android", "ios", "chrome", "unknown"]).catch("unknown");
export type LiveSurfaceKind = z.infer<typeof LiveSurfaceKind>;

export const LiveSurfaceKnownKind = z.enum(["android", "ios", "chrome"]);
export type LiveSurfaceKnownKind = z.infer<typeof LiveSurfaceKnownKind>;

export const LiveSurfaceState = z
  .enum(["starting", "live", "paused", "reconnecting", "ended", "error", "unknown"])
  .catch("unknown");
export type LiveSurfaceState = z.infer<typeof LiveSurfaceState>;

export const LiveSurfaceViewerMode = z.enum(["pip", "docked", "expanded", "mobile_single"]);
export type LiveSurfaceViewerMode = z.infer<typeof LiveSurfaceViewerMode>;

export const LiveSurfaceControlOwner = z
  .enum(["none", "agent", "user", "unknown"])
  .catch("unknown");
export type LiveSurfaceControlOwner = z.infer<typeof LiveSurfaceControlOwner>;

export const LiveSurfaceFrameCodec = z.enum(["jpeg", "png"]);
export type LiveSurfaceFrameCodec = z.infer<typeof LiveSurfaceFrameCodec>;

export const LiveSurfaceKey = z.enum(["home", "back", "enter"]);
export type LiveSurfaceKey = z.infer<typeof LiveSurfaceKey>;

export const LiveSurfaceActions = z.object({
  tap: z.boolean().default(false),
  swipe: z.boolean().default(false),
  unicodeText: z.boolean().default(false),
  home: z.boolean().default(false),
  back: z.boolean().default(false),
  enter: z.boolean().default(false),
});
export type LiveSurfaceActions = z.infer<typeof LiveSurfaceActions>;

export const LiveSurfaceGeometry = z.object({
  width: z.number().int().positive(),
  height: z.number().int().positive(),
  rotationDeg: z.number().int().default(0),
});
export type LiveSurfaceGeometry = z.infer<typeof LiveSurfaceGeometry>;

export const LiveSurfaceSummary = z.object({
  surfaceId: z.string().min(1),
  sessionId: z.string().min(1),
  kind: LiveSurfaceKind,
  state: LiveSurfaceState,
  displayName: z.string(),
  subtitle: z.string().optional(),
  actions: LiveSurfaceActions,
  controlEpoch: z.number().int().nonnegative(),
  controlOwner: LiveSurfaceControlOwner,
  controlOwnerLabel: z.string().optional(),
  canControl: z.boolean(),
  geometry: LiveSurfaceGeometry.nullable().optional(),
  lastFrameAt: z.string().nullable().optional(),
  activeViewers: z.number().int().nonnegative().default(0),
  generation: z.number().int().nonnegative().default(0),
  reasonCode: z.string().optional(),
  message: z.string().optional(),
});
export type LiveSurfaceSummary = z.infer<typeof LiveSurfaceSummary>;

export const LiveSurfaceListResponse = z.object({
  surfaces: z.array(LiveSurfaceSummary),
  mobileSingleSurfaceEnforced: z.boolean().default(true),
});
export type LiveSurfaceListResponse = z.infer<typeof LiveSurfaceListResponse>;

export const CreateLiveSurfaceRequest = z.strictObject({
  kind: LiveSurfaceKnownKind,
  targetId: z.string().min(1).max(LIVE_SURFACE_MAX_ID_LEN).optional(),
  viewerMode: LiveSurfaceViewerMode.optional(),
  maxFps: z.number().int().min(LIVE_SURFACE_MIN_FPS).max(LIVE_SURFACE_MAX_FPS).optional(),
  url: z.string().min(1).max(LIVE_SURFACE_MAX_URL_LEN).optional(),
});
export type CreateLiveSurfaceRequest = z.infer<typeof CreateLiveSurfaceRequest>;

export const LiveSurfaceTicketResponse = z.object({
  surfaceId: z.string().min(1),
  ticket: z.string().min(1),
  wsPath: z.string().min(1),
  expiresAt: z.string(),
  ttlSecs: z.number().int().positive(),
  ticketScope: z.literal(LIVE_SURFACE_TICKET_SCOPE),
  canControl: z.boolean(),
});
export type LiveSurfaceTicketResponse = z.infer<typeof LiveSurfaceTicketResponse>;

export const NormalizedPoint = z.strictObject({
  x: z.number().finite().min(0).max(1),
  y: z.number().finite().min(0).max(1),
});
export type NormalizedPoint = z.infer<typeof NormalizedPoint>;

export const LiveSurfaceInputAction = z.discriminatedUnion("kind", [
  z.strictObject({
    kind: z.literal("tap"),
    point: NormalizedPoint,
  }),
  z.strictObject({
    kind: z.literal("swipe"),
    start: NormalizedPoint,
    end: NormalizedPoint,
    durationMs: z.number().int().positive().max(10_000).optional(),
  }),
  z.strictObject({
    kind: z.literal("scroll"),
    point: NormalizedPoint,
    deltaX: z.number().finite(),
    deltaY: z.number().finite(),
  }),
  z.strictObject({
    kind: z.literal("text"),
    text: z.string(),
    composing: z.boolean().optional(),
  }),
  z.strictObject({
    kind: z.literal("key"),
    key: LiveSurfaceKey,
  }),
]);
export type LiveSurfaceInputAction = z.infer<typeof LiveSurfaceInputAction>;

export const LiveSurfaceClientMessage = z.discriminatedUnion("type", [
  z.strictObject({
    type: z.literal("hello"),
    surfaceId: z.string().min(1),
    viewerMode: LiveSurfaceViewerMode,
    maxFps: z.number().int().min(LIVE_SURFACE_MIN_FPS).max(LIVE_SURFACE_MAX_FPS).optional(),
  }),
  z.strictObject({
    type: z.literal("watch"),
    surfaceId: z.string().min(1),
  }),
  z.strictObject({
    type: z.literal("configure"),
    maxFps: z.number().int().min(LIVE_SURFACE_MIN_FPS).max(LIVE_SURFACE_MAX_FPS).optional(),
    quality: z.number().int().min(1).max(100).optional(),
    scale: z.number().finite().gt(0).max(1).optional(),
  }),
  z.strictObject({
    type: z.literal("pause"),
    reason: z.string().optional(),
  }),
  z.strictObject({
    type: z.literal("resume"),
  }),
  z.strictObject({
    type: z.literal("frame.ack"),
    generation: z.number().int().nonnegative(),
    frameSeq: z.number().int().nonnegative(),
    droppedSinceLast: z.number().int().nonnegative().optional(),
  }),
  z.strictObject({
    type: z.literal("control.claim"),
    requestId: z.string().min(1),
    expectedEpoch: z.number().int().nonnegative().optional(),
  }),
  z.strictObject({
    type: z.literal("control.release"),
    controlEpoch: z.number().int().nonnegative(),
  }),
  z.strictObject({
    type: z.literal("input"),
    inputId: z.string().min(1),
    controlEpoch: z.number().int().nonnegative(),
    isComposing: z.boolean().optional(),
    action: LiveSurfaceInputAction,
  }),
  z.strictObject({
    type: z.literal("close"),
    reason: z.string().optional(),
  }),
]);
export type LiveSurfaceClientMessage = z.infer<typeof LiveSurfaceClientMessage>;

export const LiveSurfaceServerEvent = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("ready"),
    surfaceId: z.string().min(1),
    kind: LiveSurfaceKind,
    state: LiveSurfaceState,
    generation: z.number().int().nonnegative(),
    controlEpoch: z.number().int().nonnegative(),
    controlOwner: LiveSurfaceControlOwner,
    controlOwnerLabel: z.string().optional(),
    canControl: z.boolean(),
    actions: LiveSurfaceActions,
    maxInFlightFrames: z.number().int().positive().default(1),
    geometry: LiveSurfaceGeometry.nullable().optional(),
  }),
  z.object({
    type: z.literal("state"),
    surfaceId: z.string().min(1),
    state: LiveSurfaceState,
    generation: z.number().int().nonnegative(),
    lastFrameAt: z.string().nullable().optional(),
    pauseReason: z.string().optional(),
    reasonCode: z.string().optional(),
    message: z.string().optional(),
  }),
  z.object({
    type: z.literal("control.changed"),
    surfaceId: z.string().min(1),
    controlEpoch: z.number().int().nonnegative(),
    controlOwner: LiveSurfaceControlOwner,
    controlOwnerLabel: z.string().optional(),
    canControl: z.boolean(),
    previousEpoch: z.number().int().nonnegative().optional(),
  }),
  z.object({
    type: z.literal("geometry"),
    surfaceId: z.string().min(1),
    generation: z.number().int().nonnegative(),
    geometry: LiveSurfaceGeometry,
  }),
  z.object({
    type: z.literal("input.ack"),
    inputId: z.string().min(1),
    controlEpoch: z.number().int().nonnegative(),
    accepted: z.boolean(),
    reasonCode: z.string().optional(),
    message: z.string().optional(),
  }),
  z.object({
    type: z.literal("error"),
    code: z.string().min(1),
    message: z.string(),
    retryable: z.boolean().default(false),
    controlEpoch: z.number().int().nonnegative().optional(),
    inputId: z.string().optional(),
  }),
  z.object({
    type: z.literal("ended"),
    surfaceId: z.string().min(1),
    generation: z.number().int().nonnegative(),
    reasonCode: z.string().optional(),
    message: z.string().optional(),
  }),
]);
export type LiveSurfaceServerEvent = z.infer<typeof LiveSurfaceServerEvent>;

export interface LiveSurfaceFrameHeader {
  readonly version: number;
  readonly codec: LiveSurfaceFrameCodec;
  readonly rotationDeg: 0 | 90 | 180 | 270;
  readonly generation: number;
  readonly frameSeq: number;
  readonly timestampMs: number;
  readonly width: number;
  readonly height: number;
}

export type LiveSurfaceFrameDecodeError =
  | "short_buffer"
  | "bad_magic"
  | "unsupported_version"
  | "unknown_codec"
  | "invalid_rotation"
  | "zero_dimensions"
  | "frame_too_large";

export function decodeLiveSurfaceFrameHeader(bytes: Uint8Array):
  | {
      readonly ok: true;
      readonly header: LiveSurfaceFrameHeader;
      readonly payload: Uint8Array;
    }
  | { readonly ok: false; readonly error: LiveSurfaceFrameDecodeError } {
  if (bytes.byteLength < LIVE_SURFACE_FRAME_HEADER_LEN) {
    return { ok: false, error: "short_buffer" };
  }
  if (bytes.byteLength > LIVE_SURFACE_MAX_FRAME_BYTES) {
    return { ok: false, error: "frame_too_large" };
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (
    view.getUint8(0) !== 0x41 ||
    view.getUint8(1) !== 0x46 ||
    view.getUint8(2) !== 0x4c ||
    view.getUint8(3) !== 0x53
  ) {
    return { ok: false, error: "bad_magic" };
  }
  const version = view.getUint8(4);
  if (version !== LIVE_SURFACE_FRAME_VERSION) {
    return { ok: false, error: "unsupported_version" };
  }
  const codecByte = view.getUint8(5);
  const codec: LiveSurfaceFrameCodec | null =
    codecByte === 1 ? "jpeg" : codecByte === 2 ? "png" : null;
  if (!codec) {
    return { ok: false, error: "unknown_codec" };
  }
  const rotationRaw = view.getUint16(6, false);
  if (rotationRaw !== 0 && rotationRaw !== 90 && rotationRaw !== 180 && rotationRaw !== 270) {
    return { ok: false, error: "invalid_rotation" };
  }
  const generation = Number(view.getBigUint64(8, false));
  const frameSeq = Number(view.getBigUint64(16, false));
  const timestampMs = Number(view.getBigUint64(24, false));
  const width = view.getUint16(32, false);
  const height = view.getUint16(34, false);
  if (width === 0 || height === 0) {
    return { ok: false, error: "zero_dimensions" };
  }
  return {
    ok: true,
    header: {
      version,
      codec,
      rotationDeg: rotationRaw,
      generation,
      frameSeq,
      timestampMs,
      width,
      height,
    },
    payload: bytes.subarray(LIVE_SURFACE_FRAME_HEADER_LEN),
  };
}

export function supportsLiveSurfaceBackButton(kind: LiveSurfaceKind): boolean {
  return kind === "android" || kind === "chrome";
}

export function canTransitionLiveSurfaceState(
  from: LiveSurfaceState,
  to: LiveSurfaceState,
): boolean {
  switch (from) {
    case "starting":
      return to === "live" || to === "paused" || to === "ended" || to === "error";
    case "live":
      return to === "paused" || to === "reconnecting" || to === "ended" || to === "error";
    case "paused":
      return to === "live" || to === "reconnecting" || to === "ended" || to === "error";
    case "reconnecting":
      return to === "live" || to === "paused" || to === "ended" || to === "error";
    case "ended":
    case "error":
    case "unknown":
      return false;
  }
}

export function isControlEpochAccepted(
  activeEpoch: number,
  suppliedEpoch: number | null | undefined,
): boolean {
  return (
    typeof suppliedEpoch === "number" &&
    Number.isInteger(suppliedEpoch) &&
    suppliedEpoch === activeEpoch
  );
}

const utf8Encoder = new TextEncoder();

export function validateLiveSurfaceClientInput(
  raw: unknown,
): { readonly ok: true; readonly data: LiveSurfaceClientMessage } | { readonly ok: false } {
  const parsed = LiveSurfaceClientMessage.safeParse(raw);
  if (!parsed.success) return { ok: false };
  const msg = parsed.data;
  if (msg.type === "input") {
    if (msg.isComposing === true) return { ok: false };
    if (msg.action.kind === "text") {
      if (msg.action.composing === true) return { ok: false };
      if (utf8Encoder.encode(msg.action.text).length > LIVE_SURFACE_MAX_TEXT_BYTES) {
        return { ok: false };
      }
    }
  }
  return { ok: true, data: msg };
}

export interface FrameBackpressureState {
  generation: number;
  inFlightSeq: number | null;
  pendingSeq: number | null;
  droppedTotal: number;
}

export function createFrameBackpressureState(): FrameBackpressureState {
  return { generation: 0, inFlightSeq: null, pendingSeq: null, droppedTotal: 0 };
}

export function pushFrameForViewer(
  state: FrameBackpressureState,
  generation: number,
  seq: number,
): boolean {
  if (generation > state.generation) {
    state.generation = generation;
    state.inFlightSeq = seq;
    state.pendingSeq = null;
    return true;
  }
  if (generation < state.generation) return false;
  if (state.inFlightSeq === null) {
    state.inFlightSeq = seq;
    return true;
  }
  if (state.pendingSeq !== null) {
    state.droppedTotal += 1;
  }
  state.pendingSeq = seq;
  return false;
}

export function ackFrameForViewer(
  state: FrameBackpressureState,
  generation: number,
  seq: number,
): number | null {
  if (generation !== state.generation || state.inFlightSeq !== seq) {
    return null;
  }
  if (state.pendingSeq !== null) {
    const next = state.pendingSeq;
    state.inFlightSeq = next;
    state.pendingSeq = null;
    return next;
  }
  state.inFlightSeq = null;
  return null;
}

export function isLiveSurfaceCapabilityAvailable(
  capabilities:
    | { readonly items?: Readonly<Record<string, { readonly state: string }>> }
    | undefined,
  key: LiveSurfaceCapabilityKey,
): boolean {
  return capabilities?.items?.[key]?.state === "available";
}
