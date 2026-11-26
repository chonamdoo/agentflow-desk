import type { NormalizedInboundResult } from "./connector-types";
import type { TelegramChannelAdapter } from "./telegram-adapter";

export type TelegramInboundMessage = Extract<NormalizedInboundResult, { readonly kind: "message" }>;

export interface TelegramPollRunnerOptions {
  readonly connectorId: string;
  readonly adapter: TelegramChannelAdapter;
  readonly onMessage: (msg: TelegramInboundMessage) => Promise<void> | void;
  readonly onOffsetAdvanced?: (nextOffset: number) => void;
  readonly onStateChange?: (
    state: "connected" | "reconnecting" | "paused" | "error",
    error?: string | null,
  ) => void;
  readonly pollTimeoutSec?: number;
  readonly minBackoffMs?: number;
  readonly maxBackoffMs?: number;
  readonly idleDelayMs?: number;
}

export class TelegramPollRunner {
  private readonly opts: TelegramPollRunnerOptions;
  private stopped = false;
  private running = false;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private consecutiveFailures = 0;

  constructor(opts: TelegramPollRunnerOptions) {
    this.opts = opts;
  }

  isRunning(): boolean {
    return this.running;
  }

  start(): void {
    if (this.running) return;
    this.stopped = false;
    this.running = true;
    this.opts.onStateChange?.("connected", null);
    this.scheduleNext(0);
  }

  stop(): void {
    this.stopped = true;
    this.running = false;
    if (this.timer) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.opts.onStateChange?.("paused", null);
  }

  async runSingleCycle(): Promise<number> {
    const prevOffset = this.opts.adapter.getNextUpdateOffset();
    const res = await this.opts.adapter.pollOnce({
      timeoutSec: this.opts.pollTimeoutSec ?? 25,
    });
    if (res.nextOffset !== prevOffset) {
      this.opts.onOffsetAdvanced?.(res.nextOffset);
    }
    for (const msg of res.messages) {
      if (this.stopped) break;
      await this.opts.onMessage(msg);
    }
    return res.updatesFetched;
  }

  private scheduleNext(delayMs: number): void {
    if (this.stopped || !this.running) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.tick();
    }, delayMs);
    this.timer.unref?.();
  }

  private async tick(): Promise<void> {
    if (this.stopped || !this.running) return;
    try {
      await this.runSingleCycle();
      this.consecutiveFailures = 0;
      this.opts.onStateChange?.("connected", null);
      this.scheduleNext(this.opts.idleDelayMs ?? 150);
    } catch (err) {
      this.consecutiveFailures += 1;
      const msg = err instanceof Error ? err.message : String(err);
      this.opts.adapter.recordError(msg);
      const base = this.opts.minBackoffMs ?? 1_000;
      const cap = this.opts.maxBackoffMs ?? 60_000;
      const delay = Math.min(cap, base * 2 ** Math.min(this.consecutiveFailures - 1, 6));
      this.opts.onStateChange?.("reconnecting", msg);
      this.scheduleNext(delay);
    }
  }
}
