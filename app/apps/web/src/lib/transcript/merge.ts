import type { LimitNotification, LimitResume } from "@codeden/contracts";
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

// A loaded transcript is always the latest turns of the root thread (§6): a snapshot asks for
// them (`?turns=`), and the session watch keeps them current. `earlierTurns` counts the root
// turns before the earliest loaded one, a number that never changes for a given turn (turns
// only ever start at the end), so the lower count is the transcript reaching further back.

/** Whether `have` already holds all of `next`: it is as new, and reaches back as far. */
function hasNewerTerminalTransition(have: TranscriptState, next: TranscriptState): boolean {
  for (const [id, turn] of Object.entries(next.turns)) {
    const existing = have.turns[id];
    if (isTerminalTurnStatus(turn.status) && (!existing || existing.status === "running")) {
      return true;
    }
  }
  for (const [id, entry] of Object.entries(next.items)) {
    const existing = have.items[id];
    if (
      !existing ||
      (isTerminalItemStatus(entry.item.status) && existing.item.status === "in_progress")
    ) {
      return true;
    }
  }
  return false;
}

function hasSubagentControlChange(have: TranscriptState, next: TranscriptState): boolean {
  const keys = new Set([...Object.keys(have.items), ...Object.keys(next.items)]);
  for (const id of keys) {
    const prevItem = have.items[id]?.item;
    const nextItem = next.items[id]?.item;
    if (prevItem?.kind !== "subagent" && nextItem?.kind !== "subagent") continue;
    const prevControllable = prevItem?.kind === "subagent" ? prevItem.controllable : undefined;
    const nextControllable = nextItem?.kind === "subagent" ? nextItem.controllable : undefined;
    const prevControlId = prevItem?.kind === "subagent" ? prevItem.controlId : undefined;
    const nextControlId = nextItem?.kind === "subagent" ? nextItem.controlId : undefined;
    if (prevControllable !== nextControllable || prevControlId !== nextControlId) {
      return true;
    }
  }
  return false;
}

function sameLimitResume(
  a: LimitResume | null | undefined,
  b: LimitResume | null | undefined,
): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  const revA = a.state === "scheduled" ? (a.revision ?? null) : null;
  const revB = b.state === "scheduled" ? (b.revision ?? null) : null;
  return (
    a.state === b.state &&
    a.failedTurnId === b.failedTurnId &&
    (a.resumeAt ?? null) === (b.resumeAt ?? null) &&
    (a.reason ?? null) === (b.reason ?? null) &&
    revA === revB
  );
}

function sameLimitNotification(
  a: LimitNotification | null | undefined,
  b: LimitNotification | null | undefined,
): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  const revA = a.state === "scheduled" ? (a.revision ?? null) : null;
  const revB = b.state === "scheduled" ? (b.revision ?? null) : null;
  return (
    a.state === b.state &&
    a.failedTurnId === b.failedTurnId &&
    (a.notifyAt ?? null) === (b.notifyAt ?? null) &&
    (a.notifiedAt ?? null) === (b.notifiedAt ?? null) &&
    (a.reason ?? null) === (b.reason ?? null) &&
    revA === revB
  );
}

export function coversTranscript(have: TranscriptState, next: TranscriptState): boolean {
  const coverage = compareCoverage(have, next);
  if (have.seq >= next.seq && hasNewerTerminalTransition(have, next)) {
    return false;
  }
  if (
    have.seq === next.seq &&
    (hasSubagentControlChange(have, next) ||
      !sameLimitResume(have.limitResume, next.limitResume) ||
      !sameLimitNotification(have.limitNotification, next.limitNotification))
  ) {
    return false;
  }
  return have.seq >= next.seq && coverage !== undefined && coverage <= 0;
}

function compareCoverage(a: TranscriptState, b: TranscriptState): number | undefined {
  if (a.hasMoreTurns === undefined && b.hasMoreTurns === undefined) {
    return a.earlierTurns - b.earlierTurns;
  }
  const aPartial = hasEarlierTurns(a);
  const bPartial = hasEarlierTurns(b);
  if (!aPartial || !bPartial) return Number(aPartial) - Number(bPartial);
  const firstTurn = (state: TranscriptState) => {
    const root = state.rootThreadId ? state.threads[state.rootThreadId] : undefined;
    return state.turns[root?.turnIds[0] ?? ""];
  };
  const firstA = firstTurn(a);
  const firstB = firstTurn(b);
  if (!firstA || !firstB) return undefined;
  if (firstA.id === firstB.id) return 0;
  return byStart(firstA, firstB) || undefined;
}

/**
 * Merge a newly loaded snapshot of a session (an earlier page, or one reaching further back to
 * a search hit) into the transcript already loaded. Both are runs of the latest root turns, so
 * the union is too. Where both hold a thread, turn or item, the newer one (by seq) wins; turns
 * and items keep their thread order (start time, position). Never mutates either side.
 */
