import {
  BotRealtimeEvent,
  CODEDEN_VERSION,
  type RawEventEnvelope,
  UI_PROTOCOL_VERSION,
  UiClientMessage,
  type UiServerMessage,
  type UpdateStatus,
} from "@codeden/contracts";
import type { WSContext, WSEvents } from "hono/ws";
import type { Db } from "../db/client";
import type { EventStore } from "../events/store";
import type { RunnersStatus } from "../runner/hub";
import { type ArtifactLookup, clientEvent } from "../services/sessions/client-items";
import { coalesceEvents } from "./coalesce";
import { collectDirty, type Dirty, emptyDirty, isDirty, loadTranscript } from "./transcript";

/** Clients further behind than this must reload the snapshot instead of replaying. */
const MAX_CATCH_UP = 50_000;
/** A watch replaying more events than this reloads the transcript over HTTP instead. */
const MAX_WATCH_REPLAY = 20_000;
/** A client with this many undelivered events is told to resync (it cannot keep up). */
const MAX_PENDING = 10_000;
const MAX_PENDING_BYTES = 4 * 1024 * 1024;
const MAX_BUFFERED_BYTES = 4 * 1024 * 1024;
const MAX_WATCHES_PER_CLIENT = 64;
const BATCH = 500;

interface Watch {
  threadIds: Set<string> | undefined;
  dirty: Dirty;
}

interface Client {
  ws: WSContext;
  sessionId?: string;
  /** Highest seq delivered on the global stream; `undefined` until subscribed. */
  lastSent: number | undefined;
  sessionIds: Set<string> | undefined;
  agentEvents: boolean;
  pending: RawEventEnvelope[];
  pendingBytes: number;
  watches: Map<string, Watch>;
  timer: NodeJS.Timeout | undefined;
  inboxPending: boolean;
  lastProjectionEpoch?: number;
}

export type InboxSnapshot = Omit<Extract<UiServerMessage, { type: "inbox" }>, "type">;

export interface WsHubOptions {
  /** Live updates are batched for this long (default 40ms). */
  flushMs?: number;
  /** The update status sent to each client on connect (§16). */
  updateStatus?: () => UpdateStatus;
  inboxSnapshot?: () => InboxSnapshot;
  onInboxSnapshotError?: (error: unknown) => void;
  /**
   * Maps image paths in user messages back to their artifacts (`clientItemRecord`). Without
   * it, such paths are cut down to their file name.
   */
  artifacts?: ArtifactLookup;
  presentDomainEvents?: (events: RawEventEnvelope[]) => RawEventEnvelope[];
}

const noArtifacts: ArtifactLookup = { artifactForPath: () => undefined };

/**
 * UI realtime hub (§6). Global stream: snapshot seq -> `subscribe { fromSeq }` -> catch-up ->
 * live `events`, batched every ~40ms with text deltas merged. Transcripts: `watch_session`
 * sends the latest state of changed threads, turns and items, then live `transcript` updates.
 * Catch-up runs synchronously and appends are synchronous, so nothing slips in between.
 */
export class WsHub {
  private readonly clients = new Set<Client>();
  private readonly unsubscribe: () => void;
  private readonly flushMs: number;
  private readonly artifacts: ArtifactLookup;
  private projectionEpoch = 0;

  constructor(
    private readonly store: EventStore,
    private readonly db: Db,
    private readonly runnerStatus: () => RunnersStatus,
    private readonly opts: WsHubOptions = {},
  ) {
    this.flushMs = opts.flushMs ?? 40;
    this.artifacts = opts.artifacts ?? noArtifacts;
    this.unsubscribe = store.subscribe((events) => this.onEvents(events));
  }

