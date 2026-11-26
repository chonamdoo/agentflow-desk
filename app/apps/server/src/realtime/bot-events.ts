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

export type BotRealtimeListener = (event: BotRealtimeEvent) => void;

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
  private readonly listeners = new Set<BotRealtimeListener>();

  constructor(opts: BotRealtimeBroadcasterOptions) {
    this.hub = opts.hub;
    this.store = opts.store;
    this.persist = opts.persist ?? opts.store !== undefined;
    this.now = opts.now ?? (() => new Date().toISOString());
  }

  subscribe(listener: BotRealtimeListener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  getListenerCount(): number {
    return this.listeners.size;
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
    for (const listener of [...this.listeners]) {
      try {
        listener(event);
      } catch (err) {
        console.error("BotRealtimeBroadcaster listener failed", err);
      }
    }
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

  emitGenUiBlock(payload: BotEventPayloadInputMap["bot.genui_block"]): BotRealtimeEvent {
    return this.emit("bot.genui_block", payload);
  }

  emitChatDelta(payload: BotEventPayloadInputMap["bot.chat.delta"]): BotRealtimeEvent {
    return this.emit("bot.chat.delta", payload);
  }

  emitChatDone(payload: BotEventPayloadInputMap["bot.chat.done"]): BotRealtimeEvent {
    return this.emit("bot.chat.done", payload);
  }

  emitBrowserStep(payload: BotEventPayloadInputMap["bot.browser.step"]): BotRealtimeEvent {
    return this.emit("bot.browser.step", payload);
  }

  emitBrowserScreenshot(
    payload: BotEventPayloadInputMap["bot.browser.screenshot"],
  ): BotRealtimeEvent {
    return this.emit("bot.browser.screenshot", payload);
  }

  emitBrowserWall(payload: BotEventPayloadInputMap["bot.browser.wall"]): BotRealtimeEvent {
    return this.emit("bot.browser.wall", payload);
  }
}

export function createBotRealtimeBroadcaster(
  opts: BotRealtimeBroadcasterOptions,
): BotRealtimeBroadcaster {
  return new BotRealtimeBroadcaster(opts);
}
