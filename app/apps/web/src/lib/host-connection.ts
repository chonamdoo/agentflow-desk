import type { HealthResponse } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { useConnectionStore } from "@/stores/connection";
import type { CodeDenClient } from "./api/client";
import { snapshotKey } from "./queries";

const HOST_HEARTBEAT_INTERVAL_MS = 5_000;
const HOST_HEARTBEAT_TIMEOUT_MS = 4_500;
const HOST_HEARTBEAT_MISS_THRESHOLD = 2;

export function formatDisconnectClock(timestampMs: number): string {
  const date = new Date(timestampMs);
  const hours = String(date.getHours()).padStart(2, "0");
  const minutes = String(date.getMinutes()).padStart(2, "0");
  const seconds = String(date.getSeconds()).padStart(2, "0");
  return `${hours}:${minutes}:${seconds}`;
}

export interface HostHeartbeatOptions {
  readonly intervalMs?: number;
  readonly timeoutMs?: number;
  readonly missThreshold?: number;
  readonly now?: () => number;
}

function withTimeout<T>(promise: Promise<T>, timeoutMs: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error("Heartbeat timed out")), timeoutMs);
    promise.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (err: unknown) => {
        clearTimeout(timer);
        reject(err);
      },
    );
  });
}

export async function probeHostHealth(
  client: CodeDenClient,
  queryClient: QueryClient,
  opts: Pick<HostHeartbeatOptions, "timeoutMs" | "missThreshold" | "now"> = {},
): Promise<boolean> {
  const timeoutMs = opts.timeoutMs ?? HOST_HEARTBEAT_TIMEOUT_MS;
  const missThreshold = opts.missThreshold ?? HOST_HEARTBEAT_MISS_THRESHOLD;
  const now = opts.now ?? Date.now;
  const store = useConnectionStore.getState();
  const wasDisconnected = store.disconnected;

  try {
    const health: HealthResponse = await withTimeout(client.getHealth(), timeoutMs);
    useConnectionStore.getState().markHealthy(now(), health);
    if (wasDisconnected) {
      void queryClient.refetchQueries({ queryKey: snapshotKey });
    }
    return true;
  } catch {
    useConnectionStore.getState().recordHeartbeatMiss(now(), missThreshold);
    return false;
  }
}

export function startHostHeartbeat(
  client: CodeDenClient,
  queryClient: QueryClient,
  opts: HostHeartbeatOptions = {},
): () => void {
  const intervalMs = opts.intervalMs ?? HOST_HEARTBEAT_INTERVAL_MS;
  const timeoutMs = opts.timeoutMs ?? HOST_HEARTBEAT_TIMEOUT_MS;
  const missThreshold = opts.missThreshold ?? HOST_HEARTBEAT_MISS_THRESHOLD;
  const now = opts.now ?? Date.now;
  let stopped = false;
  let inFlight = false;
  let pendingReconnectProbe = false;

  const tick = async () => {
    if (stopped) return;
    if (inFlight) {
      if (useConnectionStore.getState().disconnected) {
        pendingReconnectProbe = true;
      }
      return;
    }
    inFlight = true;
    try {
      await probeHostHealth(client, queryClient, { timeoutMs, missThreshold, now });
    } finally {
      inFlight = false;
      if (pendingReconnectProbe && !stopped && useConnectionStore.getState().disconnected) {
        pendingReconnectProbe = false;
        void tick();
      } else {
        pendingReconnectProbe = false;
      }
    }
  };

  const timer = setInterval(() => {
    void tick();
  }, intervalMs);

  let prevSocketState: "connecting" | "open" | "closed" | null = null;
  const offSocket = client.onConnectionChange((state) => {
    if (!stopped) {
      if (prevSocketState === "open" && state === "closed") {
        void tick();
      } else if (state === "open" && useConnectionStore.getState().disconnected) {
        void tick();
      }
    }
    prevSocketState = state;
  });

  const onOnline = () => {
    if (!stopped && useConnectionStore.getState().disconnected) {
      void tick();
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener("online", onOnline);
  }

  return () => {
    stopped = true;
    clearInterval(timer);
    offSocket();
    if (typeof window !== "undefined") {
      window.removeEventListener("online", onOnline);
    }
  };
}