  /** Handlers for `upgradeWebSocket`. */
  handlers(meta?: { sessionId?: string }): WSEvents {
    let client: Client | undefined;
    return {
      onOpen: (_event, ws) => {
        client = {
          ws,
          sessionId: meta?.sessionId,
          lastSent: undefined,
          sessionIds: undefined,
          agentEvents: true,
          pending: [],
          pendingBytes: 0,
          watches: new Map(),
          timer: undefined,
          inboxPending: false,
        };
        this.clients.add(client);
        send(ws, {
          type: "hello",
          protocolVersion: UI_PROTOCOL_VERSION,
          serverVersion: CODEDEN_VERSION,
          seq: this.store.headSeq(),
        });
        send(ws, { type: "runner", ...this.runnerStatus() });
        const update = this.opts.updateStatus?.();
        if (update) send(ws, { type: "update", update });
        this.sendInbox(client);
      },
      onMessage: (event, ws) => {
        if (!client) return;
        const parsed = UiClientMessage.safeParse(safeJson(event.data));
        if (!parsed.success) {
          send(ws, { type: "error", error: { code: "bad_message", message: "Invalid message" } });
          return;
        }
        const msg = parsed.data;
        switch (msg.type) {
          case "ping":
            send(ws, { type: "pong", id: msg.id });
            break;
          case "unsubscribe":
            client.lastSent = undefined;
            client.pending = [];
            client.pendingBytes = 0;
            break;
          case "subscribe":
            this.subscribe(client, msg.fromSeq, msg.sessionIds, msg.agentEvents);
            break;
          case "watch_session":
            this.watch(client, msg.sessionId, msg.fromSeq, msg.threadIds);
            break;
          case "unwatch_session":
            client.watches.delete(msg.sessionId);
            break;
        }
      },
      onClose: () => {
        if (!client) return;
        this.detachClient(client);
      },
    };
  }

  /** Push a runner status change to every client: the home runner's, and every runner. */
  broadcastRunner(status: RunnersStatus): void {
    for (const client of this.clients) send(client.ws, { type: "runner", ...status });
  }

  /** Push an update check or self-update change to every client (§16). */
  broadcastUpdate(update: UpdateStatus): void {
    for (const client of this.clients) send(client.ws, { type: "update", update });
  }

  broadcastBotEvent(event: BotRealtimeEvent): void {
    const validated = BotRealtimeEvent.parse(event);
    const msg: UiServerMessage = { type: "bot_event", event: validated };
    for (const client of this.clients) {
      if (buffered(client.ws) > MAX_BUFFERED_BYTES) continue;
      send(client.ws, msg);
    }
  }

  broadcastInbox(snapshot: () => InboxSnapshot, pendingOnly = false): void {
    let inbox = pendingOnly ? undefined : snapshot();
    for (const client of this.clients) {
      if (pendingOnly && !client.inboxPending) continue;
      inbox ??= snapshot();
      this.deliverInbox(client, inbox);
    }
  }

  broadcastResync(
    reason:
      | "gap"
      | "too_far_behind"
      | "server_restarted"
      | "projection_updated" = "projection_updated",
  ): void {
    if (reason === "projection_updated") {
      this.projectionEpoch += 1;
    }
    const head = this.store.headSeq();
    for (const client of this.clients) {
      send(client.ws, { type: "resync", reason, seq: head });
      client.lastProjectionEpoch = this.projectionEpoch;
    }
  }

  close(): void {
    this.unsubscribe();
    for (const client of [...this.clients]) {
      this.detachClient(client);
      client.ws.close(1001, "server stopping");
    }
    this.clients.clear();
  }

  private detachClient(client: Client): void {
    clearTimeout(client.timer);
    client.timer = undefined;
    client.pending = [];
    client.pendingBytes = 0;
    client.watches.clear();
    client.sessionIds = undefined;
    client.lastSent = undefined;
    this.clients.delete(client);
  }

