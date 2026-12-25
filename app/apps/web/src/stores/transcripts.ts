import type { AgentEvent, SessionSnapshot, TranscriptMessage } from "@codeden/contracts";
import { create } from "zustand";
import { applyTranscriptMessage } from "@/lib/transcript/apply-transcript";
import { coversTranscript, mergeTranscripts } from "@/lib/transcript/merge";
import {
  applyAgentEvent,
  type TranscriptState,
  transcriptFromSnapshot,
} from "@/lib/transcript/reducer";
import { type SubagentStopPhase, stripSubagentControl } from "@/lib/transcript/subagent-control";

/** A root-thread turn that just finished (read-aloud, notifications). */
export interface TurnFinished {
  sessionId: string;
  turnId: string;
  status: "completed" | "failed" | "interrupted";
}

type TurnListener = (event: TurnFinished) => void;
const turnListeners = new Set<TurnListener>();

/** Be told when a root-thread turn of a loaded transcript finishes. */
export function onTurnFinished(listener: TurnListener): () => void {
  turnListeners.add(listener);
  return () => turnListeners.delete(listener);
}

function finishedTurns(prev: TranscriptState, next: TranscriptState): TurnFinished[] {
  if (prev.turns === next.turns) return [];
  const out: TurnFinished[] = [];
  for (const turn of Object.values(next.turns)) {
    if (turn.threadId !== next.rootThreadId || turn.status === "running") continue;
    if (prev.turns[turn.id]?.status !== "running") continue;
    out.push({ sessionId: next.sessionId, turnId: turn.id, status: turn.status });
  }
  return out;
}

export const DEFAULT_MAX_RETAINED_SESSIONS = 8;

function touchLruOrder(
  prevOrder: readonly string[],
  byId: Readonly<Record<string, TranscriptState>>,
  touchedId: string | null,
): string[] {
  const order: string[] = [];
  const seen = new Set<string>();
  for (const id of prevOrder) {
    if (id !== touchedId && Object.hasOwn(byId, id) && !seen.has(id)) {
      order.push(id);
      seen.add(id);
    }
  }
  for (const id of Object.keys(byId)) {
    if (id !== touchedId && !seen.has(id)) {
      order.push(id);
      seen.add(id);
    }
  }
  if (touchedId && Object.hasOwn(byId, touchedId)) {
    order.push(touchedId);
  }
  return order;
}

function retainBoundedSessions(
  rawById: Readonly<Record<string, TranscriptState>>,
  prevOrder: readonly string[],
  touchedId: string | null,
  activeSessionId: string | null,
  pinnedIds: Readonly<Record<string, true>>,
  maxSessions: number,
  prevEvictedCount: number,
): {
  byId: Record<string, TranscriptState>;
  lruOrder: string[];
  evictedCount: number;
} {
  const nextById: Record<string, TranscriptState> = { ...rawById };
  const order = touchLruOrder(prevOrder, nextById, touchedId);
  const cap = Math.max(1, Math.floor(maxSessions));
  let evictedCount = prevEvictedCount;
  while (order.length > cap) {
    const evictIdx = order.findIndex(
      (id) => id !== activeSessionId && !Object.hasOwn(pinnedIds, id),
    );
    if (evictIdx === -1) break;
    const [evictId] = order.splice(evictIdx, 1);
    if (evictId !== undefined) {
      delete nextById[evictId];
      evictedCount += 1;
    }
  }
  return { byId: nextById, lruOrder: order, evictedCount };
}

function pruneSubagentStopStatus(
  byId: Readonly<Record<string, TranscriptState>>,
  prev: Readonly<Record<string, Record<string, SubagentStopPhase>>>,
): Record<string, Record<string, SubagentStopPhase>> {
  let changed = false;
  const next: Record<string, Record<string, SubagentStopPhase>> = {};
  for (const [sessionId, byItem] of Object.entries(prev)) {
    const transcript = byId[sessionId];
    if (!transcript) {
      changed = true;
      continue;
    }
    let sessionChanged = false;
    const nextItems: Record<string, SubagentStopPhase> = {};
    for (const [itemId, phase] of Object.entries(byItem)) {
      const entry = transcript.items[itemId];
      if (entry?.item.kind !== "subagent" || entry.item.status !== "in_progress") {
        sessionChanged = true;
        continue;
      }
      nextItems[itemId] = phase;
    }
    if (Object.keys(nextItems).length === 0) {
      changed = true;
      continue;
    }
    if (sessionChanged) {
      changed = true;
      next[sessionId] = nextItems;
    } else {
      next[sessionId] = byItem;
    }
  }
  return changed ? next : (prev as Record<string, Record<string, SubagentStopPhase>>);
}

