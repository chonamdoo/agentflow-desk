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

      expect(seenOrder).toEqual([
        "agent.item.delta",
        "agent.item.delta",
        "agent.item.delta",
        "pty.exited",
      ]);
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
});
