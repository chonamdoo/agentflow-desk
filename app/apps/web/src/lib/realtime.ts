import {
  BotChatMessageEnvelope as BotChatMessageEnvelopeSchema,
  type BotChatMessageEvent,
  BotChatMessageEvent as BotChatMessageEventSchema,
  type BotRealtimeEvent,
  BotRealtimeEvent as BotRealtimeEventSchema,
  type EventEnvelope,
  EventEnvelope as EventEnvelopeSchema,
  GITHUB_EVENT_TYPES,
  isAgentEnvelope,
  isFinalBotMessagePhase,
  parseBotMessagePhase,
  type RawEventEnvelope,
  type Snapshot,
} from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import {
  type BotChatProgressEvent,
  recordBotChatProgress,
  recordBotChatTerminal,
} from "@/components/bots/bot-chat-progress";
import { usageKeys } from "@/components/usage/api";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { recordAfSnapshotCards } from "./af-diagnostics";
import type { CodeDenClient } from "./api/client";
import { ApiRequestError } from "./api/http";
import { providerAccountsKey } from "./api/provider-accounts-api";
import { syncSessionQueries } from "./archived-sessions";
import { invalidateAutomations } from "./automations";
import { applyRoomCardRealtimeEvent, decisionKeys } from "./decision-queries";
import { invalidateFactory } from "./factory";
import { startHostHeartbeat } from "./host-connection";
import {
  advanceSnapshotEpoch,
  applyLiveInbox,
  mergeGuardedSnapshot,
  snapshotKey,
  snapshotQueryOptions,
  snapshotReadGuard,
} from "./snapshot-inbox";
import { applyDomainEvent } from "./snapshot-reducer";
import { updatesKey } from "./updates";

type EnvelopeListener = (env: EventEnvelope) => void;
type BotEventListener = (event: BotRealtimeEvent) => void;
type BotChatMessageListener = (event: BotChatMessageEvent) => void;
type BotChatProgressListener = (event: BotChatProgressEvent) => void;
const GITHUB_EVENTS = new Set<string>(GITHUB_EVENT_TYPES);
const listeners = new Set<EnvelopeListener>();
const botListeners = new Set<BotEventListener>();
const botChatMessageListeners = new Set<BotChatMessageListener>();
const botChatProgressListeners = new Set<BotChatProgressListener>();

function parseBotChatProgressEvent(raw: RawEventEnvelope): BotChatProgressEvent | null {
  if (raw.type !== "bot.chat.progress" || !raw.payload || typeof raw.payload !== "object") {
    return null;
  }
  const p = raw.payload as Record<string, unknown>;
  if (typeof p.botId !== "string" || !p.botId || typeof p.messageId !== "string" || !p.messageId) {
    return null;
  }
  return {
    type: "bot.chat.progress",
    payload: {
      botId: p.botId,
      conversationId: typeof p.conversationId === "string" ? p.conversationId : "",
      messageId: p.messageId,
      phase: typeof p.phase === "string" ? p.phase : "working",
      label: typeof p.label === "string" ? p.label : "",
      heartbeat: p.heartbeat === true,
      hasOutput: p.hasOutput === true,
      invocationId: typeof p.invocationId === "string" ? p.invocationId : null,
      parentInvocationId: typeof p.parentInvocationId === "string" ? p.parentInvocationId : null,
    },
    ts: raw.ts,
  };
}

