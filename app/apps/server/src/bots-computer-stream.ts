import type { InputArbiter, InputOwner } from "./bots/computer/input-arbiter";
import {
  type LiveBoundingBox,
  OpaqueFillError,
  type OpaqueLeakRedactor,
} from "./bots/computer/opaque-fill";
import type { ControlState, TakeoverController } from "./bots/computer/takeover-fsm";
import { detectSecretLeaks } from "./bots/pages/sandboxed-page-compiler";

export type LiveComputerState = "idle" | "bot_control" | "wall_wait" | "human_control";

export type ComputerFrameMimeType = "image/jpeg" | "image/png" | "image/webp";

export interface ComputerFramePublishInput {
  readonly mimeType: ComputerFrameMimeType;
  readonly dataBase64?: string;
  readonly width: number;
  readonly height: number;
  readonly dpr: number;
  readonly url: string;
  readonly title?: string;
  readonly capturedAt?: number;
  readonly sensitiveFieldsActive?: boolean;
  readonly liveBoxes?: readonly LiveBoundingBox[];
  readonly rgba?: Uint8Array;
  readonly encodeRgba?: (rgba: Uint8Array, width: number, height: number) => string;
}

export interface ComputerStreamFrame {
  readonly type: "frame";
  readonly botId: string;
  readonly seq: number;
  readonly capturedAt: number;
  readonly mimeType: ComputerFrameMimeType;
  readonly dataBase64: string;
  readonly width: number;
  readonly height: number;
  readonly dpr: number;
  readonly url: string;
  readonly title: string;
  readonly redacted: boolean;
  readonly maskedBoxCount: number;
  readonly computerState: LiveComputerState;
}

export interface ComputerStreamStatus {
  readonly type: "status";
  readonly botId: string;
  readonly at: number;
  readonly computerState: LiveComputerState;
  readonly arbiterOwner: InputOwner | null;
  readonly takeoverState: ControlState | null;
  readonly estop: boolean;
  readonly blockedReason?: string;
}

export interface ComputerStreamHeartbeat {
  readonly type: "heartbeat";
  readonly botId: string;
  readonly at: number;
}

export type ComputerStreamEvent =
  | ComputerStreamFrame
  | ComputerStreamStatus
  | ComputerStreamHeartbeat;

export type ComputerPublishResult =
  | {
      readonly delivered: true;
      readonly frame: ComputerStreamFrame;
      readonly subscriberCount: number;
    }
  | { readonly delivered: false; readonly reason: string; readonly status: ComputerStreamStatus };

export interface BotComputerStreamHubOptions {
  readonly maxSubscribersPerBot?: number;
  readonly maxFrameBase64Bytes?: number;
  readonly clock?: () => number;
  readonly getControlSnapshot?: (botId: string) => {
    readonly arbiterOwner: InputOwner | null;
    readonly takeoverState: ControlState | null;
    readonly estop: boolean;
  };
  readonly getRedactor?: (botId: string) => OpaqueLeakRedactor | undefined;
}

export interface ComputerStreamWebSocketLike {
  readonly readyState: number;
  send(data: string): void;
  on(event: "close" | "error", listener: () => void): void;
  off?(event: "close" | "error", listener: () => void): void;
}

const DEFAULT_MAX_SUBSCRIBERS_PER_BOT = 16;
const DEFAULT_MAX_FRAME_BASE64_BYTES = 2 * 1024 * 1024;
const DEFAULT_HEARTBEAT_INTERVAL_MS = 15_000;
const WS_OPEN_READY_STATE = 1;

export function deriveLiveComputerState(params: {
  readonly arbiterOwner: InputOwner | null;
  readonly takeoverState: ControlState | null;
  readonly estop: boolean;
}): LiveComputerState {
  if (params.estop || params.takeoverState === "ESTOPPED") return "idle";
  if (params.takeoverState === "HUMAN_CONTROL" || params.arbiterOwner === "human") {
    return "human_control";
  }
  if (
    params.takeoverState === "WAITING_HUMAN_WALL" ||
    params.takeoverState === "WAITING_APPROVAL"
  ) {
    return "wall_wait";
  }
  if (
    params.takeoverState === "AUTONOMOUS" ||
    params.takeoverState === "HANDBACK_VERIFIED" ||
    params.arbiterOwner === "bot"
  ) {
    return "bot_control";
  }
  return "idle";
}

