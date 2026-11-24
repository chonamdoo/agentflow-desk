import type { QueueSender } from "@codeden/contracts";
import { runnerErrorCode } from "../runner-port";

/** Runner failures worth retrying: the runner is away or slow, not refusing the message. */
export function isTransientRunnerError(error: unknown): boolean {
  const code = runnerErrorCode(error);
  return code === "runner_unavailable" || code === "timeout";
}

/** The provider's words when it refuses a turn because one is running. */
export const TURN_RUNNING_TEXT = /turn is already running/i;

/**
 * The runner refused a new turn because the provider is still running one, which the server
 * had not seen yet. Not a failure: the message waits for that turn to end. Runners before
 * `turn_running` report it as `command_failed` with the provider's message.
 */
export function isTurnRunningError(error: unknown): boolean {
  const code = runnerErrorCode(error);
  if (code === "turn_running") return true;
  return (
    code === "command_failed" && error instanceof Error && TURN_RUNNING_TEXT.test(error.message)
  );
}

/**
 * Sessions whose queued-message delivery failed. The message went back in its place and
 * delivery pauses, so a failing send never loops on the status change it causes. It resumes
 * after `retryMs` when the failure was transient, when the runner is ready again
 * (`releaseAll`), or once any message reaches the session (`release`).
 */
type HoldKey = QueueSender | "*";

export class OutboxHolds {
  private readonly held = new Map<string, Map<HoldKey, NodeJS.Timeout | undefined>>();

  constructor(
    private readonly opts: {
      /** Wait before retrying a transient failure (default 30 s). */
      retryMs?: number;
      /** Retry delivery for a session whose hold ran out. */
      onRetry: (sessionId: string, sender?: QueueSender) => void;
    },
  ) {}

  isHeld(sessionId: string, sender?: QueueSender): boolean {
    const senders = this.held.get(sessionId);
    if (!senders || senders.size === 0) return false;
    if (sender === undefined) return true;
    return senders.has("*") || senders.has(sender);
  }

  /** Pause delivery; `retry` resumes it on its own after the retry delay. */
  hold(sessionId: string, retry: boolean, sender?: QueueSender): void {
    const key: HoldKey = sender ?? "*";
    this.releaseKey(sessionId, key);
    let senders = this.held.get(sessionId);
    if (!senders) {
      senders = new Map();
      this.held.set(sessionId, senders);
    }
    const timer = retry
      ? setTimeout(() => {
          const current = this.held.get(sessionId);
          current?.delete(key);
          if (current && current.size === 0) this.held.delete(sessionId);
          this.opts.onRetry(sessionId, sender);
        }, this.opts.retryMs ?? 30_000)
      : undefined;
    timer?.unref?.();
    senders.set(key, timer);
  }

  release(sessionId: string, sender?: QueueSender): void {
    if (sender !== undefined) {
      this.releaseKey(sessionId, sender);
      this.releaseKey(sessionId, "*");
      return;
    }
    const senders = this.held.get(sessionId);
    if (!senders) return;
    for (const timer of senders.values()) {
      if (timer) clearTimeout(timer);
    }
    this.held.delete(sessionId);
  }

  /** Release every hold, or only those of the sessions `which` picks. */
  releaseAll(which?: (sessionId: string) => boolean): void {
    for (const id of [...this.held.keys()]) if (!which || which(id)) this.release(id);
  }

  private releaseKey(sessionId: string, key: HoldKey): void {
    const senders = this.held.get(sessionId);
    if (!senders) return;
    const timer = senders.get(key);
    if (timer) clearTimeout(timer);
    senders.delete(key);
    if (senders.size === 0) this.held.delete(sessionId);
  }
}
