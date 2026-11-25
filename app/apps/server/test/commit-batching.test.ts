import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, RunnerEvent, RunnerEventMessage } from "@codeden/contracts";
import { eq } from "drizzle-orm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { items } from "../src/db/schema";
import {
  type CommittedRunnerBatch,
  isCommitBarrier,
  RunnerCommitBatcher,
} from "../src/events/commit-batcher";
import { ingestRunnerEventBatch, lastAckedSeq } from "../src/events/ingest";
import { EventStore } from "../src/events/store";
import { sampleSession } from "./helpers";
import { removeTree } from "./support/remove-tree";

let dir: string;
let database: Database;
let store: EventStore;
let seq = 0;

beforeEach(() => {
  seq = 0;
  dir = mkdtempSync(join(tmpdir(), "codeden-batch-"));
  database = openDatabase(join(dir, "codeden.db"));
  store = new EventStore(database.db);
  store.append([{ type: "session.created", sessionId: "s1", payload: { session: sampleSession } }]);
});

afterEach(async () => {
  database.close();
  await removeTree(dir);
});

const nextMsg = (event: RunnerEvent): RunnerEventMessage => ({
  type: "event",
  seq: ++seq,
  ts: "2026-11-24T01:00:00.000Z",
  event,
});

const agentMsg = (event: AgentEvent, sessionId = "s1"): RunnerEventMessage =>
  nextMsg({ kind: "agent", sessionId, event });