/** Subscribe to every parsed live event (toasts, notifications, cache invalidation). */
export function onLiveEvent(listener: EnvelopeListener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function onBotEvent(listener: BotEventListener): () => void {
  botListeners.add(listener);
  return () => botListeners.delete(listener);
}

export function onBotChatMessageEvent(listener: BotChatMessageListener): () => void {
  botChatMessageListeners.add(listener);
  return () => botChatMessageListeners.delete(listener);
}

export function onBotChatProgressEvent(listener: BotChatProgressListener): () => void {
  botChatProgressListeners.add(listener);
  return () => botChatProgressListeners.delete(listener);
}

export function dispatchBotEvent(event: BotRealtimeEvent): void {
  const parsed = BotRealtimeEventSchema.safeParse(event);
  if (!parsed.success) return;
  if (parsed.data.type === "bot.chat.done") {
    recordBotChatTerminal(parsed.data.payload.botId, parsed.data.payload.messageId);
  }
  for (const listener of botListeners) listener(parsed.data);
}

export function dispatchBotChatMessageEvent(event: BotChatMessageEvent): void {
  const parsed = BotChatMessageEventSchema.safeParse(event);
  if (!parsed.success) return;
  if (isFinalBotMessagePhase(parseBotMessagePhase(parsed.data.payload.phase))) {
    recordBotChatTerminal(parsed.data.payload.botId, parsed.data.payload.messageId);
  }
  for (const listener of botChatMessageListeners) listener(parsed.data);
}

export function dispatchBotChatProgressEvent(event: BotChatProgressEvent): void {
  recordBotChatProgress(event);
  for (const listener of botChatProgressListeners) listener(event);
}

/** Queries that depend on a session's working tree, refreshed when it changes. */
function invalidateWorkbench(queryClient: QueryClient, env: EventEnvelope): void {
  if (env.type === "checkpoint.created") {
    const id = env.payload.checkpoint.sessionId;
    void queryClient.invalidateQueries({ queryKey: decisionKeys.sessionDiffs(id) });
    for (const key of ["files", "file", "git-status"]) {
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
  if (env.type === "qa.result") void queryClient.invalidateQueries({ queryKey: ["qa"] });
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
  let snapshotRetry: ReturnType<typeof setTimeout> | undefined;
  let startupRetryDelay = 1000;
  let inFlight: ReturnType<typeof load> | undefined;
  let restartInProgress = false;
  let generation = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let retryDelay = 500;
  let projectionPending = false;
  let projectionRetryTimer: ReturnType<typeof setTimeout> | undefined;
  let projectionRetryDelay = 500;

  let previousSocketState: string = "connecting";
  let hasOpenedOnce = false;
  conn().setSocket("connecting");
  const offState = client.onConnectionChange((state) => {
    const reconnected = hasOpenedOnce && previousSocketState !== "open" && state === "open";
    if (state === "open") hasOpenedOnce = true;
    previousSocketState = state;
    conn().setSocket(state);
    if (reconnected && !stopped) {
      invalidateOtherQueries();
    }
  });
  const stopHeartbeat = client.kind === "http" ? startHostHeartbeat(client, queryClient) : () => {};

  const apply = (raw: RawEventEnvelope) => {
    const roomCardUpdate = applyRoomCardRealtimeEvent(queryClient, raw);
    if (roomCardUpdate.handled) {
      if (roomCardUpdate.seq !== undefined && roomCardUpdate.seq > conn().seq) {
        conn().setSeq(roomCardUpdate.seq);
      }
      return;
    }
    const botChatProgress = parseBotChatProgressEvent(raw);
    if (botChatProgress) {
      recordBotChatProgress(botChatProgress);
      for (const listener of botChatProgressListeners) listener(botChatProgress);
      return;
    }
    const botChatMessage = BotChatMessageEnvelopeSchema.safeParse(raw);
    if (botChatMessage.success) {
      const env = botChatMessage.data;
      if (env.seq > conn().seq) conn().setSeq(env.seq);
      const event: BotChatMessageEvent = {
        type: env.type,
        payload: env.payload,
        ts: env.ts,
      };
      if (isFinalBotMessagePhase(parseBotMessagePhase(event.payload.phase))) {
        recordBotChatTerminal(event.payload.botId, event.payload.messageId);
      }
      for (const listener of botChatMessageListeners) listener(event);
      return;
    }
    const parsed = EventEnvelopeSchema.safeParse(raw);
    if (!parsed.success) return;
    const env = parsed.data;
    if (env.type === "bot.chat.done") {
      recordBotChatTerminal(env.payload.botId, env.payload.messageId);
    }
    if (isAgentEnvelope(env)) {
      useTranscriptsStore.getState().apply(env.sessionId, env.payload, env.seq, env.ts);
      if (env.payload.type === "session.updated" && env.payload.commands !== undefined) {
        void queryClient.invalidateQueries({ queryKey: ["commands", env.sessionId] });
      }
    } else {
      const prevSession =
        env.type === "session.updated"
          ? queryClient
              .getQueryData<Snapshot>(snapshotKey)
              ?.sessions.find((s) => s.id === env.payload.session.id)
          : undefined;
      queryClient.setQueryData(snapshotKey, (s: Snapshot | undefined) =>
        s ? applyDomainEvent(s, env) : s,
      );
      if (env.type === "host.mode_changed") {
        conn().setHostMode(env.payload.mode, env.payload.instanceId);
      }
      if (
        env.type === "session.updated" &&
        prevSession &&
        ((prevSession.status === "starting" && env.payload.session.status !== "starting") ||
          (!prevSession.rootThreadId && Boolean(env.payload.session.rootThreadId)))
      ) {
        void queryClient.invalidateQueries({ queryKey: ["commands", env.payload.session.id] });
      }
      syncSessionQueries(queryClient, env, prevSession);
      invalidateWorkbench(queryClient, env);
      invalidateAutomations(queryClient, env);
      invalidateFactory(queryClient, env);
      if (env.type === "provider.failover") {
        void queryClient.invalidateQueries({ queryKey: providerAccountsKey });
        void queryClient.invalidateQueries({ queryKey: usageKeys.limits });
      }
    }
    if (env.seq > conn().seq) conn().setSeq(env.seq);
    for (const l of listeners) l(env);
  };

  const resetProjectionRetry = () => {
    clearTimeout(projectionRetryTimer);
    projectionRetryTimer = undefined;
    projectionRetryDelay = 500;
  };

  const invalidateOtherQueries = () =>
    void queryClient.invalidateQueries({ predicate: (q) => q.queryKey[0] !== "snapshot" });

  const load = async () => {
    const requestedGeneration = generation;
    const read = snapshotReadGuard(queryClient);
    const snap = await client.getSnapshot();
    recordAfSnapshotCards(snap.af, { fromLiveUpdate: true });
    if (stopped || requestedGeneration !== generation || restartInProgress) {
      return { snap, stale: false };
    }
    let stale = false;
    const cached = queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
      stale =
        !!current &&
        (current.seq > snap.seq ||
          (current.seq === snap.seq && current.generatedAt > snap.generatedAt));
      return mergeGuardedSnapshot(current, snap, queryClient, read);
    });
    return { snap: cached ?? snap, stale };
  };

  const loadInitial = async () => {
    const snap = await queryClient.fetchQuery({
      ...snapshotQueryOptions(client, queryClient),
      staleTime: 0,
    });
    return queryClient.getQueryData<Snapshot>(snapshotKey) ?? snap;
  };

  const recoverRestart = async () => {
    const read = snapshotReadGuard(queryClient);
    try {
      const snap = await client.getSnapshot();
      recordAfSnapshotCards(snap.af, { fromLiveUpdate: true });
      if (stopped) return;
      const next = mergeGuardedSnapshot(
        queryClient.getQueryData<Snapshot>(snapshotKey),
        snap,
        queryClient,
        read,
        true,
      );
      advanceSnapshotEpoch(queryClient);
      queryClient.setQueryData(snapshotKey, next);
      restartInProgress = false;
      retryDelay = 500;
      conn().setSeq(next.seq);
      conn().setRunner(next.runner, next.runners);
      invalidateOtherQueries();
      connect(next.seq);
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

  const retrySnapshot = (error: unknown, retry: () => void) => {
    if (stopped) return;
    if (error instanceof ApiRequestError && error.status >= 400 && error.status < 500) {
      conn().setSocket("closed");
      return;
    }
    snapshotRetry = setTimeout(() => {
      snapshotRetry = undefined;
      retry();
    }, startupRetryDelay);
    startupRetryDelay = Math.min(startupRetryDelay * 2, 10_000);
  };

  const connect = (fromSeq: number) => {
    const previousSubscription = unsubscribe;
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
        case "inbox":
          applyLiveInbox(queryClient, msg);
          break;
        case "bot_event":
          dispatchBotEvent(msg.event);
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
    previousSubscription?.();
  };

  const start = async () => {
    try {
      const snap = await loadInitial();
      if (stopped) return;
      startupRetryDelay = 1000;
      conn().setAuth("ok");
      conn().setSeq(snap.seq);
      conn().setRunner(snap.runner, snap.runners);
      if (snap.hostMode) {
        conn().setHostMode(snap.hostMode);
      }
      connect(snap.seq);
    } catch (error) {
      retrySnapshot(error, () => void start());
    }
  };
  void start();

  return () => {
    stopped = true;
    clearTimeout(snapshotRetry);
    clearTimeout(retryTimer);
    resetProjectionRetry();
    stopHeartbeat();
    offState();
    unsubscribe?.();
  };
}
