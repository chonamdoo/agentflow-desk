import type { EventEnvelope, NewEvent, RawEventEnvelope } from "@codeden/contracts";
import { and, asc, gt, inArray, isNull, max, or } from "drizzle-orm";
import type { Db } from "../db/client";
import { events } from "../db/schema";
import { DbProjectionReader, type Tx } from "./projection-db";
import { applyProjection } from "./projector";
import type { ProjectionReader } from "./reducer/types";

type Listener = (events: RawEventEnvelope[]) => void;

export interface EventAppendStep {
  ts?: string;
  build: (reader: ProjectionReader) => NewEvent[];
}

export class EventStore {
  private readonly listeners = new Set<Listener>();
  private readonly flushBarriersSet = new Set<() => void>();
  private flushingBarriers = false;
  private dispatching = false;

  constructor(private readonly db: Db) {}

  registerFlushBarrier(flush: () => void): () => void {
    this.flushBarriersSet.add(flush);
    return () => {
      this.flushBarriersSet.delete(flush);
    };
  }

  flushPending(): void {
    if (this.flushingBarriers || this.dispatching || this.flushBarriersSet.size === 0) return;
    this.flushingBarriers = true;
    try {
      for (const flush of [...this.flushBarriersSet]) flush();
    } finally {
      this.flushingBarriers = false;
    }
  }

  headSeqRaw(): number {
    const row = this.db
      .select({ seq: max(events.seq) })
      .from(events)
      .get();
    return row?.seq ?? 0;
  }

  headSeq(): number {
    this.flushPending();
    return this.headSeqRaw();
  }

  append(newEvents: NewEvent[], extra?: (tx: Tx) => void): RawEventEnvelope[] {
    this.flushPending();
    if (newEvents.length === 0 && !extra) return [];
    return this.transact(() => newEvents, extra);
  }

  appendFrom(
    build: (reader: ProjectionReader) => NewEvent[],
    extra?: (tx: Tx) => void,
  ): RawEventEnvelope[] {
    this.flushPending();
    return this.transact((tx) => build(new DbProjectionReader(tx)), extra);
  }

  appendSteps(steps: readonly EventAppendStep[], extra?: (tx: Tx) => void): RawEventEnvelope[] {
    this.flushPending();
    if (steps.length === 0 && !extra) return [];
    const fallbackTs = new Date().toISOString();
    const stored = this.db.transaction((tx) => {
      const out: RawEventEnvelope[] = [];
      for (const step of steps) {
        const stepTs = step.ts ?? fallbackTs;
        const reader = new DbProjectionReader(tx);
        for (const event of step.build(reader)) insertAndProject(tx, event, stepTs, out);
      }
      extra?.(tx);
      return out;
    });
    if (stored.length > 0) this.notifyListeners(stored);
    return stored;
  }

  listAfter(afterSeq: number, limit = 1000, sessionIds?: string[]): RawEventEnvelope[] {
    this.flushPending();
    const sessionFilter =
      sessionIds && sessionIds.length > 0
        ? or(isNull(events.sessionId), inArray(events.sessionId, sessionIds))
        : undefined;
    return this.db
      .select()
      .from(events)
      .where(and(gt(events.seq, afterSeq), sessionFilter))
      .orderBy(asc(events.seq))
      .limit(limit)
      .all();
  }

  /** Subscribe to committed events; returns an unsubscribe function. */
  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private notifyListeners(stored: RawEventEnvelope[]): void {
    const prev = this.dispatching;
    this.dispatching = true;
    try {
      for (const listener of this.listeners) listener(stored);
    } finally {
      this.dispatching = prev;
    }
  }

  private transact(build: (tx: Tx) => NewEvent[], extra?: (tx: Tx) => void): RawEventEnvelope[] {
    const ts = new Date().toISOString();
    const stored = this.db.transaction((tx) => {
      const out: RawEventEnvelope[] = [];
      for (const event of build(tx)) insertAndProject(tx, event, ts, out);
      extra?.(tx);
      return out;
    });
    if (stored.length > 0) this.notifyListeners(stored);
    return stored;
  }
}

function insertAndProject(tx: Tx, event: NewEvent, ts: string, out: RawEventEnvelope[]): void {
  const row = tx
    .insert(events)
    .values({ sessionId: event.sessionId, type: event.type, payload: event.payload, ts })
    .returning({ seq: events.seq })
    .get();
  const envelope = { ...event, seq: row.seq, ts } as EventEnvelope;
  out.push(envelope);
  for (const derived of applyProjection(tx, envelope)) insertAndProject(tx, derived, ts, out);
}
