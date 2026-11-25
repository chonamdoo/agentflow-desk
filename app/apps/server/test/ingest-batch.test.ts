import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, RunnerEvent, RunnerEventMessage } from "@codeden/contracts";
import { asc } from "drizzle-orm";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { items } from "../src/db/schema";
import {
  ingestRunnerEvent,
  ingestRunnerEventBatch,
  lastAckedSeq,
  MERGED_DELTA_MAX_CHARS,
  mergeStreamedDeltas,
} from "../src/events/ingest";
import { EventStore } from "../src/events/store";
import { sampleSession } from "./helpers";
import { removeTree } from "./support/remove-tree";

let dir: string;
const open: Database[] = [];

function freshStore(): { database: Database; store: EventStore } {
  const database = openDatabase(join(dir, `codeden-${open.length}.db`));
  open.push(database);
  const store = new EventStore(database.db);
  store.append([
    { type: "session.created", sessionId: "s1", payload: { session: sampleSession } },
    {
      type: "session.created",
      sessionId: "s2",
      payload: { session: { ...sampleSession, id: "s2" } },
    },
  ]);
  return { database, store };
}

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "codeden-ingest-batch-"));
});

afterEach(async () => {
  for (const database of open.splice(0)) database.close();
  await removeTree(dir);
});

let seq = 0;
const msg = (event: RunnerEvent): RunnerEventMessage => ({
  type: "event",
  seq: ++seq,
  ts: "2026-11-07T10:00:00.000Z",
  event,
});
const agent = (sessionId: string, event: AgentEvent) => msg({ kind: "agent", sessionId, event });
const text = (sessionId: string, itemId: string, t: string) =>
  agent(sessionId, {
    type: "item.delta",
    threadId: "t",
    turnId: "u",
    itemId,
    delta: { type: "text", text: t },
  });
const started = (sessionId: string, itemId: string) =>
  agent(sessionId, {
    type: "item.started",
    threadId: "t",
    turnId: "u",
    item: { id: itemId, kind: "assistant_message", status: "in_progress", text: "" },
  });

function script(): RunnerEventMessage[] {
  seq = 0;
  return [
    agent("s1", { type: "thread.started", thread: { id: "t" } }),
    agent("s2", { type: "thread.started", thread: { id: "t" } }),
    started("s1", "a"),
    started("s2", "b"),
    text("s1", "a", "one "),
    text("s2", "b", "uno "),
    text("s1", "a", "two "),
    text("s2", "b", "dos "),
    started("s1", "c"),
    text("s1", "a", "three"),
    text("s1", "c", "other"),
    msg({ kind: "runner.draining", reason: "upgrade" }),
    text("s2", "b", "tres"),
  ];
}

const transcript = (database: Database) =>
  database.db
    .select()
    .from(items)
    .orderBy(asc(items.sessionId), asc(items.position))
    .all()
    .map((row) => ({
      session: row.sessionId,
      id: row.id,
      text: (row.data as { text?: string }).text,
    }));

describe("mergeStreamedDeltas", () => {
  it("joins each session's run of deltas for one item and keeps every other event", () => {
    const merged = mergeStreamedDeltas(script());
    const shape = merged.map((m) =>
      m.event.kind === "agent" && m.event.event.type === "item.delta"
        ? `${m.event.sessionId}:${m.event.event.itemId}:${(m.event.event.delta as { text: string }).text}`
        : m.event.kind === "agent"
          ? `${m.event.sessionId}:${m.event.event.type}`
          : m.event.kind,
    );
    expect(shape).toEqual([
      "s1:thread.started",
      "s2:thread.started",
      "s1:item.started",
      "s2:item.started",
      "s1:a:one two ",
      "s2:b:uno dos ",
      "s1:item.started",
      "s1:a:three",
      "s1:c:other",
      "runner.draining",
      "s2:b:tres",
    ]);
  });

  it("splits a long run of one item's deltas into merged events within the cap, in order", () => {
    seq = 0;
    const pieces = Array.from({ length: 256 }, (_, i) =>
      String.fromCharCode(97 + (i % 26)).repeat(1024 * (1 + (i % 5))),
    );
    const merged = mergeStreamedDeltas(pieces.map((p) => text("s1", "a", p)));
    const texts = merged.map((m) =>
      m.event.kind === "agent" && m.event.event.type === "item.delta"
        ? (m.event.event.delta as { text: string }).text
        : "",
    );
    const total = pieces.join("").length;
    expect(texts.length).toBeGreaterThanOrEqual(Math.ceil(total / MERGED_DELTA_MAX_CHARS));
    expect(texts.length).toBeLessThan(pieces.length);
    for (const t of texts) expect(t.length).toBeLessThanOrEqual(MERGED_DELTA_MAX_CHARS);
    expect(texts.join("")).toBe(pieces.join(""));
    const seqs = merged.map((m) => m.seq);
    expect(seqs).toEqual([...seqs].sort((a, b) => a - b));
    expect(seqs.at(-1)).toBe(256);
  });
});

