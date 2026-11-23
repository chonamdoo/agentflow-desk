import { agentEventToNewEvent, SessionSnapshot } from "@codeden/contracts";
import type { EventStore } from "../../src/events/store";
import { sampleSessionEvent } from "../helpers";

export const snapshotEvent = (e: Parameters<typeof agentEventToNewEvent>[1]) =>
  agentEventToNewEvent("s1", e);

/** Session s1 with root thread t1 and no turns yet. */
export function seedSession(store: EventStore) {
  store.append(sampleSessionEvent().slice(0, 2));
}

/** Root turn `u<n>`: a message and a reply (`in-<n>`, `out-<n>`). */
export function rootTurn(store: EventStore, n: number, reply = `Reply ${n}`) {
  const turnId = `u${n}`;
  store.append([
    snapshotEvent({ type: "turn.started", threadId: "t1", turnId }),
    snapshotEvent({
      type: "item.completed",
      threadId: "t1",
      turnId,
      item: {
        id: `in-${n}`,
        kind: "user_message",
        status: "completed",
        input: { text: `Message ${n}`, attachments: [] },
      },
    }),
    snapshotEvent({
      type: "item.completed",
      threadId: "t1",
      turnId,
      item: { id: `out-${n}`, kind: "assistant_message", status: "completed", text: reply },
    }),
    snapshotEvent({ type: "turn.completed", threadId: "t1", turnId }),
  ]);
}

/** Root turn `u<n>` that runs a subagent (card `sub-<n>`, thread `c<n>`, its item `c<n>-msg`). */
export function subagentTurn(store: EventStore, n: number) {
  const turnId = `u${n}`;
  const child = `c${n}`;
  const card = {
    id: `sub-${n}`,
    kind: "subagent" as const,
    childThreadId: child,
    agentType: "reviewer",
  };
  store.append([
    snapshotEvent({ type: "turn.started", threadId: "t1", turnId }),
    snapshotEvent({
      type: "thread.started",
      thread: { id: child, parentThreadId: "t1", parentItemId: card.id, agentType: "reviewer" },
    }),
    snapshotEvent({
      type: "item.started",
      threadId: "t1",
      turnId,
      item: { ...card, status: "in_progress" },
    }),
    snapshotEvent({ type: "turn.started", threadId: child, turnId: `${child}-turn` }),
    snapshotEvent({
      type: "item.completed",
      threadId: child,
      turnId: `${child}-turn`,
      item: { id: `${child}-msg`, kind: "assistant_message", status: "completed", text: "Done" },
    }),
    snapshotEvent({ type: "turn.completed", threadId: child, turnId: `${child}-turn` }),
    snapshotEvent({
      type: "item.completed",
      threadId: "t1",
      turnId,
      item: { ...card, status: "completed" },
    }),
    snapshotEvent({ type: "turn.completed", threadId: "t1", turnId }),
  ]);
}

export const parse = (v: unknown) => SessionSnapshot.parse(v);
/** Turn ids, sorted: a root turn and its subagent's can start in the same millisecond. */
export const turnIds = (snap: SessionSnapshot) => snap.turns.map((t) => t.id).sort();
