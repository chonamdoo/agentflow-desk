import { type UiClientMessage, UiServerMessage } from "@codeden/contracts";
import type { RemoteContinuityLifecycle } from "@/lib/remote/remote-continuity-lifecycle";
import { dispatchSwarmBatchFrame, parseSwarmBatchFrame } from "@/lib/swarm-batch-events";
import { ApiRequestError, normalizeConnectionId } from "./http";

export type ConnectionState = "connecting" | "open" | "closed";

const WS_CLOSE_SESSION_REVOKED = 4001;
const RECONNECT_BASE_DELAY_MS = 500;
const RECONNECT_MAX_DELAY_MS = 10_000;
const HIDDEN_RECONNECT_MIN_DELAY_MS = 15_000;
const HIDDEN_RECONNECT_MAX_DELAY_MS = 60_000;
const RECONNECT_JITTER_RATIO = 0.2;
const WS_PING_IDLE_MS = 25_000;
const WS_PONG_TIMEOUT_MS = 5_000;

function isDocumentHidden(): boolean {
  return typeof document !== "undefined" && document.visibilityState === "hidden";
}

function applyJitter(
  delayMs: number,
  random: () => number,
  maxDelayMs: number,
  minDelayMs = 1,
): number {
  const sample = Math.min(1, Math.max(0, random()));
  const factor = 1 + (sample * 2 - 1) * RECONNECT_JITTER_RATIO;
  return Math.min(maxDelayMs, Math.max(minDelayMs, Math.round(delayMs * factor)));
}

function normalizeServerMessage(raw: unknown): unknown {
  if (typeof raw !== "object" || raw === null) return raw;
  const frame = raw as Record<string, unknown>;
  if (frame.type !== "resync_required") return raw;
  const rawReason = frame.reason;
  const reason =
    rawReason === "gap" ||
    rawReason === "too_far_behind" ||
    rawReason === "server_restarted" ||
    rawReason === "projection_updated"
      ? rawReason
      : "gap";
  const seq =
    typeof frame.seq === "number" && Number.isInteger(frame.seq) && frame.seq >= 0
      ? frame.seq
      : typeof frame.headSeq === "number" && Number.isInteger(frame.headSeq) && frame.headSeq >= 0
        ? frame.headSeq
        : 0;
  return { type: "resync", reason, seq };
}

export interface RealtimeSocketOptions {
  readonly onAuthRevoked?: (reason: string) => void;
  readonly checkRevoked?: () => Promise<boolean>;
  readonly isStopped?: () => boolean;
  readonly resolveUrl?: (signal: AbortSignal) => Promise<string>;
  readonly createSocket?: (url: string) => WebSocket;
  readonly random?: () => number;
  readonly pingIdleMs?: number;
  readonly pongTimeoutMs?: number;
  readonly continuityLifecycle?: RemoteContinuityLifecycle;
  readonly getContinuityLifecycle?: () => RemoteContinuityLifecycle | undefined;
}

interface Subscription {
  seq: number;
  listener: (msg: UiServerMessage) => void;
}

export class RealtimeSocket {
  private ws: WebSocket | undefined;
  private subscription: Subscription | undefined;
  private readonly stateListeners = new Set<(s: ConnectionState) => void>();
  private state: ConnectionState = "closed";
  private connectionId: string | null = null;
  private delay = RECONNECT_BASE_DELAY_MS;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private timerForHidden = false;
  private pingIdleTimer: ReturnType<typeof setTimeout> | undefined;
  private pongTimeoutTimer: ReturnType<typeof setTimeout> | undefined;
  private pingSeq = 0;
  private onlineCleanup: (() => void) | undefined;
  private offlineCleanup: (() => void) | undefined;
  private visibilityCleanup: (() => void) | undefined;
  private checkingRevoked = false;
  private connectGen = 0;
  private resolveAbort: AbortController | undefined;

  constructor(
    private readonly url: string,
    private readonly options: RealtimeSocketOptions = {},
  ) {}