  private subscribe(
    client: Client,
    fromSeq: number,
    sessionIds: string[] | undefined,
    agentEvents: boolean,
  ): void {
    const head = this.store.headSeq();
    client.pending = [];
    client.pendingBytes = 0;
    if (fromSeq > head) {
      send(client.ws, { type: "resync", reason: "server_restarted", seq: head });
      return;
    }
    if (head - fromSeq > MAX_CATCH_UP) {
      send(client.ws, { type: "resync", reason: "too_far_behind", seq: head });
      return;
    }
    client.sessionIds = sessionIds ? new Set(sessionIds) : undefined;
    client.agentEvents = agentEvents;
    let cursor = fromSeq;
    for (;;) {
      if (buffered(client.ws) > MAX_BUFFERED_BYTES) {
        client.lastSent = undefined;
        send(client.ws, { type: "resync", reason: "too_far_behind", seq: head });
        return;
      }
      const batch = this.store.listAfter(cursor, BATCH, sessionIds);
      if (batch.length === 0) break;
      const visible = batch.filter((e) => this.visible(client, e));
      if (visible.length > 0) send(client.ws, { type: "events", events: this.present(visible) });
      cursor = batch.at(-1)?.seq ?? cursor;
      if (batch.length < BATCH) break;
    }
    client.lastSent = Math.max(cursor, head);
    this.sendInbox(client);
    if (this.projectionEpoch > (client.lastProjectionEpoch ?? 0)) {
      client.lastProjectionEpoch = this.projectionEpoch;
      send(client.ws, { type: "resync", reason: "projection_updated", seq: head });
    }
  }

  private sendInbox(client: Client): void {
    try {
      const inbox = this.opts.inboxSnapshot?.();
      if (inbox) this.deliverInbox(client, inbox);
    } catch (error) {
      client.inboxPending = true;
      this.opts.onInboxSnapshotError?.(error);
    }
  }

  private deliverInbox(client: Client, inbox: InboxSnapshot): void {
    send(client.ws, { type: "inbox", ...inbox });
    client.inboxPending = false;
  }

  private watch(client: Client, sessionId: string, fromSeq: number, threadIds?: string[]): void {
    if (!client.watches.has(sessionId) && client.watches.size >= MAX_WATCHES_PER_CLIENT) {
      send(client.ws, {
        type: "error",
        error: { code: "too_many_watches", message: "Too many watched sessions" },
      });
      return;
    }
    const head = this.store.headSeq();
    const watch: Watch = {
      threadIds: threadIds ? new Set(threadIds) : undefined,
      dirty: emptyDirty(),
    };
    client.watches.set(sessionId, watch);
    if (fromSeq > head) {
      send(client.ws, { type: "transcript_resync", sessionId, seq: head });
      return;
    }
    let cursor = fromSeq;
    let seen = 0;
    for (;;) {
      const batch = this.store.listAfter(cursor, BATCH, [sessionId]);
      if (batch.length === 0) break;
      let sessionEvents: RawEventEnvelope[] | undefined;
      for (const e of batch) {
        if (e.sessionId !== sessionId) continue;
        seen += 1;
        if (seen > MAX_WATCH_REPLAY) {
          watch.dirty = emptyDirty();
          send(client.ws, { type: "transcript_resync", sessionId, seq: head });
          return;
        }
        if (!sessionEvents) sessionEvents = [];
        sessionEvents.push(e);
      }
      if (sessionEvents) collectDirty(watch.dirty, sessionEvents, sessionId, watch.threadIds);
      cursor = batch.at(-1)?.seq ?? cursor;
      if (batch.length < BATCH) break;
    }
    watch.dirty.seq = head;
    this.sendTranscript(client, sessionId, watch);
  }

  closeSession(sessionId: string): number {
    let closed = 0;
    for (const client of [...this.clients]) {
      if (client.sessionId !== sessionId) continue;
      this.detachClient(client);
      try {
        client.ws.close(4001, "session_revoked");
      } catch {}
      closed += 1;
    }
    return closed;
  }

  closeMobileSessions(): number {
    let closed = 0;
    for (const client of [...this.clients]) {
      if (!client.sessionId) continue;
      this.detachClient(client);
      try {
        client.ws.close(4001, "session_revoked");
      } catch {}
      closed += 1;
    }
    return closed;
  }

  private visible(client: Client, e: RawEventEnvelope): boolean {
    if (!client.agentEvents && e.type.startsWith("agent.")) return false;
    const filter = client.sessionIds;
    return !filter || e.sessionId === null || filter.has(e.sessionId);
  }

