import type { Item, TranscriptMessage } from "@codeden/contracts";
import {
  byStart,
  hasEarlierTurns,
  type ItemEntry,
  isTerminalItemStatus,
  isTerminalTurnStatus,
  type ThreadState,
  type TranscriptState,
  type TurnState,
} from "./reducer";
import { sanitizeSubagentItem } from "./subagent-control";

function resolveTranscriptTurn(
  existing: TurnState | undefined,
  incoming: TranscriptMessage["turns"][number],
  sameSeq: boolean,
): TurnState {
  if (existing && isTerminalTurnStatus(existing.status) && incoming.status === "running") {
    return existing;
  }
  if (sameSeq && existing?.status === "interrupted" && incoming.status === "completed") {
    return existing;
  }
  return {
    id: incoming.id,
    threadId: incoming.threadId,
    status: incoming.status,
    startedAt: incoming.startedAt,
    rowId: incoming.rowId ?? existing?.rowId,
    completedAt: incoming.completedAt,
    error: incoming.error,
    forkPoint: incoming.forkPoint ?? existing?.forkPoint ?? null,
    kind: incoming.kind ?? null,
  };
}

function resolveTranscriptItem(
  ownerTurn: TurnState | undefined,
  existing: ItemEntry | undefined,
  incoming: Item,
  sameSeq: boolean,
): Item {
  if (ownerTurn?.status === "interrupted") {
    if (incoming.status === "in_progress") {
      return sanitizeSubagentItem({ ...incoming, status: "cancelled" });
    }
    if (sameSeq && existing?.item.status === "cancelled" && incoming.status !== "cancelled") {
      return sanitizeSubagentItem(existing.item);
    }
  }
  if (existing && isTerminalItemStatus(existing.item.status) && incoming.status === "in_progress") {
    return sanitizeSubagentItem(existing.item);
  }
  return sanitizeSubagentItem(incoming);
}

/**
 * Apply a `transcript` message from `watch_session`: the latest state of every thread, turn
 * and item that changed, replaced by id. New items are placed by their thread position.
 * Returns a new state object; never mutates `prev`.
 */