export function mergeTranscripts(have: TranscriptState, next: TranscriptState): TranscriptState {
  const [older, newer] = next.seq >= have.seq ? [have, next] : [next, have];
  // The side reaching further back lists its turns and items first, so ties keep that order.
  const coverage = compareCoverage(next, have);
  const nextIsEarlier = coverage !== undefined && coverage < 0;
  const nextHasCount =
    coverage === 0 && have.hasMoreTurns !== undefined && next.hasMoreTurns === undefined;
  const [back, front] = nextIsEarlier || nextHasCount ? [next, have] : [have, next];
  const sameSeq = next.seq === have.seq;
  const turns: Record<string, TurnState> = { ...older.turns };
  for (const [id, turn] of Object.entries(newer.turns)) {
    const prev = turns[id];
    if (prev && isTerminalTurnStatus(prev.status) && turn.status === "running") {
      continue;
    }
    if (sameSeq && prev?.status === "interrupted" && turn.status === "completed") {
      continue;
    }
    turns[id] = turn;
  }
  const items: Record<string, ItemEntry> = { ...older.items };
  for (const [id, entry] of Object.entries(newer.items)) {
    const prev = older.items[id];
    const position = entry.position ?? prev?.position;
    if (prev && isTerminalItemStatus(prev.item.status) && entry.item.status === "in_progress") {
      items[id] = position === undefined ? prev : { ...prev, position };
      continue;
    }
    const ownerTurn = turns[entry.turnId];
    if (
      ownerTurn?.status === "interrupted" &&
      sameSeq &&
      prev?.item.status === "cancelled" &&
      entry.item.status !== "cancelled"
    ) {
      items[id] = position === undefined ? prev : { ...prev, position };
      continue;
    }
    const resolvedItem = sanitizeSubagentItem(
      ownerTurn?.status === "interrupted" && entry.item.status === "in_progress"
        ? { ...entry.item, status: "cancelled" as const }
        : entry.item,
    );
    const nextEntry: ItemEntry =
      resolvedItem === entry.item ? entry : { ...entry, item: resolvedItem };
    items[id] = position === undefined ? nextEntry : { ...nextEntry, position };
  }
  for (const [id, entry] of Object.entries(items)) {
    if (turns[entry.turnId]?.status === "interrupted" && entry.item.status === "in_progress") {
      items[id] = {
        ...entry,
        item: sanitizeSubagentItem({ ...entry.item, status: "cancelled" }),
      };
    }
  }
  const threads: Record<string, ThreadState> = {};
  for (const id of new Set([...Object.keys(back.threads), ...Object.keys(front.threads)])) {
    const meta = newer.threads[id] ?? older.threads[id];
    if (!meta) continue;
    const union = (pick: (t: ThreadState) => string[]) => [
      ...new Set([...pick(back.threads[id] ?? meta), ...pick(front.threads[id] ?? meta)]),
    ];
    threads[id] = {
      ...meta,
      turnIds: union((t) => t.turnIds).sort((a, b) =>
        byStart(turns[a] ?? { startedAt: "" }, turns[b] ?? { startedAt: "" }),
      ),
      itemIds: byPosition(
        union((t) => t.itemIds),
        items,
      ),
    };
  }
  const limitResume = newer.limitResume !== undefined ? newer.limitResume : older.limitResume;
  const limitNotification =
    newer.limitNotification !== undefined ? newer.limitNotification : older.limitNotification;
  const hostInstanceId =
    newer.hostInstanceId !== undefined ? newer.hostInstanceId : older.hostInstanceId;
  const projectId = newer.projectId !== undefined ? newer.projectId : older.projectId;
  return {
    ...newer,
    ...(hostInstanceId !== undefined ? { hostInstanceId } : {}),
    ...(projectId !== undefined ? { projectId } : {}),
    rootThreadId: newer.rootThreadId ?? older.rootThreadId,
    threads,
    turns,
    items,
    usage: newer.usage ?? older.usage,
    title: newer.title ?? older.title,
    model: newer.model ?? older.model,
    earlierTurns: back.earlierTurns,
    hasMoreTurns: back.hasMoreTurns,
    ...(limitResume !== undefined ? { limitResume } : {}),
    ...(limitNotification !== undefined ? { limitNotification } : {}),
  };
}

/** Item ids by thread position; items without one (streamed live in the mock) stay last. */
function byPosition(ids: string[], items: Record<string, ItemEntry>): string[] {
  const placed = ids.filter((id) => items[id]?.position !== undefined);
  const rest = ids.filter((id) => items[id]?.position === undefined);
  placed.sort((a, b) => (items[a]?.position ?? 0) - (items[b]?.position ?? 0));
  return [...placed, ...rest];
}
