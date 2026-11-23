import {
  type EventEnvelope,
  EventEnvelope as EventEnvelopeSchema,
  GITHUB_EVENT_TYPES,
  isAgentEnvelope,
  type Snapshot,
} from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import type { CodeDenClient } from "./api/client";
import { syncSessionQueries } from "./archived-sessions";
import { invalidateAutomations } from "./automations";
import { invalidateFactory } from "./factory";
import { newerSnapshot, snapshotKey } from "./snapshot-query";
import { applyDomainEvent } from "./snapshot-reducer";
import { updatesKey } from "./updates";

type EnvelopeListener = (env: EventEnvelope) => void;
const GITHUB_EVENTS = new Set<string>(GITHUB_EVENT_TYPES);
const listeners = new Set<EnvelopeListener>();

/** Subscribe to every parsed live event (toasts, notifications, cache invalidation). */
export function onLiveEvent(listener: EnvelopeListener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Queries that depend on a session's working tree, refreshed when it changes. */
function invalidateWorkbench(queryClient: QueryClient, env: EventEnvelope): void {
  if (env.type === "checkpoint.created") {
    const id = env.payload.checkpoint.sessionId;
    for (const key of ["diff", "files", "file", "git-status"]) {
      void queryClient.invalidateQueries({ queryKey: [key, id] });
    }
  }
  // Orchestration and GitHub views (§8.4, §9) are queries over server projections.
  if (env.type === "conflict.created")
    void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
  if (
    (env.type === "inbox.created" || env.type === "inbox.updated") &&
    env.payload.item.kind === "conflict"
  )
    void queryClient.invalidateQueries({ queryKey: ["conflicts"] });
  if (env.type === "session.created" || env.type === "session.updated")
    void queryClient.invalidateQueries({ queryKey: ["project-status"] });
  if (GITHUB_EVENTS.has(env.type)) void queryClient.invalidateQueries({ queryKey: ["github"] });
  if (env.type === "message.queued" || env.type === "message.dequeued") {
    const id =
      env.type === "message.queued" ? env.payload.message.sessionId : env.payload.sessionId;
    void queryClient.invalidateQueries({ queryKey: ["session-detail", id] });
  }
}

/**
 * Realtime (§6): load the snapshot, subscribe from its seq, apply domain events to the snapshot
 * cache, and reload on `resync`. Transcripts are watched per session (`useTranscript`); the
 * mock client also sends agent events here, which go to the transcript store.
 */
export function startRealtime(client: CodeDenClient, queryClient: QueryClient): () => void {
  const conn = useConnectionStore.getState;
  let unsubscribe: (() => void) | undefined;
  let stopped = false;
  conn().setSocket("connecting");
  const offState = client.onConnectionChange((state) => conn().setSocket(state));

  const apply = (raw: unknown) => {
    const parsed = EventEnvelopeSchema.safeParse(raw);
    if (!parsed.success) return; // Unknown event types are skipped (newer server).
    const env = parsed.data;
    if (isAgentEnvelope(env)) {
      useTranscriptsStore.getState().apply(env.sessionId, env.payload, env.seq, env.ts);
    } else {
      queryClient.setQueryData(snapshotKey, (s: Snapshot | undefined) =>
        s ? applyDomainEvent(s, env) : s,
      );
      syncSessionQueries(queryClient, env);
      invalidateWorkbench(queryClient, env);
      invalidateAutomations(queryClient, env);
      invalidateFactory(queryClient, env);
    }
    if (env.seq > conn().seq) conn().setSeq(env.seq);
    for (const l of listeners) l(env);
  };

  let inFlight: ReturnType<typeof load> | undefined;
  let restartInProgress = false;
  let generation = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let retryDelay = 500;
  let projectionPending = false;
  let projectionRetryTimer: ReturnType<typeof setTimeout> | undefined;
  let projectionRetryDelay = 500;

  const resetProjectionRetry = () => {
    clearTimeout(projectionRetryTimer);
    projectionRetryTimer = undefined;
    projectionRetryDelay = 500;
  };

  const invalidateOtherQueries = () =>
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] !== "snapshot" });

  const load = async () => {
    const requestedGeneration = generation;
    const snap = await client.getSnapshot();
    if (stopped || requestedGeneration !== generation || restartInProgress) {
      return { snap, stale: false };
    }
    let stale = false;
    const cached = queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
      const next = newerSnapshot(current, snap);
      stale = next !== snap;
      return next;
    });
    return { snap: cached ?? snap, stale };
  };

  const recoverRestart = async () => {
    try {
      const snap = await client.getSnapshot();
      if (stopped) return;
      await queryClient.cancelQueries({ queryKey: snapshotKey }, { revert: false, silent: true });
      if (stopped) return;
      queryClient.getQueryCache().find({ queryKey: snapshotKey, exact: true })?.reset();
      queryClient.setQueryData(snapshotKey, snap);
      restartInProgress = false;
      retryDelay = 500;
      conn().setSeq(snap.seq);
      conn().setRunner(snap.runner, snap.runners);
      invalidateOtherQueries();
      connect(snap.seq);
    } catch {
      if (stopped) return;
      retryTimer = setTimeout(() => void recoverRestart(), retryDelay);
      retryDelay = Math.min(retryDelay * 2, 10_000);
    }
  };

  const refresh = (reason: "gap" | "too_far_behind" | "projection_updated") => {
    if (restartInProgress || (reason === "projection_updated" && projectionRetryTimer)) return;
    if (inFlight) {
      if (reason === "projection_updated") {
        projectionPending = true;
      } else {
        void inFlight.then(
          () => refresh(reason),
          () => refresh(reason),
        );
      }
      return;
    }
    if (stopped) return;
    const requestedGeneration = generation;
    const request = load();
    inFlight = request;
    void request
      .then(({ snap, stale }) => {
        if (stopped || requestedGeneration !== generation || restartInProgress) return;
        if (reason === "projection_updated") {
          resetProjectionRetry();
          if (stale) projectionPending = true;
        }
        const effectiveSeq = Math.max(snap.seq, conn().seq);
        conn().setSeq(effectiveSeq);
        invalidateOtherQueries();
        if (reason !== "projection_updated") connect(effectiveSeq);
      })
      .catch(() => {
        if (stopped || requestedGeneration !== generation || restartInProgress) return;
        if (reason === "projection_updated") {
          projectionPending = false;
          projectionRetryTimer = setTimeout(() => {
            projectionRetryTimer = undefined;
            refresh("projection_updated");
          }, projectionRetryDelay);
          projectionRetryDelay = Math.min(projectionRetryDelay * 2, 10_000);
        } else {
          conn().setSocket("closed");
        }
      })
      .finally(() => {
        if (inFlight !== request) return;
        inFlight = undefined;
        if (projectionPending && !stopped) {
          projectionPending = false;
          refresh("projection_updated");
        }
      });
  };

  const connect = (fromSeq: number) => {
    unsubscribe?.();
    unsubscribe = client.subscribe(fromSeq, (msg) => {
      switch (msg.type) {
        case "runner":
          conn().setRunner(msg.runner, msg.runners);
          // Pickers read providers and their models from the snapshot: keep it current.
          queryClient.setQueryData(snapshotKey, (s: Snapshot | undefined) =>
            s ? { ...s, runner: msg.runner, runners: msg.runners ?? s.runners } : s,
          );
          break;
        case "update":
          queryClient.setQueryData(updatesKey, msg.update);
          break;
        case "events":
          if (!restartInProgress) for (const e of msg.events) apply(e);
          break;
        case "resync":
          // The server can't replay the gap: reload everything and resubscribe.
          if (msg.reason === "server_restarted") {
            if (!restartInProgress) {
              restartInProgress = true;
              generation += 1;
              inFlight = undefined;
              projectionPending = false;
              resetProjectionRetry();
              void queryClient.cancelQueries(
                { queryKey: snapshotKey },
                { revert: false, silent: true },
              );
              void recoverRestart();
            }
          } else {
            refresh(msg.reason);
          }
          break;
        default:
          break;
      }
    });
  };

  load()
    .then(({ snap }) => {
      if (stopped) return;
      conn().setAuth("ok");
      conn().setSeq(snap.seq);
      conn().setRunner(snap.runner, snap.runners);
      connect(snap.seq);
    })
    .catch(() => conn().setSocket("closed"));

  return () => {
    stopped = true;
    clearTimeout(retryTimer);
    resetProjectionRetry();
    offState();
    unsubscribe?.();
  };
}
