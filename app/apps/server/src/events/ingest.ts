import {
  agentEventToNewEvent,
  itemDeltaText,
  mergeItemDeltas,
  type NewEvent,
  type RawEventEnvelope,
  type RunnerEvent,
  type RunnerEventMessage,
} from "@codeden/contracts";
import { eq } from "drizzle-orm";
import type { Db } from "../db/client";
import { runnerState } from "../db/schema";
import { derivedEvents } from "./projection-db";
import { reduceProcessEvent } from "./reducer/process";
import type { ProjectionReader } from "./reducer/types";
import type { EventStore } from "./store";

/**
 * Server events produced by one durable runner event (pure apart from the reader). `recordId`
 * is the runner's `runners` record (omitted for the home runner).
 */
export function runnerEventToNewEvents(
  reader: ProjectionReader,
  msg: RunnerEventMessage,
  runnerId: string,
  recordId?: string,
): NewEvent[] {
  const event = msg.event;
  switch (event.kind) {
    case "agent":
      return [agentEventToNewEvent(event.sessionId, event.event)];
    case "session.process":
      return derivedEvents(reduceProcessEvent(reader, event, msg.seq, msg.ts));
    case "workspace.setup":
      if (!reader.getSession(event.sessionId)) return [];
      return [
        {
          type: "session.setup",
          sessionId: event.sessionId,
          payload: {
            sessionId: event.sessionId,
            step: {
              command: event.command,
              status: event.status,
              output: event.output ?? "",
              updatedAt: msg.ts,
            },
          },
        },
      ];
    case "checkpoint.created":
      if (!reader.getSession(event.sessionId)) return [];
      return [
        {
          type: "checkpoint.created",
          sessionId: event.sessionId,
          payload: {
            checkpoint: {
              sessionId: event.sessionId,
              index: event.index,
              ref: event.ref,
              commit: event.commit,
              turnId: event.turnId ?? null,
              createdAt: msg.ts,
            },
          },
        },
      ];
    case "pty.exited":
      return [
        {
          type: "pty.exited",
          sessionId: null,
          payload: { ptyId: event.ptyId, exitCode: event.exitCode },
        },
      ];
    case "runner.draining":
      return [
        {
          type: "runner.draining",
          sessionId: null,
          payload: { ...(recordId ? { id: recordId } : {}), runnerId, reason: event.reason },
        },
      ];
  }
}

/** The session a runner event is about; `null` for runner-level events. */
export function runnerEventSessionId(event: RunnerEvent): string | null {
  switch (event.kind) {
    case "agent":
    case "session.process":
    case "workspace.setup":
    case "checkpoint.created":
      return event.sessionId;
    case "pty.exited":
    case "runner.draining":
      return null;
  }
}

/**
 * Why a runner that isn't trusted (any but the home runner: a sandbox runner shares its sandbox
 * with an agent that has a shell) may not write this event, or `null` when it may. An event
 * that names a session must name one routed to that runner: one whose `sessions.runnerId` is
 * its journal id `runnerId`. The server checks at `welcome` that no other runner record,
 * session or ack position carries that id (`runner/identity.ts`), so that is exactly the
 * sessions it sends to this runner. A terminal exit must be for a pty the server opened or
 * attached on it (`ownsPty`; `runner/untrusted.ts`).
 */
export function untrustedEventRefusal(
  reader: ProjectionReader,
  event: RunnerEvent,
  runnerId: string,
  ownsPty: (ptyId: string) => boolean = () => false,
): string | null {
  if (event.kind === "pty.exited") {
    return ownsPty(event.ptyId) ? null : `pty ${event.ptyId} is not open on this runner`;
  }
  const sessionId = runnerEventSessionId(event);
  if (sessionId === null) return null;
  const session = reader.getSession(sessionId)?.session;
  if (!session) return `session ${sessionId} does not exist`;
  if (session.runnerId !== runnerId) return `session ${sessionId} is not routed to this runner`;
  return null;
}

/** Who sent a runner event, beyond its journal id. */
export interface RunnerEventSource {
  /** The runner's `runners` record, stamped on its `runner.*` events (omitted: the home runner). */
  recordId?: string;
  /**
   * The runner's messages are untrusted input (every runner but the home runner): events for
   * sessions not routed to it, or ptys it doesn't own, are dropped (`untrustedEventRefusal`).
   */
  untrusted?: boolean;
  /** For an untrusted runner: whether the server opened or attached this pty on it. */
  ownsPty?: (ptyId: string) => boolean;
}

export interface IngestResult {
  stored: boolean;
  events: RawEventEnvelope[];
  ackSeq: number;
  refused?: string;
}

export interface IngestBatchEntry {
  msg: RunnerEventMessage;
  stored: boolean;
  ackSeq: number;
  refused?: string;
}

export interface IngestBatchResult {
  entries: IngestBatchEntry[];
  events: RawEventEnvelope[];
  maxAckSeq: number;
}

/** Highest runner seq durably stored for `runnerId`. */
export function lastAckedSeq(db: Db, runnerId: string): number {
  return (
    db.select().from(runnerState).where(eq(runnerState.runnerId, runnerId)).get()?.lastAckedSeq ?? 0
  );
}

/**
 * The event pipeline (§4.2, §6): store one runner event and its projections, and advance the
 * runner's acked seq in the same transaction. Idempotent by runner seq: replays at or below
 * the stored position are acknowledged without storing anything again. An untrusted runner's
 * event for a session not routed to it (or a pty it doesn't own) advances the acked seq too (so
 * it is not redelivered), but stores nothing.
 */