function sanitizeFrameUrl(rawUrl: string, redactor?: OpaqueLeakRedactor): string {
  const trimmed = rawUrl.trim();
  if (trimmed.length === 0) return "";
  let safeUrl: string;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") {
      safeUrl = `${parsed.origin}${parsed.pathname}`.slice(0, 512);
    } else if (parsed.protocol === "about:") {
      safeUrl = trimmed.slice(0, 64);
    } else {
      safeUrl = `${parsed.protocol}//<redacted>`;
    }
  } catch {
    safeUrl = "<invalid-url>";
  }
  const afterRedactor = redactor ? redactor.redactText(safeUrl) : safeUrl;
  return detectSecretLeaks(afterRedactor).length > 0 ? "<redacted-url>" : afterRedactor;
}

function sanitizeFrameTitle(rawTitle: string | undefined, redactor?: OpaqueLeakRedactor): string {
  const base = (rawTitle ?? "")
    .replace(/[\r\n\0]+/g, " ")
    .trim()
    .slice(0, 240);
  if (base.length === 0) return "";
  const afterRedactor = redactor ? redactor.redactText(base) : base;
  return detectSecretLeaks(afterRedactor).length > 0 ? "[REDACTED_SECRET]" : afterRedactor;
}

function areValidLiveBoxes(
  boxes: readonly LiveBoundingBox[] | undefined,
): boxes is readonly LiveBoundingBox[] {
  if (!Array.isArray(boxes) || boxes.length === 0) return false;
  for (const box of boxes) {
    if (
      !Number.isInteger(box.backendNodeId) ||
      !Number.isFinite(box.x) ||
      !Number.isFinite(box.y) ||
      !Number.isFinite(box.width) ||
      !Number.isFinite(box.height) ||
      box.width <= 0 ||
      box.height <= 0
    ) {
      return false;
    }
  }
  return true;
}

export class BotComputerStreamHub {
  private readonly maxSubscribersPerBot: number;
  private readonly maxFrameBase64Bytes: number;
  private readonly clock: () => number;
  private readonly getControlSnapshot?: BotComputerStreamHubOptions["getControlSnapshot"];
  private readonly getRedactor?: BotComputerStreamHubOptions["getRedactor"];
  private readonly subscribersByBot = new Map<string, Set<(event: ComputerStreamEvent) => void>>();
  private readonly latestFrameByBot = new Map<string, ComputerStreamFrame>();
  private readonly seqByBot = new Map<string, number>();

  constructor(options: BotComputerStreamHubOptions = {}) {
    this.maxSubscribersPerBot = options.maxSubscribersPerBot ?? DEFAULT_MAX_SUBSCRIBERS_PER_BOT;
    this.maxFrameBase64Bytes = options.maxFrameBase64Bytes ?? DEFAULT_MAX_FRAME_BASE64_BYTES;
    this.clock = options.clock ?? (() => Date.now());
    this.getControlSnapshot = options.getControlSnapshot;
    this.getRedactor = options.getRedactor;
  }

  buildStatus(botId: string, blockedReason?: string): ComputerStreamStatus {
    const snap = this.getControlSnapshot?.(botId) ?? {
      arbiterOwner: null,
      takeoverState: null,
      estop: false,
    };
    return {
      type: "status",
      botId,
      at: this.clock(),
      computerState: deriveLiveComputerState(snap),
      arbiterOwner: snap.arbiterOwner,
      takeoverState: snap.takeoverState,
      estop: snap.estop,
      ...(blockedReason ? { blockedReason } : {}),
    };
  }

