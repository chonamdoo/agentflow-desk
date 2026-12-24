import { EventEnvelope, Item, SessionSnapshot, TranscriptMessage, Turn } from "@codeden/contracts";
import { cleanup } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { MockWorld } from "@/lib/api/mock/world";
import { applyAgentEvent, transcriptFromSnapshot } from "@/lib/transcript/reducer";

const unknownItem = {
  id: "cc_1",
  kind: "completion_check",
  state: "reported",
  status: null,
};

function wireSnapshot() {
  const world = new MockWorld();
  const snapshot = world.sessionSnapshot("s-checkout");
  const last = snapshot.items.at(-1);
  if (!last) throw new Error("fixture has no items");
  return {
    ...snapshot,
    turns: snapshot.turns.map((turn) =>
      turn.id === last.turnId ? { ...turn, kind: "completion_check" } : turn,
    ),
    items: [...snapshot.items, { ...last, position: last.position + 1, item: unknownItem }],
  };
}

afterEach(cleanup);

describe("an item or turn kind this app does not know", () => {
  it("still opens the conversation from a snapshot, keeping every other item", () => {
    const wire = wireSnapshot();
    const parsed = SessionSnapshot.parse(wire);
    expect(parsed.items).toHaveLength(wire.items.length);
    expect(parsed.items.slice(0, -1).map((entry) => entry.item.id)).toEqual(
      wire.items.slice(0, -1).map((entry) => entry.item.id),
    );
    expect(parsed.items.at(-1)?.item).toMatchObject({
      id: "cc_1",
      kind: "notice",
      data: { kind: "completion_check" },
    });
    expect(parsed.turns.some((turn) => turn.kind === "unknown")).toBe(true);
  });

  it("applies the live events and the watched transcript", () => {
    const wire = wireSnapshot();
    const entry = wire.items.at(-1);
    if (!entry) throw new Error("fixture has no items");
    const envelope = EventEnvelope.parse({
      seq: 1,
      sessionId: entry.sessionId,
      ts: entry.createdAt,
      type: "agent.item.completed",
      payload: {
        type: "item.completed",
        threadId: entry.threadId,
        turnId: entry.turnId,
        item: unknownItem,
      },
    });
    if (envelope.type !== "agent.item.completed") throw new Error(envelope.type);
    const before = transcriptFromSnapshot(SessionSnapshot.parse({ ...wire, items: [] }));
    const after = applyAgentEvent(before, envelope.payload, {
      seq: before.seq + 1,
      ts: entry.createdAt,
    });
    expect(after.items.cc_1?.item.kind).toBe("notice");
    expect(
      TranscriptMessage.safeParse({
        type: "transcript",
        sessionId: entry.sessionId,
        seq: 1,
        threads: wire.threads,
        turns: wire.turns,
        items: wire.items,
      }).success,
    ).toBe(true);
  });

  it("still rejects bad data of a known kind", () => {
    expect(
      Item.safeParse({ id: "a", kind: "assistant_message", status: "completed" }).success,
    ).toBe(false);
    expect(Item.safeParse({ id: "a", kind: "tool_call", status: "completed" }).success).toBe(false);
    expect(Item.safeParse({ kind: "completion_check" }).success).toBe(false);
    expect(Item.safeParse({ id: "a", status: "completed" }).success).toBe(false);
    expect(
      Turn.safeParse({ id: "u", sessionId: "s", threadId: "t", status: "running", kind: 3 })
        .success,
    ).toBe(false);
  });
});
