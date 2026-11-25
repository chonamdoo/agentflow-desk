import type { RunnerEvent, RunnerEventMessage } from "@codeden/contracts";
import type { Db } from "../db/client";
import { type IngestBatchEntry, ingestRunnerEventBatch, type RunnerEventSource } from "./ingest";
import type { EventStore } from "./store";

export const DEFAULT_COMMIT_BATCH_WINDOW_MS = 16;
export const DEFAULT_COMMIT_BATCH_MAX_SIZE = 64;
export const DEFAULT_COMMIT_BATCH_MAX_PENDING = 4_096;
export const DEFAULT_COMMIT_RETRY_BASE_MS = 250;
export const DEFAULT_COMMIT_RETRY_MAX_MS = 5_000;

export function isCommitBarrier(event: RunnerEvent): boolean {
  return !(event.kind === "agent" && event.event.type === "item.delta");
}

export interface CommittedRunnerBatch {
  runnerId: string;
  entries: IngestBatchEntry[];
  maxAckSeq: number;
}

export interface RunnerCommitBatcherOptions {
  db: Db;
  store: EventStore;
  windowMs?: number;
  maxBatchSize?: number;
  maxPendingPerRunner?: number;
  retryBaseMs?: number;
  retryMaxMs?: number;
  onCommitted: (batch: CommittedRunnerBatch) => void;
  onError?: (runnerId: string, messages: RunnerEventMessage[], error: unknown) => void;
  onRunnerHalted?: (runnerId: string, bufferedCount: number) => void;
}

interface PendingRunnerQueue {
  messages: RunnerEventMessage[];
  source: RunnerEventSource;
  failedPrefix: boolean;
  halted: boolean;
  retryDelayMs: number;
  retryTimer: ReturnType<typeof setTimeout> | undefined;
}

export class RunnerCommitBatcher {
  private readonly windowMs: number;
  private readonly maxBatchSize: number;
  private readonly maxPendingPerRunner: number;
  private readonly retryBaseMs: number;
  private readonly retryMaxMs: number;
  private readonly queues = new Map<string, PendingRunnerQueue>();
  private timer: ReturnType<typeof setTimeout> | undefined;
  private flushing = false;
  private unregisterBarrier: (() => void) | null = null;

  constructor(private readonly opts: RunnerCommitBatcherOptions) {
    this.windowMs = Math.max(0, opts.windowMs ?? DEFAULT_COMMIT_BATCH_WINDOW_MS);
    this.maxBatchSize = Math.max(1, opts.maxBatchSize ?? DEFAULT_COMMIT_BATCH_MAX_SIZE);
    this.maxPendingPerRunner = Math.max(
      this.maxBatchSize,
      opts.maxPendingPerRunner ?? DEFAULT_COMMIT_BATCH_MAX_PENDING,
    );
    this.retryBaseMs = Math.max(1, opts.retryBaseMs ?? DEFAULT_COMMIT_RETRY_BASE_MS);
    this.retryMaxMs = Math.max(this.retryBaseMs, opts.retryMaxMs ?? DEFAULT_COMMIT_RETRY_MAX_MS);
    this.attachBarrier();
  }

  get pendingCount(): number {
    let total = 0;
    for (const queue of this.queues.values()) total += queue.messages.length;
    return total;
  }

  hasFailedPrefix(runnerId?: string): boolean {
    if (runnerId !== undefined) return this.queues.get(runnerId)?.failedPrefix === true;
    for (const queue of this.queues.values()) {
      if (queue.failedPrefix) return true;
    }
    return false;
  }

  isHalted(runnerId: string): boolean {
    return this.queues.get(runnerId)?.halted === true;
  }

  attachBarrier(): void {
    if (this.unregisterBarrier) return;
    this.unregisterBarrier = this.opts.store.registerFlushBarrier(() =>
      this.flush({ skipScheduledRetries: true }),
    );
  }

