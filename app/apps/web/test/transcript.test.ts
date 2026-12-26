import type { AgentEvent, Item, ItemRecord, SessionSnapshot, Turn } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { MockWorld } from "@/lib/api/mock/world";
import {
  activeTurn,
  applyAgentEvent,
  emptyTranscript,
  threadItems,
  transcriptFromSnapshot,
} from "@/lib/transcript/reducer";
import { buildTimeline, finalAssistantText, latestFollowups } from "@/lib/transcript/timeline";

const T = "t1";
const U = "u1";

function run(events: AgentEvent[]) {
  return events.reduce(
    (s, e, i) => applyAgentEvent(s, e, { seq: i + 1, ts: `2026-11-07T10:00:0${i}.000Z` }),
    emptyTranscript("s1"),
  );
}

describe("applyAgentEvent", () => {
  it("builds threads, turns and items and applies deltas", () => {
    const s = run([
      { type: "thread.started", thread: { id: T } },
      { type: "turn.started", threadId: T, turnId: U },
      {
        type: "item.started",
        threadId: T,
        turnId: U,
        item: { id: "a", kind: "assistant_message", status: "in_progress", text: "Hel" },
      },
      {
        type: "item.delta",
        threadId: T,
        turnId: U,
        itemId: "a",
        delta: { type: "text", text: "lo" },
      },
      {
        type: "item.started",
        threadId: T,
        turnId: U,
        item: {
          id: "c",
          kind: "tool_call",
          toolKind: "command",
          status: "in_progress",
          toolName: "Bash",
          command: "ls",
        },
      },
      {
        type: "item.delta",
        threadId: T,
        turnId: U,
        itemId: "c",
        delta: { type: "tool_output", text: "a.ts\n" },
      },
      {
        type: "item.delta",
        threadId: T,
        turnId: U,
        itemId: "c",
        delta: { type: "tool_output", text: "b.ts\n" },
      },
    ]);
    expect(s.rootThreadId).toBe(T);
    expect(s.seq).toBe(7);
    const items = threadItems(s, T).map((e) => e.item);
    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({ kind: "assistant_message", text: "Hello" });
    expect(items[1]).toMatchObject({ output: { text: "a.ts\nb.ts\n" } });
    expect(activeTurn(s, T)?.id).toBe(U);
  });

  it("completion replaces accumulated state and ends the turn", () => {
    const s = run([
      { type: "turn.started", threadId: T, turnId: U },
      {
        type: "item.started",
        threadId: T,
        turnId: U,
        item: { id: "a", kind: "assistant_message", status: "in_progress", text: "dra" },
      },
      {
        type: "item.completed",
        threadId: T,
        turnId: U,
        item: { id: "a", kind: "assistant_message", status: "completed", text: "Final" },
      },
      { type: "turn.completed", threadId: T, turnId: U },
    ]);
    expect(threadItems(s, T)).toHaveLength(1);
    expect(finalAssistantText(s, U)).toBe("Final");
    expect(activeTurn(s, T)).toBeNull();
    expect(s.turns[U]?.status).toBe("completed");
  });

  it("keeps threads, turns, and untouched item entry references across item deltas", () => {
    const before = run([
      { type: "thread.started", thread: { id: T } },
      { type: "turn.started", threadId: T, turnId: U },
      {
        type: "item.started",
        threadId: T,
        turnId: U,
        item: { id: "a", kind: "assistant_message", status: "in_progress", text: "Hel" },
      },
      {
        type: "item.completed",
        threadId: T,
        turnId: U,
        item: {
          id: "b",
          kind: "user_message",
          status: "completed",
          input: { text: "Hi", attachments: [] },
        },
      },
    ]);
    const after = applyAgentEvent(
      before,
      {
        type: "item.delta",
        threadId: T,
        turnId: U,
        itemId: "a",
        delta: { type: "text", text: "lo" },
      },
      { seq: before.seq + 1, ts: "2026-11-07T10:00:05.000Z" },
    );
    expect(after.threads).toBe(before.threads);
    expect(after.turns).toBe(before.turns);
    expect(after.items.b).toBe(before.items.b);
    expect(after.items.a).not.toBe(before.items.a);
    expect(after.items.a?.item).toMatchObject({ kind: "assistant_message", text: "Hello" });

    const sameNoop = applyAgentEvent(
      after,
      {
        type: "item.delta",
        threadId: T,
        turnId: U,
        itemId: "a",
        delta: { type: "tool_input", partialJson: "{}" },
      },
      { seq: after.seq, ts: "2026-11-07T10:00:06.000Z" },
    );
    expect(sameNoop).toBe(after);

    const bumpedNoop = applyAgentEvent(
      after,
      {
        type: "item.delta",
        threadId: T,
        turnId: U,
        itemId: "a",
        delta: { type: "tool_input", partialJson: "{}" },
      },
      { seq: after.seq + 1, ts: "2026-11-07T10:00:07.000Z" },
    );
    expect(bumpedNoop.seq).toBe(after.seq + 1);
    expect(bumpedNoop.threads).toBe(after.threads);
    expect(bumpedNoop.turns).toBe(after.turns);
    expect(bumpedNoop.items).toBe(after.items);
  });
});

describe("turn order", () => {
  // Turn ids are random, so a snapshot's turns can arrive in any order: here "a" is the latest.
  const at = (minute: number) => `2026-11-07T10:0${minute}:00.000Z`;
  const turn = (id: string, minute: number): Turn => ({
    id,
    threadId: T,
    sessionId: "s1",
    status: "completed",
    startedAt: at(minute),
    completedAt: at(minute),
    error: null,
    forkPoint: `fp-${id}`,
  });
  const record = (turnId: string, position: number, item: Item): ItemRecord => ({
    sessionId: "s1",
    threadId: T,
    turnId,
    position,
    item,
    createdAt: at(0),
    updatedAt: at(0),
  });
  const turnItems = (turnId: string, position: number): ItemRecord[] => [
    record(turnId, position, {
      id: `m-${turnId}`,
      kind: "assistant_message",
      status: "completed",
      text: turnId,
    }),
    record(turnId, position + 1, {
      id: `f-${turnId}`,
      kind: "followups",
      status: "completed",
      source: "agent",
      suggestions: [{ prompt: `after ${turnId}` }],
    }),
  ];
  const base = new MockWorld().sessionSnapshot("s-checkout");
  const snap: SessionSnapshot = {
    seq: 1,
    session: { ...base.session, id: "s1", rootThreadId: T },
    threads: [
      {
        id: T,
        sessionId: "s1",
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: at(0),
      },
    ],
    turns: [turn("a", 3), turn("b", 1), turn("c", 2)],
    items: [...turnItems("b", 0), ...turnItems("c", 2), ...turnItems("a", 4)],
    earlierTurns: 0,
  };

  it("builds a snapshot's turns in start order, whatever their ids", () => {
    const s = transcriptFromSnapshot(snap);
    expect(s.threads[T]?.turnIds).toEqual(["b", "c", "a"]);
    expect(latestFollowups(s, T)?.map((f) => f.prompt)).toEqual(["after a"]);
    const ends = buildTimeline(s, T).flatMap((r) =>
      r.type === "turn-end" ? [[r.turn.id, r.latest]] : [],
    );
    expect(ends).toEqual([
      ["b", false],
      ["c", false],
      ["a", true],
    ]);
  });
});
