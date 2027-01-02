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
  readonly reason: string | null;
}

export interface ProviderDroppedModelsInfo {
  readonly count: number;
  readonly serverCount: number;
  readonly clientMalformedCount: number;
  readonly reasons: readonly string[];
  readonly serverReasonMissing: boolean;
  readonly items: readonly DroppedModelNoticeItem[];
  readonly defaultModelDropped: boolean;
  readonly droppedDefaultId: string | null;
  readonly allDropped: boolean;
}

export interface SnapshotResilienceReport {
  readonly snapshotSeq: number;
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

interface SnapshotDiagnosticsState {
  snapshotSeq: number | null;
  unreadableCount: number;
  unreadableByKind: UnreadableItemBreakdown;
  droppedModelsByProvider: Readonly<Record<string, ProviderDroppedModelsInfo>>;
  dismissedSeq: number | null;
  recordSnapshotReport: (report: SnapshotResilienceReport) => void;
  recordProviderRefreshReport: (
    providerId: string,
    info: ProviderDroppedModelsInfo | null,
    unreadableModels: number,
  ) => void;
  dismissBanner: () => void;
  reset: () => void;
}

export const useSnapshotDiagnosticsStore = create<SnapshotDiagnosticsState>((set) => ({
  snapshotSeq: null,
  unreadableCount: 0,
  unreadableByKind: EMPTY_BREAKDOWN,
  droppedModelsByProvider: {},
  dismissedSeq: null,
  recordSnapshotReport: (report) =>
    set((state) => ({
      snapshotSeq: report.snapshotSeq,
      unreadableCount: report.unreadableCount,
      unreadableByKind: report.unreadableByKind,
      droppedModelsByProvider: report.droppedModelsByProvider,
      dismissedSeq:
        report.unreadableCount === 0
          ? null
          : state.dismissedSeq === report.snapshotSeq
            ? state.dismissedSeq
            : null,
    })),
  recordProviderRefreshReport: (providerId, info, unreadableModels) =>
    set((state) => {
      const nextDropped = { ...state.droppedModelsByProvider };
      const prevMalformed = nextDropped[providerId]?.clientMalformedCount ?? 0;
      if (info && info.count > 0) {
        nextDropped[providerId] = info;
      } else {
        delete nextDropped[providerId];
      }
      const nextModelsCount = Math.max(
        0,
        state.unreadableByKind.models - prevMalformed + unreadableModels,
      );
      const nextTotal = Math.max(0, state.unreadableCount - prevMalformed + unreadableModels);
      return {
        droppedModelsByProvider: nextDropped,
        unreadableCount: nextTotal,
        unreadableByKind: {
          ...state.unreadableByKind,
          models: nextModelsCount,
        },
        dismissedSeq: nextTotal > state.unreadableCount ? null : state.dismissedSeq,
      };
    }),
  dismissBanner: () =>
    set((state) => ({
      dismissedSeq: state.snapshotSeq ?? -1,
    })),
  reset: () =>
    set({
      snapshotSeq: null,
      unreadableCount: 0,
      unreadableByKind: EMPTY_BREAKDOWN,
      droppedModelsByProvider: {},
      dismissedSeq: null,
    }),
}));