interface TranscriptsState {
  byId: Record<string, TranscriptState>;
  subagentStopStatus: Record<string, Record<string, SubagentStopPhase>>;
  lruOrder: string[];
  activeSessionId: string | null;
  pinnedIds: Record<string, true>;
  maxSessions: number;
  evictedCount: number;
  setActiveSession: (sessionId: string | null) => void;
  pinSession: (sessionId: string) => void;
  unpinSession: (sessionId: string) => void;
  setMaxSessions: (limit: number) => void;
  load: (snap: SessionSnapshot, opts?: { replace?: boolean }) => void;
  apply: (sessionId: string, event: AgentEvent, seq: number, ts: string) => void;
  applyTranscript: (msg: TranscriptMessage) => void;
  removeSession: (sessionId: string) => void;
  clearSubagentControls: () => void;
  invalidateSubagentControl: (
    sessionId: string,
    itemId: string,
    expectedControlId?: string,
  ) => void;
  setSubagentStopStatus: (
    sessionId: string,
    itemId: string,
    phase: SubagentStopPhase | null,
  ) => void;
}

export const useTranscriptsStore = create<TranscriptsState>()((set, get) => ({
  byId: {},
  subagentStopStatus: {},
  lruOrder: [],
  activeSessionId: null,
  pinnedIds: {},
  maxSessions: DEFAULT_MAX_RETAINED_SESSIONS,
  evictedCount: 0,
  setActiveSession: (sessionId) =>
    set((s) => {
      const next = retainBoundedSessions(
        s.byId,
        s.lruOrder,
        sessionId,
        sessionId,
        s.pinnedIds,
        s.maxSessions,
        s.evictedCount,
      );
      return {
        ...next,
        subagentStopStatus: pruneSubagentStopStatus(next.byId, s.subagentStopStatus),
        activeSessionId: sessionId,
      };
    }),
  pinSession: (sessionId) =>
    set((s) => {
      if (Object.hasOwn(s.pinnedIds, sessionId)) return s;
      return {
        pinnedIds: { ...s.pinnedIds, [sessionId]: true },
      };
    }),
  unpinSession: (sessionId) =>
    set((s) => {
      if (!Object.hasOwn(s.pinnedIds, sessionId)) return s;
      const nextPinned = { ...s.pinnedIds };
      delete nextPinned[sessionId];
      const next = retainBoundedSessions(
        s.byId,
        s.lruOrder,
        null,
        s.activeSessionId,
        nextPinned,
        s.maxSessions,
        s.evictedCount,
      );
      return {
        ...next,
        subagentStopStatus: pruneSubagentStopStatus(next.byId, s.subagentStopStatus),
        pinnedIds: nextPinned,
      };
    }),
  setMaxSessions: (limit) =>
    set((s) => {
      const nextMax = Math.max(1, Math.floor(limit));
      const next = retainBoundedSessions(
        s.byId,
        s.lruOrder,
        null,
        s.activeSessionId,
        s.pinnedIds,
        nextMax,
        s.evictedCount,
      );
      return {
        ...next,
        subagentStopStatus: pruneSubagentStopStatus(next.byId, s.subagentStopStatus),
        maxSessions: nextMax,
      };
    }),
  load: (snap, opts) =>
    set((s) => {
      const id = snap.session.id;
      const existing = s.byId[id];
      const loaded = transcriptFromSnapshot(snap);
      if (existing && !opts?.replace && coversTranscript(existing, loaded)) {
        const lruOrder = touchLruOrder(s.lruOrder, s.byId, id);
        if (lruOrder.length === s.lruOrder.length && lruOrder[lruOrder.length - 1] === id) {
          return s;
        }
        return { lruOrder };
      }
      const nextEntry = !existing || opts?.replace ? loaded : mergeTranscripts(existing, loaded);
      const rawById = { ...s.byId, [id]: nextEntry };
      const retained = retainBoundedSessions(
        rawById,
        s.lruOrder,
        id,
        s.activeSessionId,
        s.pinnedIds,
        s.maxSessions,
        s.evictedCount,
      );
      return {
        ...retained,
        subagentStopStatus: pruneSubagentStopStatus(retained.byId, s.subagentStopStatus),
      };
    }),
  apply: (sessionId, event, seq, ts) => {
    const existing = get().byId[sessionId];
    if (!existing || seq <= existing.seq) return;
    const next = applyAgentEvent(existing, event, { seq, ts });
    set((s) => {
      const rawById = { ...s.byId, [sessionId]: next };
      const retained = retainBoundedSessions(
        rawById,
        s.lruOrder,
        sessionId,
        s.activeSessionId,
        s.pinnedIds,
        s.maxSessions,
        s.evictedCount,
      );
      return {
        ...retained,
        subagentStopStatus: pruneSubagentStopStatus(retained.byId, s.subagentStopStatus),
      };
    });
    for (const f of finishedTurns(existing, next)) for (const l of turnListeners) l(f);
  },
  applyTranscript: (msg) => {
    const existing = get().byId[msg.sessionId];
    if (!existing) return;
    const next = applyTranscriptMessage(existing, msg);
    set((s) => {
      const rawById = { ...s.byId, [msg.sessionId]: next };
      const retained = retainBoundedSessions(
        rawById,
        s.lruOrder,
        msg.sessionId,
        s.activeSessionId,
        s.pinnedIds,
        s.maxSessions,
        s.evictedCount,
      );
      return {
        ...retained,
        subagentStopStatus: pruneSubagentStopStatus(retained.byId, s.subagentStopStatus),
      };
    });
    for (const f of finishedTurns(existing, next)) for (const l of turnListeners) l(f);
  },
  removeSession: (sessionId) =>
    set((s) => {
      if (!Object.hasOwn(s.byId, sessionId) && !Object.hasOwn(s.pinnedIds, sessionId)) return s;
      const nextById = { ...s.byId };
      delete nextById[sessionId];
      const nextPinned = { ...s.pinnedIds };
      delete nextPinned[sessionId];
      const nextStop = { ...s.subagentStopStatus };
      delete nextStop[sessionId];
      return {
        byId: nextById,
        lruOrder: s.lruOrder.filter((id) => id !== sessionId),
        pinnedIds: nextPinned,
        subagentStopStatus: nextStop,
        activeSessionId: s.activeSessionId === sessionId ? null : s.activeSessionId,
      };
    }),
  clearSubagentControls: () =>
    set((s) => {
      let byIdChanged = false;
      const nextById: Record<string, TranscriptState> = {};
      for (const [sessionId, transcript] of Object.entries(s.byId)) {
        let itemsChanged = false;
        const nextItems = { ...transcript.items };
        for (const [itemId, entry] of Object.entries(transcript.items)) {
          const stripped = stripSubagentControl(entry.item);
          if (stripped !== entry.item) {
            itemsChanged = true;
            nextItems[itemId] = { ...entry, item: stripped };
          }
        }
        if (itemsChanged) {
          byIdChanged = true;
          nextById[sessionId] = { ...transcript, items: nextItems };
        } else {
          nextById[sessionId] = transcript;
        }
      }
      const hadStopStatus = Object.keys(s.subagentStopStatus).length > 0;
      if (!byIdChanged && !hadStopStatus) return s;
      return {
        ...(byIdChanged ? { byId: nextById } : {}),
        ...(hadStopStatus ? { subagentStopStatus: {} } : {}),
      };
    }),
  invalidateSubagentControl: (sessionId, itemId, expectedControlId) =>
    set((s) => {
      const transcript = s.byId[sessionId];
      const entry = transcript?.items[itemId];
      if (!transcript || !entry || entry.item.kind !== "subagent") return s;
      if (expectedControlId !== undefined && entry.item.controlId !== expectedControlId) return s;
      const stripped = stripSubagentControl(entry.item);
      if (stripped === entry.item) return s;
      return {
        byId: {
          ...s.byId,
          [sessionId]: {
            ...transcript,
            items: {
              ...transcript.items,
              [itemId]: { ...entry, item: stripped },
            },
          },
        },
      };
    }),
  setSubagentStopStatus: (sessionId, itemId, phase) =>
    set((s) => {
      const currentSession = s.subagentStopStatus[sessionId];
      if (phase === null) {
        if (!currentSession || !Object.hasOwn(currentSession, itemId)) return s;
        const nextSession = { ...currentSession };
        delete nextSession[itemId];
        const nextAll = { ...s.subagentStopStatus };
        if (Object.keys(nextSession).length === 0) {
          delete nextAll[sessionId];
        } else {
          nextAll[sessionId] = nextSession;
        }
        return { subagentStopStatus: nextAll };
      }
      if (currentSession?.[itemId] === phase) return s;
      return {
        subagentStopStatus: {
          ...s.subagentStopStatus,
          [sessionId]: {
            ...currentSession,
            [itemId]: phase,
          },
        },
      };
    }),
}));
