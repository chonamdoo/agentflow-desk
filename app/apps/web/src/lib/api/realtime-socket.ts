import { type UiClientMessage, UiServerMessage } from "@codeden/contracts";
import { dispatchSwarmBatchFrame, parseSwarmBatchFrame } from "@/lib/swarm-batch-events";
import { dispatchWorkTasksMessage, parseWorkTasksMessage } from "@/lib/work-task-events";
import { ApiRequestError, normalizeConnectionId } from "./http";

export type ConnectionState = "connecting" | "open" | "closed";

const WS_CLOSE_SESSION_REVOKED = 4001;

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
  readonly resolveUrl?: (signal: AbortSignal) => Promise<string>;
  readonly createSocket?: (url: string) => WebSocket;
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
  private delay = 500;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private onlineCleanup: (() => void) | undefined;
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
    this.ensureOnlineListener();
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
    this.timer = undefined;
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
          this.timer = setTimeout(() => this.connect(), this.delay);
          this.delay = Math.min(this.delay * 2, 10_000);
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
      this.delay = 500;
      this.sendSubscribe();
    };
    ws.onmessage = (event) => {
      if (this.ws !== ws || gen !== this.connectGen) return;
      this.onMessage(event.data);
    };
    ws.onclose = (event) => {
      if (this.ws !== ws || gen !== this.connectGen) return;
      this.ws = undefined;
      this.connectionId = null;
      this.setState("closed");
      if (event.code === WS_CLOSE_SESSION_REVOKED) {
        this.options.onAuthRevoked?.(event.reason || "session_revoked");
        return;
      }
      if (!this.subscription) return;
      if (!opened) void this.stopIfRevoked();
      this.timer = setTimeout(() => this.connect(), this.delay);
      this.delay = Math.min(this.delay * 2, 10_000);
    };
  }

  private async stopIfRevoked(): Promise<void> {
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
    const swarmBatch = parseSwarmBatchFrame(raw);
    if (swarmBatch) {
      dispatchSwarmBatchFrame(swarmBatch);
      return;
    }
    const workTasks = parseWorkTasksMessage(raw);
    if (workTasks) {
      dispatchWorkTasksMessage(workTasks);
      return;
    }
    const parsed = UiServerMessage.safeParse(normalizeServerMessage(raw));
    if (!parsed.success) return;
    const msg = parsed.data;
    switch (msg.type) {
      case "hello":
        this.connectionId = normalizeConnectionId(msg.connectionId);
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
        }
        break;
      }
      default:
        break;
    }
    this.subscription?.listener(msg);
  }

  private sendSubscribe(): void {
    if (this.subscription) {
      this.send({ type: "subscribe", fromSeq: this.subscription.seq, agentEvents: false });
    }
  }

  private send(msg: UiClientMessage): void {
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify(msg));
  }

  private ensureOnlineListener(): void {
    if (this.onlineCleanup || typeof window === "undefined") return;
    const onOnline = () => {
      if (!this.subscription || this.ws || this.resolveAbort || !this.timer) return;
      clearTimeout(this.timer);
      this.timer = undefined;
      this.delay = 500;
      this.connect();
    };
    window.addEventListener("online", onOnline);
    this.onlineCleanup = () => {
      window.removeEventListener("online", onOnline);
      this.onlineCleanup = undefined;
    };
  }

  private closeIfIdle(): void {
    if (this.subscription) return;
    this.onlineCleanup?.();
    this.disconnect();
  }

  private disconnect(): void {
    this.connectGen += 1;
    this.resolveAbort?.abort();
    this.resolveAbort = undefined;
    const ws = this.ws;
    this.ws = undefined;
    this.connectionId = null;
    if (this.timer) clearTimeout(this.timer);
    this.timer = undefined;
    ws?.close();
    this.setState("closed");
  }
}
