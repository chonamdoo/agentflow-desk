import type { AgentEvent, Item, ItemRecord, SessionSnapshot, Turn } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { MockWorld } from "@/lib/api/mock/world";
import { applyTranscriptMessage } from "@/lib/transcript/apply-transcript";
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

  it("moves a replaced unfinished-answer item below later tool cards in live and snapshot updates", () => {
    const base = new MockWorld().sessionSnapshot("s-checkout");
    const earlyId = "unfinished-answer:t1";
    const initial: SessionSnapshot = {
      seq: 1,
      session: { ...base.session, id: "s-early", rootThreadId: T },
      threads: [
        {
          id: T,
          sessionId: "s-early",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: at(0),
        },
      ],
      turns: [
        {
          id: "t1",
          sessionId: "s-early",
          threadId: T,
          kind: "messages",
          status: "running",
          startedAt: at(0),
          completedAt: null,
          error: null,
          forkPoint: null,
          stopReason: null,
        },
      ],
      items: [
        {
          sessionId: "s-early",
          id: earlyId,
          threadId: T,
          turnId: "t1",
          position: 2,
          kind: "assistant_message",
          status: "completed",
          item: {
            id: earlyId,
            kind: "assistant_message",
            status: "completed",
            text: "Early leader answer.",
          },
          createdAt: at(1),
          updatedAt: at(1),
        },
        {
          sessionId: "s-early",
          id: "tool-1",
          threadId: T,
          turnId: "t1",
          position: 3,
          kind: "tool_call",
          status: "completed",
          item: {
            id: "tool-1",
            kind: "tool_call",
            status: "completed",
            name: "Bash",
            input: { command: "echo ok" },
          },
          createdAt: at(2),
          updatedAt: at(2),
        },
      ],
      earlierTurns: 0,
    };

    const s0 = transcriptFromSnapshot(initial);
    const live = applyAgentEvent(
      s0,
      {
        type: "item.completed",
        sessionId: "s-early",
        threadId: T,
        turnId: "t1",
        item: {
          id: earlyId,
          kind: "assistant_message",
          status: "completed",
          text: "Final answer after wake.",
        },
      },
      { seq: 2, ts: at(3) },
    );
    expect(live.threads[T]?.itemIds).toEqual(["tool-1", earlyId]);
    expect(live.items[earlyId]?.createdAt).toBe(at(3));
    expect(live.items[earlyId]?.position).toBeUndefined();

    const applied = applyTranscriptMessage(s0, {
      type: "transcript",
      sessionId: "s-early",
      seq: 2,
      threads: [],
      turns: [],
      items: [
        {
          sessionId: "s-early",
          id: earlyId,
          threadId: T,
          turnId: "t1",
          position: 4,
          kind: "assistant_message",
          status: "completed",
          item: {
            id: earlyId,
            kind: "assistant_message",
            status: "completed",
            text: "Final answer after wake.",
          },
          createdAt: at(3),
          updatedAt: at(3),
        },
      ],
    });
    expect(applied.threads[T]?.itemIds).toEqual(["tool-1", earlyId]);
    expect(applied.items[earlyId]?.position).toBe(4);
  });

  it("moves an unfinished-answer item below later tool cards even when completed text is identical", () => {
    const base = new MockWorld().sessionSnapshot("s-checkout");
    const earlyId = "unfinished-answer:t1";
    const initial: SessionSnapshot = {
      seq: 1,
      session: { ...base.session, id: "s-early-same", rootThreadId: T },
      threads: [
        {
          id: T,
          sessionId: "s-early-same",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: at(0),
        },
      ],
      turns: [
        {
          id: "t1",
          sessionId: "s-early-same",
          threadId: T,
          kind: "messages",
          status: "running",
          startedAt: at(0),
          completedAt: null,
          error: null,
          forkPoint: null,
          stopReason: null,
        },
      ],
      items: [
        {
          sessionId: "s-early-same",
          id: earlyId,
          threadId: T,
          turnId: "t1",
          position: 2,
          kind: "assistant_message",
          status: "completed",
          item: {
            id: earlyId,
            kind: "assistant_message",
            status: "completed",
            text: "Same answer A.",
          },
          createdAt: at(1),
          updatedAt: at(1),
        },
        {
          sessionId: "s-early-same",
          id: "tool-1",
          threadId: T,
          turnId: "t1",
          position: 3,
          kind: "tool_call",
          status: "completed",
          item: {
            id: "tool-1",
            kind: "tool_call",
            status: "completed",
            name: "Bash",
            input: { command: "echo ok" },
          },
          createdAt: at(2),
          updatedAt: at(2),
        },
      ],
      earlierTurns: 0,
    };

    const s0 = transcriptFromSnapshot(initial);
    const live = applyAgentEvent(
      s0,
      {
        type: "item.completed",
        sessionId: "s-early-same",
        threadId: T,
        turnId: "t1",
        item: {
          id: earlyId,
          kind: "assistant_message",
          status: "completed",
          text: "Same answer A.",
        },
      },
      { seq: 2, ts: at(3) },
    );
    expect(live.threads[T]?.itemIds).toEqual(["tool-1", earlyId]);
    expect(live.items[earlyId]?.createdAt).toBe(at(3));
    expect(live.items[earlyId]?.position).toBeUndefined();
  });

  it("keeps a reordered unfinished-answer item before items from later turns", () => {
    const base = new MockWorld().sessionSnapshot("s-checkout");
    const earlyId = "unfinished-answer:t1";
    const initial: SessionSnapshot = {
      seq: 1,
      session: { ...base.session, id: "s-early-next-turn", rootThreadId: T },
      threads: [
        {
          id: T,
          sessionId: "s-early-next-turn",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: at(0),
        },
      ],
      turns: [
        {
          id: "t1",
          sessionId: "s-early-next-turn",
          threadId: T,
          kind: "messages",
          status: "running",
          startedAt: at(0),
          completedAt: null,
          error: null,
          forkPoint: null,
          stopReason: null,
        },
        {
          id: "t2",
          sessionId: "s-early-next-turn",
          threadId: T,
          kind: "messages",
          status: "running",
          startedAt: at(3),
          completedAt: null,
          error: null,
          forkPoint: null,
          stopReason: null,
        },
      ],
      items: [
        {
          sessionId: "s-early-next-turn",
          id: "user-1",
          threadId: T,
          turnId: "t1",
          position: 1,
          kind: "user_message",
          status: "completed",
          item: {
            id: "user-1",
            kind: "user_message",
            status: "completed",
            input: { text: "turn 1", attachments: [] },
          },
          createdAt: at(0),
          updatedAt: at(0),
        },
        {
          sessionId: "s-early-next-turn",
          id: earlyId,
          threadId: T,
          turnId: "t1",
          position: 2,
          kind: "assistant_message",
          status: "completed",
          item: {
            id: earlyId,
            kind: "assistant_message",
            status: "completed",
            text: "Same answer A.",
          },
          createdAt: at(1),
          updatedAt: at(1),
        },
        {
          sessionId: "s-early-next-turn",
          id: "tool-1",
          threadId: T,
          turnId: "t1",
          position: 3,
          kind: "tool_call",
          status: "completed",
          item: {
            id: "tool-1",
            kind: "tool_call",
            status: "completed",
            name: "Bash",
            input: { command: "echo ok" },
          },
          createdAt: at(2),
          updatedAt: at(2),
        },
        {
          sessionId: "s-early-next-turn",
          id: "user-2",
          threadId: T,
          turnId: "t2",
          position: 4,
          kind: "user_message",
          status: "completed",
          item: {
            id: "user-2",
            kind: "user_message",
            status: "completed",
            input: { text: "turn 2", attachments: [] },
          },
          createdAt: at(3),
          updatedAt: at(3),
        },
      ],
      earlierTurns: 0,
    };

    const s0 = transcriptFromSnapshot(initial);
    const live = applyAgentEvent(
      s0,
      {
        type: "item.completed",
        sessionId: "s-early-next-turn",
        threadId: T,
        turnId: "t1",
        item: {
          id: earlyId,
          kind: "assistant_message",
          status: "completed",
          text: "Same answer A.",
        },
      },
      { seq: 2, ts: at(4) },
    );
    expect(live.threads[T]?.itemIds).toEqual(["user-1", "tool-1", earlyId, "user-2"]);
    expect(live.items[earlyId]?.createdAt).toBe(at(3));
    expect(live.items[earlyId]?.position).toBeUndefined();
  });

  it("updates and reorders an unfinished-answer item on an interrupted turn", () => {
    const base = new MockWorld().sessionSnapshot("s-checkout");
    const earlyId = "unfinished-answer:t1";
    const initial: SessionSnapshot = {
      seq: 1,
      session: { ...base.session, id: "s-int-live", rootThreadId: T },
      threads: [
        {
          id: T,
          sessionId: "s-int-live",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: at(0),
        },
      ],
      turns: [
        {
          id: "t1",
          sessionId: "s-int-live",
          threadId: T,
          kind: "messages",
          status: "interrupted",
          startedAt: at(0),
          completedAt: at(3),
          error: null,
          forkPoint: null,
          stopReason: "user_stop",
        },
        {
          id: "t2",
          sessionId: "s-int-live",
          threadId: T,
          kind: "messages",
          status: "running",
          startedAt: at(3),
          completedAt: null,
          error: null,
          forkPoint: null,
          stopReason: null,
        },
      ],
      items: [
        {
          sessionId: "s-int-live",
          id: "user-1",
          threadId: T,
          turnId: "t1",
          position: 1,
          kind: "user_message",
          status: "completed",
          item: {
            id: "user-1",
            kind: "user_message",
            status: "completed",
            input: { text: "turn 1", attachments: [] },
          },
          createdAt: at(0),
          updatedAt: at(0),
        },
        {
          sessionId: "s-int-live",
          id: earlyId,
          threadId: T,
          turnId: "t1",
          position: 2,
          kind: "assistant_message",
          status: "completed",
          item: {
            id: earlyId,
            kind: "assistant_message",
            status: "completed",
            text: "Early A.",
          },
          createdAt: at(1),
          updatedAt: at(1),
        },
        {
          sessionId: "s-int-live",
          id: "tool-1",
          threadId: T,
          turnId: "t1",
          position: 3,
          kind: "tool_call",
          status: "completed",
          item: {
            id: "tool-1",
            kind: "tool_call",
            status: "completed",
            name: "Bash",
            input: { command: "echo ok" },
          },
          createdAt: at(2),
          updatedAt: at(2),
        },
        {
          sessionId: "s-int-live",
          id: "user-2",
          threadId: T,
          turnId: "t2",
          position: 4,
          kind: "user_message",
          status: "completed",
          item: {
            id: "user-2",
            kind: "user_message",
            status: "completed",
            input: { text: "turn 2", attachments: [] },
          },
          createdAt: at(3),
          updatedAt: at(3),
        },
      ],
      earlierTurns: 0,
    };

    const s0 = transcriptFromSnapshot(initial);
    const live = applyAgentEvent(
      s0,
      {
        type: "item.completed",
        sessionId: "s-int-live",
        threadId: T,
        turnId: "t1",
        item: {
          id: earlyId,
          kind: "assistant_message",
          status: "completed",
          text: "Answer B.",
        },
      },
      { seq: 2, ts: at(4) },
    );
    expect(live.threads[T]?.itemIds).toEqual(["user-1", "tool-1", earlyId, "user-2"]);
    expect(live.items[earlyId]?.item).toMatchObject({ text: "Answer B." });
    expect(live.items[earlyId]?.createdAt).toBe(at(3));
    expect(live.items[earlyId]?.position).toBeUndefined();
  });

  it("inserts a brand-new unfinished-answer item before items from later turns", () => {
    const base = new MockWorld().sessionSnapshot("s-checkout");
    const earlyId = "unfinished-answer:t1";
    const initial: SessionSnapshot = {
      seq: 1,
      session: { ...base.session, id: "s-new-before-t2", rootThreadId: T },
      threads: [
        {
          id: T,
          sessionId: "s-new-before-t2",
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          createdAt: at(0),
        },
      ],
      turns: [
        {
          id: "t1",
          sessionId: "s-new-before-t2",
          threadId: T,
          kind: "messages",
          status: "interrupted",
          startedAt: at(0),
          completedAt: at(2),
          error: null,
          forkPoint: null,
          stopReason: "system_interrupted",
        },
        {
          id: "t2",
          sessionId: "s-new-before-t2",
          threadId: T,
          kind: "messages",
          status: "running",
          startedAt: at(2),
          completedAt: null,
          error: null,
          forkPoint: null,
          stopReason: null,
        },
      ],
      items: [
        {
          sessionId: "s-new-before-t2",
          id: "user-1",
          threadId: T,
          turnId: "t1",
          position: 1,
          kind: "user_message",
          status: "completed",
          item: {
            id: "user-1",
            kind: "user_message",
            status: "completed",
            input: { text: "turn 1", attachments: [] },
          },
          createdAt: at(0),
          updatedAt: at(0),
        },
        {
          sessionId: "s-new-before-t2",
          id: "tool-1",
          threadId: T,
          turnId: "t1",
          position: 2,
          kind: "tool_call",
          status: "completed",
          item: {
            id: "tool-1",
            kind: "tool_call",
            status: "completed",
            name: "Bash",
            input: { command: "echo ok" },
          },
          createdAt: at(1),
          updatedAt: at(1),
        },
        {
          sessionId: "s-new-before-t2",
          id: "user-2",
          threadId: T,
          turnId: "t2",
          position: 3,
          kind: "user_message",
          status: "completed",
          item: {
            id: "user-2",
            kind: "user_message",
            status: "completed",
            input: { text: "turn 2", attachments: [] },
          },
          createdAt: at(2),
          updatedAt: at(2),
        },
      ],
      earlierTurns: 0,
    };

    const s0 = transcriptFromSnapshot(initial);
    const live = applyAgentEvent(
      s0,
      {
        type: "item.completed",
        sessionId: "s-new-before-t2",
        threadId: T,
        turnId: "t1",
        item: {
          id: earlyId,
          kind: "assistant_message",
          status: "completed",
          text: "First save after interrupt.",
        },
      },
      { seq: 2, ts: at(3) },
    );
    expect(live.threads[T]?.itemIds).toEqual(["user-1", "tool-1", earlyId, "user-2"]);
    expect(live.items[earlyId]?.createdAt).toBe(at(2));
  });
});
