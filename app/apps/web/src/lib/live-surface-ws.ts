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
  LiveSurfaceServerEvent,
  type LiveSurfaceState,
  type LiveSurfaceViewerMode,
  type NormalizedPoint,
  validateLiveSurfaceClientInput,
} from "@codeden/contracts";
import { buildLiveSurfaceWsUrl, issueLiveSurfaceTicket } from "./live-surface-api";

export interface LiveSurfaceSnapshot {
  readonly surfaceId: string | null;
  readonly kind: LiveSurfaceKind;
  readonly state: LiveSurfaceState;
  readonly generation: number;
  readonly controlEpoch: number;
  readonly controlOwner: LiveSurfaceControlOwner;
  readonly controlOwnerLabel: string | null;
  readonly canControl: boolean;
  readonly actions: LiveSurfaceActions;
  readonly geometry: LiveSurfaceGeometry | null;
  readonly frameUrl: string | null;
  readonly frameHeader: LiveSurfaceFrameHeader | null;
  readonly lastFrameAt: string | null;
  readonly reasonCode: string | null;
  readonly message: string | null;
  readonly lastErrorCode: string | null;
  readonly lastErrorMessage: string | null;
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
  actions: DEFAULT_ACTIONS,
  geometry: null,
  frameUrl: null,
  frameHeader: null,
  lastFrameAt: null,
  reasonCode: null,
  message: null,
  lastErrorCode: null,
  lastErrorMessage: null,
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
}

const DEFAULT_RECONNECT_DELAY_MS = 1000;
const MAX_RECONNECT_DELAY_MS = 10_000;
const DEFAULT_MAX_RECONNECT_ATTEMPTS = 5;

const utf8Encoder = new TextEncoder();

function makeClientId(prefix: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `${prefix}-${crypto.randomUUID()}`;
  }
  return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
}

function clampNormalizedPoint(point: NormalizedPoint): NormalizedPoint {
  return {
    x: Math.max(0, Math.min(1, point.x)),
    y: Math.max(0, Math.min(1, point.y)),
  };
}

