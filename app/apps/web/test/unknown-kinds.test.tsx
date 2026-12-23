import {
  type AgentEvent,
  EventEnvelope,
  Item,
  SessionSnapshot,
  TranscriptMessage,
  Turn,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { TimelineRowView } from "@/components/thread/timeline-row";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { MockWorld } from "@/lib/api/mock/world";
import { applyAgentEvent, emptyTranscript, transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";
import { useLocaleStore } from "@/stores/locale";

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

  it("says in the transcript that it cannot show the item, naming its kind", () => {
    useLocaleStore.setState({ language: "en" });
    const wire = wireSnapshot();
    const rows = buildTimeline(
      transcriptFromSnapshot(SessionSnapshot.parse(wire)),
      wire.items.at(-1)?.threadId ?? "",
    );
    const card = rows.find((row) => row.type === "card" && row.item.id === "cc_1");
    if (!card) throw new Error("no row for the unknown item");
    render(<TimelineRowView row={card} sessionId="s-checkout" />);
    expect(screen.getByText("This app can't show this item yet")).toBeTruthy();
    expect(screen.getByText("completion_check")).toBeTruthy();
  });

  it.each([
    ["completed", "A kind of turn this app doesn't know"],
    ["failed", "Turn failed · boom · A kind of turn this app doesn't know"],
    ["interrupted", "Interrupted · A kind of turn this app doesn't know"],
  ])("marks a live %s turn of an unknown kind", (status, text) => {
    useLocaleStore.setState({ language: "en" });
    const ts = "2026-12-23T00:00:00.000Z";
    const live = (type: string, payload: object) => {
      const envelope = EventEnvelope.parse({ seq: 1, sessionId: "s", ts, type, payload });
      return envelope.payload as AgentEvent;
    };
    const end = {
      completed: { type: "turn.completed" },
      failed: { type: "turn.failed", error: { kind: "fatal", message: "boom" } },
      interrupted: { type: "turn.interrupted", reason: "user" },
    }[status as "completed" | "failed" | "interrupted"];
    const events = [
      live("agent.thread.started", { type: "thread.started", thread: { id: "t" } }),
      live("agent.turn.started", {
        type: "turn.started",
        sessionId: "s",
        threadId: "t",
        turnId: "u",
        turn: { id: "u", threadId: "t", status: "running", kind: "completion_check" },
      }),
      live("agent.item.completed", {
        type: "item.completed",
        threadId: "t",
        turnId: "u",
        item: { id: "a", kind: "assistant_message", status: "completed", text: "answer" },
      }),
      live(`agent.${end.type}`, { ...end, threadId: "t", turnId: "u" }),
    ];
    const state = events.reduce(
      (current, event, index) => applyAgentEvent(current, event, { seq: index + 1, ts }),
      emptyTranscript("s"),
    );
    const row = buildTimeline(state, "t").find((entry) => entry.type === "turn-end");
    if (!row) throw new Error("no turn footer");
    render(
      <ClientProvider client={createMockClient()}>
        <QueryClientProvider client={new QueryClient()}>
          <TimelineRowView row={row} sessionId="s" />
        </QueryClientProvider>
      </ClientProvider>,
    );
    expect(document.body.textContent).toContain(text);
  });

  it("reads the turn kind the server nests in the turn, and still refuses a non-string one", () => {
    const envelope = (kind: unknown) =>
      EventEnvelope.safeParse({
        seq: 1,
        sessionId: "s",
        ts: "2026-12-23T00:00:00.000Z",
        type: "agent.turn.started",
        payload: { type: "turn.started", threadId: "t", turnId: "u", turn: { id: "u", kind } },
      });
    expect(envelope("compact").data?.payload).toMatchObject({ kind: "compact" });
    expect(envelope("send").data?.payload).toMatchObject({ kind: "work" });
    expect(envelope(null).success).toBe(true);
    expect(envelope(3).success).toBe(false);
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
