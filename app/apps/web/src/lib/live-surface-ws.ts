import {
  decodeLiveSurfaceFrameHeader,
  LIVE_SURFACE_MAX_TEXT_BYTES,
  type LiveSurfaceActions,
  type LiveSurfaceClientMessage,
  type LiveSurfaceControlOwner,
  type LiveSurfaceFrameHeader,
  type LiveSurfaceGeometry,
  type LiveSurfaceKey,
  type LiveSurfaceKind,
  type LiveSurfacePauseReason,
  LiveSurfaceServerEvent,
  type LiveSurfaceState,
  type LiveSurfaceViewerMode,
  type NormalizedPoint,
  validateLiveSurfaceClientInput,
} from "@codeden/contracts";
import {
  buildLiveSurfaceWsUrl,
  issueLiveSurfaceTicket,
  LiveSurfaceApiError,
} from "./live-surface-api";

export interface LiveSurfaceTextAck {
  readonly inputId: string;
  readonly accepted: boolean;
  readonly message: string | null;
}

export interface LiveSurfaceSnapshot {
  readonly surfaceId: string | null;
  readonly kind: LiveSurfaceKind;
  readonly state: LiveSurfaceState;
  readonly generation: number;
  readonly controlEpoch: number;
  readonly controlOwner: LiveSurfaceControlOwner;
  readonly controlOwnerLabel: string | null;
  readonly canControl: boolean;
  readonly holdsLocalControlLease: boolean;
  readonly actions: LiveSurfaceActions;
  readonly geometry: LiveSurfaceGeometry | null;
  readonly frameUrl: string | null;
  readonly frameHeader: LiveSurfaceFrameHeader | null;
  readonly lastFrameAt: string | null;
  readonly reasonCode: string | null;
  readonly message: string | null;
  readonly lastErrorCode: string | null;
  readonly lastErrorMessage: string | null;
  readonly lastTextAck: LiveSurfaceTextAck | null;
  readonly connected: boolean;
}

const DEFAULT_ACTIONS: LiveSurfaceActions = {
  tap: false,
  swipe: false,
  unicodeText: false,
  home: false,
  back: false,
  enter: false,
};

const INITIAL_LIVE_SURFACE_SNAPSHOT: LiveSurfaceSnapshot = {
  surfaceId: null,
  kind: "unknown",
  state: "starting",
  generation: 0,
  controlEpoch: 0,
  controlOwner: "none",
  controlOwnerLabel: null,
  canControl: false,
  holdsLocalControlLease: false,
  actions: DEFAULT_ACTIONS,
  geometry: null,
  frameUrl: null,
  frameHeader: null,
  lastFrameAt: null,
  reasonCode: null,
  message: null,
  lastErrorCode: null,
  lastErrorMessage: null,
  lastTextAck: null,
  connected: false,
};

export type LiveSurfaceSocketLike = {
  binaryType: BinaryType;
  readonly readyState: number;
  onopen: ((ev: Event) => void) | null;
  onmessage: ((ev: MessageEvent) => void) | null;
  onerror: ((ev: Event) => void) | null;
  onclose: ((ev: CloseEvent) => void) | null;
  send(data: string): void;
  close(code?: number, reason?: string): void;
};

export interface LiveSurfaceConnectionDeps {
  readonly issueTicket?: typeof issueLiveSurfaceTicket;
  readonly createSocket?: (url: string) => LiveSurfaceSocketLike;
  readonly createObjectUrl?: (blob: Blob) => string;
  readonly revokeObjectUrl?: (url: string) => void;
  readonly wsOrigin?: string;
  readonly reconnectDelayMs?: number;
  readonly maxReconnectAttempts?: number;
  readonly onTerminalSurface?: (surfaceId: string, status: number | null) => void;
  readonly onVisibilityVisible?: () => void;
  readonly onAutoClosed?: () => void;
}

const DEFAULT_RECONNECT_DELAY_MS = 1000;
const MAX_RECONNECT_DELAY_MS = 10_000;
const DEFAULT_MAX_RECONNECT_ATTEMPTS = 5;
const TERMINAL_TICKET_STATUSES = new Set([401, 403, 404, 409]);
const AUTH_REVOKED_ERROR_CODES = new Set([
  "unauthorized",
  "forbidden",
  "permission_revoked",
  "mobile_readonly",
]);