describe("ingestRunnerEventBatch", () => {
  it("projects the same transcript as storing each event on its own, in one commit with fewer stored deltas", () => {
    const one = freshStore();
    for (const m of script()) ingestRunnerEvent(one.database.db, one.store, "r1", m);
    const batch = freshStore();
    const result = ingestRunnerEventBatch(batch.database.db, batch.store, "r1", script());

    expect(transcript(batch.database)).toEqual(transcript(one.database));
    expect(transcript(batch.database).map((r) => r.text)).toEqual([
      "one two three",
      "other",
      "uno dos tres",
    ]);
    expect(result.maxAckSeq).toBe(13);
    expect(result.entries).toHaveLength(13);
    expect(result.entries.every((e) => e.stored)).toBe(true);
    expect(lastAckedSeq(batch.database.db, "r1")).toBe(13);
    expect(batch.store.headSeq()).toBeLessThan(one.store.headSeq());
  });

  it("skips events at or below the stored ack position during reconnect replay", () => {
    const { database, store } = freshStore();
    const events = script();
    ingestRunnerEventBatch(database.db, store, "r1", events.slice(0, 6));
    const head = store.headSeq();
    const replay = ingestRunnerEventBatch(database.db, store, "r1", events.slice(0, 6));
    expect(replay.events).toEqual([]);
    expect(replay.entries.every((e) => !e.stored)).toBe(true);
    expect(replay.maxAckSeq).toBe(6);
    expect(store.headSeq()).toBe(head);

    ingestRunnerEventBatch(database.db, store, "r1", events.slice(3));
    expect(transcript(database).map((r) => r.text)).toEqual([
      "one two three",
      "other",
      "uno dos tres",
    ]);
  });

  it("drops merged deltas of an untrusted runner for sessions not routed to it and marks every entry refused", () => {
    const { database, store } = freshStore();
    seq = 0;
    const result = ingestRunnerEventBatch(
      database.db,
      store,
      "r-sbx",
      [text("s1", "a", "one "), text("s1", "a", "two")],
      { recordId: "rn-1", untrusted: true },
    );
    expect(result.events).toEqual([]);
    expect(result.entries.map((e) => ({ stored: e.stored, refused: e.refused }))).toEqual([
      { stored: false, refused: "session s1 is not routed to this runner" },
      { stored: false, refused: "session s1 is not routed to this runner" },
    ]);
    expect(lastAckedSeq(database.db, "r-sbx")).toBe(2);
  });

  it("refuses a second exit of an untrusted runner's pty in the same batch", () => {
    const { database, store } = freshStore();
    seq = 0;
    const exit = () => msg({ kind: "pty.exited", ptyId: "p1", exitCode: 0 });
    const result = ingestRunnerEventBatch(database.db, store, "r-sbx", [exit(), exit()], {
      recordId: "rn-1",
      untrusted: true,
      ownsPty: (ptyId) => ptyId === "p1",
    });
    expect(
      result.entries.map((e) => ({ seq: e.ackSeq, stored: e.stored, refused: e.refused })),
    ).toEqual([
      { seq: 1, stored: true, refused: undefined },
      { seq: 2, stored: false, refused: "pty p1 is not open on this runner" },
    ]);
    expect(result.events.filter((e) => e.type === "pty.exited")).toHaveLength(1);
    expect(lastAckedSeq(database.db, "r-sbx")).toBe(2);
  });
});