  subscribe(fromSeq: number, listener: (msg: UiServerMessage) => void): () => void {
    const sub: Subscription = { seq: fromSeq, listener };
    this.subscription = sub;
    this.ensureListeners();
    this.ensureOpen();
    this.sendSubscribe();
    return () => {
      if (this.subscription !== sub) return;
      this.subscription = undefined;
      this.send({ type: "unsubscribe" });
      this.closeIfIdle();
    };
  }

  onState(listener: (s: ConnectionState) => void): () => void {
    this.stateListeners.add(listener);
    listener(this.state);
    return () => this.stateListeners.delete(listener);
  }

  getConnectionId(): string | null {
    return this.connectionId;
  }

  clearConnectionId(): void {
    this.connectionId = null;
  }

  stop(): void {
    this.disconnect();
  }

  private getContinuity(): RemoteContinuityLifecycle | undefined {
    return this.options.getContinuityLifecycle
      ? this.options.getContinuityLifecycle()
      : this.options.continuityLifecycle;
  }

  private setState(state: ConnectionState): void {
    if (this.state === state) return;
    this.state = state;
    for (const l of this.stateListeners) l(state);
  }

  private ensureOpen(): void {
    if (this.ws || this.timer || this.resolveAbort) return;
    this.connect();
  }

  private connect(): void {
    if (this.options.isStopped?.()) {
      this.disconnect();
      return;
    }
    this.timer = undefined;
    this.timerForHidden = false;
    this.connectionId = null;
    this.resolveAbort?.abort();
    this.resolveAbort = undefined;
    const gen = ++this.connectGen;
    this.setState("connecting");
    if (this.options.resolveUrl) {
      const controller = new AbortController();
      this.resolveAbort = controller;
      void this.options
        .resolveUrl(controller.signal)
        .then((resolvedUrl) => {
          if (this.resolveAbort === controller) {
            this.resolveAbort = undefined;
          }
          if (gen !== this.connectGen || !this.subscription || controller.signal.aborted) {
            return;
          }
          this.openSocket(resolvedUrl, gen);
        })
        .catch((err: unknown) => {
          if (this.resolveAbort === controller) {
            this.resolveAbort = undefined;
          }
          if (gen !== this.connectGen || !this.subscription || controller.signal.aborted) {
            return;
          }
          this.setState("closed");
          if (err instanceof ApiRequestError && (err.status === 401 || err.status === 403)) {
            this.options.onAuthRevoked?.(err.code || "unauthorized");
            return;
          }
          void this.stopIfRevoked();
          this.scheduleReconnect();
        });
      return;
    }
    this.openSocket(this.url, gen);
  }

  private openSocket(targetUrl: string, gen: number): void {
    if (gen !== this.connectGen || !this.subscription) return;
    const ws = this.options.createSocket
      ? this.options.createSocket(targetUrl)
      : new WebSocket(targetUrl);
    this.ws = ws;
    let opened = false;
    ws.onopen = () => {
      if (this.ws !== ws || gen !== this.connectGen) return;
      opened = true;
      this.delay = RECONNECT_BASE_DELAY_MS;
      this.sendSubscribe();
      this.resetHeartbeat(ws, gen);
    };
    ws.onmessage = (event) => {
      if (this.ws !== ws || gen !== this.connectGen) return;
      this.resetHeartbeat(ws, gen);
      this.onMessage(event.data);
    };
    ws.onclose = (event) => {
      if (this.ws !== ws || gen !== this.connectGen) return;
      this.clearHeartbeatTimers();
      this.ws = undefined;
      this.connectionId = null;
      this.setState("closed");
      if (event.code === WS_CLOSE_SESSION_REVOKED) {
        this.getContinuity()?.onPermissionRevoked();
        this.options.onAuthRevoked?.(event.reason || "session_revoked");
        return;
      }
      this.getContinuity()?.onRelayDisconnected();
      if (!this.subscription) return;
      if (this.options.isStopped?.()) {
        this.disconnect();
        return;
      }
      if (!opened) void this.stopIfRevoked();
      this.scheduleReconnect();
    };
  }

