import {
  BotChatMessageEnvelope as BotChatMessageEnvelopeSchema,
  type BotChatMessageEvent,
  BotChatProgressEnvelope as BotChatProgressEnvelopeSchema,
  type BotChatProgressEvent,
  type BotRealtimeEvent,
  BotRealtimeEvent as BotRealtimeEventSchema,
  type EventEnvelope,
  EventEnvelope as EventEnvelopeSchema,
  GITHUB_EVENT_TYPES,
  isAgentEnvelope,
  PersonalAssistNoticeEnvelope as PersonalAssistNoticeEnvelopeSchema,
  type RawEventEnvelope,
  RoomProgressEnvelope as RoomProgressEnvelopeSchema,
  type RoomProgressEvent,
  type Session,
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
import { unifiedConnectorsQuery } from "@/components/channels/unified-connectors";
import { CLAUDE_SDK_KEY } from "@/components/setup/claude-support";
import { usageKeys } from "@/components/usage/api";
import { sessionArtifactsKey, sessionFlowKey } from "@/components/workbench/overview-api";
import {
  clearObservedSessionAgentsRevisions,
  handleSessionAgentsWsUpdate,
} from "@/components/workbench/session-agents-api";
import {
  sessionWorkItemsHistoryKey,
  sessionWorkItemsKey,
} from "@/components/workbench/work-items-api";
import { invalidateGithubQueries } from "@/lib/github-checks";
import {
  clearPmWorkTasksClientState,
  pmWorkTasksKeys,
  type WorkTaskDetailResponse,
  type WorkTaskListResponse,
} from "@/lib/pm-work-tasks";
import { useBotConversationStopStore } from "@/stores/bot-conversation-stop";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { discardPersistedComposerDrafts, purgePersistedComposerDrafts } from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { type DraftScope, useConnectionStore } from "@/stores/connection";
import { useFailoverNoticesStore } from "@/stores/failover-notices";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { resolveSessionReadScope, useSessionReadStore } from "@/stores/session-read";
import { useSnapshotDiagnosticsStore } from "@/stores/snapshot-diagnostics";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useTurnBookmarksStore } from "@/stores/turn-bookmarks";
import { rereadAccountFailover } from "./account-rotation";
import type { CodeDenClient } from "./api/client";
import { ApiRequestError, normalizeConnectionId } from "./api/http";
import { mobileAccessKey } from "./api/mobile-access-api";
import { providerAccountsKey } from "./api/provider-accounts-api";
import { syncSessionQueries, withSnapshotProjectId } from "./archived-sessions";
import { invalidateAutomations, isAutomationEvent, isScheduleCalendarEvent } from "./automations";
import { BOTS_STATUS_KEY } from "./bots-status-key";
import { isCapabilityAvailable } from "./capabilities";
import { applyRoomCardRealtimeEvent, decisionKeys } from "./decision-queries";
import { invalidateFactory } from "./factory";
import { isActive } from "./format";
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
  allSecretRequestsKey,
  applySecretRequestUpdate,
  forgetSecretRequests,
  reloadSecretRequests,
  resetLockedSecretRequests,
} from "./secret-requests";
import { clearSnapshotCoalesce, coalesceSnapshotRequest } from "./snapshot-coalesce";
import {
  advanceSnapshotEpoch,
  applyLiveInbox,
  captureConnectionResponseGuard,
  getSnapshotHost,
  isConnectionResponseGuardCurrent,
  mergeGuardedSnapshot,
  setSnapshotHost,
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
import { invalidatePendingToolApprovals, invalidateSessionToolApprovals } from "./tool-approvals";
import {
  clearRoomProgress,
  recordRoomProgress,
  recordTurnProgress,
  resetTurnProgress,
} from "./turn-progress";
import { updatesHostKey, updatesKey } from "./updates";

type EnvelopeListener = (env: EventEnvelope, prevSnapshotSeq?: number) => void;
type BotEventListener = (event: BotRealtimeEvent) => void;
type BotChatMessageListener = (event: BotChatMessageEvent) => void;
type WorkflowLifecycleListener = (event: {
  readonly type: string;
  readonly workflowRunId?: string;
  readonly workflowId?: string;
  readonly botId?: string;
  readonly trialId?: string;
  readonly projectId?: string | null;
  readonly revision?: number;
  readonly status?: string;
  readonly attempt?: number;
  readonly stepIndex?: number;
  readonly stepState?: string;
}) => void;
type ChannelEventListener = (event: {
  readonly type: string;
  readonly botId?: string;
  readonly connectorId?: string;
}) => void;
type RoomProgressListener = (event: RoomProgressEvent) => void;
const GITHUB_EVENTS = new Set<string>(GITHUB_EVENT_TYPES);
const WORKFLOW_LIFECYCLE_EVENTS = new Set<string>([
  "workflow.run.created",
  "workflow.run.completed",
  "workflow.delegation.verified",
  "workflow.run.needs_you",
  "workflow.run.failed",
  "workflow.run.cancelled",
  "workflow.handoff.completed",
  "workflow.definition.created",
  "workflow.definition.updated",
  "workflow.definition.deleted",
  "workflow.model_handoff.claimed",
  "workflow.model_handoff.failed",
  "workflow.model_handoff.needs_you",
  "workflow.model_handoff.succeeded",
  "workflow.trial.updated",
]);
const CHANNEL_EVENTS = new Set<string>([
  "connector.created",
  "connector.updated",
  "connector.upserted",
  "connector.deleted",
  "connector.enabled",
  "connector.disabled",
  "connector.send_requested",
  "connector.send_executed",
  "connector.send_failed",
  "connector.synced",
  "connector.sync_failed",
  "connector.tested",
  "connector.test_failed",
  "channel_ticket.created",
  "channel_ticket.consumed",
  "channel_ticket.revoked",
  "channel_ticket.delivery_claimed",
  "channel_ticket.delivery_completed",
  "channel_ticket.delivered",
  "channel_ticket.delivery_failed",
  "channel_ticket.delivery_indeterminate",
  "bot.channel_binding.deleted",
]);

function hasSessionLimitResume(data: unknown): boolean {
  if (!data || typeof data !== "object" || !("session" in data)) return false;
  const session = data.session;
  return Boolean(
    session &&
      typeof session === "object" &&
      (("limitResume" in session && session.limitResume != null) ||
        ("limitNotification" in session && session.limitNotification != null)),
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
        (Object.hasOwn(transcripts, sessionId) &&
          (transcripts[sessionId]?.limitResume != null ||
            transcripts[sessionId]?.limitNotification != null)) ||
        hasSessionLimitResume(query.state.data)
      );
    },
  });
}