describe("dependency-aware SQLite commit batching", () => {
  it("classifies only item.delta as batchable and every state transition as a barrier", () => {
    expect(
      isCommitBarrier({
        kind: "agent",
        sessionId: "s1",
        event: {
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "hi" },
        },
      }),
    ).toBe(false);
    expect(
      isCommitBarrier({
        kind: "agent",
        sessionId: "s1",
        event: { type: "turn.completed", threadId: "t1", turnId: "u1", stopReason: "end_turn" },
      }),
    ).toBe(true);
    expect(
      isCommitBarrier({
        kind: "session.process",
        sessionId: "s1",
        state: "exited",
        reason: "stopped",
      }),
    ).toBe(true);
  });

  it("coalesces a burst of item.delta events into a single SQLite transaction", async () => {
    const committed: CommittedRunnerBatch[] = [];
    const batcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 25,
      onCommitted: (batch) => committed.push(batch),
    });

    try {
      batcher.enqueue("r1", agentMsg({ type: "thread.started", thread: { id: "t1" } }));
      batcher.enqueue("r1", agentMsg({ type: "turn.started", threadId: "t1", turnId: "u1" }));
      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.started",
          threadId: "t1",
          turnId: "u1",
          item: {
            id: "i1",
            kind: "assistant_message",
            status: "in_progress",
            text: "",
          },
        }),
      );

      const txSpy = vi.spyOn(database.db, "transaction");
      for (let k = 0; k < 20; k++) {
        batcher.enqueue(
          "r1",
          agentMsg({
            type: "item.delta",
            threadId: "t1",
            turnId: "u1",
            itemId: "i1",
            delta: { type: "text", text: `${k},` },
          }),
        );
      }

      expect(batcher.pendingCount).toBe(20);
      expect(txSpy).toHaveBeenCalledTimes(0);

      await new Promise((r) => setTimeout(r, 60));

      expect(batcher.pendingCount).toBe(0);
      expect(txSpy).toHaveBeenCalledTimes(1);
      expect(lastAckedSeq(database.db, "r1")).toBe(23);

      const row = database.db.select().from(items).where(eq(items.id, "i1")).get();
      const expectedText = Array.from({ length: 20 }, (_, i) => `${i},`).join("");
      expect((row?.data as { text?: string } | undefined)?.text).toBe(expectedText);
    } finally {
      batcher.dispose();
    }
  });

  it("flushes buffered deltas together with a barrier event immediately in one transaction", () => {
    const committed: CommittedRunnerBatch[] = [];
    const batcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 5_000,
      onCommitted: (batch) => committed.push(batch),
    });

    try {
      batcher.enqueue("r1", agentMsg({ type: "thread.started", thread: { id: "t1" } }));
      batcher.enqueue("r1", agentMsg({ type: "turn.started", threadId: "t1", turnId: "u1" }));
      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.started",
          threadId: "t1",
          turnId: "u1",
          item: { id: "i1", kind: "assistant_message", status: "in_progress", text: "" },
        }),
      );

      const txSpy = vi.spyOn(database.db, "transaction");
      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "hello " },
        }),
      );
      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "world" },
        }),
      );
      expect(txSpy).toHaveBeenCalledTimes(0);

      batcher.enqueue(
        "r1",
        agentMsg({
          type: "turn.completed",
          threadId: "t1",
          turnId: "u1",
          stopReason: "end_turn",
        }),
      );

      expect(txSpy).toHaveBeenCalledTimes(1);
      expect(batcher.pendingCount).toBe(0);
      expect(lastAckedSeq(database.db, "r1")).toBe(6);
      const lastBatch = committed.at(-1);
      expect(lastBatch?.entries).toHaveLength(3);
      expect(lastBatch?.maxAckSeq).toBe(6);
    } finally {
      batcher.dispose();
    }
  });

  it("flushes pending deltas synchronously before EventStore reads or direct appends", () => {
    const seenOrder: string[] = [];
    store.subscribe((batch) => {
      for (const e of batch) seenOrder.push(e.type);
    });

    const batcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 5_000,
      onCommitted: () => {},
    });

    try {
      batcher.enqueue("r1", agentMsg({ type: "thread.started", thread: { id: "t1" } }));
      batcher.enqueue("r1", agentMsg({ type: "turn.started", threadId: "t1", turnId: "u1" }));
      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.started",
          threadId: "t1",
          turnId: "u1",
          item: { id: "i1", kind: "assistant_message", status: "in_progress", text: "" },
        }),
      );
      seenOrder.length = 0;

      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "A" },
        }),
      );
      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "B" },
        }),
      );
      expect(batcher.pendingCount).toBe(2);

      const headBefore = store.headSeq();
      expect(batcher.pendingCount).toBe(0);
      expect(headBefore).toBeGreaterThan(0);

      batcher.enqueue(
        "r1",
        agentMsg({
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "C" },
        }),
      );
      store.append([
        { type: "pty.exited", sessionId: null, payload: { ptyId: "p1", exitCode: 0 } },
      ]);

      expect(seenOrder).toEqual(["agent.item.delta", "agent.item.delta", "pty.exited"]);
      const row = database.db.select().from(items).where(eq(items.id, "i1")).get();
      expect((row?.data as { text?: string } | undefined)?.text).toBe("ABC");
    } finally {
      batcher.dispose();
    }
  });

  it("handles untrusted mixed batches and withholds ack on transaction failure", () => {
    store.append([
      {
        type: "session.created",
        sessionId: "s2",
        payload: { session: { ...sampleSession, id: "s2", runnerId: "r-sbx" } },
      },
    ]);

    const res = ingestRunnerEventBatch(
      database.db,
      store,
      "r-sbx",
      [
        agentMsg({ type: "thread.started", thread: { id: "t-bad" } }, "s1"),
        agentMsg({ type: "thread.started", thread: { id: "t-ok" } }, "s2"),
      ],
      { recordId: "rn-1", untrusted: true },
    );

    expect(res.entries[0]?.stored).toBe(false);
    expect(res.entries[0]?.refused).toMatch(/not routed/);
    expect(res.entries[1]?.stored).toBe(true);
    expect(res.entries[1]?.refused).toBeUndefined();
    expect(lastAckedSeq(database.db, "r-sbx")).toBe(2);

    const onCommitted = vi.fn();
    const onError = vi.fn();
    const failBatcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 0,
      onCommitted,
      onError,
    });
    const spy = vi.spyOn(database.db, "transaction").mockImplementationOnce(() => {
      throw new Error("SQLITE_BUSY");
    });
    try {
      failBatcher.enqueue("r-err", agentMsg({ type: "thread.started", thread: { id: "t-err" } }));
      expect(onCommitted).not.toHaveBeenCalled();
      expect(onError).toHaveBeenCalledTimes(1);
    } finally {
      spy.mockRestore();
      failBatcher.dispose();
    }
  });

  it("preserves failed batch 101..110 and never ACKs 111 before 101..110 commit", () => {
    const seqMsg = (s: number, event: AgentEvent): RunnerEventMessage => ({
      type: "event",
      seq: s,
      ts: "2026-11-24T01:00:00.000Z",
      event: { kind: "agent", sessionId: "s1", event },
    });

    const emittedAcks: number[] = [];
    const errors: unknown[] = [];
    const batcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 5_000,
      maxBatchSize: 10,
      onCommitted: (batch) => {
        for (const entry of batch.entries) emittedAcks.push(entry.ackSeq);
      },
      onError: (_runnerId, _msgs, err) => errors.push(err),
    });

    batcher.enqueue("r-crit", seqMsg(98, { type: "thread.started", thread: { id: "t-c" } }));
    batcher.enqueue("r-crit", seqMsg(99, { type: "turn.started", threadId: "t-c", turnId: "u-c" }));
    batcher.enqueue(
      "r-crit",
      seqMsg(100, {
        type: "item.started",
        threadId: "t-c",
        turnId: "u-c",
        item: { id: "i-c", kind: "assistant_message", status: "in_progress", text: "" },
      }),
    );
    expect(lastAckedSeq(database.db, "r-crit")).toBe(100);
    emittedAcks.length = 0;

    const txSpy = vi.spyOn(database.db, "transaction").mockImplementation(() => {
      throw new Error("SQLITE_BUSY");
    });

    try {
      for (let s = 101; s <= 110; s++) {
        batcher.enqueue(
          "r-crit",
          seqMsg(s, {
            type: "item.delta",
            threadId: "t-c",
            turnId: "u-c",
            itemId: "i-c",
            delta: { type: "text", text: `[${s}]` },
          }),
        );
      }

      expect(errors).toHaveLength(1);
      expect(emittedAcks).toEqual([]);
      expect(batcher.hasFailedPrefix("r-crit")).toBe(true);
      expect(batcher.pendingCount).toBe(10);
      expect(lastAckedSeq(database.db, "r-crit")).toBe(100);

      batcher.enqueue(
        "r-crit",
        seqMsg(111, {
          type: "turn.completed",
          threadId: "t-c",
          turnId: "u-c",
          stopReason: "end_turn",
        }),
      );

      expect(emittedAcks).toEqual([]);
      expect(emittedAcks.some((a) => a >= 111)).toBe(false);
      expect(batcher.pendingCount).toBe(11);
      expect(lastAckedSeq(database.db, "r-crit")).toBe(100);

      txSpy.mockRestore();

      expect(batcher.flushRunner("r-crit")).toBe(true);
      expect(batcher.hasFailedPrefix("r-crit")).toBe(false);
      expect(batcher.pendingCount).toBe(0);
      expect(lastAckedSeq(database.db, "r-crit")).toBe(111);
      expect(emittedAcks).toEqual([101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111]);

      const row = database.db.select().from(items).where(eq(items.id, "i-c")).get();
      const expected = Array.from({ length: 10 }, (_, idx) => `[${101 + idx}]`).join("");
      expect((row?.data as { text?: string } | undefined)?.text).toBe(expected);
    } finally {
      txSpy.mockRestore();
      batcher.dispose();
    }
  });

  it("halts a runner past maxPendingPerRunner without blocking other runners until resetRunner", () => {
    const committedByRunner = new Map<string, number[]>();
    const batcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 0,
      maxBatchSize: 2,
      maxPendingPerRunner: 2,
      onCommitted: (batch) => {
        const list = committedByRunner.get(batch.runnerId) ?? [];
        for (const entry of batch.entries) list.push(entry.ackSeq);
        committedByRunner.set(batch.runnerId, list);
      },
      onError: () => {},
    });

    const origTx = database.db.transaction.bind(database.db);
    let failCount = 2;
    const txSpy = vi.spyOn(database.db, "transaction").mockImplementation(((...args: unknown[]) => {
      if (failCount > 0) {
        failCount--;
        throw new Error("SQLITE_FULL");
      }
      return origTx(...(args as Parameters<typeof origTx>));
    }) as typeof database.db.transaction);

    try {
      batcher.enqueue("r-bad", agentMsg({ type: "thread.started", thread: { id: "tb1" } }));
      batcher.enqueue("r-bad", agentMsg({ type: "thread.started", thread: { id: "tb2" } }));
      expect(batcher.isHalted("r-bad")).toBe(true);
      expect(committedByRunner.get("r-bad")).toBeUndefined();

      batcher.enqueue("r-bad", agentMsg({ type: "thread.started", thread: { id: "tb3" } }));
      expect(committedByRunner.get("r-bad")).toBeUndefined();
      expect(lastAckedSeq(database.db, "r-bad")).toBe(0);

      batcher.enqueue("r-ok", agentMsg({ type: "thread.started", thread: { id: "tok1" } }));
      expect(committedByRunner.get("r-ok")).toHaveLength(1);

      batcher.resetRunner("r-bad");
      expect(batcher.isHalted("r-bad")).toBe(false);
    } finally {
      txSpy.mockRestore();
      batcher.dispose();
    }
  });

  it("auto-retries failed prefix with backoff below cap and invokes onRunnerHalted once at cap for reconnect replay", async () => {
    const seqMsg = (s: number, event: AgentEvent): RunnerEventMessage => ({
      type: "event",
      seq: s,
      ts: "2026-11-24T01:00:00.000Z",
      event: { kind: "agent", sessionId: "s1", event },
    });

    const autoAcks: number[] = [];
    const origTx = database.db.transaction.bind(database.db);
    let failNext = true;
    const txSpy = vi.spyOn(database.db, "transaction").mockImplementation(((...args: unknown[]) => {
      if (failNext) {
        failNext = false;
        throw new Error("SQLITE_BUSY");
      }
      return origTx(...(args as Parameters<typeof origTx>));
    }) as typeof database.db.transaction);

    const retryBatcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 0,
      maxBatchSize: 4,
      maxPendingPerRunner: 8,
      retryBaseMs: 15,
      retryMaxMs: 60,
      onCommitted: (batch) => {
        for (const entry of batch.entries) autoAcks.push(entry.ackSeq);
      },
      onError: () => {},
    });

    try {
      retryBatcher.enqueue("r-auto", seqMsg(1, { type: "thread.started", thread: { id: "ta" } }));
      expect(autoAcks).toEqual([]);
      expect(retryBatcher.hasFailedPrefix("r-auto")).toBe(true);

      await new Promise((r) => setTimeout(r, 60));
      expect(retryBatcher.hasFailedPrefix("r-auto")).toBe(false);
      expect(retryBatcher.pendingCount).toBe(0);
      expect(autoAcks).toEqual([1]);
      expect(lastAckedSeq(database.db, "r-auto")).toBe(1);
    } finally {
      txSpy.mockRestore();
      retryBatcher.dispose();
    }

    const haltedCalls: Array<{ runnerId: string; count: number }> = [];
    const haltAcks: number[] = [];
    let outage = true;
    const outageSpy = vi.spyOn(database.db, "transaction").mockImplementation(((
      ...args: unknown[]
    ) => {
      if (outage) throw new Error("SQLITE_FULL");
      return origTx(...(args as Parameters<typeof origTx>));
    }) as typeof database.db.transaction);

    const haltBatcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 0,
      maxBatchSize: 2,
      maxPendingPerRunner: 2,
      retryBaseMs: 20,
      retryMaxMs: 80,
      onCommitted: (batch) => {
        for (const entry of batch.entries) haltAcks.push(entry.ackSeq);
      },
      onError: () => {},
      onRunnerHalted: (runnerId, count) => {
        haltedCalls.push({ runnerId, count });
      },
    });

    try {
      haltBatcher.enqueue("r-halt", seqMsg(10, { type: "thread.started", thread: { id: "th1" } }));
      haltBatcher.enqueue("r-halt", seqMsg(11, { type: "thread.started", thread: { id: "th2" } }));
      haltBatcher.enqueue("r-halt", seqMsg(12, { type: "thread.started", thread: { id: "th3" } }));

      expect(haltBatcher.isHalted("r-halt")).toBe(true);
      expect(haltedCalls).toEqual([{ runnerId: "r-halt", count: 2 }]);
      expect(haltAcks).toEqual([]);
      expect(lastAckedSeq(database.db, "r-halt")).toBe(0);

      outage = false;
      haltBatcher.resetRunner("r-halt");
      expect(haltBatcher.isHalted("r-halt")).toBe(false);

      for (const s of [10, 11, 12]) {
        haltBatcher.enqueue(
          "r-halt",
          seqMsg(s, { type: "thread.started", thread: { id: `th-replayed-${s}` } }),
        );
      }
      expect(haltAcks).toEqual([10, 11, 12]);
      expect(lastAckedSeq(database.db, "r-halt")).toBe(12);
    } finally {
      outageSpy.mockRestore();
      haltBatcher.dispose();
    }
  });

  it("preserves retry backoff across EventStore reads and appends and blocks re-entrant flush during listener dispatch", async () => {
    const seqMsg = (s: number, event: AgentEvent): RunnerEventMessage => ({
      type: "event",
      seq: s,
      ts: "2026-11-24T01:00:00.000Z",
      event: { kind: "agent", sessionId: "s1", event },
    });

    const errors: unknown[] = [];
    const committed: CommittedRunnerBatch[] = [];
    const batcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 16,
      maxBatchSize: 10,
      maxPendingPerRunner: 32,
      retryBaseMs: 80,
      retryMaxMs: 320,
      onCommitted: (batch) => committed.push(batch),
      onError: (_runnerId, _msgs, err) => errors.push(err),
    });

    const origTx = database.db.transaction.bind(database.db);
    let failFailedRunner = true;
    let txCalls = 0;
    const txSpy = vi.spyOn(database.db, "transaction").mockImplementation(((...args: unknown[]) => {
      txCalls += 1;
      if (failFailedRunner) throw new Error("SQLITE_BUSY");
      return origTx(...(args as Parameters<typeof origTx>));
    }) as typeof database.db.transaction);

    try {
      batcher.enqueue("r-backoff", seqMsg(1, { type: "thread.started", thread: { id: "tb-1" } }));
      expect(errors).toHaveLength(1);
      expect(txCalls).toBe(1);
      expect(batcher.hasFailedPrefix("r-backoff")).toBe(true);

      failFailedRunner = false;
      txCalls = 0;

      const head = store.headSeq();
      expect(head).toBeGreaterThanOrEqual(1);
      expect(store.listAfter(0)).toBeInstanceOf(Array);
      expect(txCalls).toBe(0);
      expect(batcher.hasFailedPrefix("r-backoff")).toBe(true);

      batcher.enqueue("r-backoff", seqMsg(2, { type: "thread.started", thread: { id: "tb-2" } }));
      expect(txCalls).toBe(0);
      expect(batcher.hasFailedPrefix("r-backoff")).toBe(true);

      batcher.enqueue(
        "r-healthy",
        seqMsg(1, {
          type: "item.delta",
          threadId: "t1",
          turnId: "u1",
          itemId: "i1",
          delta: { type: "text", text: "healthy" },
        }),
      );
      await new Promise((r) => setTimeout(r, 35));
      expect(txCalls).toBe(1);
      expect(lastAckedSeq(database.db, "r-healthy")).toBe(1);
      expect(batcher.hasFailedPrefix("r-backoff")).toBe(true);
      expect(lastAckedSeq(database.db, "r-backoff")).toBe(0);

      store.append([
        { type: "pty.exited", sessionId: null, payload: { ptyId: "p-ok", exitCode: 0 } },
      ]);
      expect(txCalls).toBe(2);
      expect(batcher.hasFailedPrefix("r-backoff")).toBe(true);

      await new Promise((r) => setTimeout(r, 90));
      expect(batcher.hasFailedPrefix("r-backoff")).toBe(false);
      expect(lastAckedSeq(database.db, "r-backoff")).toBe(2);
      expect(committed.some((b) => b.runnerId === "r-backoff")).toBe(true);
    } finally {
      txSpy.mockRestore();
      batcher.dispose();
    }

    const order: string[] = [];
    const listenerBatcher = new RunnerCommitBatcher({
      db: database.db,
      store,
      windowMs: 5_000,
      maxBatchSize: 10,
      onCommitted: () => {},
    });
    const unsubA = store.subscribe((evts) => {
      for (const e of evts) order.push(`A:${e.type}`);
      if (evts.some((e) => e.type === "pty.exited")) {
        listenerBatcher.enqueue(
          "r-reent",
          seqMsg(2, {
            type: "item.delta",
            threadId: "t1",
            turnId: "u1",
            itemId: "i1",
            delta: { type: "text", text: "pending" },
          }),
        );
        expect(store.headSeqRaw()).toBeGreaterThan(0);
        expect(store.headSeq()).toBeGreaterThan(0);
        expect(listenerBatcher.pendingCount).toBe(1);
      }
    });
    const unsubB = store.subscribe((evts) => {
      for (const e of evts) order.push(`B:${e.type}`);
    });
    try {
      store.append([
        { type: "pty.exited", sessionId: null, payload: { ptyId: "p-reent", exitCode: 0 } },
      ]);
      expect(order).toEqual(["A:pty.exited", "B:pty.exited"]);
      expect(listenerBatcher.pendingCount).toBe(1);
    } finally {
      unsubA();
      unsubB();
      listenerBatcher.dispose();
    }
  });
});