  enqueue(runnerId: string, msg: RunnerEventMessage, source: RunnerEventSource = {}): void {
    let queue = this.queues.get(runnerId);
    if (!queue) {
      queue = {
        messages: [],
        source,
        failedPrefix: false,
        halted: false,
        retryDelayMs: this.retryBaseMs,
        retryTimer: undefined,
      };
      this.queues.set(runnerId, queue);
    } else {
      queue.source = source;
    }

    if (queue.halted) return;

    if (queue.messages.length >= this.maxPendingPerRunner) {
      this.markHalted(runnerId, queue);
      return;
    }

    queue.messages.push(msg);

    if (queue.failedPrefix && queue.retryTimer !== undefined) {
      if (queue.messages.length >= this.maxPendingPerRunner) {
        this.flushRunner(runnerId);
      }
      return;
    }

    if (
      this.windowMs <= 0 ||
      isCommitBarrier(msg.event) ||
      queue.messages.length >= this.maxBatchSize
    ) {
      this.flushRunner(runnerId, { skipScheduledRetries: true });
      return;
    }

    if (this.timer === undefined) {
      this.timer = setTimeout(() => {
        this.timer = undefined;
        this.flush({ skipScheduledRetries: true });
      }, this.windowMs);
      this.timer.unref?.();
    }
  }

  flush(opts?: { skipScheduledRetries?: boolean }): void {
    if (this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
    if (this.flushing || this.queues.size === 0) return;
    for (const runnerId of [...this.queues.keys()]) {
      this.flushRunner(runnerId, opts);
    }
  }

  flushRunner(runnerId: string, opts?: { skipScheduledRetries?: boolean }): boolean {
    if (this.flushing) return false;
    const queue = this.queues.get(runnerId);
    if (!queue || queue.halted || queue.messages.length === 0) return false;
    if (opts?.skipScheduledRetries && queue.failedPrefix && queue.retryTimer !== undefined) {
      return false;
    }

    if (this.timer !== undefined && this.queues.size <= 1) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
    if (queue.retryTimer !== undefined) {
      clearTimeout(queue.retryTimer);
      queue.retryTimer = undefined;
    }

    const batch = queue.messages.slice();
    const source = queue.source;
    this.flushing = true;
    let committed: CommittedRunnerBatch | null = null;
    try {
      const result = ingestRunnerEventBatch(this.opts.db, this.opts.store, runnerId, batch, source);
      queue.messages.splice(0, batch.length);
      queue.failedPrefix = false;
      queue.retryDelayMs = this.retryBaseMs;
      if (queue.messages.length === 0) this.queues.delete(runnerId);
      committed = {
        runnerId,
        entries: result.entries,
        maxAckSeq: result.maxAckSeq,
      };
    } catch (error) {
      queue.failedPrefix = true;
      this.opts.onError?.(runnerId, batch, error);
      if (queue.messages.length >= this.maxPendingPerRunner) {
        this.markHalted(runnerId, queue);
      } else {
        this.scheduleRetry(runnerId, queue);
      }
      return false;
    } finally {
      this.flushing = false;
    }

    if (committed) this.opts.onCommitted(committed);
    return true;
  }

  private markHalted(runnerId: string, queue: PendingRunnerQueue): void {
    if (queue.halted) return;
    queue.halted = true;
    if (queue.retryTimer !== undefined) {
      clearTimeout(queue.retryTimer);
      queue.retryTimer = undefined;
    }
    this.opts.onRunnerHalted?.(runnerId, queue.messages.length);
  }

  private scheduleRetry(runnerId: string, queue: PendingRunnerQueue): void {
    if (queue.halted || queue.retryTimer !== undefined) return;
    const delay = queue.retryDelayMs;
    queue.retryDelayMs = Math.min(queue.retryDelayMs * 2, this.retryMaxMs);
    queue.retryTimer = setTimeout(() => {
      queue.retryTimer = undefined;
      this.flushRunner(runnerId);
    }, delay);
    queue.retryTimer.unref?.();
  }

  resetRunner(runnerId: string): void {
    const queue = this.queues.get(runnerId);
    if (queue?.retryTimer !== undefined) {
      clearTimeout(queue.retryTimer);
      queue.retryTimer = undefined;
    }
    this.queues.delete(runnerId);
    if (this.queues.size === 0 && this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
  }

  reset(): void {
    for (const queue of this.queues.values()) {
      if (queue.retryTimer !== undefined) {
        clearTimeout(queue.retryTimer);
        queue.retryTimer = undefined;
      }
    }
    this.queues.clear();
    if (this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
  }

  dispose(): void {
    this.flush();
    this.reset();
    this.unregisterBarrier?.();
    this.unregisterBarrier = null;
  }
}