function changesEmergencyStop(event: { type?: unknown; payload?: unknown }): boolean {
  if (event.type === "bot.estop_changed" || event.type === "bots.estop.updated") return true;
  if (event.type !== "schedule.updated") return false;
  const payload = event.payload;
  return Boolean(
    payload && typeof payload === "object" && "action" in payload && payload.action === "estop",
  );
}

function providerViews(): readonly QueryKey[] {
  return [snapshotKey, setupKey, providerAccountsKey, usageKeys.limits];
}

const POLICY_EVALUATION_QUERY_KEYS: readonly QueryKey[] = [
  ["policy-autonomy-scope"],
  ["draft-policy"],
  ["draft-policy-options"],
];

const POLICY_SCOPE_QUERY_KEYS: readonly QueryKey[] = [
  ["policy-autonomy-scope"],
  ["session-effective-autonomy-scope"],
  ["draft-policy"],
  ["draft-policy-options"],
];

function serverStateViews(): readonly QueryKey[] {
  return [setupKey, ["server-deployment"]];
}

const listeners = new Set<EnvelopeListener>();
const botListeners = new Set<BotEventListener>();
const botChatMessageListeners = new Set<BotChatMessageListener>();
const workflowLifecycleListeners = new Set<WorkflowLifecycleListener>();
const channelListeners = new Set<ChannelEventListener>();
const roomProgressListeners = new Set<RoomProgressListener>();