  subscribe(botId: string, listener: (event: ComputerStreamEvent) => void): () => void {
    let set = this.subscribersByBot.get(botId);
    if (!set) {
      set = new Set();
      this.subscribersByBot.set(botId, set);
    }
    if (set.size >= this.maxSubscribersPerBot) {
      throw new Error(`E_STREAM_SUBSCRIBER_CAP:${this.maxSubscribersPerBot}`);
    }
    set.add(listener);
    return () => {
      const current = this.subscribersByBot.get(botId);
      if (!current) return;
      current.delete(listener);
      if (current.size === 0) {
        this.subscribersByBot.delete(botId);
      }
    };
  }

  getSubscriberCount(botId?: string): number {
    if (botId !== undefined) {
      return this.subscribersByBot.get(botId)?.size ?? 0;
    }
    let total = 0;
    for (const set of this.subscribersByBot.values()) {
      total += set.size;
    }
    return total;
  }

  getLatestFrame(botId: string): ComputerStreamFrame | null {
    return this.latestFrameByBot.get(botId) ?? null;
  }

  clearBot(botId: string): void {
    this.latestFrameByBot.delete(botId);
    this.seqByBot.delete(botId);
    this.subscribersByBot.delete(botId);
  }

  publishStatus(botId: string, blockedReason?: string): ComputerStreamStatus {
    const status = this.buildStatus(botId, blockedReason);
    this.broadcast(botId, status);
    return status;
  }

