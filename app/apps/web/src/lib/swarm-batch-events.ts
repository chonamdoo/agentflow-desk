import type { QueryClient } from "@tanstack/react-query";
import type { SwarmBatchDetail, SwarmBatchListResponse, SwarmBatchState } from "./api/feature-apis";

export interface SwarmBatchRealtimeFrame {
  readonly type: "swarm_batch";
  readonly action: string;
  readonly projectId: string;
  readonly batchId: string;
  readonly planSha: string;
  readonly state: string;
  readonly at: string;
}

type SwarmBatchListener = (frame: SwarmBatchRealtimeFrame) => void;

interface ObservedBatchRecord {
  readonly batchId: string;
  readonly planSha: string;
  readonly state: SwarmBatchState;
  readonly action: string;
  readonly at: string;
  readonly seq: number;
  readonly fromRealtime: boolean;
}

interface ProjectSwarmSync {
  epoch: number;
  refreshRequestedEpoch: number;
  refreshHandledEpoch: number;
  refreshLoop: Promise<void> | null;
  activeRefetch: Promise<void> | null;
  observedByBatchId: Map<string, ObservedBatchRecord>;
}

const MAX_OBSERVED_BATCHES = 128;

const SWARM_BATCH_STATES = new Set<SwarmBatchState>([
  "proposed",
  "active",
  "partial_failure",
  "conflict",
  "completed",
  "rejected",
]);

const swarmBatchListeners = new Set<SwarmBatchListener>();
const syncByClient = new WeakMap<QueryClient, Map<string, ProjectSwarmSync>>();
const processedFramesByClient = new WeakMap<QueryClient, WeakSet<SwarmBatchRealtimeFrame>>();

function swarmBatchesRootKey() {
  return ["swarm-batches"] as const;
}

function swarmBatchesProjectKey(projectId: string) {
  return ["swarm-batches", projectId] as const;
}

export function swarmBatchesQueryKey(projectId: string, updatedAt: string) {
  return ["swarm-batches", projectId, updatedAt] as const;
}

function parseSwarmBatchState(value: string, action?: string): SwarmBatchState | null {
  if (SWARM_BATCH_STATES.has(value as SwarmBatchState)) {
    return value as SwarmBatchState;
  }
  if (action === "rejected") return "rejected";
  return null;
}

function getClientSyncMap(queryClient: QueryClient): Map<string, ProjectSwarmSync> {
  let map = syncByClient.get(queryClient);
  if (!map) {
    map = new Map();
    syncByClient.set(queryClient, map);
  }
  return map;
}

function getProjectSync(queryClient: QueryClient, projectId: string): ProjectSwarmSync {
  const map = getClientSyncMap(queryClient);
  let state = map.get(projectId);
  if (!state) {
    state = {
      epoch: 0,
      refreshRequestedEpoch: 0,
      refreshHandledEpoch: 0,
      refreshLoop: null,
      activeRefetch: null,
      observedByBatchId: new Map(),
    };
    map.set(projectId, state);
  }
  return state;
}

function getProcessedFrames(queryClient: QueryClient): WeakSet<SwarmBatchRealtimeFrame> {
  let set = processedFramesByClient.get(queryClient);
  if (!set) {
    set = new WeakSet();
    processedFramesByClient.set(queryClient, set);
  }
  return set;
}

function recordObservation(
  map: Map<string, ObservedBatchRecord>,
  record: ObservedBatchRecord,
): void {
  map.delete(record.batchId);
  map.set(record.batchId, record);
  while (map.size > MAX_OBSERVED_BATCHES) {
    let evictKey: string | undefined;
    for (const [key, entry] of map) {
      if (entry.state !== "rejected") {
        evictKey = key;
        break;
      }
    }
    if (!evictKey) {
      evictKey = map.keys().next().value;
    }
    if (!evictKey) break;
    map.delete(evictKey);
  }
}

