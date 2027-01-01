import {
  type AgentEvent,
  appendToolOutput,
  type ErrorInfo,
  type Item,
  type ItemDelta,
  type LimitNotification,
  type LimitResume,
  OUTPUT_PREVIEW_CHARS,
  type SessionSnapshot,
  type TurnStatus,
  type Usage,
  type WireTurnKind,
} from "@codeden/contracts";
import { sanitizeSubagentItem } from "./subagent-control";

export interface TurnState {
  id: string;
  threadId: string;
  status: TurnStatus;
  startedAt: string;
  rowId?: number;
  completedAt: string | null;
  error: ErrorInfo | null;
  /** Set when the conversation can be forked through this turn ("Fork from here", §9). */
  forkPoint?: string | null;
  /** `compact` for a compaction ("Compact now"); absent or null: a work turn. */
  kind?: WireTurnKind | null;
}

export interface ThreadState {
  id: string;
  parentThreadId: string | null;
  parentItemId: string | null;
  title: string | null;
  agentType: string | null;
  /** Item ids in display order. */
  itemIds: string[];
  /** Turn ids in start order: the last one is the thread's latest turn. */
  turnIds: string[];
}

export interface ItemEntry {
  item: Item;
  turnId: string;
  threadId: string;
  /** Order within the thread, when known from the server projection. */
  position?: number;
  createdAt?: string;
}

/** Client-side transcript of one session, built from a snapshot plus live agent events. */
export interface TranscriptState {
  sessionId: string;
  projectId?: string | null;
  hostInstanceId?: string | null;
  /** Highest event seq applied. */
  seq: number;
  rootThreadId: string | null;
  threads: Record<string, ThreadState>;
  turns: Record<string, TurnState>;
  items: Record<string, ItemEntry>;
  usage: Usage | null;
  title: string | null;
  model: string | null;
  /**
   * Root-thread turns before the earliest loaded one, still only on the server: a long session
   * opens at its latest turns and loads earlier ones on demand (0 when it is all here).
   */
  earlierTurns: number;
  hasMoreTurns?: boolean;
  limitResume?: LimitResume | null;
  limitNotification?: LimitNotification | null;
}

export function emptyTranscript(sessionId: string): TranscriptState {
  return {
    sessionId,
    seq: 0,
    rootThreadId: null,
    threads: {},
    turns: {},
    items: {},
    usage: null,
    title: null,
    model: null,
    earlierTurns: 0,
  };
}

/** Build transcript state from `GET /api/sessions/:id/snapshot`. */
export function transcriptFromSnapshot(
  snap: SessionSnapshot,
  opts?: { hostInstanceId?: string | null },
): TranscriptState {
  const state = emptyTranscript(snap.session.id);
  state.projectId = snap.session.projectId ?? null;
  if (opts?.hostInstanceId !== undefined) {
    state.hostInstanceId = opts.hostInstanceId;
  }
  state.seq = snap.seq;
  state.rootThreadId = snap.session.rootThreadId;
  state.title = snap.session.title;
  state.model = snap.session.model;
  state.earlierTurns = snap.earlierTurns;
  state.hasMoreTurns = snap.hasMoreTurns;
  if (snap.session.limitResume !== undefined) {
    state.limitResume = snap.session.limitResume;
    state.limitNotification = snap.session.limitNotification ?? null;
  } else if (snap.session.limitNotification !== undefined) {
    state.limitNotification = snap.session.limitNotification;
  }
  for (const t of snap.threads) {
    state.threads[t.id] = {
      id: t.id,
      parentThreadId: t.parentThreadId,
      parentItemId: t.parentItemId,
      title: t.title,
      agentType: t.agentType,
      itemIds: [],
      turnIds: [],
    };
  }
  // Turn ids are random, so never rely on the order they arrive in. The sort is stable, so turns
  // that started together keep the server's order.
  for (const turn of [...snap.turns].sort(byStart)) {
    state.turns[turn.id] = { ...turn };
    ensureThread(state, turn.threadId).turnIds.push(turn.id);
  }
  const records = [...snap.items].sort((a, b) => a.position - b.position);
  for (const r of records) {
    state.items[r.item.id] = {
      item: sanitizeSubagentItem(r.item),
      turnId: r.turnId,
      threadId: r.threadId,
      position: r.position,
      createdAt: r.createdAt,
    };
    ensureThread(state, r.threadId).itemIds.push(r.item.id);
  }
  if (!state.rootThreadId) {
    state.rootThreadId = Object.values(state.threads).find((t) => !t.parentThreadId)?.id ?? null;
  }
  return state;
}