  private onEvents(events: RawEventEnvelope[]): void {
    let eventBytes: number[] | undefined;
    for (const client of this.clients) {
      let schedule = false;
      const lastSent = client.lastSent;
      if (lastSent !== undefined) {
        let overflow = false;
        for (let i = 0; i < events.length; i += 1) {
          const e = events[i];
          if (!e) continue;
          if (e.seq > lastSent && this.visible(client, e)) {
            if (!eventBytes) eventBytes = new Array<number>(events.length);
            let bytes = eventBytes[i];
            if (bytes === undefined) {
              bytes = estimateEventBytes(e);
              eventBytes[i] = bytes;
            }
            client.pending.push(e);
            client.pendingBytes += bytes;
            if (client.pending.length > MAX_PENDING || client.pendingBytes > MAX_PENDING_BYTES) {
              overflow = true;
              break;
            }
          }
        }
        const last = events.at(-1);
        if (last) client.lastSent = Math.max(lastSent, last.seq);
        schedule = client.pending.length > 0;
        if (overflow) {
          client.pending = [];
          client.pendingBytes = 0;
          client.lastSent = undefined;
          send(client.ws, { type: "resync", reason: "gap", seq: this.store.headSeqRaw() });
          schedule = false;
        }
      }
      for (const [sessionId, watch] of client.watches) {
        collectDirty(watch.dirty, events, sessionId, watch.threadIds);
        if (isDirty(watch.dirty)) schedule = true;
      }
      if (schedule && !client.timer) {
        client.timer = setTimeout(() => this.flush(client), this.flushMs);
      }
    }
  }

  private flush(client: Client): void {
    client.timer = undefined;
    if (!this.clients.has(client)) return;
    if (buffered(client.ws) > MAX_BUFFERED_BYTES) {
      const head = this.store.headSeq();
      if (client.pending.length > 0) {
        client.pending = [];
        client.pendingBytes = 0;
        client.lastSent = undefined;
        send(client.ws, { type: "resync", reason: "gap", seq: head });
      }
      for (const [sessionId, watch] of client.watches) {
        if (!isDirty(watch.dirty)) continue;
        watch.dirty = emptyDirty();
        send(client.ws, { type: "transcript_resync", sessionId, seq: head });
      }
      return;
    }
    if (client.pending.length > 0) {
      const events = this.present(client.pending);
      client.pending = [];
      client.pendingBytes = 0;
      send(client.ws, { type: "events", events });
    }
    for (const [sessionId, watch] of client.watches) {
      if (isDirty(watch.dirty)) this.sendTranscript(client, sessionId, watch);
    }
  }

  private sendTranscript(client: Client, sessionId: string, watch: Watch): void {
    send(client.ws, loadTranscript(this.db, sessionId, watch.dirty, this.artifacts));
    watch.dirty = emptyDirty();
  }

  /** Events as sent to a client: deltas merged, attachment paths mapped. */
  private present(events: RawEventEnvelope[]): RawEventEnvelope[] {
    const coalesced = coalesceEvents(events).map((e) => clientEvent(e, this.artifacts));
    return this.opts.presentDomainEvents?.(coalesced) ?? coalesced;
  }
}

function buffered(ws: WSContext): number {
  const raw = ws.raw as { bufferedAmount?: number } | undefined;
  return raw?.bufferedAmount ?? 0;
}

function estimateValueBytes(value: unknown, depth = 0): number {
  if (typeof value === "string") return value.length * 2;
  if (value === null || value === undefined || typeof value !== "object") return 16;
  if (depth >= 8) return 256;
  let total = 32;
  if (Array.isArray(value)) {
    for (const item of value) total += estimateValueBytes(item, depth + 1);
    return total;
  }
  for (const v of Object.values(value as Record<string, unknown>)) {
    total += estimateValueBytes(v, depth + 1);
  }
  return total;
}

function estimateEventBytes(event: RawEventEnvelope): number {
  return 128 + event.type.length * 2 + estimateValueBytes(event.payload);
}

function send(ws: WSContext, msg: UiServerMessage): void {
  if (ws.readyState === 1) ws.send(JSON.stringify(msg));
}

function safeJson(data: unknown): unknown {
  try {
    return typeof data === "string" ? JSON.parse(data) : undefined;
  } catch {
    return undefined;
  }
}
