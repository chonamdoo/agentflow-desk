import WebSocket from "ws";
import { assertDestinationAllowed } from "../security/ssrf-policy";
import type { NormalizedInboundResult } from "./connector-types";
import type { SlackChannelAdapter } from "./slack-adapter";

export type SocketInboundMessage = Extract<NormalizedInboundResult, { readonly kind: "message" }>;

export interface SlackSocketRunnerOptions {
  readonly connectorId: string;
  readonly adapter: SlackChannelAdapter;
  readonly onMessage: (msg: SocketInboundMessage) => Promise<void> | void;
  readonly onStateChange?: (
    state: "connected" | "reconnecting" | "paused" | "error",
    error?: string | null,
  ) => void;
  readonly createWebSocket?: (url: string) => WebSocket;
  readonly allowLoopbackForTests?: boolean;
  readonly minBackoffMs?: number;
  readonly maxBackoffMs?: number;
}

export class SlackSocketRunner {
  private readonly opts: SlackSocketRunnerOptions;
  private stopped = false;
  private running = false;
  private ws: WebSocket | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private attempt = 0;

  constructor(opts: SlackSocketRunnerOptions) {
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
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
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
      const wssUrl = await this.opts.adapter.openSocketConnection();
      if (this.stopped || !this.running) return;
      const parsedUrl = new URL(wssUrl);
      if (parsedUrl.protocol !== "wss:") {
        throw new Error("Slack Socket Mode URL must use wss://");
      }
      if (!this.opts.allowLoopbackForTests) {
        await assertDestinationAllowed(wssUrl.replace(/^wss:/, "https:"));
      }

      const ws = this.opts.createWebSocket
        ? this.opts.createWebSocket(wssUrl)
        : new WebSocket(wssUrl);
      this.ws = ws;

      ws.on("open", () => {
        if (this.stopped) return;
        this.attempt = 0;
        this.opts.onStateChange?.("connected", null);
      });

      ws.on("message", (raw) => {
        if (this.stopped) return;
        void this.handleRawFrame(ws, raw.toString());
      });

      ws.on("close", () => {
        if (this.ws === ws) this.ws = null;
        if (!this.stopped && this.running) {
          this.scheduleReconnect("socket_closed");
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

  private async handleRawFrame(ws: WebSocket, rawText: string): Promise<void> {
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(rawText) as Record<string, unknown>;
    } catch {
      return;
    }
    if (typeof parsed.envelope_id === "string" && parsed.envelope_id.length > 0) {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ envelope_id: parsed.envelope_id }));
      }
    }
    if (parsed.type === "disconnect") {
      try {
        ws.close(1000, "slack_disconnect_request");
      } catch {
        // ignore close error
      }
      return;
    }
    if (parsed.type === "hello") {
      return;
    }
    const normalized = this.opts.adapter.normalizeSocketEnvelope(parsed);
    if (normalized.result.kind === "message") {
      this.opts.adapter.recordInboundSuccess(new Date().toISOString());
      await this.opts.onMessage(normalized.result);
    }
  }
}
