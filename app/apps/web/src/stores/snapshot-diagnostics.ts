import { create } from "zustand";

export interface UnreadableItemBreakdown {
  readonly sessions: number;
  readonly projects: number;
  readonly inbox: number;
  readonly automations: number;
  readonly scheduled: number;
  readonly providers: number;
  readonly models: number;
  readonly other: number;
}

export interface DroppedModelNoticeItem {
  readonly id: string | null;
}

export interface ProviderDroppedModelsInfo {
  readonly count: number;
  readonly items: readonly DroppedModelNoticeItem[];
  readonly defaultModelDropped: boolean;
  readonly droppedDefaultId: string | null;
  readonly allDropped: boolean;
}

export interface SnapshotResilienceReport {
  readonly snapshotSeq: number;
  readonly snapshotGeneratedAt: string;
  readonly unreadableCount: number;
  readonly unreadableByKind: UnreadableItemBreakdown;
  readonly droppedModelsByProvider: Readonly<Record<string, ProviderDroppedModelsInfo>>;
}

const EMPTY_BREAKDOWN: UnreadableItemBreakdown = {
  sessions: 0,
  projects: 0,
  inbox: 0,
  automations: 0,
  scheduled: 0,
  providers: 0,
  models: 0,
  other: 0,
};

function sumBreakdown(breakdown: UnreadableItemBreakdown): number {
  return (
    breakdown.sessions +
    breakdown.projects +
    breakdown.inbox +
    breakdown.automations +
    breakdown.scheduled +
    breakdown.providers +
    breakdown.models +
    breakdown.other
  );
}

function computeDiagnosticsFingerprint(
  unreadableCount: number,
  unreadableByKind: UnreadableItemBreakdown,
  droppedModelsByProvider: Readonly<Record<string, ProviderDroppedModelsInfo>>,
): string | null {
  if (unreadableCount <= 0) return null;
  const droppedPart = Object.keys(droppedModelsByProvider)
    .sort()
    .map((id) => {
      const info = droppedModelsByProvider[id];
      if (!info) return "";
      return `${id}:${info.count}:${info.allDropped ? 1 : 0}:${info.defaultModelDropped ? 1 : 0}`;
    })
    .filter((part) => part.length > 0)
    .join(",");
  return [
    unreadableCount,
    unreadableByKind.sessions,
    unreadableByKind.projects,
    unreadableByKind.inbox,
    unreadableByKind.automations,
    unreadableByKind.scheduled,
    unreadableByKind.providers,
    unreadableByKind.models,
    unreadableByKind.other,
    droppedPart,
  ].join("|");
}

function nextDismissedFingerprint(
  previousDismissed: string | null,
  nextFingerprint: string | null,
): string | null {
  if (nextFingerprint === null) return null;
  return previousDismissed === nextFingerprint ? previousDismissed : null;
}

function sumSessionFetchDropped(byKey: Readonly<Record<string, number>>): number {
  let total = 0;
  for (const count of Object.values(byKey)) {
    total += count;
  }
  return total;
}

interface SnapshotDiagnosticsState {
  snapshotSeq: number | null;
  snapshotGeneratedAt: string | null;
  snapshotUnreadableByKind: UnreadableItemBreakdown;
  sessionFetchDroppedByKey: Readonly<Record<string, number>>;
  unreadableCount: number;
  unreadableByKind: UnreadableItemBreakdown;
  droppedModelsByProvider: Readonly<Record<string, ProviderDroppedModelsInfo>>;
  errorFingerprint: string | null;
  dismissedFingerprint: string | null;
  recordSnapshotReport: (report: SnapshotResilienceReport) => void;
  recordProviderRefreshReport: (
    providerId: string,
    info: ProviderDroppedModelsInfo | null,
    unreadableModels: number,
  ) => void;
  recordSessionsFetchReport: (requestKey: string, dropped: number) => void;
  dismissBanner: () => void;
  reset: () => void;
}

