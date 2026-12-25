import {
  BotChatMessageEnvelope as BotChatMessageEnvelopeSchema,
  type BotChatMessageEvent,
  BotChatMessageEvent as BotChatMessageEventSchema,
  BotChatProgressEnvelope as BotChatProgressEnvelopeSchema,
  type BotChatProgressEvent,
  BotChatProgressEvent as BotChatProgressEventSchema,
  type BotRealtimeEvent,
  BotRealtimeEvent as BotRealtimeEventSchema,
  type EventEnvelope,
  EventEnvelope as EventEnvelopeSchema,
  GITHUB_EVENT_TYPES,
  isAgentEnvelope,
  PersonalAssistNoticeEnvelope as PersonalAssistNoticeEnvelopeSchema,
  type RawEventEnvelope,
  type Snapshot,
  TurnProgressEnvelope as TurnProgressEnvelopeSchema,
} from "@codeden/contracts";
import type { QueryClient, QueryKey } from "@tanstack/react-query";
import {
  recordBotChatProgress,
  recordBotChatTerminal,
  resetBotChatProgressStore,
} from "@/components/bots/bot-chat-progress";
import { isBotChatRowTerminal } from "@/components/bots/bot-chat-state";
import { usageKeys } from "@/components/usage/api";
import {
  sessionWorkItemsHistoryKey,
  sessionWorkItemsKey,
} from "@/components/workbench/work-items-api";
import { useBotConversationStopStore } from "@/stores/bot-conversation-stop";
import { purgePersistedComposerDrafts } from "@/stores/composer";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";
import { recordAfSnapshotCards } from "./af-diagnostics";
import type { CodeDenClient } from "./api/client";
import { ApiRequestError, normalizeConnectionId } from "./api/http";
import { providerAccountsKey } from "./api/provider-accounts-api";
import { syncSessionQueries } from "./archived-sessions";
import { invalidateAutomations, isAutomationEvent } from "./automations";
import { isCapabilityAvailable } from "./capabilities";
import { applyRoomCardRealtimeEvent, decisionKeys } from "./decision-queries";
import { invalidateFactory } from "./factory";
import { startHostHeartbeat } from "./host-connection";
import {
  beginPersonalAssistCapabilityRevalidation,
  blockPersonalAssistCapability,
  failPersonalAssistCapabilityRefetch,
  getPersonalAssistAuthorityState,
  isPersonalAssistEpochCurrent,
  registerPersonalAssistCapabilityRefetcher,
  settlePersonalAssistCapabilityRefetch,
  withoutPersonalReplyStyleCapability,
} from "./personal-assist-authority";
import { setupKey } from "./queries";
import {
  advanceSnapshotEpoch,
  applyLiveInbox,
  mergeGuardedSnapshot,
  snapshotKey,
  snapshotQueryOptions,
  snapshotReadGuard,
} from "./snapshot-inbox";
import { applyDomainEvent } from "./snapshot-reducer";
import {
  applySwarmBatchFrame,
  onSwarmBatchFrame,
  refreshActiveSwarmBatches,
} from "./swarm-batch-events";
import { invalidatePendingToolApprovals, sessionToolApprovalsKey } from "./tool-approvals";
import { recordTurnProgress, resetTurnProgress } from "./turn-progress";
import { updatesKey } from "./updates";

type EnvelopeListener = (env: EventEnvelope) => void;
type BotEventListener = (event: BotRealtimeEvent) => void;
type BotChatMessageListener = (event: BotChatMessageEvent) => void;
type BotChatProgressListener = (event: BotChatProgressEvent) => void;
type WorkflowLifecycleListener = (event: {
  readonly type: string;
  readonly workflowRunId?: string;
  readonly botId?: string;
}) => void;
const GITHUB_EVENTS = new Set<string>(GITHUB_EVENT_TYPES);
const WORKFLOW_LIFECYCLE_EVENTS = new Set<string>([
  "workflow.run.created",
  "workflow.delegation.verified",
  "workflow.run.needs_you",
  "workflow.run.failed",
  "workflow.run.cancelled",
  "workflow.handoff.completed",
]);

function hasSessionLimitResume(data: unknown): boolean {
  if (!data || typeof data !== "object" || !("session" in data)) return false;
  const session = data.session;
  return Boolean(
    session &&
      typeof session === "object" &&
      "limitResume" in session &&
      session.limitResume != null,
  );
}