function shouldAcceptObservation(
  prev: ObservedBatchRecord | undefined,
  next: ObservedBatchRecord,
  readEpoch?: number,
): boolean {
  if (!prev) return true;
  if (prev.state === "rejected") return false;
  if (prev.state !== "proposed" && next.state === "proposed") return false;
  if (!next.fromRealtime && readEpoch !== undefined && readEpoch < prev.seq) {
    return false;
  }
  return true;
}

function reconcileBatch(
  batch: SwarmBatchDetail,
  obs: ObservedBatchRecord | undefined,
  readEpoch?: number,
): SwarmBatchDetail {
  if (!obs) return batch;
  if (obs.state === "rejected" && batch.state !== "rejected") {
    return { ...batch, state: "rejected" };
  }
  if (batch.state === "proposed" && obs.state !== "proposed") {
    return { ...batch, state: obs.state };
  }
  if (
    obs.fromRealtime &&
    readEpoch !== undefined &&
    readEpoch < obs.seq &&
    obs.state !== "proposed" &&
    batch.state !== obs.state
  ) {
    return { ...batch, state: obs.state };
  }
  return batch;
}

function startRefreshLoop(
  queryClient: QueryClient,
  projectId: string,
  state: ProjectSwarmSync,
): void {
  if (state.refreshLoop) return;
  const queryKey = swarmBatchesProjectKey(projectId);
  state.refreshLoop = (async () => {
    try {
      while (state.refreshHandledEpoch < state.refreshRequestedEpoch) {
        const targetEpoch = state.refreshRequestedEpoch;
        await queryClient.cancelQueries({ queryKey });
        if (state.refreshRequestedEpoch !== targetEpoch) continue;
        state.refreshHandledEpoch = targetEpoch;
        void queryClient.invalidateQueries({ queryKey, refetchType: "none" });
        const refetch = queryClient.refetchQueries({ queryKey, type: "active" });
        state.activeRefetch = refetch;
        void refetch.finally(() => {
          if (state.activeRefetch === refetch) {
            state.activeRefetch = null;
          }
        });
      }
    } finally {
      state.refreshLoop = null;
      if (state.refreshHandledEpoch < state.refreshRequestedEpoch) {
        startRefreshLoop(queryClient, projectId, state);
      }
    }
  })();
}

export function getSwarmBatchSyncEpoch(queryClient: QueryClient, projectId: string): number {
  return syncByClient.get(queryClient)?.get(projectId)?.epoch ?? 0;
}

function scheduleSwarmBatchRefresh(queryClient: QueryClient, projectId: string): void {
  const state = getProjectSync(queryClient, projectId);
  state.epoch += 1;
  state.refreshRequestedEpoch = state.epoch;
  startRefreshLoop(queryClient, projectId, state);
}

export async function settleSwarmBatchesRefresh(
  queryClient: QueryClient,
  projectId: string,
): Promise<void> {
  const state = getProjectSync(queryClient, projectId);
  state.epoch += 1;
  state.refreshRequestedEpoch = state.epoch;
  startRefreshLoop(queryClient, projectId, state);
  while (state.refreshLoop || state.activeRefetch) {
    if (state.refreshLoop) {
      await state.refreshLoop;
    }
    if (state.activeRefetch) {
      await state.activeRefetch;
    }
  }
}

export function refreshActiveSwarmBatches(queryClient: QueryClient): void {
  const projectIds = new Set<string>();
  for (const query of queryClient.getQueryCache().findAll({ queryKey: swarmBatchesRootKey() })) {
    const projectId = query.queryKey[1];
    if (typeof projectId === "string" && projectId.length > 0) {
      projectIds.add(projectId);
    }
  }
  for (const projectId of projectIds) {
    scheduleSwarmBatchRefresh(queryClient, projectId);
  }
}

