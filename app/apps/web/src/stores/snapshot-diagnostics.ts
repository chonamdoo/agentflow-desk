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
  readonly runnerProviderIds: readonly string[];
  readonly unreadableCount: number;
  readonly unreadableByKind: UnreadableItemBreakdown;
  readonly droppedModelsByProvider: Readonly<Record<string, ProviderDroppedModelsInfo>>;
}

interface ProviderRefreshGuard {
  readonly expectedSnapshotSeq?: number | null;
  readonly expectedSnapshotRevision?: number;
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
  if (nextFingerprint === null) return previousDismissed;
  return previousDismissed === nextFingerprint ? previousDismissed : null;
}

function sameStringList(a: readonly string[], b: readonly string[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

interface SnapshotDiagnosticsState {
  snapshotSeq: number | null;
  snapshotGeneratedAt: string | null;
  snapshotRevision: number;
  runnerProviderIds: readonly string[];
  snapshotUnreadableByKind: UnreadableItemBreakdown;
  failedSessionFetchIds: readonly string[];
  unreadableCount: number;
  unreadableByKind: UnreadableItemBreakdown;
  droppedModelsByProvider: Readonly<Record<string, ProviderDroppedModelsInfo>>;
  errorFingerprint: string | null;
  dismissedFingerprint: string | null;
  recordSnapshotReport: (report: SnapshotResilienceReport) => void;
  syncRunnerProviders: (providerIds: readonly string[]) => void;
  recordProviderRefreshReport: (
    providerId: string,
    info: ProviderDroppedModelsInfo | null,
    unreadableModels: number,
    guard?: ProviderRefreshGuard,
  ) => void;
  recordSessionsFetchReport: (
    failedIds: readonly string[],
    resolvedIds: readonly string[],
    clearAnonymous?: boolean,
  ) => void;
  dismissBanner: () => void;
  reset: () => void;
}

export const useSnapshotDiagnosticsStore = create<SnapshotDiagnosticsState>((set) => ({
  snapshotSeq: null,
  snapshotGeneratedAt: null,
  snapshotRevision: 0,
  runnerProviderIds: [],
  snapshotUnreadableByKind: EMPTY_BREAKDOWN,
  failedSessionFetchIds: [],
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
        snapshotRevision: state.snapshotRevision + 1,
        runnerProviderIds: [...report.runnerProviderIds],
        snapshotUnreadableByKind: report.unreadableByKind,
        failedSessionFetchIds: [],
        unreadableCount: report.unreadableCount,
        unreadableByKind: report.unreadableByKind,
        droppedModelsByProvider: report.droppedModelsByProvider,
        errorFingerprint: nextFingerprint,
        dismissedFingerprint: nextDismissedFingerprint(state.dismissedFingerprint, nextFingerprint),
      };
    }),
  syncRunnerProviders: (providerIds) =>
    set((state) => {
      const nextProviderIds = [...providerIds];
      const activeSet = new Set(nextProviderIds);
      let removedModels = 0;
      const nextDropped: Record<string, ProviderDroppedModelsInfo> = {};
      for (const [id, info] of Object.entries(state.droppedModelsByProvider)) {
        if (activeSet.has(id)) {
          nextDropped[id] = info;
        } else {
          removedModels += info.count;
        }
      }
      if (removedModels === 0 && sameStringList(state.runnerProviderIds, nextProviderIds)) {
        return state;
      }
      const nextSnapshotBreakdown: UnreadableItemBreakdown = {
        ...state.snapshotUnreadableByKind,
        models: Math.max(0, state.snapshotUnreadableByKind.models - removedModels),
      };
      const nextByKind: UnreadableItemBreakdown = {
        ...nextSnapshotBreakdown,
        sessions: nextSnapshotBreakdown.sessions + state.failedSessionFetchIds.length,
      };
      const nextTotal = sumBreakdown(nextByKind);
      const nextFingerprint = computeDiagnosticsFingerprint(nextTotal, nextByKind, nextDropped);
      return {
        snapshotRevision: state.snapshotRevision + 1,
        runnerProviderIds: nextProviderIds,
        snapshotUnreadableByKind: nextSnapshotBreakdown,
        droppedModelsByProvider: nextDropped,
        unreadableCount: nextTotal,
        unreadableByKind: nextByKind,
        errorFingerprint: nextFingerprint,
        dismissedFingerprint: nextDismissedFingerprint(state.dismissedFingerprint, nextFingerprint),
      };
    }),
  recordProviderRefreshReport: (providerId, info, unreadableModels, guard) =>
    set((state) => {
      if (
        guard?.expectedSnapshotRevision !== undefined &&
        state.snapshotRevision !== guard.expectedSnapshotRevision
      ) {
        return state;
      }
      if (
        guard?.expectedSnapshotSeq !== undefined &&
        guard.expectedSnapshotSeq !== null &&
        state.snapshotSeq !== null &&
        state.snapshotSeq > guard.expectedSnapshotSeq
      ) {
        return state;
      }
      if (state.snapshotSeq !== null && !state.runnerProviderIds.includes(providerId)) {
        return state;
      }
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
      const nextByKind: UnreadableItemBreakdown = {
        ...nextSnapshotBreakdown,
        sessions: nextSnapshotBreakdown.sessions + state.failedSessionFetchIds.length,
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
  recordSessionsFetchReport: (failedIds, resolvedIds, clearAnonymous = false) =>
    set((state) => {
      const nextSet = new Set(state.failedSessionFetchIds);
      if (clearAnonymous) {
        for (const id of nextSet) {
          if (id === "__non_array__" || id.startsWith("__unattributed_")) {
            nextSet.delete(id);
          }
        }
      }
      for (const id of resolvedIds) {
        nextSet.delete(id);
      }
      for (const id of failedIds) {
        nextSet.add(id);
      }
      const nextFailed = [...nextSet].sort();
      if (sameStringList(state.failedSessionFetchIds, nextFailed)) return state;
      const nextByKind: UnreadableItemBreakdown = {
        ...state.snapshotUnreadableByKind,
        sessions: state.snapshotUnreadableByKind.sessions + nextFailed.length,
      };
      const nextTotal = sumBreakdown(nextByKind);
      const nextFingerprint = computeDiagnosticsFingerprint(
        nextTotal,
        nextByKind,
        state.droppedModelsByProvider,
      );
      return {
        failedSessionFetchIds: nextFailed,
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
    set((state) => ({
      snapshotSeq: null,
      snapshotGeneratedAt: null,
      snapshotRevision: state.snapshotRevision + 1,
      runnerProviderIds: [],
      snapshotUnreadableByKind: EMPTY_BREAKDOWN,
      failedSessionFetchIds: [],
      unreadableCount: 0,
      unreadableByKind: EMPTY_BREAKDOWN,
      droppedModelsByProvider: {},
      errorFingerprint: null,
      dismissedFingerprint: null,
    })),
}));
