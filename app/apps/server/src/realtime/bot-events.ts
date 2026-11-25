import {
  BOT_EVENT_PAYLOADS,
  type BotEventPayloadInputMap,
  type BotEventType,
  BotRealtimeEvent,
  type NewEvent,
  type RawEventEnvelope,
} from "@codeden/contracts";

export interface BotRealtimeSink {
  broadcastBotEvent(event: BotRealtimeEvent): void;
}

export interface BotEventStoreSink {
  append(newEvents: NewEvent[]): RawEventEnvelope[];
}

export interface BotRealtimeBroadcasterOptions {
  readonly hub: BotRealtimeSink;
  readonly store?: BotEventStoreSink;
  readonly persist?: boolean;
  readonly now?: () => string;
}

export class BotRealtimeBroadcaster {
  private readonly hub: BotRealtimeSink;
  private readonly store: BotEventStoreSink | undefined;
  private readonly persist: boolean;
  private readonly now: () => string;

  constructor(opts: BotRealtimeBroadcasterOptions) {
    this.hub = opts.hub;
    this.store = opts.store;
    this.persist = opts.persist ?? opts.store !== undefined;
    this.now = opts.now ?? (() => new Date().toISOString());
  }

  emit<T extends BotEventType>(type: T, payload: BotEventPayloadInputMap[T]): BotRealtimeEvent {
    const validatedPayload = BOT_EVENT_PAYLOADS[type].parse(payload);
    const ts = this.now();
    const event = BotRealtimeEvent.parse({
      type,
      payload: validatedPayload,
      ts,
    });
    if (this.persist && this.store) {
      this.store.append([
        {
          sessionId: null,
          type,
          payload: validatedPayload,
        } as NewEvent,
      ]);
    }
    this.hub.broadcastBotEvent(event);
    return event;
  }

  emitBotUpdated(payload: BotEventPayloadInputMap["bot.updated"]): BotRealtimeEvent {
    return this.emit("bot.updated", payload);
  }

  emitBotStatusChanged(payload: BotEventPayloadInputMap["bot.status_changed"]): BotRealtimeEvent {
    return this.emit("bot.status_changed", payload);
  }

  emitApprovalCreated(payload: BotEventPayloadInputMap["bot.approval_created"]): BotRealtimeEvent {
    return this.emit("bot.approval_created", payload);
  }

  emitApprovalResolved(
    payload: BotEventPayloadInputMap["bot.approval_resolved"],
  ): BotRealtimeEvent {
    return this.emit("bot.approval_resolved", payload);
  }

  emitEstopChanged(payload: BotEventPayloadInputMap["bot.estop_changed"]): BotRealtimeEvent {
    return this.emit("bot.estop_changed", payload);
  }

  emitDeliverableSealed(
    payload: BotEventPayloadInputMap["bot.deliverable_sealed"],
  ): BotRealtimeEvent {
    return this.emit("bot.deliverable_sealed", payload);
  }

  emitWorkflowUpdated(payload: BotEventPayloadInputMap["bot.workflow_updated"]): BotRealtimeEvent {
    return this.emit("bot.workflow_updated", payload);
  }

  emitPageUpdated(payload: BotEventPayloadInputMap["bot.page_updated"]): BotRealtimeEvent {
    return this.emit("bot.page_updated", payload);
  }
}

export function createBotRealtimeBroadcaster(
  opts: BotRealtimeBroadcasterOptions,
): BotRealtimeBroadcaster {
  return new BotRealtimeBroadcaster(opts);
}