/** Compare turns by when they started (ISO timestamps sort as strings). */
export function byStart(
  a: Pick<TurnState, "startedAt" | "rowId">,
  b: Pick<TurnState, "startedAt" | "rowId">,
): number {
  if (a.startedAt !== b.startedAt) return a.startedAt < b.startedAt ? -1 : 1;
  return a.rowId !== undefined && b.rowId !== undefined ? a.rowId - b.rowId : 0;
}

export function isTerminalTurnStatus(status: TurnStatus | undefined): boolean {
  return status === "completed" || status === "failed" || status === "interrupted";
}

export function isTerminalItemStatus(status: Item["status"] | undefined): boolean {
  return status === "completed" || status === "failed" || status === "cancelled";
}

export function hasEarlierTurns(state: TranscriptState): boolean {
  return state.hasMoreTurns ?? state.earlierTurns > 0;
}

function ensureThread(state: TranscriptState, id: string): ThreadState {
  let thread = state.threads[id];
  if (!thread) {
    thread = {
      id,
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      itemIds: [],
      turnIds: [],
    };
    state.threads[id] = thread;
  }
  return thread;
}

function applyDelta(item: Item, delta: ItemDelta): Item {
  switch (delta.type) {
    case "text":
      if (item.kind === "assistant_message" || item.kind === "reasoning" || item.kind === "plan") {
        return { ...item, text: item.text + delta.text };
      }
      return item;
    case "reasoning_summary":
      if (item.kind === "reasoning") return { ...item, summary: (item.summary ?? "") + delta.text };
      return item;
    case "tool_output":
      // Live output keeps the same bounded tail the server previews, so a long command never
      // grows the tab; the rest is fetched on demand ("Show full output").
      if (item.kind === "tool_call") {
        return { ...item, output: appendToolOutput(item.output, delta.text, OUTPUT_PREVIEW_CHARS) };
      }
      return item;
    case "tool_input":
      return item;
  }
}

/**
 * Apply one normalized agent event. Returns a new state object (shallow-copied where it
 * changed) so React selectors re-render; never mutates `prev`.
 */