export function isAuthRevokedLiveSurfaceCode(code: string | null | undefined): boolean {
  return typeof code === "string" && AUTH_REVOKED_ERROR_CODES.has(code);
}
const BLOCKED_DISPLAY_REASON_CODES = new Set([
  "sensitive_screen",
  "sensitive_screen_redacted",
  "device_locked",
]);

function isBlockedDisplayReason(reasonCode: string | null | undefined): boolean {
  return typeof reasonCode === "string" && BLOCKED_DISPLAY_REASON_CODES.has(reasonCode);
}

function sanitizeLiveSurfaceErrorMessage(message: string): string {
  return message.replace(/([?&]ticket=)[^&\s"'<>]+/gi, "$1[redacted]");
}

function extractHttpStatus(err: unknown): number | null {
  if (err instanceof LiveSurfaceApiError) return err.status;
  if (typeof err === "object" && err !== null && "status" in err) {
    const val = (err as { status: unknown }).status;
    if (typeof val === "number" && Number.isInteger(val)) return val;
  }
  return null;
}

function extractErrorCode(err: unknown, fallback: string): string {
  if (err instanceof LiveSurfaceApiError) return err.code;
  return fallback;
}

const utf8Encoder = new TextEncoder();

function makeClientId(prefix: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `${prefix}-${crypto.randomUUID()}`;
  }
  return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

function isNormalizedPoint(point: NormalizedPoint): boolean {
  return (
    Number.isFinite(point.x) &&
    Number.isFinite(point.y) &&
    point.x >= 0 &&
    point.x <= 1 &&
    point.y >= 0 &&
    point.y <= 1
  );
}

export class LiveSurfaceConnection {
  private snapshot: LiveSurfaceSnapshot = INITIAL_LIVE_SURFACE_SNAPSHOT;
  private socket: LiveSurfaceSocketLike | null = null;
  private inFlightFrame: { readonly generation: number; readonly frameSeq: number } | null = null;
  private pendingFrame: { readonly header: LiveSurfaceFrameHeader; readonly blob: Blob } | null =
    null;
  private droppedSinceLast = 0;
  private disposed = false;
  private pausedByThisViewer = false;
  private connectSeq = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private unmountCloseTimer: ReturnType<typeof setTimeout> | null = null;
  private reconnectAttempts = 0;
  private pendingClaimRequestId: string | null = null;
  private pendingTextInputId: string | null = null;
  private visibilityHandler: (() => void) | null = null;
  private activeOpenArgs: {
    readonly surfaceId: string;
    readonly viewerMode: LiveSurfaceViewerMode;
    readonly maxFps: number;
  } | null = null;
  private readonly listeners = new Set<() => void>();
  private readonly deps: Required<
    Pick<
      LiveSurfaceConnectionDeps,
      "issueTicket" | "createSocket" | "createObjectUrl" | "revokeObjectUrl"
    >
  > & {
    readonly wsOrigin?: string;
    readonly reconnectDelayMs: number;
    readonly maxReconnectAttempts: number;
    readonly onTerminalSurface?: (surfaceId: string, status: number | null) => void;
    readonly onVisibilityVisible?: () => void;
    readonly onAutoClosed?: () => void;
  };
  private callbacks: {
    onTerminalSurface?: (surfaceId: string, status: number | null) => void;
    onVisibilityVisible?: () => void;
    onAutoClosed?: () => void;
  } = {};

  constructor(deps: LiveSurfaceConnectionDeps = {}) {
    this.deps = {
      issueTicket: deps.issueTicket ?? issueLiveSurfaceTicket,
      createSocket: deps.createSocket ?? ((url) => new WebSocket(url)),
      createObjectUrl: deps.createObjectUrl ?? ((blob) => URL.createObjectURL(blob)),
      revokeObjectUrl: deps.revokeObjectUrl ?? ((url) => URL.revokeObjectURL(url)),
      wsOrigin: deps.wsOrigin,
      reconnectDelayMs: deps.reconnectDelayMs ?? DEFAULT_RECONNECT_DELAY_MS,
      maxReconnectAttempts: deps.maxReconnectAttempts ?? DEFAULT_MAX_RECONNECT_ATTEMPTS,
      onTerminalSurface: deps.onTerminalSurface,
      onVisibilityVisible: deps.onVisibilityVisible,
      onAutoClosed: deps.onAutoClosed,
    };
    this.callbacks = {
      onTerminalSurface: deps.onTerminalSurface,
      onVisibilityVisible: deps.onVisibilityVisible,
      onAutoClosed: deps.onAutoClosed,
    };
  }

  setCallbacks(callbacks: {
    onTerminalSurface?: (surfaceId: string, status: number | null) => void;
    onVisibilityVisible?: () => void;
    onAutoClosed?: () => void;
  }) {
    this.callbacks = callbacks;
  }

  isDisposed = (): boolean => this.disposed;

  getSnapshot = (): LiveSurfaceSnapshot => this.snapshot;

  private attachVisibilityListener() {
    if (this.visibilityHandler || typeof document === "undefined") return;
    const handler = () => {
      if (document.visibilityState === "hidden") {
        if (this.snapshot.connected && this.pause("backgrounded")) {
          this.pausedByThisViewer = true;
        }
      } else if (document.visibilityState === "visible") {
        if (
          this.snapshot.connected &&
          this.pausedByThisViewer &&
          !isBlockedDisplayReason(this.snapshot.reasonCode)
        ) {
          this.pausedByThisViewer = false;
          this.resume();
        }
        this.callbacks.onVisibilityVisible?.();
      }
    };
    this.visibilityHandler = handler;
    document.addEventListener("visibilitychange", handler);
  }

  private detachVisibilityListener() {
    if (!this.visibilityHandler || typeof document === "undefined") return;
    document.removeEventListener("visibilitychange", this.visibilityHandler);
    this.visibilityHandler = null;
  }

  private clearUnmountCloseTimer() {
    if (this.unmountCloseTimer !== null) {
      clearTimeout(this.unmountCloseTimer);
      this.unmountCloseTimer = null;
    }
  }

  subscribe = (listener: () => void): (() => void) => {
    this.clearUnmountCloseTimer();
    this.listeners.add(listener);
    this.attachVisibilityListener();
    return () => {
      this.listeners.delete(listener);
      if (this.listeners.size === 0 && this.unmountCloseTimer === null) {
        this.unmountCloseTimer = setTimeout(() => {
          this.unmountCloseTimer = null;
          if (this.listeners.size === 0) {
            this.close();
            this.callbacks.onAutoClosed?.();
          }
        }, 0);
      }
    };
  };

  private emit(patch: Partial<LiveSurfaceSnapshot>) {
    this.snapshot = { ...this.snapshot, ...patch };
    for (const listener of this.listeners) {
      listener();
    }
  }

  private clearFrameUrl() {
    if (this.snapshot.frameUrl) {
      this.deps.revokeObjectUrl(this.snapshot.frameUrl);
    }
  }

  private discardFrame(patch: Partial<LiveSurfaceSnapshot> = {}) {
    this.inFlightFrame = null;
    this.pendingFrame = null;
    this.droppedSinceLast = 0;
    this.clearFrameUrl();
    this.emit({
      frameUrl: null,
      frameHeader: null,
      ...patch,
    });
  }

  private clearReconnectTimer() {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private clearPendingInputState() {
    this.pendingClaimRequestId = null;
    this.pendingTextInputId = null;
  }

  private scheduleReconnect() {
    this.clearReconnectTimer();
    if (this.disposed || !this.activeOpenArgs) return;
    this.clearPendingInputState();
    if (this.reconnectAttempts >= this.deps.maxReconnectAttempts) {
      this.discardFrame({
        connected: false,
        holdsLocalControlLease: false,
        lastTextAck: null,
        state: "error",
        lastErrorCode: "reconnect_exhausted",
        lastErrorMessage: "다시 연결 시도가 만료되었습니다",
      });
      return;
    }
    const delay = Math.min(
      MAX_RECONNECT_DELAY_MS,
      this.deps.reconnectDelayMs * 2 ** this.reconnectAttempts,
    );
    this.reconnectAttempts += 1;
    const args = this.activeOpenArgs;
    this.discardFrame({
      connected: false,
      holdsLocalControlLease: false,
      lastTextAck: null,
      state: "reconnecting",
    });
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      if (this.disposed) return;
      void this.openAttempt(args.surfaceId, args.viewerMode, args.maxFps, true);
    }, delay);
  }

  async open(
    surfaceId: string,
    viewerMode: LiveSurfaceViewerMode = "expanded",
    maxFps = 15,
  ): Promise<void> {
    this.disposed = false;
    this.clearUnmountCloseTimer();
    if (this.listeners.size > 0) {
      this.attachVisibilityListener();
    }
    this.reconnectAttempts = 0;
    this.clearReconnectTimer();
    this.activeOpenArgs = { surfaceId, viewerMode, maxFps };
    await this.openAttempt(surfaceId, viewerMode, maxFps, false);
  }

  private async openAttempt(
    surfaceId: string,
    viewerMode: LiveSurfaceViewerMode,
    maxFps: number,
    isReconnect: boolean,
  ): Promise<void> {
    this.closeSocketOnly();
    const seq = ++this.connectSeq;
    this.pausedByThisViewer = false;
    this.pendingClaimRequestId = null;
    this.pendingTextInputId = null;
    this.inFlightFrame = null;
    this.pendingFrame = null;
    this.droppedSinceLast = 0;
    if (!isReconnect) {
      this.clearFrameUrl();
      this.emit({
        ...INITIAL_LIVE_SURFACE_SNAPSHOT,
        surfaceId,
        state: "starting",
      });
    }

    let ticketRes: Awaited<ReturnType<typeof issueLiveSurfaceTicket>>;
    try {
      ticketRes = await this.deps.issueTicket(surfaceId);
    } catch (err) {
      if (this.disposed || seq !== this.connectSeq) return;
      const status = extractHttpStatus(err);
      const isTerminal = status !== null && TERMINAL_TICKET_STATUSES.has(status);
      const code = extractErrorCode(err, isTerminal ? `http_${status}` : "ticket_error");
      const message = sanitizeLiveSurfaceErrorMessage(
        err instanceof Error ? err.message : String(err),
      );
      if (isTerminal) {
        this.clearReconnectTimer();
        this.activeOpenArgs = null;
        this.clearPendingInputState();
        this.discardFrame({
          state: "ended",
          connected: false,
          holdsLocalControlLease: false,
          canControl: false,
          controlOwner: "none",
          controlOwnerLabel: null,
          lastTextAck: null,
          reasonCode: code,
          lastErrorCode: code,
          lastErrorMessage: message,
        });
        this.callbacks.onTerminalSurface?.(surfaceId, status);
        return;
      }
      this.clearPendingInputState();
      this.discardFrame({
        state: "error",
        connected: false,
        holdsLocalControlLease: false,
        lastTextAck: null,
        ...(isBlockedDisplayReason(code) ? { reasonCode: code } : {}),
        lastErrorCode: code,
        lastErrorMessage: message,
      });
      return;
    }
    if (this.disposed || seq !== this.connectSeq) return;

    const wsUrl = buildLiveSurfaceWsUrl(ticketRes, this.deps.wsOrigin);
    let socket: LiveSurfaceSocketLike;
    try {
      socket = this.deps.createSocket(wsUrl);
    } catch (err) {
      const message = sanitizeLiveSurfaceErrorMessage(
        err instanceof Error ? err.message : String(err),
      );
      this.discardFrame({
        state: "error",
        connected: false,
        holdsLocalControlLease: false,
        lastErrorCode: "socket_open_failed",
        lastErrorMessage: message,
      });
      return;
    }
    socket.binaryType = "arraybuffer";
    this.socket = socket;

    socket.onopen = () => {
      if (this.socket !== socket || seq !== this.connectSeq) return;
      this.reconnectAttempts = 0;
      this.clearReconnectTimer();
      this.emit({ connected: true, lastErrorCode: null, lastErrorMessage: null });
      this.sendMessage({ type: "hello", surfaceId, viewerMode, maxFps });
      this.sendMessage({ type: "watch", surfaceId });
    };

    socket.onmessage = (event) => {
      if (this.socket !== socket || seq !== this.connectSeq) return;
      this.handleMessage(event.data);
    };

    socket.onerror = () => {
      if (this.socket !== socket || seq !== this.connectSeq) return;
      this.clearPendingInputState();
      this.discardFrame({
        connected: false,
        holdsLocalControlLease: false,
        lastTextAck: null,
        lastErrorCode: "socket_error",
      });
    };

    socket.onclose = () => {
      if (this.socket !== socket || seq !== this.connectSeq) return;
      this.socket = null;
      this.clearPendingInputState();
      if (this.disposed || this.snapshot.state === "ended" || this.snapshot.state === "error") {
        this.discardFrame({
          connected: false,
          holdsLocalControlLease: false,
          lastTextAck: null,
        });
        return;
      }
      this.scheduleReconnect();
    };
  }

  private handleMessage(data: unknown) {
    if (data instanceof ArrayBuffer) {
      this.handleBinaryFrame(new Uint8Array(data));
      return;
    }
    if (ArrayBuffer.isView(data)) {
      this.handleBinaryFrame(new Uint8Array(data.buffer, data.byteOffset, data.byteLength));
      return;
    }
    if (typeof data !== "string") return;
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(data);
    } catch {
      return;
    }
    const parsed = LiveSurfaceServerEvent.safeParse(parsedJson);
    if (!parsed.success) return;
    const ev = parsed.data;
    switch (ev.type) {
      case "ready":
        this.pendingClaimRequestId = null;
        this.emit({
          surfaceId: ev.surfaceId,
          kind: ev.kind,
          state: ev.state,
          generation: ev.generation,
          controlEpoch: ev.controlEpoch,
          controlOwner: ev.controlOwner,
          controlOwnerLabel: ev.controlOwnerLabel ?? null,
          canControl: ev.canControl,
          holdsLocalControlLease: false,
          actions: ev.actions,
          geometry: ev.geometry ?? this.snapshot.geometry,
          ...(ev.state === "paused" ? {} : { reasonCode: null, message: null }),
        });
        break;
      case "state": {
        const nextReason = ev.reasonCode ?? ev.pauseReason ?? null;
        const authRevoked = isAuthRevokedLiveSurfaceCode(nextReason);
        const patch: Partial<LiveSurfaceSnapshot> = {
          state: ev.state,
          generation: ev.generation,
          lastFrameAt: ev.lastFrameAt ?? this.snapshot.lastFrameAt,
          reasonCode: nextReason,
          message: ev.message ? sanitizeLiveSurfaceErrorMessage(ev.message) : null,
        };
        if (authRevoked) {
          this.clearReconnectTimer();
          this.activeOpenArgs = null;
          this.pausedByThisViewer = false;
          this.clearPendingInputState();
          this.discardFrame({
            ...patch,
            state: "ended",
            connected: false,
            holdsLocalControlLease: false,
            canControl: false,
            controlOwner: "none",
            controlOwnerLabel: null,
            lastTextAck: null,
          });
          if (this.snapshot.surfaceId) {
            this.callbacks.onTerminalSurface?.(this.snapshot.surfaceId, 403);
          }
          this.closeSocketOnly();
        } else if (ev.state === "ended") {
          this.clearReconnectTimer();
          this.activeOpenArgs = null;
          this.pausedByThisViewer = false;
          this.clearPendingInputState();
          this.discardFrame({
            ...patch,
            holdsLocalControlLease: false,
            connected: false,
            canControl: false,
            controlOwner: "none",
            controlOwnerLabel: null,
            lastTextAck: null,
          });
          if (this.snapshot.surfaceId) {
            this.callbacks.onTerminalSurface?.(this.snapshot.surfaceId, null);
          }
          this.closeSocketOnly();
        } else if (ev.state === "error") {
          this.clearReconnectTimer();
          this.activeOpenArgs = null;
          this.pausedByThisViewer = false;
          this.clearPendingInputState();
          this.ackDiscardedFrames();
          this.discardFrame({
            ...patch,
            holdsLocalControlLease: false,
            canControl: false,
            controlOwner: "none",
            controlOwnerLabel: null,
            lastTextAck: null,
          });
        } else if (ev.state === "reconnecting") {
          this.pendingTextInputId = null;
          this.ackDiscardedFrames();
          this.discardFrame({
            ...patch,
            lastTextAck: null,
          });
        } else if (isBlockedDisplayReason(nextReason)) {
          this.pendingTextInputId = null;
          this.discardFrame({
            ...patch,
            lastTextAck: null,
          });
        } else {
          this.emit(patch);
          if (
            ev.state === "live" &&
            this.pausedByThisViewer &&
            typeof document !== "undefined" &&
            document.visibilityState === "visible"
          ) {
            this.resume();
          }
        }
        break;
      }
      case "control.changed": {
        const keepExistingLease =
          ev.canControl &&
          ev.controlOwner === "user" &&
          ev.controlEpoch === this.snapshot.controlEpoch &&
          this.snapshot.holdsLocalControlLease &&
          this.snapshot.controlOwner === "user";
        const grantedToLocal =
          ev.canControl &&
          ev.controlOwner === "user" &&
          (this.pendingClaimRequestId !== null || keepExistingLease);
        this.pendingClaimRequestId = null;
        if (!grantedToLocal) {
          this.pendingTextInputId = null;
        }
        this.emit({
          controlEpoch: ev.controlEpoch,
          controlOwner: ev.controlOwner,
          controlOwnerLabel: ev.controlOwnerLabel ?? null,
          canControl: ev.canControl,
          holdsLocalControlLease: grantedToLocal,
          ...(!ev.canControl ? { lastTextAck: null } : {}),
        });
        break;
      }
      case "geometry":
        this.emit({
          generation: ev.generation,
          geometry: ev.geometry,
        });
        break;
      case "input.ack": {
        const matchesPendingText = this.pendingTextInputId === ev.inputId;
        if (matchesPendingText) {
          this.pendingTextInputId = null;
        }
        const sanitizedMessage = ev.message ? sanitizeLiveSurfaceErrorMessage(ev.message) : null;
        const ackMessage = ev.accepted
          ? null
          : (sanitizedMessage ?? ev.reasonCode ?? "입력이 거부되었어요");
        this.emit({
          ...(matchesPendingText
            ? {
                lastTextAck: {
                  inputId: ev.inputId,
                  accepted: ev.accepted,
                  message: ackMessage,
                },
              }
            : {}),
          ...(!ev.accepted
            ? {
                lastErrorCode: ev.reasonCode ?? "input_rejected",
                lastErrorMessage: sanitizedMessage,
              }
            : {}),
        });
        break;
      }
      case "error": {
        const sanitizedMessage = sanitizeLiveSurfaceErrorMessage(ev.message);
        const authRevoked = isAuthRevokedLiveSurfaceCode(ev.code);
        const matchesPendingText =
          this.pendingTextInputId !== null && ev.inputId === this.pendingTextInputId;
        if (matchesPendingText) {
          this.pendingTextInputId = null;
        }
        const textAckPatch: Partial<LiveSurfaceSnapshot> =
          matchesPendingText && ev.inputId
            ? {
                lastTextAck: {
                  inputId: ev.inputId,
                  accepted: false,
                  message: sanitizedMessage,
                },
              }
            : {};
        this.pendingClaimRequestId = null;
        if (authRevoked) {
          this.clearReconnectTimer();
          this.activeOpenArgs = null;
          this.pausedByThisViewer = false;
          this.clearPendingInputState();
          this.discardFrame({
            state: "ended",
            connected: false,
            holdsLocalControlLease: false,
            canControl: false,
            controlOwner: "none",
            controlOwnerLabel: null,
            lastTextAck: null,
            reasonCode: ev.code,
            lastErrorCode: ev.code,
            lastErrorMessage: sanitizedMessage,
          });
          if (this.snapshot.surfaceId) {
            this.callbacks.onTerminalSurface?.(this.snapshot.surfaceId, 403);
          }
          this.closeSocketOnly();
          break;
        }
        const blockedReason = isBlockedDisplayReason(ev.code);
        const lostControlLease =
          ev.code === "stale_control_epoch" || ev.code === "control_not_held";
        if (blockedReason || lostControlLease) {
          this.pendingTextInputId = null;
        }
        const errorPatch: Partial<LiveSurfaceSnapshot> = {
          lastErrorCode: ev.code,
          lastErrorMessage: sanitizedMessage,
          holdsLocalControlLease: lostControlLease ? false : this.snapshot.holdsLocalControlLease,
          ...(blockedReason ? { reasonCode: ev.code, lastTextAck: null } : {}),
          ...(typeof ev.controlEpoch === "number" ? { controlEpoch: ev.controlEpoch } : {}),
          ...(!blockedReason ? textAckPatch : {}),
        };
        if (blockedReason) {
          this.discardFrame(errorPatch);
        } else {
          this.emit(errorPatch);
        }
        break;
      }
      case "ended":
        this.clearReconnectTimer();
        this.activeOpenArgs = null;
        this.pausedByThisViewer = false;
        this.clearPendingInputState();
        this.discardFrame({
          state: "ended",
          connected: false,
          holdsLocalControlLease: false,
          canControl: false,
          controlOwner: "none",
          controlOwnerLabel: null,
          lastTextAck: null,
          generation: ev.generation,
          reasonCode: ev.reasonCode ?? null,
          message: ev.message ? sanitizeLiveSurfaceErrorMessage(ev.message) : null,
        });
        this.callbacks.onTerminalSurface?.(ev.surfaceId, null);
        this.closeSocketOnly();
        break;
    }
  }

  private displayFrame(header: LiveSurfaceFrameHeader, blob: Blob) {
    const nextUrl = this.deps.createObjectUrl(blob);
    this.clearFrameUrl();
    this.inFlightFrame = { generation: header.generation, frameSeq: header.frameSeq };
    this.emit({
      generation: header.generation,
      frameUrl: nextUrl,
      frameHeader: header,
      lastFrameAt: new Date().toISOString(),
      geometry: {
        width: header.width,
        height: header.height,
        rotationDeg: header.rotationDeg,
      },
    });
  }

  private handleBinaryFrame(bytes: Uint8Array) {
    if (
      this.disposed ||
      !this.snapshot.connected ||
      this.snapshot.state === "ended" ||
      this.snapshot.state === "error" ||
      isBlockedDisplayReason(this.snapshot.reasonCode) ||
      isAuthRevokedLiveSurfaceCode(this.snapshot.reasonCode)
    ) {
      this.droppedSinceLast += 1;
      return;
    }
    const decoded = decodeLiveSurfaceFrameHeader(bytes);
    if (!decoded.ok) {
      this.droppedSinceLast += 1;
      return;
    }
    const { header, payload } = decoded;
    if (header.generation < this.snapshot.generation) {
      this.droppedSinceLast += 1;
      return;
    }
    const mime = header.codec === "png" ? "image/png" : "image/jpeg";
    const copy = new Uint8Array(payload.byteLength);
    copy.set(payload);
    const blob = new Blob([copy], { type: mime });
    if (header.generation > this.snapshot.generation) {
      this.pendingFrame = null;
      this.displayFrame(header, blob);
      return;
    }
    if (this.inFlightFrame !== null) {
      if (this.pendingFrame !== null) {
        this.droppedSinceLast += 1;
      }
      this.pendingFrame = { header, blob };
      return;
    }
    this.displayFrame(header, blob);
  }

  private ackDiscardedFrames() {
    const current = this.inFlightFrame;
    const pending = this.pendingFrame;
    const dropped = this.droppedSinceLast;
    this.droppedSinceLast = 0;
    this.inFlightFrame = null;
    this.pendingFrame = null;
    if (current) {
      this.sendMessage({
        type: "frame.ack",
        generation: current.generation,
        frameSeq: current.frameSeq,
        ...(dropped > 0 ? { droppedSinceLast: dropped } : {}),
      });
    }
    if (
      pending &&
      (!current ||
        pending.header.generation !== current.generation ||
        pending.header.frameSeq !== current.frameSeq)
    ) {
      this.sendMessage({
        type: "frame.ack",
        generation: pending.header.generation,
        frameSeq: pending.header.frameSeq,
      });
    }
  }

  ackFrame(generation?: number, frameSeq?: number): boolean {
    const current = this.inFlightFrame;
    if (!current) return false;
    if (generation !== undefined && current.generation !== generation) return false;
    if (frameSeq !== undefined && current.frameSeq !== frameSeq) return false;
    const dropped = this.droppedSinceLast;
    this.droppedSinceLast = 0;
    this.inFlightFrame = null;
    this.sendMessage({
      type: "frame.ack",
      generation: current.generation,
      frameSeq: current.frameSeq,
      ...(dropped > 0 ? { droppedSinceLast: dropped } : {}),
    });
    const pending = this.pendingFrame;
    if (pending !== null) {
      this.pendingFrame = null;
      this.displayFrame(pending.header, pending.blob);
    }
    return true;
  }

  private sendMessage(message: LiveSurfaceClientMessage): boolean {
    if (this.socket?.readyState !== 1) return false;
    const checked = validateLiveSurfaceClientInput(message);
    if (!checked.ok) return false;
    this.socket.send(JSON.stringify(checked.data));
    return true;
  }

  claimControl(): boolean {
    if (!this.snapshot.canControl || isBlockedDisplayReason(this.snapshot.reasonCode)) {
      return false;
    }
    const requestId = makeClientId("req-ctrl");
    this.pendingClaimRequestId = requestId;
    const ok = this.sendMessage({
      type: "control.claim",
      requestId,
      expectedEpoch: this.snapshot.controlEpoch,
    });
    if (!ok) {
      this.pendingClaimRequestId = null;
    }
    return ok;
  }

  releaseControl(): boolean {
    this.pendingClaimRequestId = null;
    this.emit({ holdsLocalControlLease: false });
    return this.sendMessage({
      type: "control.release",
      controlEpoch: this.snapshot.controlEpoch,
    });
  }

  private canSendInput(): boolean {
    return (
      this.snapshot.connected &&
      this.snapshot.canControl &&
      this.snapshot.controlOwner === "user" &&
      this.snapshot.holdsLocalControlLease &&
      this.snapshot.state === "live" &&
      !isBlockedDisplayReason(this.snapshot.reasonCode)
    );
  }

  sendTap(point: NormalizedPoint): boolean {
    if (!this.canSendInput() || !this.snapshot.actions.tap || !isNormalizedPoint(point)) {
      return false;
    }
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-tap"),
      controlEpoch: this.snapshot.controlEpoch,
      action: { kind: "tap", point },
    });
  }

  sendSwipe(start: NormalizedPoint, end: NormalizedPoint, durationMs = 280): boolean {
    if (
      !this.canSendInput() ||
      !this.snapshot.actions.swipe ||
      !isNormalizedPoint(start) ||
      !isNormalizedPoint(end)
    ) {
      return false;
    }
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-swp"),
      controlEpoch: this.snapshot.controlEpoch,
      action: {
        kind: "swipe",
        start,
        end,
        durationMs,
      },
    });
  }

  sendScroll(point: NormalizedPoint, deltaX: number, deltaY: number): boolean {
    if (
      !this.canSendInput() ||
      !isNormalizedPoint(point) ||
      !Number.isFinite(deltaX) ||
      !Number.isFinite(deltaY)
    ) {
      return false;
    }
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-scr"),
      controlEpoch: this.snapshot.controlEpoch,
      action: {
        kind: "scroll",
        point,
        deltaX,
        deltaY,
      },
    });
  }

  sendText(text: string, isComposing = false): string | null {
    if (!this.canSendInput() || isComposing || !text) return null;
    if (utf8Encoder.encode(text).length > LIVE_SURFACE_MAX_TEXT_BYTES) return null;
    const inputId = makeClientId("inp-txt");
    const sent = this.sendMessage({
      type: "input",
      inputId,
      controlEpoch: this.snapshot.controlEpoch,
      isComposing: false,
      action: { kind: "text", text, composing: false },
    });
    if (!sent) return null;
    this.pendingTextInputId = inputId;
    return inputId;
  }

  sendKey(key: LiveSurfaceKey): boolean {
    if (!this.canSendInput()) return false;
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-key"),
      controlEpoch: this.snapshot.controlEpoch,
      action: { kind: "key", key },
    });
  }

  pause(reason: LiveSurfacePauseReason = "backgrounded"): boolean {
    return this.sendMessage({ type: "pause", reason });
  }

  resume(): boolean {
    this.pausedByThisViewer = false;
    return this.sendMessage({ type: "resume" });
  }

  private closeSocketOnly() {
    if (!this.socket) return;
    const sock = this.socket;
    this.socket = null;
    try {
      if (sock.readyState === 1) {
        sock.send(JSON.stringify({ type: "close", reason: "user_closed" }));
      }
    } catch (err) {
      if (!this.disposed) {
        this.emit({
          lastErrorCode: "socket_close_failed",
          lastErrorMessage: sanitizeLiveSurfaceErrorMessage(
            err instanceof Error ? err.message : "Failed to send close frame",
          ),
        });
      }
    } finally {
      if (sock.readyState === 0 || sock.readyState === 1) {
        sock.close();
      }
    }
  }

  close() {
    const hadLocalLease = this.snapshot.holdsLocalControlLease;
    const releaseEpoch = this.snapshot.controlEpoch;
    this.disposed = true;
    this.connectSeq += 1;
    this.clearUnmountCloseTimer();
    this.clearReconnectTimer();
    this.detachVisibilityListener();
    this.activeOpenArgs = null;
    this.pausedByThisViewer = false;
    this.reconnectAttempts = 0;
    this.pendingClaimRequestId = null;
    this.pendingTextInputId = null;
    this.inFlightFrame = null;
    this.pendingFrame = null;
    this.droppedSinceLast = 0;
    if (hadLocalLease && this.socket?.readyState === 1) {
      this.sendMessage({
        type: "control.release",
        controlEpoch: releaseEpoch,
      });
    }
    this.closeSocketOnly();
    this.clearFrameUrl();
    this.emit({
      connected: false,
      holdsLocalControlLease: false,
      lastTextAck: null,
      frameUrl: null,
      frameHeader: null,
    });
  }
}