  private async stopIfRevoked(): Promise<void> {
    if (this.options.isStopped?.()) {
      this.disconnect();
      return;
    }
    if (this.checkingRevoked || !this.options.checkRevoked) return;
    this.checkingRevoked = true;
    try {
      if (await this.options.checkRevoked()) this.disconnect();
    } finally {
      this.checkingRevoked = false;
    }
  }

  private onMessage(data: unknown): void {
    let raw: unknown;
    try {
      raw = JSON.parse(String(data));
    } catch {
      return;
    }
    if (typeof raw === "object" && raw !== null && (raw as { type?: unknown }).type === "pong") {
      return;
    }
    const swarmBatch = parseSwarmBatchFrame(raw);
    if (swarmBatch) {
      dispatchSwarmBatchFrame(swarmBatch);
      return;
    }
    const parsed = UiServerMessage.safeParse(normalizeServerMessage(raw));
    if (!parsed.success) return;
    const msg = parsed.data;
    let appliedWsSeq: number | null = null;
    let resyncResetSeq: number | null = null;
    switch (msg.type) {
      case "hello":
        this.connectionId = normalizeConnectionId(msg.connectionId);
        this.getContinuity()?.onRelayConnected();
        this.setState("open");
        break;
      case "events": {
        const sub = this.subscription;
        if (sub) {
          for (const e of msg.events) {
            if (
              e.type !== "agent.turn.progress" &&
              e.type !== "bot.chat.progress" &&
              e.type !== "personal_assist.capability_changed" &&
              e.type !== "personal_assist.access_revoked" &&
              e.seq > 0
            ) {
              sub.seq = Math.max(sub.seq, e.seq);
            }
          }
          appliedWsSeq = sub.seq;
        }
        break;
      }
      case "resync":
        if (msg.reason === "server_restarted") {
          resyncResetSeq = msg.seq;
          if (this.subscription && Number.isInteger(msg.seq) && msg.seq >= 0) {
            this.subscription.seq = msg.seq;
          }
        }
        break;
      default:
        break;
    }
    this.subscription?.listener(msg);
    if (resyncResetSeq !== null) {
      this.getContinuity()?.resetReadCursorOnResync(resyncResetSeq);
    } else if (appliedWsSeq !== null) {
      this.getContinuity()?.recordReadCursor({
        wsSeq: appliedWsSeq,
        uiApplied: true,
      });
    }
  }

  private sendSubscribe(): void {
    if (this.subscription) {
      this.send({ type: "subscribe", fromSeq: this.subscription.seq, agentEvents: false });
    }
  }