export function applySwarmBatchFrame(
  queryClient: QueryClient,
  frame: SwarmBatchRealtimeFrame,
): void {
  const processed = getProcessedFrames(queryClient);
  if (processed.has(frame)) return;
  processed.add(frame);

  const state = getProjectSync(queryClient, frame.projectId);
  state.epoch += 1;
  const seq = state.epoch;
  const parsedState = parseSwarmBatchState(frame.state, frame.action);
  let effectiveObs: ObservedBatchRecord | undefined;

  if (parsedState) {
    const candidate: ObservedBatchRecord = {
      batchId: frame.batchId,
      planSha: frame.planSha,
      state: parsedState,
      action: frame.action,
      at: frame.at,
      seq,
      fromRealtime: true,
    };
    const prev = state.observedByBatchId.get(frame.batchId);
    if (shouldAcceptObservation(prev, candidate)) {
      recordObservation(state.observedByBatchId, candidate);
      effectiveObs = candidate;
    } else {
      effectiveObs = prev;
    }
  }

  if (effectiveObs && effectiveObs.state !== "proposed") {
    const obs = effectiveObs;
    queryClient.setQueriesData<SwarmBatchListResponse>(
      { queryKey: swarmBatchesProjectKey(frame.projectId) },
      (current) => {
        if (!current) return current;
        let changed = false;
        const batches = current.batches.map((batch) => {
          if (batch.batchId !== frame.batchId) return batch;
          const next = reconcileBatch(batch, obs, seq - 1);
          if (next !== batch) changed = true;
          return next;
        });
        return changed ? { ...current, batches } : current;
      },
    );
  }

  state.refreshRequestedEpoch = state.epoch;
  startRefreshLoop(queryClient, frame.projectId, state);
}

export function reconcileSwarmBatchListReadOnly(
  queryClient: QueryClient,
  projectId: string,
  response: SwarmBatchListResponse,
  readEpoch?: number,
): SwarmBatchListResponse {
  const state = syncByClient.get(queryClient)?.get(projectId);
  if (!state || state.observedByBatchId.size === 0) return response;
  let changed = false;
  const batches = response.batches.map((batch) => {
    const next = reconcileBatch(batch, state.observedByBatchId.get(batch.batchId), readEpoch);
    if (next !== batch) changed = true;
    return next;
  });
  return changed ? { ...response, batches } : response;
}

export function reconcileSwarmBatchList(
  queryClient: QueryClient,
  projectId: string,
  response: SwarmBatchListResponse,
  readEpoch: number,
): SwarmBatchListResponse {
  const state = getProjectSync(queryClient, projectId);
  const reconciled = reconcileSwarmBatchListReadOnly(queryClient, projectId, response, readEpoch);

  for (const batch of reconciled.batches) {
    if (batch.state === "proposed") continue;
    const candidate: ObservedBatchRecord = {
      batchId: batch.batchId,
      planSha: batch.planSha,
      state: batch.state,
      action: "fetched",
      at: batch.updatedAt ?? "",
      seq: readEpoch,
      fromRealtime: false,
    };
    const prev = state.observedByBatchId.get(batch.batchId);
    if (shouldAcceptObservation(prev, candidate, readEpoch)) {
      recordObservation(state.observedByBatchId, candidate);
    }
  }

  if (readEpoch < state.epoch && state.refreshHandledEpoch < state.epoch) {
    state.refreshRequestedEpoch = state.epoch;
    startRefreshLoop(queryClient, projectId, state);
  }

  return reconciled;
}

export function parseSwarmBatchFrame(raw: unknown): SwarmBatchRealtimeFrame | null {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return null;
  const frame = raw as Record<string, unknown>;
  if (frame.type !== "swarm_batch") return null;
  if (
    typeof frame.action !== "string" ||
    typeof frame.projectId !== "string" ||
    typeof frame.batchId !== "string" ||
    typeof frame.planSha !== "string" ||
    typeof frame.state !== "string"
  ) {
    return null;
  }
  return {
    type: "swarm_batch",
    action: frame.action,
    projectId: frame.projectId,
    batchId: frame.batchId,
    planSha: frame.planSha,
    state: frame.state,
    at: typeof frame.at === "string" ? frame.at : "",
  };
}

export function onSwarmBatchFrame(listener: SwarmBatchListener): () => void {
  swarmBatchListeners.add(listener);
  return () => {
    swarmBatchListeners.delete(listener);
  };
}

export function dispatchSwarmBatchFrame(frame: SwarmBatchRealtimeFrame): void {
  for (const listener of swarmBatchListeners) listener(frame);
}