export function applyAgentEvent(
  prev: TranscriptState,
  event: AgentEvent,
  meta: { seq?: number; ts?: string } = {},
): TranscriptState {
  let threads = prev.threads;
  let turns = prev.turns;
  let items = prev.items;
  let rootThreadId = prev.rootThreadId;
  let usage = prev.usage;
  let title = prev.title;
  let model = prev.model;
  const nextSeq = meta.seq !== undefined ? Math.max(prev.seq, meta.seq) : prev.seq;
  const ts = meta.ts ?? new Date().toISOString();

  const mutableThreads = (): Record<string, ThreadState> => {
    if (threads === prev.threads) threads = { ...prev.threads };
    return threads;
  };
  const mutableTurns = (): Record<string, TurnState> => {
    if (turns === prev.turns) turns = { ...prev.turns };
    return turns;
  };
  const mutableItems = (): Record<string, ItemEntry> => {
    if (items === prev.items) items = { ...prev.items };
    return items;
  };
  const emptyThread = (id: string): ThreadState => ({
    id,
    parentThreadId: null,
    parentItemId: null,
    title: null,
    agentType: null,
    itemIds: [],
    turnIds: [],
  });
  const appendThreadTurnId = (threadId: string, turnId: string) => {
    const existing = threads[threadId];
    if (existing?.turnIds.includes(turnId)) return;
    mutableThreads()[threadId] = existing
      ? { ...existing, turnIds: [...existing.turnIds, turnId] }
      : { ...emptyThread(threadId), turnIds: [turnId] };
  };
  const appendThreadItemId = (threadId: string, itemId: string) => {
    const existing = threads[threadId];
    mutableThreads()[threadId] = existing
      ? { ...existing, itemIds: [...existing.itemIds, itemId] }
      : { ...emptyThread(threadId), itemIds: [itemId] };
  };

  const upsertItem = (threadId: string, turnId: string, item: Item) => {
    const ownerTurn = turns[turnId];
    const existing = items[item.id];
    const isUnfinishedAnswerCompleted =
      item.kind === "assistant_message" &&
      item.id.startsWith("unfinished-answer:") &&
      item.status === "completed" &&
      item.text.trim().length > 0;
    if (ownerTurn?.status === "interrupted" && !isUnfinishedAnswerCompleted) {
      if (!existing || existing.item.status === "cancelled" || item.status !== "cancelled") {
        return;
      }
    }
    if (isTerminalTurnStatus(ownerTurn?.status) && item.status === "in_progress") {
      return;
    }
    if (existing && isTerminalItemStatus(existing.item.status)) {
      if (item.status === "in_progress") return;
      if (existing.item.status === "cancelled" && item.status !== "cancelled") return;
    }
    const nextItem =
      existing?.item.kind === "assistant_message" &&
      item.kind === "assistant_message" &&
      item.text.trim().length === 0 &&
      existing.item.text.trim().length > 0
        ? { ...item, text: existing.item.text }
        : item;
    const owner = threads[threadId];
    let replacedUnfinished = false;
    let reorderedItemIds: string[] | undefined;
    let nextCreatedAt = existing?.createdAt ?? ts;
    const previousItem = existing?.item;
    if (isUnfinishedAnswerCompleted && (!previousItem || previousItem.kind === "assistant_message")) {
      const withoutItem = owner ? owner.itemIds.filter((id) => id !== item.id) : [];
      const currentIdx = owner ? owner.itemIds.indexOf(item.id) : -1;
      let lastSameTurnIdx = -1;
      for (let i = 0; i < withoutItem.length; i += 1) {
        const otherId = withoutItem[i];
        if (otherId !== undefined && items[otherId]?.turnId === turnId) {
          lastSameTurnIdx = i;
        }
      }
      const targetIdx =
        lastSameTurnIdx >= 0
          ? lastSameTurnIdx + 1
          : currentIdx >= 0
            ? currentIdx
            : withoutItem.length;
      const shouldPlace = !previousItem
        ? targetIdx < withoutItem.length
        : item.text !== previousItem.text || (owner !== undefined && currentIdx !== targetIdx);
      if (shouldPlace) {
        replacedUnfinished = Boolean(existing);
        const nextOtherTurnId = withoutItem[targetIdx];
        const nextOtherTurnCreatedAt =
          nextOtherTurnId !== undefined ? items[nextOtherTurnId]?.createdAt : undefined;
        nextCreatedAt =
          nextOtherTurnCreatedAt !== undefined && nextOtherTurnCreatedAt < ts
            ? nextOtherTurnCreatedAt
            : ts;
        if (owner) {
          const nextItemIds = [...withoutItem];
          nextItemIds.splice(targetIdx, 0, item.id);
          reorderedItemIds = nextItemIds;
        }
      }
    }
    mutableItems()[item.id] = {
      item: sanitizeSubagentItem(nextItem),
      threadId,
      turnId,
      ...(!replacedUnfinished && existing?.position !== undefined
        ? { position: existing.position }
        : {}),
      createdAt: nextCreatedAt,
    };
    if (!existing) {
      if (reorderedItemIds && owner) {
        mutableThreads()[threadId] = {
          ...owner,
          itemIds: reorderedItemIds,
        };
      } else {
        appendThreadItemId(threadId, item.id);
      }
    } else if (reorderedItemIds && owner) {
      mutableThreads()[threadId] = {
        ...owner,
        itemIds: reorderedItemIds,
      };
    }
  };

  switch (event.type) {
    case "session.updated":
      if (event.title !== undefined) title = event.title;
      if (event.model !== undefined) model = event.model;
      break;
    case "thread.started": {
      const existing = threads[event.thread.id];
      const nextThread: ThreadState = existing
        ? {
            ...existing,
            parentThreadId: event.thread.parentThreadId ?? null,
            parentItemId: event.thread.parentItemId ?? null,
            title: event.thread.title ?? null,
            agentType: event.thread.agentType ?? null,
          }
        : {
            ...emptyThread(event.thread.id),
            parentThreadId: event.thread.parentThreadId ?? null,
            parentItemId: event.thread.parentItemId ?? null,
            title: event.thread.title ?? null,
            agentType: event.thread.agentType ?? null,
          };
      mutableThreads()[event.thread.id] = nextThread;
      if (!nextThread.parentThreadId && !rootThreadId) rootThreadId = nextThread.id;
      break;
    }
    case "turn.started": {
      if (isTerminalTurnStatus(turns[event.turnId]?.status)) {
        break;
      }
      appendThreadTurnId(event.threadId, event.turnId);
      mutableTurns()[event.turnId] = {
        id: event.turnId,
        threadId: event.threadId,
        status: "running",
        startedAt: ts,
        completedAt: null,
        error: null,
        kind: event.kind ?? null,
      };
      if (!rootThreadId) rootThreadId = event.threadId;
      break;
    }
    case "turn.completed":
    case "turn.failed":
    case "turn.interrupted": {
      const turn = turns[event.turnId];
      const status: TurnStatus =
        event.type === "turn.completed"
          ? "completed"
          : event.type === "turn.failed"
            ? "failed"
            : "interrupted";
      if (turn?.status === "interrupted" && status !== "interrupted") {
        break;
      }
      if (turn?.status === "failed" && status === "completed") {
        break;
      }
      appendThreadTurnId(event.threadId, event.turnId);
      mutableTurns()[event.turnId] = {
        id: event.turnId,
        threadId: event.threadId,
        startedAt: turn?.startedAt ?? ts,
        status,
        completedAt: turn?.status === status && turn.completedAt ? turn.completedAt : ts,
        error: event.type === "turn.failed" ? event.error : (turn?.error ?? null),
        forkPoint: event.forkPoint ?? turn?.forkPoint ?? null,
        kind: turn?.kind ?? null,
      };
      if (status === "interrupted") {
        for (const [itemId, entry] of Object.entries(items)) {
          if (entry.turnId === event.turnId && entry.item.status === "in_progress") {
            mutableItems()[itemId] = {
              ...entry,
              item: sanitizeSubagentItem({ ...entry.item, status: "cancelled" }),
            };
          }
        }
      }
      break;
    }
    case "item.started":
    case "item.updated":
    case "item.completed":
      upsertItem(event.threadId, event.turnId, event.item);
      break;
    case "item.delta": {
      const entry = items[event.itemId];
      if (!entry) break;
      if (event.turnId && event.turnId !== entry.turnId) break;
      const ownerTurn = turns[entry.turnId];
      if (isTerminalTurnStatus(ownerTurn?.status) || isTerminalItemStatus(entry.item.status)) {
        break;
      }
      const nextItem = applyDelta(entry.item, event.delta);
      if (nextItem === entry.item) break;
      mutableItems()[event.itemId] = { ...entry, item: nextItem };
      break;
    }
    case "usage.updated":
      usage = { ...(usage ?? {}), ...event.usage };
      break;
  }
  if (
    nextSeq === prev.seq &&
    threads === prev.threads &&
    turns === prev.turns &&
    items === prev.items &&
    rootThreadId === prev.rootThreadId &&
    usage === prev.usage &&
    title === prev.title &&
    model === prev.model
  ) {
    return prev;
  }
  return {
    ...prev,
    seq: nextSeq,
    rootThreadId,
    threads,
    turns,
    items,
    usage,
    title,
    model,
  };
}