export const useSnapshotDiagnosticsStore = create<SnapshotDiagnosticsState>((set) => ({
  snapshotSeq: null,
  snapshotGeneratedAt: null,
  snapshotUnreadableByKind: EMPTY_BREAKDOWN,
  sessionFetchDroppedByKey: {},
  unreadableCount: 0,
  unreadableByKind: EMPTY_BREAKDOWN,
  droppedModelsByProvider: {},
  errorFingerprint: null,
  dismissedFingerprint: null,
  recordSnapshotReport: (report) =>
    set((state) => {
      if (
        state.snapshotSeq !== null &&
        (state.snapshotSeq > report.snapshotSeq ||
          (state.snapshotSeq === report.snapshotSeq &&
            state.snapshotGeneratedAt !== null &&
            state.snapshotGeneratedAt > report.snapshotGeneratedAt))
      ) {
        return state;
      }
      const nextFingerprint = computeDiagnosticsFingerprint(
        report.unreadableCount,
        report.unreadableByKind,
        report.droppedModelsByProvider,
      );
      return {
        snapshotSeq: report.snapshotSeq,
        snapshotGeneratedAt: report.snapshotGeneratedAt,
        snapshotUnreadableByKind: report.unreadableByKind,
        sessionFetchDroppedByKey: {},
        unreadableCount: report.unreadableCount,
        unreadableByKind: report.unreadableByKind,
        droppedModelsByProvider: report.droppedModelsByProvider,
        errorFingerprint: nextFingerprint,
        dismissedFingerprint: nextDismissedFingerprint(state.dismissedFingerprint, nextFingerprint),
      };
    }),
  recordProviderRefreshReport: (providerId, info, unreadableModels) =>
    set((state) => {
      const nextDropped = { ...state.droppedModelsByProvider };
      const prevMalformed = nextDropped[providerId]?.count ?? 0;
      if (info && info.count > 0) {
        nextDropped[providerId] = info;
      } else {
        delete nextDropped[providerId];
      }
      const nextModelsCount = Math.max(
        0,
        state.snapshotUnreadableByKind.models - prevMalformed + unreadableModels,
      );
      const nextSnapshotBreakdown: UnreadableItemBreakdown = {
        ...state.snapshotUnreadableByKind,
        models: nextModelsCount,
      };
      const extraSessions = sumSessionFetchDropped(state.sessionFetchDroppedByKey);
      const nextByKind: UnreadableItemBreakdown = {
        ...nextSnapshotBreakdown,
        sessions: nextSnapshotBreakdown.sessions + extraSessions,
      };
      const nextTotal = sumBreakdown(nextByKind);
      const nextFingerprint = computeDiagnosticsFingerprint(nextTotal, nextByKind, nextDropped);
      return {
        snapshotUnreadableByKind: nextSnapshotBreakdown,
        droppedModelsByProvider: nextDropped,
        unreadableCount: nextTotal,
        unreadableByKind: nextByKind,
        errorFingerprint: nextFingerprint,
        dismissedFingerprint: nextDismissedFingerprint(state.dismissedFingerprint, nextFingerprint),
      };
    }),
  recordSessionsFetchReport: (requestKey, dropped) =>
    set((state) => {
      const normalized = Math.max(0, dropped);
      const prevForKey = state.sessionFetchDroppedByKey[requestKey] ?? 0;
      if (prevForKey === normalized) return state;
      const nextMap = { ...state.sessionFetchDroppedByKey };
      if (normalized > 0) {
        nextMap[requestKey] = normalized;
      } else {
        delete nextMap[requestKey];
      }
      const extraSessions = sumSessionFetchDropped(nextMap);
      const nextByKind: UnreadableItemBreakdown = {
        ...state.snapshotUnreadableByKind,
        sessions: state.snapshotUnreadableByKind.sessions + extraSessions,
      };
      const nextTotal = sumBreakdown(nextByKind);
      const nextFingerprint = computeDiagnosticsFingerprint(
        nextTotal,
        nextByKind,
        state.droppedModelsByProvider,
      );
      return {
        sessionFetchDroppedByKey: nextMap,
        unreadableCount: nextTotal,
        unreadableByKind: nextByKind,
        errorFingerprint: nextFingerprint,
        dismissedFingerprint: nextDismissedFingerprint(state.dismissedFingerprint, nextFingerprint),
      };
    }),
  dismissBanner: () =>
    set((state) => ({
      dismissedFingerprint: state.errorFingerprint,
    })),
  reset: () =>
    set({
      snapshotSeq: null,
      snapshotGeneratedAt: null,
      snapshotUnreadableByKind: EMPTY_BREAKDOWN,
      sessionFetchDroppedByKey: {},
      unreadableCount: 0,
      unreadableByKind: EMPTY_BREAKDOWN,
      droppedModelsByProvider: {},
      errorFingerprint: null,
      dismissedFingerprint: null,
    }),
}));