export function ingestRunnerEvent(
  db: Db,
  store: EventStore,
  runnerId: string,
  msg: RunnerEventMessage,
  source: RunnerEventSource = {},
): IngestResult {
  if (msg.seq <= lastAckedSeq(db, runnerId)) {
    return { stored: false, events: [], ackSeq: msg.seq };
  }
  const now = new Date().toISOString();
  // Set inside the transaction; `as` keeps TypeScript from narrowing it to `null` here.
  let refused = null as string | null;
  const events = store.appendFrom(
    (reader) => {
      refused = source.untrusted
        ? untrustedEventRefusal(reader, msg.event, runnerId, source.ownsPty)
        : null;
      return refused ? [] : runnerEventToNewEvents(reader, msg, runnerId, source.recordId);
    },
    (tx) => {
      tx.insert(runnerState)
        .values({ runnerId, lastAckedSeq: msg.seq, updatedAt: now })
        .onConflictDoUpdate({
          target: runnerState.runnerId,
          set: { lastAckedSeq: msg.seq, updatedAt: now },
        })
        .run();
    },
  );
  if (refused) return { stored: false, events: [], ackSeq: msg.seq, refused };
  return { stored: true, events, ackSeq: msg.seq };
}

export const MERGED_DELTA_MAX_CHARS = 16 * 1024;

interface DeltaGroup<T> {
  msg: RunnerEventMessage;
  items: T[];
}

function mergeDeltaGroups<T>(
  inputs: readonly { msg: RunnerEventMessage; item: T }[],
  maxChars: number,
): DeltaGroup<T>[] {
  const out: DeltaGroup<T>[] = [];
  const open = new Map<string, { at: number; chars: number }>();
  for (const { msg, item } of inputs) {
    const { event } = msg;
    if (event.kind === "agent" && event.event.type === "item.delta") {
      const chars = itemDeltaText(event.event.delta).length;
      const run = open.get(event.sessionId);
      const prevGroup = run && run.chars + chars <= maxChars ? out[run.at] : undefined;
      const prev = prevGroup?.msg;
      const merged =
        prev?.event.kind === "agent" && prev.event.event.type === "item.delta"
          ? mergeItemDeltas(prev.event.event, event.event)
          : undefined;
      if (run && prevGroup && merged) {
        prevGroup.msg = { ...msg, event: { ...event, event: merged } };
        prevGroup.items.push(item);
        run.chars += chars;
      } else {
        open.set(event.sessionId, { at: out.length, chars });
        out.push({ msg, items: [item] });
      }
      continue;
    }
    const sessionId = runnerEventSessionId(event);
    if (sessionId === null) open.clear();
    else open.delete(sessionId);
    out.push({ msg, items: [item] });
  }
  return out;
}

export function mergeStreamedDeltas(
  msgs: readonly RunnerEventMessage[],
  maxChars = MERGED_DELTA_MAX_CHARS,
): RunnerEventMessage[] {
  return mergeDeltaGroups(
    msgs.map((msg) => ({ msg, item: undefined })),
    maxChars,
  ).map((group) => group.msg);
}

export function ingestRunnerEventBatch(
  db: Db,
  store: EventStore,
  runnerId: string,
  messages: readonly RunnerEventMessage[],
  source: RunnerEventSource = {},
): IngestBatchResult {
  if (messages.length === 0) return { entries: [], events: [], maxAckSeq: 0 };
  let acked = lastAckedSeq(db, runnerId);
  let highestSeq = acked;
  const entries: IngestBatchEntry[] = [];
  const fresh: Array<{ msg: RunnerEventMessage; item: IngestBatchEntry }> = [];
  const now = new Date().toISOString();

  for (const msg of messages) {
    if (msg.seq <= acked) {
      entries.push({ msg, stored: false, ackSeq: msg.seq });
      continue;
    }
    const entry: IngestBatchEntry = { msg, stored: true, ackSeq: msg.seq };
    entries.push(entry);
    acked = msg.seq;
    if (msg.seq > highestSeq) highestSeq = msg.seq;
    fresh.push({ msg, item: entry });
  }

  if (fresh.length === 0) {
    const maxAckSeq = messages.reduce((maxSeq, m) => Math.max(maxSeq, m.seq), 0);
    return { entries, events: [], maxAckSeq };
  }

  const groups = mergeDeltaGroups(fresh, MERGED_DELTA_MAX_CHARS);
  const exited = new Set<string>();
  const { ownsPty } = source;
  const ownsLivePty = ownsPty && ((ptyId: string) => !exited.has(ptyId) && ownsPty(ptyId));
  const steps = groups.map((group) => ({
    ts: now,
    build: (reader: ProjectionReader): NewEvent[] => {
      const refused = source.untrusted
        ? untrustedEventRefusal(reader, group.msg.event, runnerId, ownsLivePty)
        : null;
      if (refused) {
        for (const entry of group.items) {
          entry.stored = false;
          entry.refused = refused;
        }
        return [];
      }
      if (group.msg.event.kind === "pty.exited") exited.add(group.msg.event.ptyId);
      return runnerEventToNewEvents(reader, group.msg, runnerId, source.recordId);
    },
  }));

  const events = store.appendSteps(steps, (tx) => {
    tx.insert(runnerState)
      .values({ runnerId, lastAckedSeq: highestSeq, updatedAt: now })
      .onConflictDoUpdate({
        target: runnerState.runnerId,
        set: { lastAckedSeq: highestSeq, updatedAt: now },
      })
      .run();
  });

  return { entries, events, maxAckSeq: highestSeq };
}