/** Items of a thread in order. */
export function threadItems(state: TranscriptState, threadId: string): ItemEntry[] {
  const thread = state.threads[threadId];
  if (!thread) return [];
  return thread.itemIds.flatMap((id) => {
    const entry = state.items[id];
    return entry ? [entry] : [];
  });
}

/** The running turn of a thread, if any. */
export function activeTurn(state: TranscriptState, threadId: string): TurnState | null {
  const thread = state.threads[threadId];
  if (!thread) return null;
  for (let i = thread.turnIds.length - 1; i >= 0; i--) {
    const turn = state.turns[thread.turnIds[i] ?? ""];
    if (turn?.status === "running") return turn;
  }
  return null;
}

export function hasLoadedRootTurn(
  transcript: TranscriptState | undefined,
  itemId: string | undefined,
): boolean {
  if (!transcript || !itemId) return false;
  const rootId = transcript.rootThreadId;
  if (!rootId) return false;
  const seenThreads = new Set<string>();
  let cardsByChild: Map<string, string> | undefined;
  let entry = transcript.items[itemId];
  while (entry) {
    if (entry.threadId === rootId) {
      return transcript.threads[rootId]?.turnIds.includes(entry.turnId) ?? false;
    }
    if (seenThreads.has(entry.threadId)) return false;
    seenThreads.add(entry.threadId);
    const thread = transcript.threads[entry.threadId];
    if (!thread?.parentItemId && !cardsByChild) {
      cardsByChild = new Map();
      for (const candidate of Object.values(transcript.items)) {
        const { item } = candidate;
        if (
          item.kind === "subagent" &&
          item.childThreadId &&
          !cardsByChild.has(item.childThreadId)
        ) {
          cardsByChild.set(item.childThreadId, item.id);
        }
      }
    }
    const parentItemId = thread?.parentItemId || cardsByChild?.get(entry.threadId);
    entry = parentItemId ? transcript.items[parentItemId] : undefined;
  }
  return false;
}