  publishFrame(botId: string, input: ComputerFramePublishInput): ComputerPublishResult {
    const control = this.getControlSnapshot?.(botId) ?? {
      arbiterOwner: null,
      takeoverState: null,
      estop: false,
    };
    if (control.estop) {
      const status = this.publishStatus(botId, "E_ESTOP");
      return { delivered: false, reason: "E_ESTOP", status };
    }

    const redactor = this.getRedactor?.(botId);
    const sensitiveActive =
      input.sensitiveFieldsActive === true || Boolean(redactor?.hasSensitiveFieldsActive());

    if (sensitiveActive && (!Number.isFinite(input.dpr) || input.dpr <= 0)) {
      this.latestFrameByBot.delete(botId);
      const status = this.publishStatus(botId, "E_STALE_REDACTION_COORDS");
      return { delivered: false, reason: "E_STALE_REDACTION_COORDS", status };
    }

    if (
      !Number.isInteger(input.width) ||
      input.width <= 0 ||
      !Number.isInteger(input.height) ||
      input.height <= 0 ||
      !Number.isFinite(input.dpr) ||
      input.dpr <= 0
    ) {
      if (sensitiveActive) {
        this.latestFrameByBot.delete(botId);
      }
      const status = this.publishStatus(botId, "E_INVALID_FRAME_DIMENSIONS");
      return { delivered: false, reason: "E_INVALID_FRAME_DIMENSIONS", status };
    }

    let encodedBase64 = input.dataBase64 ?? "";
    let redacted = false;
    let maskedBoxCount = 0;

    if (sensitiveActive) {
      if (!areValidLiveBoxes(input.liveBoxes)) {
        this.latestFrameByBot.delete(botId);
        const status = this.publishStatus(botId, "E_STALE_REDACTION_COORDS");
        return { delivered: false, reason: "E_STALE_REDACTION_COORDS", status };
      }
      if (redactor) {
        if (!input.rgba) {
          this.latestFrameByBot.delete(botId);
          const status = this.publishStatus(botId, "E_REDACTION_RGBA_REQUIRED");
          return { delivered: false, reason: "E_REDACTION_RGBA_REQUIRED", status };
        }
        try {
          const masked = redactor.redactScreenshot(
            {
              width: input.width,
              height: input.height,
              rgba: input.rgba,
              metadata: input.title,
            },
            {
              liveBoxes: input.liveBoxes,
              dpr: input.dpr,
            },
          );
          encodedBase64 = input.encodeRgba
            ? input.encodeRgba(masked.rgba, masked.width, masked.height)
            : Buffer.from(masked.rgba).toString("base64");
          redacted = true;
          maskedBoxCount = input.liveBoxes.length;
        } catch (err) {
          this.latestFrameByBot.delete(botId);
          const reason = err instanceof OpaqueFillError ? err.code : "E_STALE_REDACTION_COORDS";
          const status = this.publishStatus(botId, reason);
          return { delivered: false, reason, status };
        }
      } else {
        if (!input.rgba || !input.encodeRgba) {
          this.latestFrameByBot.delete(botId);
          const status = this.publishStatus(botId, "E_REDACTION_EXECUTOR_REQUIRED");
          return { delivered: false, reason: "E_REDACTION_EXECUTOR_REQUIRED", status };
        }
        const rgbaCopy = new Uint8Array(input.rgba);
        for (const box of input.liveBoxes) {
          const minX = Math.max(0, Math.floor(box.x * input.dpr));
          const minY = Math.max(0, Math.floor(box.y * input.dpr));
          const maxX = Math.min(input.width, Math.ceil((box.x + box.width) * input.dpr));
          const maxY = Math.min(input.height, Math.ceil((box.y + box.height) * input.dpr));
          for (let y = minY; y < maxY; y += 1) {
            for (let x = minX; x < maxX; x += 1) {
              const idx = (y * input.width + x) * 4;
              if (idx + 3 < rgbaCopy.length) {
                rgbaCopy[idx] = 0;
                rgbaCopy[idx + 1] = 0;
                rgbaCopy[idx + 2] = 0;
                rgbaCopy[idx + 3] = 255;
              }
            }
          }
        }
        encodedBase64 = input.encodeRgba(rgbaCopy, input.width, input.height);
        redacted = true;
        maskedBoxCount = input.liveBoxes.length;
      }
    } else if (encodedBase64.length === 0 && input.rgba) {
      encodedBase64 = input.encodeRgba
        ? input.encodeRgba(input.rgba, input.width, input.height)
        : Buffer.from(input.rgba).toString("base64");
    }

    if (
      encodedBase64.length === 0 ||
      Buffer.byteLength(encodedBase64, "utf8") > this.maxFrameBase64Bytes
    ) {
      const status = this.publishStatus(botId, "E_FRAME_PAYLOAD_INVALID");
      return { delivered: false, reason: "E_FRAME_PAYLOAD_INVALID", status };
    }

    const nextSeq = (this.seqByBot.get(botId) ?? 0) + 1;
    this.seqByBot.set(botId, nextSeq);
    const frame: ComputerStreamFrame = {
      type: "frame",
      botId,
      seq: nextSeq,
      capturedAt: input.capturedAt ?? this.clock(),
      mimeType: input.mimeType,
      dataBase64: encodedBase64,
      width: input.width,
      height: input.height,
      dpr: input.dpr,
      url: sanitizeFrameUrl(input.url, redactor),
      title: sanitizeFrameTitle(input.title, redactor),
      redacted,
      maskedBoxCount,
      computerState: deriveLiveComputerState(control),
    };
    this.latestFrameByBot.set(botId, frame);
    this.broadcast(botId, frame);
    return {
      delivered: true,
      frame,
      subscriberCount: this.getSubscriberCount(botId),
    };
  }

  private broadcast(botId: string, event: ComputerStreamEvent): void {
    const listeners = this.subscribersByBot.get(botId);
    if (!listeners || listeners.size === 0) return;
    for (const listener of [...listeners]) {
      try {
        listener(event);
      } catch {}
    }
  }
}

export function createBotComputerStreamHub(opts?: {
  readonly arbiter?: InputArbiter;
  readonly takeover?: TakeoverController;
  readonly isEstopActive?: () => boolean;
  readonly getRedactor?: (botId: string) => OpaqueLeakRedactor | undefined;
  readonly maxSubscribersPerBot?: number;
  readonly clock?: () => number;
}): BotComputerStreamHub {
  return new BotComputerStreamHub({
    maxSubscribersPerBot: opts?.maxSubscribersPerBot,
    clock: opts?.clock,
    getRedactor: opts?.getRedactor,
    getControlSnapshot: () => ({
      arbiterOwner: opts?.arbiter?.getOwner() ?? null,
      takeoverState: opts?.takeover?.getState() ?? null,
      estop: opts?.isEstopActive ? opts.isEstopActive() : false,
    }),
  });
}

