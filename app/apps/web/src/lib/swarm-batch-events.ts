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

const swarmBatchListeners = new Set<SwarmBatchListener>();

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