  private send(msg: UiClientMessage): void {
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(msg));
  }

  private clearHeartbeatTimers(): void {
    if (this.pingIdleTimer) clearTimeout(this.pingIdleTimer);
    if (this.pongTimeoutTimer) clearTimeout(this.pongTimeoutTimer);
    this.pingIdleTimer = undefined;
    this.pongTimeoutTimer = undefined;
  }

  private resetHeartbeat(ws: WebSocket, gen: number): void {
    this.clearHeartbeatTimers();
    if (this.ws !== ws || gen !== this.connectGen) return;
    const idleMs = this.options.pingIdleMs ?? WS_PING_IDLE_MS;
    const pongTimeoutMs = this.options.pongTimeoutMs ?? WS_PONG_TIMEOUT_MS;
    this.pingIdleTimer = setTimeout(() => {
      this.pingIdleTimer = undefined;
      if (this.ws !== ws || gen !== this.connectGen || ws.readyState !== WebSocket.OPEN) return;
      this.send({ type: "ping", id: `hb-${++this.pingSeq}` });
      this.pongTimeoutTimer = setTimeout(() => {
        this.pongTimeoutTimer = undefined;
        if (this.ws !== ws || gen !== this.connectGen) return;
        this.clearHeartbeatTimers();
        this.ws = undefined;
        this.connectionId = null;
        this.setState("closed");
        this.getContinuity()?.onRelayDisconnected();
        ws.close();
        if (this.subscription) {
          this.scheduleReconnect();
        }
      }, pongTimeoutMs);
    }, idleMs);
  }

  private scheduleReconnect(): void {
    if (this.options.isStopped?.()) {
      this.disconnect();
      return;
    }
    if (this.timer) clearTimeout(this.timer);
    const hidden = isDocumentHidden();
    const minCap = hidden ? HIDDEN_RECONNECT_MIN_DELAY_MS : 1;
    const maxCap = hidden ? HIDDEN_RECONNECT_MAX_DELAY_MS : RECONNECT_MAX_DELAY_MS;
    const base = hidden
      ? Math.min(Math.max(this.delay, HIDDEN_RECONNECT_MIN_DELAY_MS), maxCap)
      : Math.min(this.delay, maxCap);
    const delayMs = applyJitter(base, this.options.random ?? Math.random, maxCap, minCap);
    this.timerForHidden = hidden;
    this.timer = setTimeout(() => this.connect(), delayMs);
    const nextBase = hidden ? Math.max(this.delay, HIDDEN_RECONNECT_MIN_DELAY_MS) : this.delay;
    this.delay = Math.min(nextBase * 2, maxCap);
  }

  private reconnectNow(): void {
    if (this.options.isStopped?.()) {
      this.disconnect();
      return;
    }
    if (!this.subscription || this.ws || this.resolveAbort || !this.timer) return;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.timerForHidden = false;
    this.delay = RECONNECT_BASE_DELAY_MS;
    this.connect();
  }

  private ensureListeners(): void {
    if (!this.onlineCleanup && typeof window !== "undefined") {
      const onOnline = () => {
        if (this.options.isStopped?.()) {
          this.disconnect();
          return;
        }
        this.getContinuity()?.onNetworkChanged("online");
        this.reconnectNow();
      };
      window.addEventListener("online", onOnline);
      this.onlineCleanup = () => {
        window.removeEventListener("online", onOnline);
        this.onlineCleanup = undefined;
      };
    }
    if (!this.offlineCleanup && typeof window !== "undefined") {
      const onOffline = () => {
        this.getContinuity()?.onNetworkChanged("offline");
      };
      window.addEventListener("offline", onOffline);
      this.offlineCleanup = () => {
        window.removeEventListener("offline", onOffline);
        this.offlineCleanup = undefined;
      };
    }
    if (!this.visibilityCleanup && typeof document !== "undefined") {
      const onVisibility = () => {
        if (!this.subscription) return;
        if (!isDocumentHidden()) {
          if (this.options.isStopped?.()) {
            this.disconnect();
            return;
          }
          this.delay = RECONNECT_BASE_DELAY_MS;
          const returnOutcome = this.getContinuity()?.onBackgroundReturn();
          if (returnOutcome?.reason === "revoked") {
            this.disconnect();
            return;
          }
          if (
            (!returnOutcome || returnOutcome.shouldRecoverReads) &&
            !this.ws &&
            !this.resolveAbort &&
            this.timer
          ) {
            this.reconnectNow();
          }
        } else if (!this.ws && !this.resolveAbort && this.timer && !this.timerForHidden) {
          this.scheduleReconnect();
        }
      };
      document.addEventListener("visibilitychange", onVisibility);
      this.visibilityCleanup = () => {
        document.removeEventListener("visibilitychange", onVisibility);
        this.visibilityCleanup = undefined;
      };
    }
  }

  private closeIfIdle(): void {
    if (this.subscription) return;
    this.onlineCleanup?.();
    this.offlineCleanup?.();
    this.visibilityCleanup?.();
    this.disconnect();
  }

  private disconnect(): void {
    const hadActiveOrConnecting =
      this.ws !== undefined || this.resolveAbort !== undefined || this.state !== "closed";
    this.connectGen += 1;
    this.clearHeartbeatTimers();
    this.resolveAbort?.abort();
    this.resolveAbort = undefined;
    const ws = this.ws;
    this.ws = undefined;
    this.connectionId = null;
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    this.timerForHidden = false;
    ws?.close();
    this.setState("closed");
    if (hadActiveOrConnecting && !this.getContinuity()?.snapshot().revoked) {
      this.getContinuity()?.onRelayDisconnected();
    }
  }
}