export function applyTranscriptMessage(
  prev: TranscriptState,
  msg: TranscriptMessage,
): TranscriptState {
  if (msg.seq < prev.seq) return prev;
  const sameSeq = msg.seq === prev.seq;
  const state: TranscriptState = {
    ...prev,
    seq: Math.max(prev.seq, msg.seq),
    threads: { ...prev.threads },
    turns: { ...prev.turns },
    items: { ...prev.items },
  };
  // A transcript holding only the latest turns ignores changes to root turns before them (a late
  // update to an old item): those arrive, current, with their page.
  const placeThreadItem = (threadId: string, itemId: string, position: number) => {
    const t = thread(threadId);
    const prevIdx = t.itemIds.indexOf(itemId);
    if (prevIdx !== -1) t.itemIds.splice(prevIdx, 1);
    const at = t.itemIds.findIndex((id) => (state.items[id]?.position ?? -1) > position);
    if (at === -1) t.itemIds.push(itemId);
    else t.itemIds.splice(at, 0, itemId);
  };
  const root = prev.rootThreadId ? prev.threads[prev.rootThreadId] : undefined;
  const partial = hasEarlierTurns(prev) && root !== undefined;
  const firstTurn = root ? prev.turns[root.turnIds[0] ?? ""] : undefined;
  const firstPosition = root ? prev.items[root.itemIds[0] ?? ""]?.position : undefined;
  const touched = new Set<string>();
  const thread = (id: string): ThreadState => {
    const existing = state.threads[id];
    if (existing && touched.has(id)) return existing;
    const copy: ThreadState = existing
      ? { ...existing, itemIds: [...existing.itemIds], turnIds: [...existing.turnIds] }
      : {
          id,
          parentThreadId: null,
          parentItemId: null,
          title: null,
          agentType: null,
          itemIds: [],
          turnIds: [],
        };
    state.threads[id] = copy;
    touched.add(id);
    return copy;
  };

  for (const t of msg.threads) {
    if (partial && t.id !== root.id && t.parentThreadId !== null) continue;
    const copy = thread(t.id);
    copy.parentThreadId = t.parentThreadId;
    copy.parentItemId = t.parentItemId;
    copy.title = t.title;
    copy.agentType = t.agentType;
    if (!t.parentThreadId && !state.rootThreadId) state.rootThreadId = t.id;
  }
  for (const turn of msg.turns) {
    if (partial && turn.threadId !== root.id) continue;
    const unloaded =
      partial &&
      turn.threadId === root?.id &&
      !prev.turns[turn.id] &&
      firstTurn !== undefined &&
      byStart(turn, firstTurn) <= 0;
    if (unloaded) continue;
    state.turns[turn.id] = resolveTranscriptTurn(prev.turns[turn.id], turn, sameSeq);
    const t = thread(turn.threadId);
    if (!t.turnIds.includes(turn.id)) {
      // Placed by start time, so the thread's last turn stays its latest one.
      const at = t.turnIds.findIndex((id) => {
        const other = state.turns[id];
        return other !== undefined && byStart(other, turn) > 0;
      });
      if (at === -1) t.turnIds.push(turn.id);
      else t.turnIds.splice(at, 0, turn.id);
    }
    if (!state.rootThreadId) state.rootThreadId = turn.threadId;
  }
  const rejectedRootItems = new Set<string>();
  for (const r of msg.items) {
    if (partial && r.threadId !== root.id) continue;
    const existing = state.items[r.item.id];
    const unloaded =
      partial &&
      !existing &&
      r.threadId === root?.id &&
      (!state.turns[r.turnId] || (firstPosition !== undefined && r.position < firstPosition));
    if (unloaded) {
      rejectedRootItems.add(r.item.id);
      continue;
    }
    state.items[r.item.id] = {
      item: resolveTranscriptItem(state.turns[r.turnId], existing, r.item, sameSeq),
      threadId: r.threadId,
      turnId: r.turnId,
      position: r.position,
    };
    if (existing && existing.position === r.position) continue;
    placeThreadItem(r.threadId, r.item.id, r.position);
  }
  if (partial) {
    const childThreads = msg.threads.filter((t) => t.id !== root.id && t.parentThreadId !== null);
    const acceptedThreads = new Set<string>();
    let added = true;
    while (added) {
      added = false;
      for (const t of childThreads) {
        if (acceptedThreads.has(t.id)) continue;
        const parentAllowed = t.parentItemId === null || !rejectedRootItems.has(t.parentItemId);
        const alreadyLoaded = Boolean(prev.threads[t.id]);
        const linksLoadedParent =
          parentAllowed &&
          ((t.parentItemId !== null && Boolean(state.items[t.parentItemId])) ||
            (t.parentThreadId !== root.id &&
              t.parentThreadId !== null &&
              Boolean(state.threads[t.parentThreadId])) ||
            (t.parentThreadId === root.id &&
              !t.parentItemId &&
              Object.values(state.items).some(
                (entry) => entry.item.kind === "subagent" && entry.item.childThreadId === t.id,
              )) ||
            (t.parentThreadId === root.id &&
              firstTurn !== undefined &&
              t.createdAt >= firstTurn.startedAt));
        if (!alreadyLoaded && !linksLoadedParent) continue;
        const copy = thread(t.id);
        copy.parentThreadId = t.parentThreadId;
        copy.parentItemId = t.parentItemId;
        copy.title = t.title;
        copy.agentType = t.agentType;
        acceptedThreads.add(t.id);
        added = true;
      }
    }
    for (const turn of msg.turns) {
      if (turn.threadId === root.id || !state.threads[turn.threadId]) continue;
      state.turns[turn.id] = resolveTranscriptTurn(prev.turns[turn.id], turn, sameSeq);
      const t = thread(turn.threadId);
      if (!t.turnIds.includes(turn.id)) {
        const at = t.turnIds.findIndex((id) => {
          const other = state.turns[id];
          return other !== undefined && byStart(other, turn) > 0;
        });
        if (at === -1) t.turnIds.push(turn.id);
        else t.turnIds.splice(at, 0, turn.id);
      }
    }
    for (const r of msg.items) {
      if (r.threadId === root.id) continue;
      const existing = state.items[r.item.id];
      if (!existing && !state.threads[r.threadId]) continue;
      state.items[r.item.id] = {
        item: resolveTranscriptItem(state.turns[r.turnId], existing, r.item, sameSeq),
        threadId: r.threadId,
        turnId: r.turnId,
        position: r.position,
      };
      if (existing && existing.position === r.position) continue;
      placeThreadItem(r.threadId, r.item.id, r.position);
    }
  }
  for (const [id, entry] of Object.entries(state.items)) {
    if (
      state.turns[entry.turnId]?.status === "interrupted" &&
      entry.item.status === "in_progress"
    ) {
      state.items[id] = {
        ...entry,
        item: sanitizeSubagentItem({ ...entry.item, status: "cancelled" }),
      };
    }
  }
  if (msg.usage) state.usage = msg.usage;
  return state;
}