export class LiveSurfaceConnection {
  private snapshot: LiveSurfaceSnapshot = INITIAL_LIVE_SURFACE_SNAPSHOT;
  private socket: LiveSurfaceSocketLike | null = null;
  private inFlightFrame: { readonly generation: number; readonly frameSeq: number } | null = null;
  private pendingFrame: { readonly header: LiveSurfaceFrameHeader; readonly blob: Blob } | null =
    null;
  private droppedSinceLast = 0;
  private disposed = false;
  private connectSeq = 0;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private reconnectAttempts = 0;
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
  };

  constructor(deps: LiveSurfaceConnectionDeps = {}) {
    this.deps = {
      issueTicket: deps.issueTicket ?? issueLiveSurfaceTicket,
      createSocket: deps.createSocket ?? ((url) => new WebSocket(url)),
      createObjectUrl: deps.createObjectUrl ?? ((blob) => URL.createObjectURL(blob)),
      revokeObjectUrl: deps.revokeObjectUrl ?? ((url) => URL.revokeObjectURL(url)),
      wsOrigin: deps.wsOrigin,
      reconnectDelayMs: deps.reconnectDelayMs ?? DEFAULT_RECONNECT_DELAY_MS,
      maxReconnectAttempts: deps.maxReconnectAttempts ?? DEFAULT_MAX_RECONNECT_ATTEMPTS,
    };
  }

  getSnapshot = (): LiveSurfaceSnapshot => this.snapshot;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
      if (this.listeners.size === 0) {
        this.close();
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

  private clearReconnectTimer() {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private scheduleReconnect() {
    this.clearReconnectTimer();
    if (this.disposed || !this.activeOpenArgs) return;
    if (this.reconnectAttempts >= this.deps.maxReconnectAttempts) {
      this.emit({
        connected: false,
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
    this.emit({ connected: false, state: "reconnecting" });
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
      this.emit({
        state: "error",
        connected: false,
        lastErrorCode: "ticket_error",
        lastErrorMessage: err instanceof Error ? err.message : String(err),
      });
      return;
    }
    if (this.disposed || seq !== this.connectSeq) return;

    const wsUrl = buildLiveSurfaceWsUrl(ticketRes, this.deps.wsOrigin);
    const socket = this.deps.createSocket(wsUrl);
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
      this.emit({
        connected: false,
        lastErrorCode: "socket_error",
      });
    };

    socket.onclose = () => {
      if (this.socket !== socket || seq !== this.connectSeq) return;
      this.socket = null;
      if (this.disposed || this.snapshot.state === "ended" || this.snapshot.state === "error") {
        this.emit({ connected: false });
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
        this.emit({
          surfaceId: ev.surfaceId,
          kind: ev.kind,
          state: ev.state,
          generation: ev.generation,
          controlEpoch: ev.controlEpoch,
          controlOwner: ev.controlOwner,
          controlOwnerLabel: ev.controlOwnerLabel ?? null,
          canControl: ev.canControl,
          actions: ev.actions,
          geometry: ev.geometry ?? this.snapshot.geometry,
        });
        break;
      case "state":
        this.emit({
          state: ev.state,
          generation: ev.generation,
          lastFrameAt: ev.lastFrameAt ?? this.snapshot.lastFrameAt,
          reasonCode: ev.reasonCode ?? ev.pauseReason ?? null,
          message: ev.message ?? null,
        });
        break;
      case "control.changed":
        this.emit({
          controlEpoch: ev.controlEpoch,
          controlOwner: ev.controlOwner,
          controlOwnerLabel: ev.controlOwnerLabel ?? null,
          canControl: ev.canControl,
        });
        break;
      case "geometry":
        this.emit({
          generation: ev.generation,
          geometry: ev.geometry,
        });
        break;
      case "input.ack":
        if (!ev.accepted) {
          this.emit({
            lastErrorCode: ev.reasonCode ?? "input_rejected",
            lastErrorMessage: ev.message ?? null,
          });
        }
        break;
      case "error":
        this.emit({
          lastErrorCode: ev.code,
          lastErrorMessage: ev.message,
          ...(typeof ev.controlEpoch === "number" ? { controlEpoch: ev.controlEpoch } : {}),
        });
        break;
      case "ended":
        this.emit({
          state: "ended",
          connected: false,
          generation: ev.generation,
          reasonCode: ev.reasonCode ?? null,
          message: ev.message ?? null,
        });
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
      lastFrameAt: new Date(header.timestampMs).toISOString(),
      geometry: {
        width: header.width,
        height: header.height,
        rotationDeg: header.rotationDeg,
      },
    });
  }

  private handleBinaryFrame(bytes: Uint8Array) {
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
    if (!this.snapshot.canControl) return false;
    return this.sendMessage({
      type: "control.claim",
      requestId: makeClientId("req-ctrl"),
      expectedEpoch: this.snapshot.controlEpoch,
    });
  }

  releaseControl(): boolean {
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
      this.snapshot.state === "live" &&
      this.snapshot.reasonCode !== "sensitive_screen_redacted"
    );
  }

  sendTap(point: NormalizedPoint): boolean {
    if (!this.canSendInput()) return false;
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-tap"),
      controlEpoch: this.snapshot.controlEpoch,
      action: { kind: "tap", point: clampNormalizedPoint(point) },
    });
  }

  sendSwipe(start: NormalizedPoint, end: NormalizedPoint, durationMs = 280): boolean {
    if (!this.canSendInput()) return false;
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-swp"),
      controlEpoch: this.snapshot.controlEpoch,
      action: {
        kind: "swipe",
        start: clampNormalizedPoint(start),
        end: clampNormalizedPoint(end),
        durationMs,
      },
    });
  }

  sendScroll(point: NormalizedPoint, deltaX: number, deltaY: number): boolean {
    if (!this.canSendInput()) return false;
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-scr"),
      controlEpoch: this.snapshot.controlEpoch,
      action: {
        kind: "scroll",
        point: clampNormalizedPoint(point),
        deltaX,
        deltaY,
      },
    });
  }

  sendText(text: string, isComposing = false): boolean {
    if (!this.canSendInput() || isComposing || !text) return false;
    if (utf8Encoder.encode(text).length > LIVE_SURFACE_MAX_TEXT_BYTES) return false;
    return this.sendMessage({
      type: "input",
      inputId: makeClientId("inp-txt"),
      controlEpoch: this.snapshot.controlEpoch,
      isComposing: false,
      action: { kind: "text", text, composing: false },
    });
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

  pause(reason = "backgrounded"): boolean {
    return this.sendMessage({ type: "pause", reason });
  }

  resume(): boolean {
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
          lastErrorMessage: err instanceof Error ? err.message : "Failed to send close frame",
        });
      }
    } finally {
      if (sock.readyState === 0 || sock.readyState === 1) {
        sock.close();
      }
    }
  }

  close() {
    this.disposed = true;
    this.connectSeq += 1;
    this.clearReconnectTimer();
    this.activeOpenArgs = null;
    this.reconnectAttempts = 0;
    this.inFlightFrame = null;
    this.pendingFrame = null;
    this.droppedSinceLast = 0;
    this.closeSocketOnly();
    this.clearFrameUrl();
    this.emit({
      connected: false,
      frameUrl: null,
      frameHeader: null,
    });
  }
}
