import type { RunnerEvent, RunnerEventMessage } from "@codeden/contracts";
import type { Db } from "../db/client";
import { type IngestBatchEntry, ingestRunnerEventBatch, type RunnerEventSource } from "./ingest";
import type { EventStore } from "./store";

export const DEFAULT_COMMIT_BATCH_WINDOW_MS = 16;
export const DEFAULT_COMMIT_BATCH_MAX_SIZE = 64;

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
  onCommitted: (batch: CommittedRunnerBatch) => void;
  onError?: (runnerId: string, messages: RunnerEventMessage[], error: unknown) => void;
}

export class RunnerCommitBatcher {
  private readonly windowMs: number;
  private readonly maxBatchSize: number;
  private pendingRunnerId: string | null = null;
  private pendingSource: RunnerEventSource = {};
  private pendingMessages: RunnerEventMessage[] = [];
  private timer: ReturnType<typeof setTimeout> | undefined;
  private unregisterBarrier: (() => void) | null = null;

  constructor(private readonly opts: RunnerCommitBatcherOptions) {
    this.windowMs = Math.max(0, opts.windowMs ?? DEFAULT_COMMIT_BATCH_WINDOW_MS);
    this.maxBatchSize = Math.max(1, opts.maxBatchSize ?? DEFAULT_COMMIT_BATCH_MAX_SIZE);
    this.attachBarrier();
  }

  get pendingCount(): number {
    return this.pendingMessages.length;
  }

  attachBarrier(): void {
    if (this.unregisterBarrier) return;
    this.unregisterBarrier = this.opts.store.registerFlushBarrier(() => this.flush());
  }

  enqueue(runnerId: string, msg: RunnerEventMessage, source: RunnerEventSource = {}): void {
    if (this.pendingRunnerId !== null && this.pendingRunnerId !== runnerId) {
      this.flush();
    }
    this.pendingRunnerId = runnerId;
    this.pendingSource = source;
    this.pendingMessages.push(msg);

    if (
      this.windowMs <= 0 ||
      isCommitBarrier(msg.event) ||
      this.pendingMessages.length >= this.maxBatchSize
    ) {
      this.flush();
      return;
    }

    if (this.timer === undefined) {
      this.timer = setTimeout(() => {
        this.timer = undefined;
        this.flush();
      }, this.windowMs);
      this.timer.unref?.();
    }
  }

  flush(): void {
    if (this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
    const runnerId = this.pendingRunnerId;
    if (!runnerId || this.pendingMessages.length === 0) return;

    const messages = this.pendingMessages;
    const source = this.pendingSource;
    this.pendingRunnerId = null;
    this.pendingSource = {};
    this.pendingMessages = [];

    try {
      const result = ingestRunnerEventBatch(
        this.opts.db,
        this.opts.store,
        runnerId,
        messages,
        source,
      );
      this.opts.onCommitted({
        runnerId,
        entries: result.entries,
        maxAckSeq: result.maxAckSeq,
      });
    } catch (error) {
      this.opts.onError?.(runnerId, messages, error);
    }
  }

  dispose(): void {
    this.flush();
    this.unregisterBarrier?.();
    this.unregisterBarrier = null;
  }
}