export function formatComputerSseChunk(event: ComputerStreamEvent): string {
  const idLine = event.type === "frame" ? `id: ${event.seq}\n` : "";
  return `event: ${event.type}\n${idLine}data: ${JSON.stringify(event)}\n\n`;
}

export function createComputerSseResponse(opts: {
  readonly hub: BotComputerStreamHub;
  readonly botId: string;
  readonly signal?: AbortSignal;
  readonly heartbeatIntervalMs?: number;
  readonly once?: boolean;
}): Response {
  const encoder = new TextEncoder();
  const heartbeatMs = opts.heartbeatIntervalMs ?? DEFAULT_HEARTBEAT_INTERVAL_MS;
  let unsubscribe: (() => void) | null = null;
  let heartbeatTimer: NodeJS.Timeout | null = null;
  let closed = false;

  const cleanup = () => {
    if (closed) return;
    closed = true;
    if (heartbeatTimer) {
      clearInterval(heartbeatTimer);
      heartbeatTimer = null;
    }
    if (unsubscribe) {
      unsubscribe();
      unsubscribe = null;
    }
  };

  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      const enqueueEvent = (event: ComputerStreamEvent) => {
        if (closed) return;
        try {
          controller.enqueue(encoder.encode(formatComputerSseChunk(event)));
        } catch {
          cleanup();
        }
      };

      const initialStatus = opts.hub.buildStatus(opts.botId);
      enqueueEvent(initialStatus);
      const latest = opts.hub.getLatestFrame(opts.botId);
      if (latest && !initialStatus.estop) {
        enqueueEvent(latest);
      }

      if (opts.once) {
        cleanup();
        controller.close();
        return;
      }

      try {
        unsubscribe = opts.hub.subscribe(opts.botId, enqueueEvent);
      } catch (err) {
        const message = err instanceof Error ? err.message : "E_STREAM_SUBSCRIBER_CAP";
        enqueueEvent(opts.hub.buildStatus(opts.botId, message));
        cleanup();
        controller.close();
        return;
      }

      if (heartbeatMs > 0) {
        heartbeatTimer = setInterval(() => {
          enqueueEvent({
            type: "heartbeat",
            botId: opts.botId,
            at: Date.now(),
          });
        }, heartbeatMs);
        heartbeatTimer.unref?.();
      }

      if (opts.signal) {
        if (opts.signal.aborted) {
          cleanup();
          try {
            controller.close();
          } catch {}
          return;
        }
        opts.signal.addEventListener(
          "abort",
          () => {
            cleanup();
            try {
              controller.close();
            } catch {}
          },
          { once: true },
        );
      }
    },
    cancel() {
      cleanup();
    },
  });

  return new Response(stream, {
    status: 200,
    headers: {
      "content-type": "text/event-stream; charset=utf-8",
      "cache-control": "no-cache, no-transform",
      connection: "keep-alive",
      "x-accel-buffering": "no",
    },
  });
}

export function attachComputerStreamWebSocket(
  hub: BotComputerStreamHub,
  botId: string,
  ws: ComputerStreamWebSocketLike,
): () => void {
  const sendEvent = (event: ComputerStreamEvent) => {
    if (ws.readyState !== WS_OPEN_READY_STATE) return;
    try {
      ws.send(JSON.stringify(event));
    } catch {}
  };

  const initialStatus = hub.buildStatus(botId);
  sendEvent(initialStatus);
  const latest = hub.getLatestFrame(botId);
  if (latest && !initialStatus.estop) {
    sendEvent(latest);
  }

  const unsubscribe = hub.subscribe(botId, sendEvent);
  const onDisconnect = () => {
    unsubscribe();
  };
  ws.on("close", onDisconnect);
  ws.on("error", onDisconnect);
  return () => {
    unsubscribe();
    ws.off?.("close", onDisconnect);
    ws.off?.("error", onDisconnect);
  };
}
