import type { HealthResponse } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import type { CodeDenClient } from "./api/client";
import { ApiRequestError } from "./api/http";
import { snapshotKey } from "./queries";

const HOST_HEARTBEAT_INTERVAL_MS = 5_000;
const HOST_HEARTBEAT_HIDDEN_INTERVAL_MS = 30_000;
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
  readonly hiddenIntervalMs?: number;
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
  if (store.hostOriginExpired) return false;
  const wasDisconnected = store.disconnected;
  const guard = {
    authEpoch: getComposerDraftAuthEpoch(),
    connectionPeriod: store.connectionPeriod,
    hostInstanceId: store.hostInstanceId,
    accountScope: store.accountScope,
    origin: store.draftScope?.origin ?? null,
  };
  const isSameEpochAndPeriod = () => {
    const conn = useConnectionStore.getState();
    return (
      getComposerDraftAuthEpoch() === guard.authEpoch &&
      conn.connectionPeriod === guard.connectionPeriod &&
      conn.accountScope === guard.accountScope &&
      (guard.origin === null ||
        conn.draftScope === null ||
        conn.draftScope.origin === guard.origin) &&
      conn.auth !== "unauthorized"
    );
  };

  try {
    const health: HealthResponse = await withTimeout(client.getHealth(), timeoutMs);
    const current = useConnectionStore.getState();
    const hostMatches =
      current.hostInstanceId === null ||
      current.hostInstanceId === guard.hostInstanceId ||
      (health.instanceId !== undefined && current.hostInstanceId === health.instanceId);
    if (!isSameEpochAndPeriod() || current.hostOriginExpired || !hostMatches) {
      return false;
    }
    current.markHealthy(now(), health);
    if (wasDisconnected) {
      void queryClient.refetchQueries({ queryKey: snapshotKey });
    }
    return true;
  } catch (error) {
    if (
      !isSameEpochAndPeriod() ||
      useConnectionStore.getState().hostInstanceId !== guard.hostInstanceId
    ) {
      return false;
    }
    if (
      error instanceof ApiRequestError &&
      error.status === 403 &&
      error.code === "forbidden_host"
    ) {
      useConnectionStore.getState().markHostOriginExpired(now());
    } else {
      useConnectionStore.getState().recordHeartbeatMiss(now(), missThreshold);
    }
    return false;
  }
}

export function startHostHeartbeat(
  client: CodeDenClient,
  queryClient: QueryClient,
  opts: HostHeartbeatOptions = {},
): () => void {
  const intervalMs = opts.intervalMs ?? HOST_HEARTBEAT_INTERVAL_MS;
  const hiddenIntervalMs = opts.hiddenIntervalMs ?? HOST_HEARTBEAT_HIDDEN_INTERVAL_MS;
  const timeoutMs = opts.timeoutMs ?? HOST_HEARTBEAT_TIMEOUT_MS;
  const missThreshold = opts.missThreshold ?? HOST_HEARTBEAT_MISS_THRESHOLD;
  const now = opts.now ?? Date.now;
  let stopped = false;
  let inFlight = false;
  let pendingReconnectProbe = false;

  const tick = async () => {
    if (stopped || useConnectionStore.getState().hostOriginExpired) return;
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
      const conn = useConnectionStore.getState();
      if (pendingReconnectProbe && !stopped && conn.disconnected && !conn.hostOriginExpired) {
        pendingReconnectProbe = false;
        void tick();
      } else {
        pendingReconnectProbe = false;
      }
      if (!stopped) reschedule();
    }
  };

  let socketState: "connecting" | "open" | "closed" | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let hiddenAt: number | null = typeof document !== "undefined" && document.hidden ? now() : null;
  const shouldPause = () => {
    const conn = useConnectionStore.getState();
    return (
      conn.hostOriginExpired ||
      (socketState === "open" && !conn.disconnected && conn.missedHeartbeats === 0)
    );
  };
  const schedule = () => {
    clearTimeout(timer);
    timer = undefined;
    if (stopped || shouldPause()) return;
    timer = setTimeout(() => {
      void tick();
      schedule();
    }, intervalMs);
  };
  const reschedule = () => {
    if (stopped) return;
    if (shouldPause()) {
      clearTimeout(timer);
      timer = undefined;
      return;
    }
    if (timer === undefined) {
      schedule();
    }
  };

  const offSocket = client.onConnectionChange((state) => {
    const prevSocketState = socketState;
    socketState = state;
    if (!stopped) {
      const conn = useConnectionStore.getState();
      if (!conn.hostOriginExpired) {
        if (prevSocketState === "open" && state !== "open") {
          void tick();
        } else if (state === "open" && conn.disconnected) {
          void tick();
        }
      }
      reschedule();
    }
  });
  reschedule();

  const offConnection = useConnectionStore.subscribe((next, prev) => {
    if (
      !stopped &&
      (next.disconnected !== prev.disconnected ||
        next.missedHeartbeats !== prev.missedHeartbeats ||
        next.hostOriginExpired !== prev.hostOriginExpired)
    ) {
      reschedule();
    }
  });

  const onVisibility = () => {
    if (stopped) return;
    if (document.hidden) {
      hiddenAt = now();
      reschedule();
      return;
    }
    const hiddenFor = hiddenAt === null ? 0 : now() - hiddenAt;
    hiddenAt = null;
    const conn = useConnectionStore.getState();
    if (conn.hostOriginExpired) {
      reschedule();
      return;
    }
    if (conn.disconnected || socketState !== "open" || hiddenFor >= hiddenIntervalMs) {
      void tick();
      schedule();
    } else {
      reschedule();
    }
  };
  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibility);
  }

  const onOnline = () => {
    if (!stopped && !useConnectionStore.getState().hostOriginExpired) {
      void tick();
      reschedule();
    }
  };
  if (typeof window !== "undefined") {
    window.addEventListener("online", onOnline);
  }

  return () => {
    stopped = true;
    clearTimeout(timer);
    timer = undefined;
    offSocket();
    offConnection();
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", onVisibility);
    }
    if (typeof window !== "undefined") {
      window.removeEventListener("online", onOnline);
    }
  };
}