/** Subscribe to every parsed live event (toasts, notifications, cache invalidation). */
export function onLiveEvent(listener: EnvelopeListener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function onWorkflowLifecycleEvent(listener: WorkflowLifecycleListener): () => void {
  workflowLifecycleListeners.add(listener);
  return () => workflowLifecycleListeners.delete(listener);
}

export function onChannelEvent(listener: ChannelEventListener): () => void {
  channelListeners.add(listener);
  return () => channelListeners.delete(listener);
}

export function onRoomProgressEvent(listener: RoomProgressListener): () => void {
  roomProgressListeners.add(listener);
  return () => roomProgressListeners.delete(listener);
}

export function onBotEvent(listener: BotEventListener): () => void {
  botListeners.add(listener);
  return () => botListeners.delete(listener);
}

export function onBotChatMessageEvent(listener: BotChatMessageListener): () => void {
  botChatMessageListeners.add(listener);
  return () => botChatMessageListeners.delete(listener);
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

function sessionUsageChanged(prev: Session | undefined, next: Session): boolean {
  return prev?.status !== next.status || !isActive(next.status);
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
  if (
    env.type === "session.created" ||
    env.type === "session.updated" ||
    env.type === "session.archived" ||
    env.type === "session.deleted"
  )
    void queryClient.invalidateQueries({ queryKey: ["project-status"] });
  if (GITHUB_EVENTS.has(env.type)) void invalidateGithubQueries(queryClient);
  if (env.type === "qa.result") void queryClient.invalidateQueries({ queryKey: ["qa"] });
  if (env.type === "message.queued" || env.type === "message.dequeued") {
    const id =
      env.type === "message.queued" ? env.payload.message.sessionId : env.payload.sessionId;
    void queryClient.invalidateQueries({ queryKey: ["session-detail", id] });
  }
  if (env.type === "artifact.created") {
    const id = env.payload.artifact.sessionId ?? env.sessionId;
    if (id) {
      void queryClient.invalidateQueries({ queryKey: sessionArtifactsKey(id) });
    }
  }
  if (env.type === "session.flow.updated") {
    const id = env.payload.sessionId ?? env.sessionId;
    if (id) {
      void queryClient.invalidateQueries({ queryKey: sessionFlowKey(id) });
    }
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
    env.type === "session.tool_approval.resolved" ||
    (env.type === "session.needs_input" && Boolean(env.payload.approvalId))
  ) {
    const id = env.payload.sessionId || env.sessionId;
    if (id) invalidateSessionToolApprovals(queryClient, id);
    invalidatePendingToolApprovals(queryClient);
  }
  if (env.type === "session.secret_request.updated") {
    applySecretRequestUpdate(queryClient, env.payload);
  }
  if (env.type === "session.archived") {
    void reloadSecretRequests(queryClient, env.payload.session.id);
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

  type IdentityState = "unverified" | "known" | "unknown" | "invalid";
  const identity = client.draftIdentity;
  let identityRequest: AbortController | undefined;
  let retryIdentity = false;
  let identityState: IdentityState =
    identity && conn().draftScope && conn().draftScope?.origin === identity.origin
      ? "known"
      : "unverified";
  let knownHostInstanceId: string | null = null;
  let knownUnknownFingerprint: string | null = null;

  const suspendDrafts = () => {
    identityRequest?.abort();
    retryIdentity = false;
    useConnectionStore.setState({ draftScope: null, checkingDrafts: true });
  };

  const purgeIdentityDrafts = () => {
    purgePersistedComposerDrafts();
    useBotDraftStore.getState().purgeAll();
  };

  const verifyDrafts = async (expectedInstance?: string) => {
    if (
      !identity ||
      stopped ||
      restartInProgress ||
      conn().auth !== "ok" ||
      conn().hostOriginExpired
    )
      return;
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
      if (!verified) {
        identityState = "invalid";
        knownHostInstanceId = null;
        knownUnknownFingerprint = null;
        purgeIdentityDrafts();
        useConnectionStore.setState({ checkingDrafts: false });
        return;
      }
      if ("unknown" in verified) {
        const instanceChanged =
          knownHostInstanceId !== null && knownHostInstanceId !== verified.instanceId;
        const fingerprintChanged =
          knownUnknownFingerprint !== null && knownUnknownFingerprint !== verified.fingerprint;
        const shouldPurge =
          identityState === "known" ||
          identityState === "invalid" ||
          instanceChanged ||
          fingerprintChanged;
        identityState = "unknown";
        knownHostInstanceId = verified.instanceId;
        knownUnknownFingerprint = verified.fingerprint;
        if (shouldPurge) {
          purgeIdentityDrafts();
        } else {
          discardPersistedComposerDrafts();
        }
        useConnectionStore.setState({
          hostInstanceId: verified.instanceId,
          checkingDrafts: false,
        });
        return;
      }
      if (verified.scope.origin !== identity.origin) {
        identityState = "invalid";
        knownHostInstanceId = null;
        knownUnknownFingerprint = null;
        purgeIdentityDrafts();
        useConnectionStore.setState({ checkingDrafts: false });
        return;
      }
      const mustPurge = identityState === "unknown" || identityState === "invalid";
      identityState = "known";
      knownHostInstanceId = verified.instanceId;
      knownUnknownFingerprint = null;
      if (mustPurge) {
        purgeIdentityDrafts();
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
      purgeIdentityDrafts();
    }
    useConnectionStore.setState({ auth: "unknown", draftScope: null, checkingDrafts: true });
  }
  const offIdentity = useConnectionStore.subscribe((next, prev) => {
    if (!identity || stopped) return;
    if (next.auth !== "ok" || next.hostOriginExpired) {
      identityRequest?.abort();
      if (next.auth === "unauthorized") {
        identityState = "unverified";
        knownHostInstanceId = null;
        knownUnknownFingerprint = null;
      }
      return;
    }
    if (restartInProgress) return;
    const priorHost = prev.hostInstanceId ?? knownHostInstanceId;
    const hostChanged =
      priorHost !== null && next.hostInstanceId !== null && next.hostInstanceId !== priorHost;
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
    useFailoverNoticesStore.getState().clear();
  };
  const refreshPersonalAssistCapability = (refetchEpoch: number, shareInFlight = false) => {
    if (stopped || restartInProgress) return;
    const guard = captureConnectionResponseGuard();
    const read = snapshotReadGuard(queryClient);
    if (!shareInFlight) clearSnapshotCoalesce(client);
    void coalesceSnapshotRequest(client, () => client.getSnapshot())
      .then((snap) => {
        if (
          stopped ||
          restartInProgress ||
          !isConnectionResponseGuardCurrent(guard) ||
          !isPersonalAssistEpochCurrent(refetchEpoch)
        ) {
          return;
        }
        setSnapshotHost(queryClient, guard.hostInstanceId, new Date().toISOString());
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
        if (stopped || guard.authEpoch !== getComposerDraftAuthEpoch()) return;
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
  const clearSuggestionQueries = () => {
    queryClient.removeQueries({ queryKey: ["composer-bots"] });
    queryClient.removeQueries({ queryKey: ["mentions"] });
    queryClient.removeQueries({ queryKey: ["commands"] });
  };
  const clearPolicyScopeQueries = () => {
    for (const queryKey of POLICY_SCOPE_QUERY_KEYS) {
      void queryClient.cancelQueries({ queryKey });
      queryClient.removeQueries({ queryKey });
    }
  };
  const clearAccountRecoveryQueries = () => {
    void queryClient.cancelQueries({ queryKey: ["session-account-unconfirmed"] });
    queryClient.removeQueries({ queryKey: ["session-account-unconfirmed"] });
  };
  const offSuggestionAuthEpoch = useComposerDraftAuthEpoch.subscribe(() => {
    if (!stopped) {
      clearSuggestionQueries();
      clearPolicyScopeQueries();
      clearAccountRecoveryQueries();
    }
  });
  const clearHostQueries = () => {
    clearMissedTranscriptState();
    setSnapshotHost(queryClient, null);
    clearPmWorkTasksClientState();
    clearObservedSessionAgentsRevisions();
    clearPolicyScopeQueries();
    clearAccountRecoveryQueries();
    void queryClient.cancelQueries({ queryKey: ["auth", "status", "owner-settings"] });
    void queryClient.cancelQueries({ queryKey: setupKey });
    void queryClient.cancelQueries({ queryKey: ["setup", "claude-sdk"] });
    void queryClient.cancelQueries({ queryKey: providerAccountsKey });
    void queryClient.cancelQueries({ queryKey: ["provider-login-status"] });
    void queryClient.cancelQueries({ queryKey: updatesKey });
    void queryClient.cancelQueries({ queryKey: ["about"] });
    queryClient.removeQueries({ queryKey: ["auth", "status", "owner-settings"] });
    void queryClient.cancelQueries({ queryKey: setupKey });
    queryClient.removeQueries({ queryKey: setupKey });
    void queryClient.cancelQueries({ queryKey: CLAUDE_SDK_KEY });
    queryClient.removeQueries({ queryKey: CLAUDE_SDK_KEY });
    void queryClient.cancelQueries({ queryKey: providerAccountsKey });
    queryClient.removeQueries({ queryKey: providerAccountsKey });
    void queryClient.cancelQueries({ queryKey: ["provider-login-status"] });
    queryClient.removeQueries({ queryKey: ["provider-login-status"] });
    queryClient.removeQueries({ queryKey: ["session"] });
    queryClient.removeQueries({ queryKey: ["session-record"] });
    queryClient.removeQueries({ queryKey: ["pm-work-tasks"] });
    queryClient.removeQueries({ queryKey: ["session-agents"] });
    queryClient.removeQueries({ queryKey: updatesKey });
    queryClient.removeQueries({ queryKey: ["about"] });
    queryClient.removeQueries({ queryKey: snapshotKey });
  };
  let lastVerifiedDraftScope: DraftScope | null = conn().draftScope;
  let lastVerifiedDraftHostInstanceId: string | null = conn().hostInstanceId;
  const offPersonalConnection = useConnectionStore.subscribe((next, prev) => {
    if (stopped) return;
    const prevAccount = prev.draftScope?.accountScope ?? prev.accountScope ?? null;
    const nextAccount = next.draftScope?.accountScope ?? next.accountScope ?? null;
    const hostInstanceChanged =
      prev.hostInstanceId !== null &&
      next.hostInstanceId !== null &&
      prev.hostInstanceId !== next.hostInstanceId;
    const hostInstanceCleared = prev.hostInstanceId !== null && next.hostInstanceId === null;
    const authRevoked = next.auth === "unauthorized" && prev.auth !== "unauthorized";
    let draftScopeHostChanged = false;
    let draftIdentityChanged = false;
    const prevDraftHostInstanceId = lastVerifiedDraftHostInstanceId;
    if (next.auth === "unauthorized") {
      lastVerifiedDraftScope = null;
      lastVerifiedDraftHostInstanceId = null;
    } else if (
      next.draftScope !== null &&
      (next.draftScope !== prev.draftScope || lastVerifiedDraftHostInstanceId === null)
    ) {
      if (lastVerifiedDraftScope !== null) {
        draftScopeHostChanged =
          lastVerifiedDraftScope.origin !== next.draftScope.origin ||
          lastVerifiedDraftScope.hostEnvironmentId !== next.draftScope.hostEnvironmentId;
        draftIdentityChanged =
          lastVerifiedDraftScope.accountScope !== next.draftScope.accountScope ||
          lastVerifiedDraftScope.deviceId !== next.draftScope.deviceId;
      }
      lastVerifiedDraftScope = next.draftScope;
      lastVerifiedDraftHostInstanceId = next.hostInstanceId;
    }
    const draftScopeAlreadyHostSwitched =
      draftScopeHostChanged &&
      !draftIdentityChanged &&
      next.accountScope === prev.accountScope &&
      !hostInstanceChanged &&
      prev.draftScope === null &&
      prevDraftHostInstanceId !== null &&
      next.hostInstanceId !== null &&
      next.hostInstanceId !== prevDraftHostInstanceId &&
      getSnapshotHost(queryClient) === next.hostInstanceId;
    const draftScopePendingHostClear = draftScopeHostChanged && !draftScopeAlreadyHostSwitched;
    const hostChanged = hostInstanceChanged || draftScopePendingHostClear;
    const accountChanged = prev.accountScope !== next.accountScope || draftIdentityChanged;
    const sameHostAccountChanged = accountChanged && !draftScopeHostChanged;
    if (authRevoked || accountChanged || prevAccount !== nextAccount || draftScopeHostChanged) {
      clearSuggestionQueries();
    }
    const prevReadScope = resolveSessionReadScope({
      draftScope: prev.draftScope,
      accountScope: prev.accountScope,
      identitySettled: prev.auth === "ok" && !prev.checkingDrafts,
    });
    const nextReadScope = resolveSessionReadScope({
      draftScope: next.draftScope,
      accountScope: next.accountScope,
      identitySettled: next.auth === "ok" && !next.checkingDrafts,
    });
    if (next.hostInstanceId !== prev.hostInstanceId) {
      useTranscriptsStore.getState().setHostScope(next.hostInstanceId);
    }
    if (hostChanged || hostInstanceCleared || authRevoked || accountChanged) {
      clearHostQueries();
    } else if (draftScopeAlreadyHostSwitched) {
      clearPolicyScopeQueries();
    } else if (
      prev.hostInstanceId === null &&
      next.hostInstanceId !== null &&
      getSnapshotHost(queryClient) === null &&
      queryClient.getQueryData(snapshotKey) !== undefined
    ) {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
    }
    if (authRevoked || accountChanged || draftScopePendingHostClear) {
      useTranscriptsStore.getState().clearAll();
    }
    if (authRevoked || sameHostAccountChanged) {
      useSessionReadStore.getState().clearForAuthLoss();
    }
    if (!authRevoked && nextReadScope !== null && nextReadScope !== prevReadScope) {
      useSessionReadStore.getState().setHostScope(nextReadScope);
    }
    if (
      hostInstanceChanged ||
      draftScopeHostChanged ||
      accountChanged ||
      (prev.auth === "unauthorized" && next.auth === "ok")
    ) {
      for (const queryKey of serverStateViews()) void queryClient.invalidateQueries({ queryKey });
    }
    if (prev.auth === "unauthorized" && next.auth === "ok") {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session"] });
    }
    if (
      (prev.auth === "ok" && next.auth !== "ok") ||
      (!prev.disconnected && next.disconnected) ||
      (!prev.viewOnly && next.viewOnly) ||
      accountChanged ||
      prev.connectionPeriod !== next.connectionPeriod
    ) {
      clearLiveControls();
    } else if (hostChanged) {
      useTranscriptsStore.getState().clearSubagentControls();
      useFailoverNoticesStore.getState().clear();
    }
    if (prev.connectionPeriod !== next.connectionPeriod) {
      void queryClient.cancelQueries({ queryKey: updatesKey });
      void queryClient.cancelQueries({ queryKey: ["about"] });
      const refetchType =
        next.socket === "open" && !next.disconnected && !next.hostOriginExpired ? "active" : "none";
      void queryClient.invalidateQueries({ queryKey: updatesKey, refetchType });
      void queryClient.invalidateQueries({ queryKey: ["about"], refetchType });
    } else if (
      ((prev.socket !== "open" && next.socket === "open") ||
        (prev.disconnected && !next.disconnected)) &&
      !next.hostOriginExpired
    ) {
      const updatesState = queryClient.getQueryState(
        updatesHostKey(next.hostInstanceId ?? "local"),
      );
      if (updatesState?.isInvalidated || updatesState?.status === "error") {
        void queryClient.invalidateQueries({ queryKey: updatesKey });
      }
    }
    if (next.hostOriginExpired && !prev.hostOriginExpired) {
      identityRequest?.abort();
      clearTimeout(snapshotRetry);
      snapshotRetry = undefined;
      clearTimeout(retryTimer);
      retryTimer = undefined;
      restartInProgress = false;
      projectionPending = false;
      resetProjectionRetry();
      clearLiveControls();
      clearPolicyScopeQueries();
      blockPersonalAssistCapability();
      return;
    }
    if (prev.auth === "ok" && next.auth !== "ok") {
      blockPersonalAssistCapability();
      return;
    }
    if (!prev.disconnected && next.disconnected) {
      blockPersonalAssistCapability();
      return;
    }
    if (next.hostOriginExpired) {
      return;
    }
    if (accountChanged) {
      void queryClient.invalidateQueries({ queryKey: ["session"] });
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      refreshPersonalAssistCapability(refetchEpoch);
      return;
    }
    if (
      (prev.disconnected && !next.disconnected && next.auth === "ok" && !restartInProgress) ||
      (hostChanged && next.auth === "ok" && !restartInProgress)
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
    if (reconnected && !stopped && !conn().hostOriginExpired) {
      useTranscriptsStore.getState().clearSubagentControls();
      useFailoverNoticesStore.getState().clear();
      resetBotChatProgressStore();
      resetTurnProgress();
      void verifyDrafts();
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      clearSnapshotCoalesce(client);
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      refreshPersonalAssistCapability(refetchEpoch, true);
      invalidateOtherQueries();
      justReconnected = true;
    } else if (state === "open" && !stopped && !conn().hostOriginExpired) {
      refreshActiveSwarmBatches(queryClient);
    }
  });
  const stopHeartbeat = client.kind === "http" ? startHostHeartbeat(client, queryClient) : () => {};
  const offSwarmBatch = onSwarmBatchFrame((frame) => {
    if (stopped) return;
    applySwarmBatchFrame(queryClient, frame);
  });

  const apply = (raw: RawEventEnvelope) => {
    if (changesEmergencyStop(raw)) {
      rereadFromStart(BOTS_STATUS_KEY);
      for (const queryKey of POLICY_EVALUATION_QUERY_KEYS) rereadFromStart(queryKey);
    }
    const personalAssistNotice = PersonalAssistNoticeEnvelopeSchema.safeParse(raw);
    if (personalAssistNotice.success) {
      const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
      refreshPersonalAssistCapability(refetchEpoch);
      return;
    }
    if (
      (raw.type === "room.completed" ||
        raw.type === "room.chain_completed" ||
        raw.type === "room.halted" ||
        raw.type === "room.halted_budget" ||
        raw.type === "room.halted_loop" ||
        raw.type === "room.policy_stopped") &&
      raw.payload &&
      typeof raw.payload === "object" &&
      "roomId" in raw.payload &&
      typeof (raw.payload as { roomId?: unknown }).roomId === "string"
    ) {
      clearRoomProgress((raw.payload as { roomId: string }).roomId);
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
      recordTurnProgress(
        turnProgress.data.payload.sessionId,
        turnProgress.data.payload.turnId,
        turnProgress.data.payload.phase,
        turnProgress.data.payload.label,
      );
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
      return;
    }
    const roomProgress = RoomProgressEnvelopeSchema.safeParse(raw);
    if (roomProgress.success) {
      const event: RoomProgressEvent = {
        type: roomProgress.data.type,
        payload: roomProgress.data.payload,
        ts: roomProgress.data.ts,
      };
      recordRoomProgress(event.payload);
      for (const listener of roomProgressListeners) listener(event);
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
      const workflowId = typeof payload?.workflowId === "string" ? payload.workflowId : undefined;
      const trialId = typeof payload?.trialId === "string" ? payload.trialId : undefined;
      const projectId =
        typeof payload?.projectId === "string" || payload?.projectId === null
          ? payload.projectId
          : undefined;
      const revision = typeof payload?.revision === "number" ? payload.revision : undefined;
      const status = typeof payload?.status === "string" ? payload.status : undefined;
      const attempt = typeof payload?.attempt === "number" ? payload.attempt : undefined;
      const stepIndex = typeof payload?.stepIndex === "number" ? payload.stepIndex : undefined;
      const stepState = typeof payload?.stepState === "string" ? payload.stepState : undefined;
      for (const listener of workflowLifecycleListeners) {
        listener({
          type: raw.type,
          workflowRunId,
          workflowId,
          botId: typeof payload?.botId === "string" ? payload.botId : undefined,
          trialId,
          projectId,
          revision,
          status,
          attempt,
          stepIndex,
          stepState,
        });
      }
      return;
    }
    if (
      typeof raw.type === "string" &&
      (CHANNEL_EVENTS.has(raw.type) || raw.type.startsWith("bot.channel_binding."))
    ) {
      if (typeof raw.seq === "number" && raw.seq > conn().seq) {
        conn().setSeq(raw.seq);
      }
      if (raw.type.startsWith("bot.channel_binding.") || raw.type.startsWith("connector.")) {
        void queryClient.invalidateQueries({ queryKey: ["bot-channel-bindings"] });
      }
      const payload =
        raw.payload && typeof raw.payload === "object"
          ? (raw.payload as Record<string, unknown>)
          : undefined;
      if (raw.type.startsWith("connector.") || raw.type === "bot.channel_binding.deleted") {
        void queryClient.invalidateQueries({ queryKey: unifiedConnectorsQuery.queryKey });
      }
      for (const listener of channelListeners) {
        listener({
          type: raw.type,
          botId: typeof payload?.botId === "string" ? payload.botId : undefined,
          connectorId:
            typeof payload?.connectorId === "string"
              ? payload.connectorId
              : typeof payload?.id === "string"
                ? payload.id
                : undefined,
        });
      }
      return;
    }
    if (raw.type === "providers.updated") {
      if (typeof raw.seq === "number" && raw.seq > conn().seq) conn().setSeq(raw.seq);
      for (const queryKey of providerViews()) void queryClient.invalidateQueries({ queryKey });
      for (const queryKey of POLICY_EVALUATION_QUERY_KEYS) rereadFromStart(queryKey);
      return;
    }
    if (raw.type === "provider.model_telemetry") {
      if (typeof raw.seq === "number" && raw.seq > conn().seq) conn().setSeq(raw.seq);
      const taskSessionId = raw.sessionId;
      if (taskSessionId) {
        const predicate = (query: { queryKey: QueryKey; state: { data: unknown } }) => {
          if (query.queryKey[2] !== "detail") return false;
          const data = query.state.data as WorkTaskDetailResponse | undefined;
          return data === undefined || data.task.sessionId === taskSessionId;
        };
        void queryClient
          .cancelQueries({ queryKey: ["pm-work-tasks"], predicate })
          .then(() => queryClient.invalidateQueries({ queryKey: ["pm-work-tasks"], predicate }));
      }
      return;
    }
    if (raw.type === "github.updated") {
      if (typeof raw.seq === "number" && raw.seq > conn().seq) conn().setSeq(raw.seq);
      void queryClient.invalidateQueries({ queryKey: ["github"] });
      return;
    }
    const parsed = EventEnvelopeSchema.safeParse(raw);
    if (!parsed.success) {
      if (isAutomationEvent(raw.type) || isScheduleCalendarEvent(raw.type)) {
        invalidateAutomations(queryClient, raw);
        if (raw.seq > conn().seq) conn().setSeq(raw.seq);
      }
      return;
    }
    const env = withSnapshotProjectId(queryClient, parsed.data);
    let prevSnapshotSeq: number | undefined;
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
      const knownSession = queryClient
        .getQueryData<Snapshot>(snapshotKey)
        ?.sessions.find((s) => s.id === env.sessionId);
      const isApplied = useTranscriptsStore
        .getState()
        .apply(env.sessionId, env.payload, env.seq, env.ts, {
          hostInstanceId: conn().hostInstanceId,
          ...(knownSession !== undefined ? { projectId: knownSession.projectId ?? null } : {}),
        });
      if (!isApplied) markTranscriptMissed(env.sessionId, env.seq);
      if (env.payload.type === "turn.failed" && env.payload.error.code === "usage_limit_reached") {
        limitedTurns.set(env.sessionId, env.payload.turnId);
      }
      if (env.payload.type === "session.updated" && env.payload.commands !== undefined) {
        void queryClient.invalidateQueries({ queryKey: ["commands", env.sessionId] });
      }
      if (
        env.payload.type === "turn.completed" ||
        env.payload.type === "turn.failed" ||
        env.payload.type === "turn.interrupted"
      ) {
        void queryClient.invalidateQueries({ queryKey: usageKeys.session(env.sessionId) });
        void queryClient.invalidateQueries({ queryKey: ["session-schedules", env.sessionId] });
      }
    } else {
      const targetSessionId =
        env.type === "session.updated" || env.type === "session.archived"
          ? env.payload.session.id
          : env.type === "session.deleted"
            ? env.payload.sessionId
            : undefined;
      if (targetSessionId) {
        void queryClient.invalidateQueries({ queryKey: ["session-schedules", targetSessionId] });
      }
      const prevSession = targetSessionId
        ? queryClient
            .getQueryData<Snapshot>(snapshotKey)
            ?.sessions.find((s) => s.id === targetSessionId)
        : undefined;
      queryClient.setQueryData(snapshotKey, (s: Snapshot | undefined) => {
        prevSnapshotSeq = s?.seq;
        return s ? applyDomainEvent(s, env) : s;
      });
      if (env.type === "host.mode_changed") {
        conn().setHostMode(env.payload.mode, env.payload.instanceId);
        for (const queryKey of POLICY_EVALUATION_QUERY_KEYS) rereadFromStart(queryKey);
      }
      if (env.type === "host.resources.changed") {
        conn().setHostResources(env.payload);
      }
      if (
        env.type === "session.updated" &&
        prevSession &&
        ((prevSession.status === "starting" && env.payload.session.status !== "starting") ||
          (!prevSession.rootThreadId && Boolean(env.payload.session.rootThreadId)))
      ) {
        void queryClient.invalidateQueries({ queryKey: ["commands", env.payload.session.id] });
      }
      if (
        (env.type === "session.updated" || env.type === "session.archived") &&
        sessionUsageChanged(prevSession, env.payload.session)
      ) {
        void queryClient.invalidateQueries({ queryKey: usageKeys.session(env.payload.session.id) });
      }
      if (
        (env.type === "session.updated" || env.type === "session.archived") &&
        prevSession &&
        isActive(prevSession.status) &&
        !isActive(env.payload.session.status)
      ) {
        void queryClient.invalidateQueries({ queryKey: ["git-status", env.payload.session.id] });
        void queryClient.invalidateQueries({
          queryKey: ["github", "session", env.payload.session.id],
        });
      }
      if (env.type === "session.deleted") {
        deleteMissedTranscriptSession(env.payload.sessionId);
        useTranscriptsStore.getState().removeSession(env.payload.sessionId);
        useTurnBookmarksStore.getState().deleteSession(env.payload.sessionId);
        forgetSecretRequests(queryClient, env.payload.sessionId);
        void queryClient.removeQueries({ queryKey: usageKeys.session(env.payload.sessionId) });
      }
      if (
        env.type === "bot.dashboard.previewed" ||
        env.type === "bot.dashboard.confirmed" ||
        env.type === "bot.dashboard.deleted" ||
        env.type === "bot.dashboard.restored" ||
        env.type === "bot.dashboard.revoked"
      ) {
        void queryClient.invalidateQueries({ queryKey: ["bot-dashboard", env.payload.botId] });
      }
      syncSessionQueries(queryClient, env, prevSession);
      invalidateWorkbench(queryClient, env);
      invalidateAutomations(queryClient, env);
      invalidateFactory(queryClient, env);
      if (env.type === "settings.updated") {
        for (const queryKey of POLICY_SCOPE_QUERY_KEYS) rereadFromStart(queryKey);
        void rereadAccountFailover(queryClient);
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
        void queryClient.invalidateQueries({ queryKey: ["settings", "feature-status"] });
        void queryClient.invalidateQueries({ queryKey: ["lsp-status"] });
        rereadFromStart(mobileAccessKey);
        rereadFromStart(allSecretRequestsKey);
        void queryClient.invalidateQueries({ queryKey: usageKeys.sessions });
        invalidateLimitResumeSessions(queryClient);
      }
      if (env.type === "bot.estop_changed") {
        invalidateLimitResumeSessions(queryClient);
      }
      if (env.type === "provider.limit_reached") {
        const known = queryClient.getQueryData<Snapshot>(snapshotKey);
        const session = known?.sessions.find((s) => s.id === env.payload.sessionId);
        const splitSupported =
          isCapabilityAvailable(known?.capabilities, "sessions.limit_resume_policy") &&
          isCapabilityAvailable(known?.capabilities, "sessions.limit_reset_notify") &&
          known?.settings.sessions.limitResumeMode !== undefined;
        const resumesByPolicy = splitSupported
          ? known.settings.sessions.limitResumeMode === "auto_resume"
          : (known?.settings.sessions.autoRetry ?? false);
        useSessionLimitsStore.getState().record(env.payload, {
          autoRetry: resumesByPolicy,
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
    for (const l of listeners) l(env, prevSnapshotSeq);
  };

  const resetProjectionRetry = () => {
    clearTimeout(projectionRetryTimer);
    projectionRetryTimer = undefined;
    projectionRetryDelay = 500;
  };

  const invalidateOtherQueries = () => {
    resetLockedSecretRequests(queryClient);
    markAllCachedTranscriptsMissed();
    void queryClient.invalidateQueries({
      predicate: (q) => q.queryKey[0] !== "snapshot" && q.queryKey[0] !== "swarm-batches",
    });
    refreshActiveSwarmBatches(queryClient);
    rereadFromStart(mobileAccessKey);
  };

  let transcriptGen = 0;
  const missedByQueryHash = new Map<
    string,
    { sessionId: string; gen: number; seq: number | null }
  >();
  const fetchStartByQueryHash = new Map<string, number>();
  const isSessionTranscriptQuery = (query: { queryKey: QueryKey }) =>
    query.queryKey[0] === "session" &&
    typeof query.queryKey[1] === "string" &&
    (query.queryKey.length === 2 || typeof query.queryKey[2] === "number");
  const clearMissedTranscriptState = () => {
    missedByQueryHash.clear();
    fetchStartByQueryHash.clear();
  };
  const deleteMissedTranscriptSession = (sessionId: string) => {
    for (const [hash, entry] of missedByQueryHash) {
      if (entry.sessionId === sessionId) {
        missedByQueryHash.delete(hash);
        fetchStartByQueryHash.delete(hash);
      }
    }
  };
  const markTranscriptQueryMissed = (
    query: {
      queryKey: QueryKey;
      queryHash: string;
      state: { fetchStatus: string };
      getObserversCount: () => number;
    },
    sessionId: string,
    gen: number,
    seq: number | null,
    invalidateActiveIdle: boolean,
  ) => {
    const prev = missedByQueryHash.get(query.queryHash);
    const nextSeq =
      seq === null || prev?.seq === null
        ? null
        : prev !== undefined
          ? Math.max(prev.seq, seq)
          : seq;
    missedByQueryHash.set(query.queryHash, { sessionId, gen, seq: nextSeq });
    if (query.getObserversCount() === 0) {
      if (query.state.fetchStatus === "fetching") {
        void queryClient.cancelQueries({ queryKey: query.queryKey, exact: true });
      }
      if (invalidateActiveIdle) {
        void queryClient.invalidateQueries({
          queryKey: query.queryKey,
          exact: true,
          refetchType: "none",
        });
      }
    } else if (invalidateActiveIdle && query.state.fetchStatus === "idle") {
      void queryClient.invalidateQueries({ queryKey: query.queryKey, exact: true });
    }
  };
  const markTranscriptMissed = (sessionId: string, seq: number | null) => {
    if (stopped) return;
    const queries = queryClient
      .getQueryCache()
      .findAll({ queryKey: ["session", sessionId] })
      .filter(isSessionTranscriptQuery);
    if (queries.length === 0) return;
    const gen = ++transcriptGen;
    for (const query of queries) {
      markTranscriptQueryMissed(query, sessionId, gen, seq, true);
    }
  };
  const markAllCachedTranscriptsMissed = () => {
    if (stopped) return;
    const queries = queryClient
      .getQueryCache()
      .findAll({ queryKey: ["session"] })
      .filter(isSessionTranscriptQuery);
    if (queries.length === 0) return;
    const gen = ++transcriptGen;
    for (const query of queries) {
      const sessionId = query.queryKey[1];
      if (typeof sessionId === "string") {
        markTranscriptQueryMissed(query, sessionId, gen, null, false);
      }
    }
  };
  const unsubscribeTranscriptCache = queryClient.getQueryCache().subscribe((event) => {
    if (stopped) return;
    const query = event.query;
    if (!isSessionTranscriptQuery(query)) return;
    if (event.type === "removed") {
      missedByQueryHash.delete(query.queryHash);
      fetchStartByQueryHash.delete(query.queryHash);
      return;
    }
    if (event.type === "updated" && event.action.type === "fetch") {
      fetchStartByQueryHash.set(query.queryHash, ++transcriptGen);
      return;
    }
    if (event.type === "updated" && event.action.type === "success") {
      if (event.action.manual) return;
      const missed = missedByQueryHash.get(query.queryHash);
      if (!missed) return;
      const started = fetchStartByQueryHash.get(query.queryHash) ?? 0;
      const dataSeq = (query.state.data as { seq?: unknown } | undefined)?.seq;
      const coveredBySeq =
        missed.seq !== null && typeof dataSeq === "number" && dataSeq >= missed.seq;
      if (started > missed.gen || coveredBySeq) {
        missedByQueryHash.delete(query.queryHash);
      } else if (query.getObserversCount() > 0) {
        void queryClient.invalidateQueries({ queryKey: query.queryKey, exact: true });
      } else {
        void queryClient.invalidateQueries({
          queryKey: query.queryKey,
          exact: true,
          refetchType: "none",
        });
      }
      return;
    }
    if (event.type === "observerAdded") {
      const missed = missedByQueryHash.get(query.queryHash);
      if (!missed) return;
      if (query.state.fetchStatus === "idle") {
        void queryClient.invalidateQueries({ queryKey: query.queryKey, exact: true });
      }
      return;
    }
    if (
      event.type === "observerRemoved" &&
      query.getObserversCount() === 0 &&
      query.state.fetchStatus === "fetching" &&
      missedByQueryHash.has(query.queryHash)
    ) {
      void queryClient.cancelQueries({ queryKey: query.queryKey, exact: true });
      void queryClient.invalidateQueries({
        queryKey: query.queryKey,
        exact: true,
        refetchType: "none",
      });
    }
  });

  const rereadFromStart = (queryKey: QueryKey) => {
    void queryClient
      .cancelQueries({ queryKey })
      .then(() => queryClient.invalidateQueries({ queryKey }));
  };

  const load = async () => {
    const requestedGeneration = generation;
    const guard = captureConnectionResponseGuard();
    const read = snapshotReadGuard(queryClient);
    const authorityEpoch = getPersonalAssistAuthorityState().epoch;
    const snap = await coalesceSnapshotRequest(client, () => client.getSnapshot());
    if (
      stopped ||
      requestedGeneration !== generation ||
      restartInProgress ||
      !isConnectionResponseGuardCurrent(guard)
    ) {
      return { snap, stale: false, discarded: true };
    }
    const guardedSnap = isPersonalAssistEpochCurrent(authorityEpoch)
      ? snap
      : withoutPersonalReplyStyleCapability(snap);
    let stale = false;
    setSnapshotHost(queryClient, guard.hostInstanceId, new Date().toISOString());
    const cached = queryClient.setQueryData<Snapshot>(snapshotKey, (current) => {
      stale =
        !!current &&
        (current.seq > guardedSnap.seq ||
          (current.seq === guardedSnap.seq && current.generatedAt > guardedSnap.generatedAt));
      return mergeGuardedSnapshot(current, guardedSnap, queryClient, read);
    });
    return { snap: cached ?? guardedSnap, stale, discarded: false };
  };

  const loadInitial = async () => {
    const snap = await queryClient.fetchQuery({
      ...snapshotQueryOptions(client, queryClient),
      staleTime: 0,
    });
    return queryClient.getQueryData<Snapshot>(snapshotKey) ?? snap;
  };

  const recoverRestart = async () => {
    if (conn().hostOriginExpired) {
      clearTimeout(retryTimer);
      retryTimer = undefined;
      restartInProgress = false;
      return;
    }
    useSessionLimitsStore.getState().clear();
    useSnapshotDiagnosticsStore.getState().reset();
    const guard = captureConnectionResponseGuard();
    const read = snapshotReadGuard(queryClient);
    const refetchEpoch = beginPersonalAssistCapabilityRevalidation();
    try {
      clearSnapshotCoalesce(client);
      const snap = await coalesceSnapshotRequest(client, () => client.getSnapshot());
      if (stopped) return;
      const latestConn = conn();
      if (
        latestConn.auth === "unauthorized" ||
        latestConn.hostOriginExpired ||
        getComposerDraftAuthEpoch() !== guard.authEpoch
      ) {
        clearTimeout(retryTimer);
        retryTimer = undefined;
        restartInProgress = false;
        return;
      }
      if (
        latestConn.hostInstanceId !== guard.hostInstanceId ||
        latestConn.accountScope !== guard.accountScope
      ) {
        clearTimeout(retryTimer);
        retryTimer = undefined;
        retryDelay = 500;
        if (latestConn.hostInstanceId !== null) {
          void recoverRestart();
        } else {
          restartInProgress = false;
        }
        return;
      }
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
      setSnapshotHost(queryClient, guard.hostInstanceId, new Date().toISOString());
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
      if (stopped) return;
      const latestConn = conn();
      if (error instanceof ApiRequestError && error.status === 401) {
        clearTimeout(retryTimer);
        retryTimer = undefined;
        restartInProgress = false;
        conn().setAuth("unauthorized");
        return;
      }
      if (
        error instanceof ApiRequestError &&
        error.status === 403 &&
        error.code === "forbidden_host"
      ) {
        clearTimeout(retryTimer);
        retryTimer = undefined;
        restartInProgress = false;
        return;
      }
      if (
        latestConn.auth === "unauthorized" ||
        latestConn.hostOriginExpired ||
        getComposerDraftAuthEpoch() !== guard.authEpoch
      ) {
        clearTimeout(retryTimer);
        retryTimer = undefined;
        restartInProgress = false;
        return;
      }
      if (
        latestConn.hostInstanceId !== guard.hostInstanceId ||
        latestConn.accountScope !== guard.accountScope
      ) {
        clearTimeout(retryTimer);
        retryTimer = undefined;
        retryDelay = 500;
        if (latestConn.hostInstanceId !== null) {
          void recoverRestart();
        } else {
          restartInProgress = false;
        }
        return;
      }
      failPersonalAssistCapabilityRefetch(refetchEpoch);
      retryTimer = setTimeout(() => void recoverRestart(), retryDelay);
      retryDelay = Math.min(retryDelay * 2, 10_000);
    }
  };

  const refresh = (reason: "gap" | "too_far_behind" | "projection_updated") => {
    if (
      restartInProgress ||
      conn().hostOriginExpired ||
      (reason === "projection_updated" && projectionRetryTimer)
    )
      return;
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
    const guard = captureConnectionResponseGuard();
    clearSnapshotCoalesce(client);
    const request = load();
    inFlight = request;
    void request
      .then(({ snap, stale, discarded }) => {
        if (
          discarded ||
          stopped ||
          requestedGeneration !== generation ||
          restartInProgress ||
          !isConnectionResponseGuardCurrent(guard)
        ) {
          return;
        }
        if (reason === "projection_updated") {
          resetProjectionRetry();
          if (stale) projectionPending = true;
        }
        const effectiveSeq = Math.max(snap.seq, conn().seq);
        conn().setSeq(effectiveSeq);
        invalidateOtherQueries();
        if (reason !== "projection_updated") connect(effectiveSeq);
      })
      .catch((error) => {
        if (
          stopped ||
          requestedGeneration !== generation ||
          restartInProgress ||
          !isConnectionResponseGuardCurrent(guard)
        ) {
          return;
        }
        if (
          conn().hostOriginExpired ||
          (error instanceof ApiRequestError &&
            error.status === 403 &&
            error.code === "forbidden_host")
        ) {
          projectionPending = false;
          resetProjectionRetry();
          conn().setSocket("closed");
          return;
        }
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
        if (
          projectionPending &&
          !stopped &&
          conn().auth !== "unauthorized" &&
          !conn().hostOriginExpired
        ) {
          projectionPending = false;
          refresh("projection_updated");
        }
      });
  };

  const retrySnapshot = (error: unknown, retry: () => void) => {
    if (stopped || conn().hostOriginExpired) return;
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
            markAllCachedTranscriptsMissed();
            void queryClient.invalidateQueries({ queryKey: ["session"] });
            void queryClient.invalidateQueries({ queryKey: ["host", "status"] });
            void queryClient.invalidateQueries({ queryKey: ["pm-work-tasks"] });
            void queryClient.invalidateQueries({ queryKey: ["session-schedules"] });
            void queryClient.invalidateQueries({ queryKey: ["session-agents"] });
          }
          break;
        }
        case "runner":
          conn().setRunner(msg.runner, msg.runners);
          useSnapshotDiagnosticsStore
            .getState()
            .syncRunnerProviders(msg.runner.providers.map((p) => p.id));
          // Pickers read providers and their models from the snapshot: keep it current.
          queryClient.setQueryData(snapshotKey, (s: Snapshot | undefined) =>
            s ? { ...s, runner: msg.runner, runners: msg.runners ?? s.runners } : s,
          );
          break;
        case "update":
          queryClient.setQueryData(updatesHostKey(conn().hostInstanceId ?? "local"), msg.update);
          break;
        case "inbox":
          applyLiveInbox(queryClient, msg);
          break;
        case "bot_event": {
          const event = dispatchBotEvent(msg.event);
          if (event?.type === "bot.estop_changed") {
            rereadFromStart(BOTS_STATUS_KEY);
            for (const queryKey of POLICY_EVALUATION_QUERY_KEYS) rereadFromStart(queryKey);
            invalidateLimitResumeSessions(queryClient);
          }
          break;
        }
        case "work_tasks": {
          const cached = queryClient.getQueryData<WorkTaskListResponse>(
            pmWorkTasksKeys.list(msg.sessionId),
          );
          if (!cached || cached.revision !== msg.revision) {
            void queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.all(msg.sessionId) });
          }
          break;
        }
        case "session_schedules": {
          void queryClient.invalidateQueries({ queryKey: ["session-schedules", msg.sessionId] });
          break;
        }
        case "session_agents": {
          void handleSessionAgentsWsUpdate(queryClient, msg.sessionId, msg.revision);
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
          if (msg.reason !== "projection_updated") useFailoverNoticesStore.getState().clear();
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
    if (stopped || conn().hostOriginExpired) return;
    const epoch = getComposerDraftAuthEpoch();
    try {
      const snap = await loadInitial();
      if (
        stopped ||
        epoch !== getComposerDraftAuthEpoch() ||
        conn().auth === "unauthorized" ||
        conn().hostOriginExpired
      )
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
      if (stopped || epoch !== getComposerDraftAuthEpoch() || conn().hostOriginExpired) return;
      if (error instanceof ApiRequestError && error.status === 401) {
        conn().setAuth("unauthorized");
      }
      if (
        error instanceof ApiRequestError &&
        error.status === 403 &&
        error.code === "forbidden_host"
      ) {
        conn().setSocket("closed");
        return;
      }
      retrySnapshot(error, () => void start());
    }
  };
  void start();

  return () => {
    stopped = true;
    unsubscribeTranscriptCache();
    clearMissedTranscriptState();
    identityRequest?.abort();
    offIdentity();
    offSuggestionAuthEpoch();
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
