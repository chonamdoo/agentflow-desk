import type { SubscriptionState } from "@codeden/contracts";
import type {
  IncomingTriggerRequest,
  TriggerIngestOutcome,
  TriggerPipeline,
  TriggerSource,
} from "../routines/trigger-pipeline";
import { subscriptionStep } from "./fsm";

export interface ManagedSubscriptionOptions {
  readonly subscriptionId: string;
  readonly botId: string;
  readonly routineId: string;
  readonly source: TriggerSource;
  readonly pipeline: TriggerPipeline;
}

export type SubscriptionPushResult =
  | { readonly delivered: true; readonly outcome: TriggerIngestOutcome }
  | {
      readonly delivered: false;
      readonly action: "drop_aborted" | "drop_closed";
      readonly reason: string;
    };

export class ManagedSubscription {
  readonly subscriptionId: string;
  readonly botId: string;
  readonly routineId: string;
  readonly source: TriggerSource;
  private readonly pipeline: TriggerPipeline;
  private readonly controller = new AbortController();
  private state: SubscriptionState = "open";
  private inFlightCount = 0;

  constructor(opts: ManagedSubscriptionOptions) {
    this.subscriptionId = opts.subscriptionId;
    this.botId = opts.botId;
    this.routineId = opts.routineId;
    this.source = opts.source;
    this.pipeline = opts.pipeline;
  }

  getState(): SubscriptionState {
    return this.state;
  }

  getSignal(): AbortSignal {
    return this.controller.signal;
  }

  getInFlightCount(): number {
    return this.inFlightCount;
  }

  async push(
    req: Omit<IncomingTriggerRequest, "routineId" | "source" | "signal">,
  ): Promise<SubscriptionPushResult> {
    const decision = subscriptionStep({ state: this.state, event: "push" });
    this.state = decision.nextState;
    if (decision.action === "drop_aborted" || decision.action === "drop_closed") {
      return {
        delivered: false,
        action: decision.action,
        reason: decision.reason,
      };
    }

    this.inFlightCount += 1;
    try {
      const outcome = await this.pipeline.ingest({
        ...req,
        routineId: this.routineId,
        source: this.source,
        signal: this.controller.signal,
      });
      return { delivered: true, outcome };
    } finally {
      this.inFlightCount = Math.max(0, this.inFlightCount - 1);
      if (this.inFlightCount === 0 && this.state === "closing") {
        const settleDecision = subscriptionStep({
          state: this.state,
          event: "handler_settled",
        });
        this.state = settleDecision.nextState;
      }
    }
  }

  abort(reason = "subscription_aborted"): SubscriptionState {
    const decision = subscriptionStep({ state: this.state, event: "abort" });
    this.state = decision.nextState;
    if (!this.controller.signal.aborted) {
      this.controller.abort(reason);
    }
    if (this.inFlightCount === 0 && this.state === "closing") {
      const settleDecision = subscriptionStep({
        state: this.state,
        event: "handler_settled",
      });
      this.state = settleDecision.nextState;
    }
    return this.state;
  }
}

export class SubscriptionManager {
  private readonly subscriptions = new Map<string, ManagedSubscription>();
  private readonly pipeline: TriggerPipeline;

  constructor(pipeline: TriggerPipeline) {
    this.pipeline = pipeline;
  }

  open(opts: {
    readonly subscriptionId: string;
    readonly botId: string;
    readonly routineId: string;
    readonly source: TriggerSource;
  }): ManagedSubscription {
    const existing = this.subscriptions.get(opts.subscriptionId);
    if (existing && existing.getState() === "open") {
      return existing;
    }
    const sub = new ManagedSubscription({
      ...opts,
      pipeline: this.pipeline,
    });
    this.subscriptions.set(opts.subscriptionId, sub);
    return sub;
  }

  get(subscriptionId: string): ManagedSubscription | undefined {
    return this.subscriptions.get(subscriptionId);
  }

  list(): readonly ManagedSubscription[] {
    return [...this.subscriptions.values()];
  }

  abortSubscription(subscriptionId: string, reason = "subscription_aborted"): boolean {
    const sub = this.subscriptions.get(subscriptionId);
    if (!sub) return false;
    sub.abort(reason);
    return true;
  }

  abortRoutine(routineId: string, reason = "routine_paused"): number {
    let count = 0;
    for (const sub of this.subscriptions.values()) {
      if (sub.routineId === routineId && sub.getState() !== "closed") {
        sub.abort(reason);
        count += 1;
      }
    }
    return count;
  }

  abortBot(botId: string, reason = "bot_estop"): number {
    let count = 0;
    for (const sub of this.subscriptions.values()) {
      if (sub.botId === botId && sub.getState() !== "closed") {
        sub.abort(reason);
        count += 1;
      }
    }
    return count;
  }

  abortAll(reason = "server_shutdown"): number {
    let count = 0;
    for (const sub of this.subscriptions.values()) {
      if (sub.getState() !== "closed") {
        sub.abort(reason);
        count += 1;
      }
    }
    return count;
  }
}
