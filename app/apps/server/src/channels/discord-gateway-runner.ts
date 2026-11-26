import WebSocket from "ws";
import { assertDestinationAllowed } from "../security/ssrf-policy";
import type { NormalizedInboundResult } from "./connector-types";
import type { DiscordChannelAdapter } from "./discord-adapter";

export type DiscordInboundMessage = Extract<NormalizedInboundResult, { readonly kind: "message" }>;

export interface DiscordGatewayRunnerOptions {
  readonly connectorId: string;
  readonly adapter: DiscordChannelAdapter;
  readonly onMessage: (msg: DiscordInboundMessage) => Promise<void> | void;
  readonly onStateChange?: (
    state: "connected" | "reconnecting" | "paused" | "error",
    error?: string | null,
  ) => void;
  readonly createWebSocket?: (url: string) => WebSocket;
  readonly allowLoopbackForTests?: boolean;
  readonly minBackoffMs?: number;
  readonly maxBackoffMs?: number;
}

export class DiscordGatewayRunner {
  private readonly opts: DiscordGatewayRunnerOptions;
  private stopped = false;
  private running = false;
  private ws: WebSocket | null = null;
  private heartbeatTimer: ReturnType<typeof setInterval> | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private lastSeq: number | null = null;
  private sessionId: string | null = null;
  private resumeGatewayUrl: string | null = null;
  private attempt = 0;

  constructor(opts: DiscordGatewayRunnerOptions) {
    this.opts = opts;
  }

  isRunning(): boolean {
    return this.running;
  }

  start(): void {
    if (this.running) return;
    this.stopped = false;
    this.running = true;
    void this.connectLoop();
  }

  stop(): void {
    this.stopped = true;
    this.running = false;
    this.clearTimers();
    if (this.ws) {
      try {
        this.ws.close(1000, "supervisor_stop");
      } catch {
        // ignore close error
      }
      this.ws = null;
    }
    this.opts.onStateChange?.("paused", null);
  }

  private clearTimers(): void {
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private scheduleReconnect(reason: string): void {
    if (this.stopped || !this.running) return;
    this.attempt += 1;
    const base = this.opts.minBackoffMs ?? 1_000;
    const cap = this.opts.maxBackoffMs ?? 60_000;
    const exp = Math.min(cap, base * 2 ** Math.min(this.attempt - 1, 6));
    const jitter = Math.floor(Math.random() * Math.min(500, exp * 0.2));
    this.opts.onStateChange?.("reconnecting", reason);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      void this.connectLoop();
    }, exp + jitter);
    this.reconnectTimer.unref?.();
  }

  private async connectLoop(): Promise<void> {
    if (this.stopped || !this.running) return;
    try {
      const baseUrl = this.resumeGatewayUrl ?? (await this.opts.adapter.getGatewayBot()).url;
      if (this.stopped || !this.running) return;
      const urlObj = new URL(baseUrl);
      if (urlObj.protocol !== "wss:") {
        throw new Error("Discord Gateway URL must use wss://");
      }
      if (!urlObj.searchParams.has("v")) urlObj.searchParams.set("v", "10");
      if (!urlObj.searchParams.has("encoding")) urlObj.searchParams.set("encoding", "json");
      const gatewayUrl = urlObj.toString();

      if (!this.opts.allowLoopbackForTests) {
        await assertDestinationAllowed(gatewayUrl.replace(/^wss:/, "https:"));
      }

      const ws = this.opts.createWebSocket
        ? this.opts.createWebSocket(gatewayUrl)
        : new WebSocket(gatewayUrl);
      this.ws = ws;

      ws.on("message", (raw) => {
        if (this.stopped) return;
        void this.handleGatewayFrame(ws, raw.toString());
      });

      ws.on("close", () => {
        this.clearHeartbeat();
        if (this.ws === ws) this.ws = null;
        if (!this.stopped && this.running) {
          this.scheduleReconnect("gateway_closed");
        }
      });

      ws.on("error", (err) => {
        const msg = err instanceof Error ? err.message : String(err);
        this.opts.adapter.recordError(msg);
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      this.opts.adapter.recordError(msg);
      this.scheduleReconnect(msg);
    }
  }

  private clearHeartbeat(): void {
    if (this.heartbeatTimer) {
      clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
  }

  private sendJson(ws: WebSocket, payload: Record<string, unknown>): void {
    if (ws.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(payload));
    }
  }

  private startHeartbeat(ws: WebSocket, intervalMs: number): void {
    this.clearHeartbeat();
    const clamped = Math.max(250, intervalMs);
    this.heartbeatTimer = setInterval(() => {
      this.sendJson(ws, { op: 1, d: this.lastSeq });
    }, clamped);
    this.heartbeatTimer.unref?.();
  }

  private async handleGatewayFrame(ws: WebSocket, rawText: string): Promise<void> {
    let frame: Record<string, unknown>;
    try {
      frame = JSON.parse(rawText) as Record<string, unknown>;
    } catch {
      return;
    }
    if (typeof frame.s === "number") {
      this.lastSeq = frame.s;
    }
    const op = typeof frame.op === "number" ? frame.op : -1;

    if (op === 10) {
      const d = frame.d as Record<string, unknown> | undefined;
      const interval = typeof d?.heartbeat_interval === "number" ? d.heartbeat_interval : 41_250;
      this.startHeartbeat(ws, interval);
      if (this.sessionId && this.lastSeq !== null) {
        this.sendJson(ws, {
          op: 6,
          d: {
            token: this.opts.adapter.getBotTokenForGateway(),
            session_id: this.sessionId,
            seq: this.lastSeq,
          },
        });
      } else {
        this.sendJson(ws, {
          op: 2,
          d: {
            token: this.opts.adapter.getBotTokenForGateway(),
            intents: this.opts.adapter.getGatewayIntents(),
            properties: {
              os: process.platform,
              browser: "agentflow-desk",
              device: "agentflow-desk",
            },
          },
        });
      }
      return;
    }

    if (op === 1) {
      this.sendJson(ws, { op: 1, d: this.lastSeq });
      return;
    }

    if (op === 7) {
      try {
        ws.close(4000, "discord_reconnect");
      } catch {
        // ignore close error
      }
      return;
    }

    if (op === 9) {
      const resumable = frame.d === true;
      if (!resumable) {
        this.sessionId = null;
        this.lastSeq = null;
        this.resumeGatewayUrl = null;
      }
      try {
        ws.close(4000, "discord_invalid_session");
      } catch {
        // ignore close error
      }
      return;
    }

    if (op !== 0) {
      return;
    }

    const eventType = typeof frame.t === "string" ? frame.t : "";
    if (eventType === "READY") {
      const d = frame.d as Record<string, unknown> | undefined;
      if (typeof d?.session_id === "string") this.sessionId = d.session_id;
      if (typeof d?.resume_gateway_url === "string") {
        this.resumeGatewayUrl = d.resume_gateway_url;
      }
      this.attempt = 0;
      this.opts.onStateChange?.("connected", null);
      return;
    }

    if (eventType === "RESUMED") {
      this.attempt = 0;
      this.opts.onStateChange?.("connected", null);
      return;
    }

    const normalized = this.opts.adapter.normalizeGatewayDispatch(frame);
    if (normalized.kind === "message") {
      this.opts.adapter.recordInboundSuccess(new Date().toISOString());
      await this.opts.onMessage(normalized);
    }
  }
}