export function invalidateLimitResumeSessions(queryClient: QueryClient): void {
  const transcripts = useTranscriptsStore.getState().byId;
  void queryClient.invalidateQueries({
    predicate: (query) => {
      if (query.queryKey[0] !== "session") return false;
      const sessionId = query.queryKey[1];
      if (typeof sessionId !== "string") return false;
      return (
        (Object.hasOwn(transcripts, sessionId) && transcripts[sessionId]?.limitResume != null) ||
        hasSessionLimitResume(query.state.data)
      );
    },
  });
}

function providerViews(): readonly QueryKey[] {
  return [snapshotKey, setupKey, providerAccountsKey, usageKeys.limits];
}

const listeners = new Set<EnvelopeListener>();
const botListeners = new Set<BotEventListener>();
const botChatMessageListeners = new Set<BotChatMessageListener>();
const botChatProgressListeners = new Set<BotChatProgressListener>();
const workflowLifecycleListeners = new Set<WorkflowLifecycleListener>();

/** Subscribe to every parsed live event (toasts, notifications, cache invalidation). */
export function onLiveEvent(listener: EnvelopeListener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function onWorkflowLifecycleEvent(listener: WorkflowLifecycleListener): () => void {
  workflowLifecycleListeners.add(listener);
  return () => workflowLifecycleListeners.delete(listener);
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

export function dispatchBotEvent(event: BotRealtimeEvent): BotRealtimeEvent | undefined {
  const parsed = BotRealtimeEventSchema.safeParse(event);
  if (!parsed.success) return undefined;
  if (parsed.data.type === "bot.chat.done") {
    recordBotChatTerminal(
      parsed.data.payload.botId,
      parsed.data.payload.messageId,
      parsed.data.payload.conversationId ?? "",
    );
    useBotConversationStopStore
      .getState()
      .recordTerminal(
        parsed.data.payload.botId,
        parsed.data.payload.conversationId ?? "",
        parsed.data.payload.messageId,
      );
  }
  for (const listener of botListeners) listener(parsed.data);
  return parsed.data;
}

export function dispatchBotChatMessageEvent(event: BotChatMessageEvent): void {
  const parsed = BotChatMessageEventSchema.safeParse(event);
  if (!parsed.success) return;
  if (
    isBotChatRowTerminal({
      phase: parsed.data.payload.phase,
      statusCode: parsed.data.payload.statusCode,
      isFinal: parsed.data.payload.isFinal,
    })
  ) {
    recordBotChatTerminal(
      parsed.data.payload.botId,
      parsed.data.payload.messageId,
      parsed.data.payload.conversationId,
    );
    useBotConversationStopStore
      .getState()
      .recordTerminal(
        parsed.data.payload.botId,
        parsed.data.payload.conversationId,
        parsed.data.payload.messageId,
      );
  }
  for (const listener of botChatMessageListeners) listener(parsed.data);
}

export function dispatchBotChatProgressEvent(event: BotChatProgressEvent): void {
  const parsed = BotChatProgressEventSchema.safeParse(event);
  if (!parsed.success) return;
  recordBotChatProgress(parsed.data);
  for (const listener of botChatProgressListeners) listener(parsed.data);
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
  if (env.type === "session.work_items.updated") {
    const id = env.payload.sessionId || env.sessionId;
    if (id) {
      void queryClient.invalidateQueries({ queryKey: sessionWorkItemsKey(id) });
      void queryClient.invalidateQueries({ queryKey: sessionWorkItemsHistoryKey(id) });
    }
  }
  if (
    env.type === "session.tool_approval.requested" ||
    env.type === "session.tool_approval.resolved"
  ) {
    const id = env.payload.sessionId || env.sessionId;
    if (id) {
      void queryClient.invalidateQueries({ queryKey: sessionToolApprovalsKey(id) });
    }
    invalidatePendingToolApprovals(queryClient);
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
  const limitedTurns = new Map<string, string>();

  const identity = client.draftIdentity;
  let identityRequest: AbortController | undefined;
  let retryIdentity = false;

  const suspendDrafts = () => {
    identityRequest?.abort();
    retryIdentity = false;
    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
  };

  const verifyDrafts = async (expectedInstance?: string) => {
    if (!identity || stopped || restartInProgress || conn().auth !== "ok") return;
    suspendDrafts();
    const request = new AbortController();
    identityRequest = request;
    const epoch = getComposerDraftAuthEpoch();
    const current = () =>
      !stopped &&
      !request.signal.aborted &&
      conn().auth === "ok" &&
      conn().draftScope === null &&
      getComposerDraftAuthEpoch() === epoch;
    const timeout = setTimeout(() => {
      if (!current()) return;
      request.abort();
      retryIdentity = true;
    }, 8_000);
    try {
      const verified = await identity.read(request.signal, () => {
        if (current()) conn().setAuth("unauthorized");
      });
      if (!current()) return;
      if (expectedInstance && verified && verified.instanceId !== expectedInstance) {
        retryIdentity = true;
        return;
      }
      if (!verified || verified.scope.origin !== identity.origin) {
        purgePersistedComposerDrafts();
        useConnectionStore.setState({ checkingDrafts: false });
        return;
      }
      useConnectionStore.setState({
        draftScope: verified.scope,
        hostInstanceId: verified.instanceId,
        checkingDrafts: false,
      });
    } catch (error) {
      if (!current()) return;
      if (error instanceof ApiRequestError && error.status === 401) {
        conn().setAuth("unauthorized");
      } else {
        retryIdentity = true;
      }
    } finally {
      clearTimeout(timeout);
    }
  };

  if (identity) {
    if (conn().draftScope && conn().draftScope?.origin !== identity.origin) {
      purgePersistedComposerDrafts();
    }
    useConnectionStore.setState({ auth: "unknown", draftScope: null, checkingDrafts: true });
  }
  const offIdentity = useConnectionStore.subscribe((next, prev) => {
    if (!identity || stopped) return;
    if (next.auth !== "ok") {
      identityRequest?.abort();
      return;
    }
    if (restartInProgress) return;
    const hostChanged = next.hostInstanceId !== prev.hostInstanceId && next.hostInstanceId !== null;
    const recovered =
      next.lastHealthyAt !== prev.lastHealthyAt && (prev.disconnected || retryIdentity);
    if ((hostChanged && next.draftScope === prev.draftScope) || recovered) {
      void verifyDrafts(next.hostInstanceId ?? undefined);
    }
  });

  let previousSocketState: string = "connecting";
  let hasOpenedOnce = false;
  let lastHelloConnectionId: string | null = null;
  let justReconnected = false;
  const clearLiveControls = () => {
    lastHelloConnectionId = null;
    client.clearConnectionId?.();
    useTranscriptsStore.getState().clearSubagentControls();
  };
  const refreshPersonalAssistCapability = (refetchEpoch: number) => {
    if (stopped || restartInProgress) return;
    const authEpoch = getComposerDraftAuthEpoch();
    const read = snapshotReadGuard(queryClient);
    void client
      .getSnapshot()
      .then((snap) => {
        if (
          stopped ||
          restartInProgress ||
          authEpoch !== getComposerDraftAuthEpoch() ||
          conn().auth === "unauthorized" ||
          !isPersonalAssistEpochCurrent(refetchEpoch)
        ) {
          return;
        }
        recordAfSnapshotCards(snap.af, { fromLiveUpdate: true });
        queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
          const merged = mergeGuardedSnapshot(current, snap, queryClient, read);
          return merged.capabilities === snap.capabilities
            ? merged
            : { ...merged, capabilities: snap.capabilities };
        });
        settlePersonalAssistCapabilityRefetch(
          refetchEpoch,
          isCapabilityAvailable(snap.capabilities, "personal_assist.reply_style"),
        );
      })
      .catch((error) => {
        if (stopped || authEpoch !== getComposerDraftAuthEpoch()) return;
        if (error instanceof ApiRequestError && error.status === 401) {
          conn().setAuth("unauthorized");
        }
        failPersonalAssistCapabilityRefetch(refetchEpoch);
      });
  };
  const unregisterPersonalAssistRefetcher = registerPersonalAssistCapabilityRefetcher(
    (refetchEpoch) => {
      refreshPersonalAssistCapability(refetchEpoch);
    },
  );
  const offPersonalConnection = useConnectionStore.subscribe((next, prev) => {
    if (stopped) return;
    const hostInstanceChanged =
      prev.hostInstanceId !== null &&
      next.hostInstanceId !== null &&
      prev.hostInstanceId !== next.hostInstanceId;
    if (
      (prev.auth === "ok" && next.auth !== "ok") ||
      (!prev.disconnected && next.disconnected) ||
      (!prev.viewOnly && next.viewOnly) ||
      prev.accountScope !== next.accountScope ||
      prev.connectionPeriod !== next.connectionPeriod
    ) {
      clearLiveControls();
    } else if (hostInstanceChanged) {
      useTranscriptsStore.getState().clearSubagentControls();
    }
    if (prev.auth === "ok" && next.auth !== "ok") {
      blockPersonalAssistCapability();
      return;
    }
    if (!prev.disconnected && next.disconnected) {
      blockPersonalAssistCapability();
      return;
    }
    if (prev.accountScope !== next.accountScope) {
      void queryClient.invalidateQueries({ queryKey: ["session"] });
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      refreshPersonalAssistCapability(refetchEpoch);
      return;
    }
    if (
      (prev.disconnected && !next.disconnected && next.auth === "ok" && !restartInProgress) ||
      (hostInstanceChanged && next.auth === "ok" && !restartInProgress)
    ) {
      void queryClient.invalidateQueries({ queryKey: ["session"] });
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      refreshPersonalAssistCapability(refetchEpoch);
    }
  });
  conn().setSocket("connecting");
  const offState = client.onConnectionChange((state) => {
    const disconnectedFromLive =
      hasOpenedOnce && previousSocketState === "open" && state !== "open";
    const reconnected = hasOpenedOnce && previousSocketState !== "open" && state === "open";
    if (state === "open") hasOpenedOnce = true;
    previousSocketState = state;
    conn().setSocket(state);
    if (disconnectedFromLive && !stopped) {
      clearLiveControls();
      blockPersonalAssistCapability();
    }
    if (reconnected && !stopped) {
      useTranscriptsStore.getState().clearSubagentControls();
      resetBotChatProgressStore();
      void verifyDrafts();
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      refreshPersonalAssistCapability(refetchEpoch);
      invalidateOtherQueries();
      justReconnected = true;
    } else if (state === "open" && !stopped) {
      refreshActiveSwarmBatches(queryClient);
    }
  });
  const stopHeartbeat = client.kind === "http" ? startHostHeartbeat(client, queryClient) : () => {};
  const offSwarmBatch = onSwarmBatchFrame((frame) => {
    if (stopped) return;
    applySwarmBatchFrame(queryClient, frame);
  });

  const apply = (raw: RawEventEnvelope) => {
    const personalAssistNotice = PersonalAssistNoticeEnvelopeSchema.safeParse(raw);
    if (personalAssistNotice.success) {
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      refreshPersonalAssistCapability(refetchEpoch);
      return;
    }
    const roomCardUpdate = applyRoomCardRealtimeEvent(queryClient, raw);
    if (roomCardUpdate.handled) {
      if (roomCardUpdate.seq !== undefined && roomCardUpdate.seq > conn().seq) {
        conn().setSeq(roomCardUpdate.seq);
      }
      return;
    }
    const turnProgress = TurnProgressEnvelopeSchema.safeParse(raw);
    if (turnProgress.success) {
      recordTurnProgress(turnProgress.data.payload.sessionId, turnProgress.data.payload.turnId);
      return;
    }
    const botChatProgress = BotChatProgressEnvelopeSchema.safeParse(raw);
    if (botChatProgress.success) {
      const event: BotChatProgressEvent = {
        type: botChatProgress.data.type,
        payload: botChatProgress.data.payload,
        ts: botChatProgress.data.ts,
      };
      recordBotChatProgress(event);
      for (const listener of botChatProgressListeners) listener(event);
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
      if (
        isBotChatRowTerminal({
          phase: event.payload.phase,
          statusCode: event.payload.statusCode,
          isFinal: event.payload.isFinal,
        })
      ) {
        recordBotChatTerminal(
          event.payload.botId,
          event.payload.messageId,
          event.payload.conversationId,
        );
        useBotConversationStopStore
          .getState()
          .recordTerminal(
            event.payload.botId,
            event.payload.conversationId,
            event.payload.messageId,
          );
      }
      for (const listener of botChatMessageListeners) listener(event);
      return;
    }
    if (typeof raw.type === "string" && WORKFLOW_LIFECYCLE_EVENTS.has(raw.type)) {
      if (typeof raw.seq === "number" && raw.seq > conn().seq) {
        conn().setSeq(raw.seq);
      }
      const payload =
        raw.payload && typeof raw.payload === "object"
          ? (raw.payload as Record<string, unknown>)
          : undefined;
      const workflowRunId =
        typeof payload?.workflowRunId === "string" ? payload.workflowRunId : undefined;
      for (const listener of workflowLifecycleListeners) {
        listener({
          type: raw.type,
          workflowRunId,
          botId: typeof payload?.botId === "string" ? payload.botId : undefined,
        });
      }
      return;
    }
    if (raw.type === "providers.updated") {
      if (typeof raw.seq === "number" && raw.seq > conn().seq) conn().setSeq(raw.seq);
      for (const queryKey of providerViews()) void queryClient.invalidateQueries({ queryKey });
      return;
    }
    const parsed = EventEnvelopeSchema.safeParse(raw);
    if (!parsed.success) {
      if (isAutomationEvent(raw.type)) {
        invalidateAutomations(queryClient, raw);
        if (raw.seq > conn().seq) conn().setSeq(raw.seq);
      }
      return;
    }
    const env = parsed.data;
    if (env.type === "bot.chat.done") {
      recordBotChatTerminal(
        env.payload.botId,
        env.payload.messageId,
        env.payload.conversationId ?? "",
      );
      useBotConversationStopStore
        .getState()
        .recordTerminal(env.payload.botId, env.payload.conversationId ?? "", env.payload.messageId);
    }
    if (isAgentEnvelope(env)) {
      useTranscriptsStore.getState().apply(env.sessionId, env.payload, env.seq, env.ts);
      if (env.payload.type === "turn.failed" && env.payload.error.code === "usage_limit_reached") {
        limitedTurns.set(env.sessionId, env.payload.turnId);
      }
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
      if (env.type === "settings.updated") {
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
        void queryClient.invalidateQueries({ queryKey: ["settings", "feature-status"] });
        void queryClient.invalidateQueries({ queryKey: ["lsp-status"] });
        invalidateLimitResumeSessions(queryClient);
      }
      if (env.type === "bot.estop_changed") {
        invalidateLimitResumeSessions(queryClient);
      }
      if (env.type === "provider.limit_reached") {
        const known = queryClient.getQueryData<Snapshot>(snapshotKey);
        const session = known?.sessions.find((s) => s.id === env.payload.sessionId);
        useSessionLimitsStore.getState().record(env.payload, {
          autoRetry: known?.settings.sessions.autoRetry ?? false,
          turnId: limitedTurns.get(env.payload.sessionId),
          sessionAccountId: session && (session.accountId ?? null),
        });
        void queryClient.invalidateQueries({ queryKey: ["session", env.payload.sessionId] });
      }
      if (env.type === "provider.failover" || env.type === "provider.limit_reached") {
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

  const invalidateOtherQueries = () => {
    void queryClient.invalidateQueries({
      predicate: (q) => q.queryKey[0] !== "snapshot" && q.queryKey[0] !== "swarm-batches",
    });
    refreshActiveSwarmBatches(queryClient);
  };

  const load = async () => {
    const requestedGeneration = generation;
    const read = snapshotReadGuard(queryClient);
    const authorityEpoch = getPersonalAssistAuthorityState().epoch;
    const snap = await client.getSnapshot();
    recordAfSnapshotCards(snap.af, { fromLiveUpdate: true });
    if (stopped || requestedGeneration !== generation || restartInProgress) {
      return { snap, stale: false };
    }
    const guardedSnap = isPersonalAssistEpochCurrent(authorityEpoch)
      ? snap
      : withoutPersonalReplyStyleCapability(snap);
    let stale = false;
    const cached = queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
      stale =
        !!current &&
        (current.seq > guardedSnap.seq ||
          (current.seq === guardedSnap.seq && current.generatedAt > guardedSnap.generatedAt));
      return mergeGuardedSnapshot(current, guardedSnap, queryClient, read);
    });
    return { snap: cached ?? guardedSnap, stale };
  };

  const loadInitial = async () => {
    const snap = await queryClient.fetchQuery({
      ...snapshotQueryOptions(client, queryClient),
      staleTime: 0,
    });
    return queryClient.getQueryData<Snapshot>(snapshotKey) ?? snap;
  };

  const recoverRestart = async () => {
    useSessionLimitsStore.getState().clear();
    const epoch = getComposerDraftAuthEpoch();
    const read = snapshotReadGuard(queryClient);
    const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
    try {
      const snap = await client.getSnapshot();
      recordAfSnapshotCards(snap.af, { fromLiveUpdate: true });
      if (stopped || epoch !== getComposerDraftAuthEpoch() || conn().auth === "unauthorized")
        return;
      const guardedSnap = isPersonalAssistEpochCurrent(refetchEpoch)
        ? snap
        : withoutPersonalReplyStyleCapability(snap);
      const next = mergeGuardedSnapshot(
        queryClient.getQueryData<Snapshot>(snapshotKey),
        guardedSnap,
        queryClient,
        read,
        true,
      );
      advanceSnapshotEpoch(queryClient);
      queryClient.setQueryData(snapshotKey, next);
      if (isPersonalAssistEpochCurrent(refetchEpoch)) {
        settlePersonalAssistCapabilityRefetch(
          refetchEpoch,
          isCapabilityAvailable(next.capabilities, "personal_assist.reply_style"),
        );
      }
      restartInProgress = false;
      if (
        !isPersonalAssistEpochCurrent(refetchEpoch) &&
        !conn().disconnected &&
        conn().socket !== "closed"
      ) {
        const latestEpoch = beginPersonalAssistCapabilityRevalidation();
        refreshPersonalAssistCapability(latestEpoch);
      }
      void verifyDrafts();
      retryDelay = 500;
      conn().setSeq(next.seq);
      conn().setRunner(next.runner, next.runners);
      invalidateOtherQueries();
      connect(next.seq);
    } catch (error) {
      if (stopped || epoch !== getComposerDraftAuthEpoch()) return;
      if (error instanceof ApiRequestError && error.status === 401) {
        conn().setAuth("unauthorized");
        return;
      }
      failPersonalAssistCapabilityRefetch(refetchEpoch);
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
        case "hello": {
          const nextConnectionId = normalizeConnectionId(msg.connectionId);
          const shouldRefetch =
            nextConnectionId !== null &&
            nextConnectionId !== lastHelloConnectionId &&
            !justReconnected;
          lastHelloConnectionId = nextConnectionId;
          justReconnected = false;
          if (shouldRefetch) {
            void queryClient.invalidateQueries({ queryKey: ["session"] });
          }
          break;
        }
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
        case "bot_event": {
          const event = dispatchBotEvent(msg.event);
          if (event?.type === "bot.estop_changed") {
            invalidateLimitResumeSessions(queryClient);
          }
          break;
        }
        case "events":
          for (const e of msg.events) {
            if (
              e.type === "personal_assist.capability_changed" ||
              e.type === "personal_assist.access_revoked"
            ) {
              apply(e);
              continue;
            }
            if (!restartInProgress) apply(e);
          }
          break;
        case "resync":
          useTranscriptsStore.getState().clearSubagentControls();
          resetBotChatProgressStore();
          if (msg.reason === "server_restarted") {
            blockPersonalAssistCapability();
            if (!restartInProgress) {
              restartInProgress = true;
              if (identity) suspendDrafts();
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
    const epoch = getComposerDraftAuthEpoch();
    try {
      const snap = await loadInitial();
      if (stopped || epoch !== getComposerDraftAuthEpoch() || conn().auth === "unauthorized")
        return;
      startupRetryDelay = 1000;
      conn().setAuth("ok");
      void verifyDrafts();
      conn().setSeq(snap.seq);
      conn().setRunner(snap.runner, snap.runners);
      if (snap.hostMode) {
        conn().setHostMode(snap.hostMode);
      }
      connect(snap.seq);
    } catch (error) {
      if (stopped || epoch !== getComposerDraftAuthEpoch()) return;
      if (error instanceof ApiRequestError && error.status === 401) {
        conn().setAuth("unauthorized");
      }
      retrySnapshot(error, () => void start());
    }
  };
  void start();

  return () => {
    stopped = true;
    identityRequest?.abort();
    offIdentity();
    offPersonalConnection();
    unregisterPersonalAssistRefetcher();
    clearTimeout(snapshotRetry);
    clearTimeout(retryTimer);
    resetProjectionRetry();
    stopHeartbeat();
    offSwarmBatch();
    offState();
    unsubscribe?.();
    clearLiveControls();
    resetBotChatProgressStore();
    resetTurnProgress();
    useSessionLimitsStore.getState().clear();
  };
}
