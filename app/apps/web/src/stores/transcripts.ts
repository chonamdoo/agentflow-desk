import type {
  AgentEvent,
  LimitNotification,
  LimitResume,
  SessionSnapshot,
  TranscriptMessage,
} from "@codeden/contracts";
import { create } from "zustand";
import { applyTranscriptMessage } from "@/lib/transcript/apply-transcript";
import { coversTranscript, mergeTranscripts } from "@/lib/transcript/merge";
import {
  applyAgentEvent,
  type TranscriptState,
  transcriptFromSnapshot,
} from "@/lib/transcript/reducer";
import { type SubagentStopPhase, stripSubagentControl } from "@/lib/transcript/subagent-control";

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

export interface SubagentStopState {
  readonly phase: SubagentStopPhase;
  readonly controlId?: string;
}

function pruneSubagentStopStatus(
  byId: Readonly<Record<string, TranscriptState>>,
  prev: Readonly<Record<string, Record<string, SubagentStopState>>>,
): Record<string, Record<string, SubagentStopState>> {
  let changed = false;
  const next: Record<string, Record<string, SubagentStopState>> = {};
  for (const [sessionId, byItem] of Object.entries(prev)) {
    const transcript = byId[sessionId];
    if (!transcript) {
      changed = true;
      continue;
    }
    let sessionChanged = false;
    const nextItems: Record<string, SubagentStopState> = {};
    for (const [itemId, state] of Object.entries(byItem)) {
      const entry = transcript.items[itemId];
      if (entry?.item.kind !== "subagent" || entry.item.status !== "in_progress") {
        sessionChanged = true;
        continue;
      }
      nextItems[itemId] = state;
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
  return changed ? next : (prev as Record<string, Record<string, SubagentStopState>>);
}

export interface TranscriptScopeExpectation {
  readonly hostInstanceId?: string | null;
  readonly projectId?: string | null;
}

function scopeMatchesTranscript(
  existing: TranscriptState,
  expected: TranscriptScopeExpectation | undefined,
): boolean {
  if (!expected) return true;
  if (
    expected.hostInstanceId !== undefined &&
    (existing.hostInstanceId ?? null) !== (expected.hostInstanceId ?? null)
  ) {
    return false;
  }
  if (
    expected.projectId !== undefined &&
    existing.projectId !== undefined &&
    (existing.projectId ?? null) !== (expected.projectId ?? null)
  ) {
    return false;
  }
  return true;
}

interface TranscriptsState {
  byId: Record<string, TranscriptState>;
  subagentStopStatus: Record<string, Record<string, SubagentStopState>>;
  lruOrder: string[];
  activeSessionId: string | null;
  hostInstanceId: string | null;
  pinnedIds: Record<string, true>;
  maxSessions: number;
  evictedCount: number;
  setHostScope: (hostInstanceId: string | null) => void;
  clearAll: () => void;
  setActiveSession: (sessionId: string | null) => void;
  pinSession: (sessionId: string) => void;
  unpinSession: (sessionId: string) => void;
  setMaxSessions: (limit: number) => void;
  load: (
    snap: SessionSnapshot,
    opts?: { replace?: boolean; hostInstanceId?: string | null },
  ) => void;
  apply: (
    sessionId: string,
    event: AgentEvent,
    seq: number,
    ts: string,
    expectedScope?: TranscriptScopeExpectation,
  ) => boolean;
  applyTranscript: (msg: TranscriptMessage) => void;
  removeSession: (sessionId: string) => void;
  setSessionLimitViews: (
    sessionId: string,
    limitResume: LimitResume | null,
    limitNotification: LimitNotification | null,
    expectedHostInstanceId?: string | null,
  ) => void;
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
    expectedControlId?: string,
  ) => void;
}

export const useTranscriptsStore = create<TranscriptsState>()((set, get) => ({
  byId: {},
  subagentStopStatus: {},
  lruOrder: [],
  activeSessionId: null,
  hostInstanceId: null,
  pinnedIds: {},
  maxSessions: DEFAULT_MAX_RETAINED_SESSIONS,
  evictedCount: 0,
  setHostScope: (hostInstanceId) =>
    set((s) => {
      if (s.hostInstanceId === hostInstanceId) return s;
      if (s.hostInstanceId !== null && hostInstanceId !== s.hostInstanceId) {
        return {
          byId: {},
          subagentStopStatus: {},
          lruOrder: [],
          activeSessionId: null,
          hostInstanceId,
          pinnedIds: {},
        };
      }
      if (hostInstanceId === null) {
        return { hostInstanceId: null };
      }
      const nextById: Record<string, TranscriptState> = {};
      let dropped = false;
      for (const [id, entry] of Object.entries(s.byId)) {
        if (entry.hostInstanceId && entry.hostInstanceId !== hostInstanceId) {
          dropped = true;
          continue;
        }
        nextById[id] = entry;
      }
      if (!dropped) return { hostInstanceId };
      const nextPinned: Record<string, true> = {};
      for (const id of Object.keys(s.pinnedIds)) {
        if (Object.hasOwn(nextById, id)) nextPinned[id] = true;
      }
      return {
        byId: nextById,
        lruOrder: s.lruOrder.filter((id) => Object.hasOwn(nextById, id)),
        pinnedIds: nextPinned,
        subagentStopStatus: pruneSubagentStopStatus(nextById, s.subagentStopStatus),
        activeSessionId:
          s.activeSessionId && Object.hasOwn(nextById, s.activeSessionId)
            ? s.activeSessionId
            : null,
        hostInstanceId,
      };
    }),
  clearAll: () =>
    set((s) => {
      if (
        Object.keys(s.byId).length === 0 &&
        Object.keys(s.subagentStopStatus).length === 0 &&
        s.lruOrder.length === 0 &&
        Object.keys(s.pinnedIds).length === 0 &&
        s.activeSessionId === null
      ) {
        return s;
      }
      return {
        byId: {},
        subagentStopStatus: {},
        lruOrder: [],
        activeSessionId: null,
        pinnedIds: {},
      };
    }),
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
      const resolvedHost =
        opts?.hostInstanceId !== undefined ? opts.hostInstanceId : s.hostInstanceId;
      const loaded = transcriptFromSnapshot(snap, {
        ...(resolvedHost !== null ? { hostInstanceId: resolvedHost } : {}),
      });
      const hostMismatch = Boolean(
        existing && (existing.hostInstanceId ?? null) !== (loaded.hostInstanceId ?? null),
      );
      const projectMismatch = Boolean(
        existing &&
          existing.projectId !== undefined &&
          (existing.projectId ?? null) !== (loaded.projectId ?? null),
      );
      const mustReplace = Boolean(opts?.replace) || hostMismatch || projectMismatch;
      if (existing && !mustReplace && coversTranscript(existing, loaded)) {
        const lruOrder = touchLruOrder(s.lruOrder, s.byId, id);
        if (lruOrder.length === s.lruOrder.length && lruOrder[lruOrder.length - 1] === id) {
          return s;
        }
        return { lruOrder };
      }
      const nextEntry = !existing || mustReplace ? loaded : mergeTranscripts(existing, loaded);
      const rawById = { ...s.byId, [id]: nextEntry };
      const baseStopStatus =
        hostMismatch || projectMismatch
          ? (() => {
              const nextStop = { ...s.subagentStopStatus };
              delete nextStop[id];
              return nextStop;
            })()
          : s.subagentStopStatus;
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
        subagentStopStatus: pruneSubagentStopStatus(retained.byId, baseStopStatus),
      };
    }),
  apply: (sessionId, event, seq, ts, expectedScope) => {
    const existing = get().byId[sessionId];
    if (!existing || !scopeMatchesTranscript(existing, expectedScope)) return false;
    if (seq <= existing.seq) return true;
    const next = applyAgentEvent(existing, event, { seq, ts });
    set((s) => {
      const current = s.byId[sessionId];
      if (!current || seq <= current.seq) return s;
      if (!scopeMatchesTranscript(current, expectedScope)) return s;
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
    return true;
  },
  applyTranscript: (msg) => {
    const existing = get().byId[msg.sessionId];
    if (!existing) return;
    const next = applyTranscriptMessage(existing, msg);
    set((s) => {
      const current = s.byId[msg.sessionId];
      if (!current) return s;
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
  setSessionLimitViews: (sessionId, limitResume, limitNotification, expectedHostInstanceId) =>
    set((s) => {
      if (
        expectedHostInstanceId !== undefined &&
        expectedHostInstanceId !== null &&
        s.hostInstanceId !== null &&
        s.hostInstanceId !== expectedHostInstanceId
      ) {
        return s;
      }
      const existing = s.byId[sessionId];
      if (!existing) return s;
      if (
        expectedHostInstanceId !== undefined &&
        expectedHostInstanceId !== null &&
        existing.hostInstanceId &&
        existing.hostInstanceId !== expectedHostInstanceId
      ) {
        return s;
      }
      return {
        byId: {
          ...s.byId,
          [sessionId]: {
            ...existing,
            limitResume,
            limitNotification,
          },
        },
      };
    }),
  setSubagentStopStatus: (sessionId, itemId, phase, expectedControlId) =>
    set((s) => {
      const currentSession = s.subagentStopStatus[sessionId];
      const current = currentSession?.[itemId];
      if (phase === null) {
        if (expectedControlId !== undefined && current?.controlId !== expectedControlId) return s;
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
      if (
        expectedControlId !== undefined &&
        phase !== "stopping" &&
        current?.controlId !== expectedControlId
      ) {
        return s;
      }
      const nextControlId = expectedControlId ?? current?.controlId;
      if (current?.phase === phase && current.controlId === nextControlId) return s;
      const nextEntry: SubagentStopState =
        nextControlId === undefined ? { phase } : { phase, controlId: nextControlId };
      return {
        subagentStopStatus: {
          ...s.subagentStopStatus,
          [sessionId]: {
            ...currentSession,
            [itemId]: nextEntry,
          },
        },
      };
    }),
}));
