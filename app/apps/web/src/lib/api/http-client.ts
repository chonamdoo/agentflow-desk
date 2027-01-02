import {
  AfAttachRetryRequest,
  AfAttachRetryResponse,
  AfOperationResult,
  AfStartReceipt,
  ApproveRecallMemoryRequest,
  ApproveRecallMemoryResponse,
  ArchivedSessionsPage,
  CancelLimitResumeRequest,
  ChangeLimitResumeRequest,
  CloneProjectResponse,
  CompactSessionResponse,
  ContextHandoffResponse,
  type CreateEmptyProjectRequest,
  CreateEmptyProjectResponse,
  CreateProjectResponse,
  DiffResult,
  DisconnectGithubResponse,
  DismissInboxResponse,
  ExecutionBackendsResponse,
  ExecutionDecision,
  FeatureStatusResponseSchema,
  ForkPreviewResponse,
  ForkSessionResponse,
  FsListResponse,
  GitCommitResponse,
  GitPushResponse,
  GitStatusResponse,
  HandoffSessionResponse,
  HealthResponse,
  HideProviderHistoryResponse,
  HostResumeResponse,
  HostStatusResponse,
  InboxItem,
  LimitResumeMutationResponse,
  OwnerItemSource,
  OwnerTranscriptSearchResponse,
  Project,
  ProjectChecksResponse,
  ProjectMaterialPreviewResponse,
  ProjectMaterialsListResponse,
  ProjectReviewOutcomes,
  PromoteSessionResponse,
  ProviderCliUpdateStatus,
  ProviderCliUpdateTriggerResponse,
  ProviderHistoryResponse,
  RecallMemoryListResponse,
  RefreshProjectResponse,
  RemoteImageGrant,
  ReorderProjectsResponse,
  RestoreFilesResponse,
  RestoreInboxResponse,
  RetryInboxResponse,
  ReviewSessionResponse,
  RevokeRecallMemoryResponse,
  remoteImagePath,
  type SendMessageRequestInit,
  SessionDetail,
  SessionFileContent,
  SessionFileList,
  SessionSnapshot,
  SessionTranscriptExport,
  Settings,
  SlashCommandList,
  SpeechSummaryResponse,
  StarterIssueRevalidationResponse,
  StarterIssuesListResponse,
  StartSessionResponse,
  StartSideChatResponse,
  StopSubagentRequest,
  StopSubagentResponse,
  ToolOutputResponse,
  TranscriptSearchResponse,
  UpdateStatus,
  WorkTasksViewSchema,
} from "@codeden/contracts";
import { BotAnswerChangeSchema, ProviderBindingSchema } from "@codeden/contracts/bots";
import { z } from "zod";

const InstallOriginRecoveryCountsSchema = z.object({
  sessions: z.number().int().nonnegative(),
  pendingLimitResumes: z.number().int().nonnegative(),
  pendingLimitNotifications: z.number().int().nonnegative(),
  pendingRestartContinues: z.number().int().nonnegative(),
  pendingBotRestartContinues: z.number().int().nonnegative(),
  enabledAutomations: z.number().int().nonnegative(),
});

const InstallOriginRecoveryInspectionSchema = z.object({
  origin: z.string(),
  markerState: z.string(),
  rollbackState: z.string(),
  settingsReadable: z.boolean(),
  allowlistKeyAbsent: z.boolean(),
  currentLimitResumeMode: z.string().nullable(),
  effectiveLimitResumeMode: z.string().nullable(),
  settingsGeneration: z.number().int().nonnegative(),
  counts: InstallOriginRecoveryCountsSchema,
  canConfirm: z.boolean(),
  blockedCode: z.string().nullable(),
  blockedReason: z.string().nullable(),
});

const InstallOriginRecoveryReportSchema = z.object({
  ok: z.boolean(),
  previousMarkerState: z.string(),
  origin: z.string(),
  previousLimitResumeMode: z.string().nullable(),
  savedLimitResumeMode: z.string(),
  seededAllowlist: z.boolean(),
  closedResumes: z.number().int().nonnegative(),
  closedNotifications: z.number().int().nonnegative(),
  closedRestartContinues: z.number().int().nonnegative(),
  closedBotRestartContinues: z.number().int().nonnegative(),
  settingsGeneration: z.number().int().nonnegative(),
  counts: InstallOriginRecoveryCountsSchema,
});

import { resolveClientMessageId } from "@/lib/client-message-id";
import { parseCommentPolicyBoundary } from "@/lib/decision-queries";
import { RemoteContinuityLifecycle } from "@/lib/remote/remote-continuity-lifecycle";
import {
  parseClaudeSdkStatus,
  parseLoginCommandResponse,
  parseSetupCompleteResponse,
  parseSetupStatus,
} from "@/lib/setup-compat";
import { clearSnapshotCoalesce, coalesceSnapshotRequest } from "@/lib/snapshot-coalesce";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import {
  parseResilientRefreshModels,
  parseResilientSessionsFetch,
  parseResilientSnapshot,
} from "@/lib/snapshot-resilience";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useSessionReadStore } from "@/stores/session-read";
import { useSnapshotDiagnosticsStore } from "@/stores/snapshot-diagnostics";
import { useTranscriptsStore } from "@/stores/transcripts";
import { httpAutomationsApi } from "./automations-api";
import { httpBotBackupsApi } from "./bot-backups-api";
import type { BotRouteStepRecord, CodeDenClient, SendMode } from "./client";
import { httpCompletionChecksApi } from "./completion-checks-api";
import { httpDecisionMetricsApi } from "./decision-metrics-api";
import { httpDiagnosticsApi } from "./diagnostics-api";
import { httpFactoryApi } from "./factory-api";
import {
  ApiRequestError,
  capabilityDetails,
  createFetcher,
  type Fetcher,
  throwIfAfResultFailed,
} from "./http";
import {
  httpAfCompositionsApi,
  httpAgentConfigApi,
  httpBrowserApi,
  httpImagesApi,
  httpMcpMarketplaceApi,
  httpSecretsApi,
  httpVoiceApi,
} from "./http-features";
import { httpGithubApi, httpOrchestrationApi, httpSessionConflictApi } from "./http-orchestration";
import { httpIncidentsApi } from "./incidents-api";
import { httpMobileAccessApi } from "./mobile-access-api";
import { httpAuthApi, httpDraftIdentity, httpNetworkApi } from "./network-api";
import { httpPrFeedbackFixApi } from "./pr-feedback-fix-api";
import { createHttpProviderAccountsApi } from "./provider-accounts-api";
import { providerBindingRequestBody } from "./provider-binding-body";
import { httpQaApi } from "./qa-api";
import { httpQueueApi } from "./queue-api";
import { RealtimeSocket } from "./realtime-socket";
import { httpRemoteWorkApi } from "./remote-work-api";
import { ResumableSessionsSchema } from "./restart-resume-api";
import { parseRiskBriefing } from "./risk-briefing-api";
import { httpSecretRequestsApi } from "./secret-requests-api";
import { httpSelfImprovementApi } from "./self-improvement-api";
import { httpStudiosApi } from "./studios-api";
import { openTerminalSocket } from "./terminal-channel";
import { httpTurnTimingApi } from "./turn-timing-api";
import type { MentionCandidate } from "./types";
import { httpUpdatesApi } from "./updates-api";
import { httpWorktreeConflictsApi } from "./worktree-conflicts-api";
import { probeTicketedRealtimeConnection } from "./ws-ticket";

const ProviderBindingsListResponse = z.object({
  bindings: z.array(ProviderBindingSchema),
});

const ProviderBindingSaveResponse = z
  .looseObject({ affectedBots: z.array(z.string()).optional() })
  .transform(({ affectedBots: _affectedBots, ...binding }) => ProviderBindingSchema.parse(binding));

const AnswerChangesResponse = z.object({ answerChanges: z.array(BotAnswerChangeSchema) });

const BotRouteStepSlotSchema = z.enum(["bot_turn", "bot_draft", "bot_polish", "bot_media"]);

const BotRouteStepRecordSchema = z.object({
  botId: z.string(),
  routineKey: z.string(),
  seq: z.number().int().min(1),
  stepKey: z.string(),
  slot: BotRouteStepSlotSchema,
  bindingId: z.string(),
  requiredCaps: z.array(z.string()),
  paramsJson: z.string(),
  createdAt: z.number(),
  updatedAt: z.number(),
});

const BotRouteStepsResponse = z.object({
  steps: z.array(BotRouteStepRecordSchema),
});

const whenBusy: Record<SendMode, SendMessageRequestInit["whenBusy"]> = {
  send: "queue",
  queue: "queue",
  steer: "steer",
};

export interface HttpClientOptions {
  /**
   * Called when the server answers 401 (missing or expired cookie), with the server's code.
   */
  onUnauthorized?: (code: string) => void;
}

type QueueWirePage = {
  turns: { id: string; status: string }[];
  items: { turnId: string; item: { kind: string; status: string; input?: { origin?: unknown } } }[];
};

function parseTranscriptSnapshot(value: unknown): SessionSnapshot {
  const snapshot = SessionSnapshot.parse(value);
  const raw = value as QueueWirePage & { focused?: QueueWirePage };
  function separateQueue(page: Pick<SessionSnapshot, "items" | "turns">, wire: QueueWirePage) {
    const pending = new Set(wire.turns.filter((t) => t.status === "queued").map((t) => t.id));
    const hidden = new Set<string>();
    for (const { turnId, item } of wire.items) {
      if (item.kind !== "user_message" || item.input?.origin !== "owner") continue;
      if (pending.has(turnId) || item.status === "cancelled") hidden.add(turnId);
    }
    if (hidden.size > 0) {
      page.turns = page.turns.filter((turn) => !hidden.has(turn.id));
      page.items = page.items.filter((entry) => !hidden.has(entry.turnId));
    }
  }
  separateQueue(snapshot, raw);
  if (snapshot.focused && raw.focused) separateQueue(snapshot.focused, raw.focused);
  return snapshot;
}

function readStartReceipt(result: AfOperationResult) {
  if (result.requested !== undefined || result.origin !== undefined || result.run !== undefined) {
    return AfStartReceipt.safeParse(result);
  }
  try {
    return AfStartReceipt.safeParse(JSON.parse(result.stdout.trimStart().split("\n", 1)[0] ?? ""));
  } catch {
    return null;
  }
}

/**
 * Real client: fetch + WebSocket against the CodeDen server's `/api`, `/ws` and `/ws/pty`.
 * Request and response shapes come from `@codeden/contracts`; responses are validated.
 */
function withoutSkipped(ids: readonly string[], skipped: readonly string[]): string[] {
  const left = new Set(skipped);
  return ids.filter((id) => !left.has(id));
}

export function createHttpClient(origin: string, opts: HttpClientOptions = {}): CodeDenClient {
  let socket: RealtimeSocket | undefined;
  let continuityLifecycle = new RemoteContinuityLifecycle({ hostId: origin });
  let revokedSawUnauthorized = false;
  const isPermissionRevocation = (status: 401 | 403, code?: string) =>
    status === 401 || code === "token_revoked";
  const revokeContinuity = () => {
    continuityLifecycle.onPermissionRevoked();
    revokedSawUnauthorized = useConnectionStore.getState().auth === "unauthorized";
  };
  const recoverContinuityIfReauthenticated = () => {
    if (
      continuityLifecycle.snapshot().revoked &&
      revokedSawUnauthorized &&
      useConnectionStore.getState().auth === "ok"
    ) {
      continuityLifecycle = new RemoteContinuityLifecycle({ hostId: origin });
      revokedSawUnauthorized = false;
    }
  };
  const fileCache = new Map<
    string,
    { at: number; epoch: number; accountScope: string | null; list: SessionFileList }
  >();
  const handleAuthLoss = (status: 401 | 403, code?: string) => {
    if (isPermissionRevocation(status, code)) {
      revokeContinuity();
    }
    fileCache.clear();
    clearSnapshotCoalesce(client);
    socket?.clearConnectionId();
    if (status === 401) {
      useTranscriptsStore.getState().clearAll();
      useSessionReadStore.getState().clearForAuthLoss();
      useSnapshotDiagnosticsStore.getState().reset();
    } else {
      useTranscriptsStore.getState().clearSubagentControls();
      if (code === "forbidden_host" && useConnectionStore.getState().hostOriginExpired) {
        socket?.stop();
      }
    }
  };
  const http = createFetcher(origin, {
    onUnauthorized: opts.onUnauthorized,
    getConnectionId: () => socket?.getConnectionId() ?? null,
    onAuthLoss: handleAuthLoss,
  });
  const { get, post, call } = http;
  const wsBase = origin.replace(/^http/, "ws");
  socket = new RealtimeSocket(`${wsBase}/ws`, {
    getContinuityLifecycle: () => continuityLifecycle,
    onAuthRevoked: (reason) => {
      fileCache.clear();
      clearSnapshotCoalesce(client);
      useTranscriptsStore.getState().clearAll();
      useSessionReadStore.getState().clearForAuthLoss();
      useSnapshotDiagnosticsStore.getState().reset();
      if (opts.onUnauthorized) {
        opts.onUnauthorized(reason);
      } else {
        useConnectionStore.getState().setAuth("unauthorized");
      }
      revokeContinuity();
    },
    isStopped: () => useConnectionStore.getState().hostOriginExpired,
    checkRevoked: async () => {
      const locked = () => {
        const conn = useConnectionStore.getState();
        return conn.auth === "unauthorized" || conn.hostOriginExpired;
      };
      if (!locked()) await get("/host/status", HostStatusResponse.parse).catch(() => undefined);
      return locked();
    },
  });
  const liveSocket = socket;
  const enc = encodeURIComponent;
  const parseFileList = (raw: unknown): SessionFileList => {
    if (raw && typeof raw === "object" && "entries" in raw && Array.isArray(raw.entries)) {
      const normalized = raw.entries.map((entry) => {
        if (!entry || typeof entry !== "object") return entry;
        const rec = entry as Record<string, unknown>;
        return {
          ...rec,
          kind: rec.kind === "directory" ? "dir" : rec.kind,
          ...(rec.sizeBytes === undefined && typeof rec.size === "number"
            ? { sizeBytes: rec.size }
            : {}),
        };
      });
      return SessionFileList.parse({ ...(raw as Record<string, unknown>), entries: normalized });
    }
    return SessionFileList.parse(raw);
  };
  const mentionsFrom = async (path: string, query: string, signal?: AbortSignal) => {
    const epoch = getComposerDraftAuthEpoch();
    const conn = useConnectionStore.getState();
    const accountScope = conn.draftScope?.accountScope ?? conn.accountScope ?? null;
    const cached = fileCache.get(path);
    const cacheHit =
      cached &&
      cached.epoch === epoch &&
      cached.accountScope === accountScope &&
      Date.now() - cached.at < 30_000;
    const list = cacheHit ? cached.list : await get(path, parseFileList, signal ? { signal } : {});
    const latestConn = useConnectionStore.getState();
    const latestAccountScope =
      latestConn.draftScope?.accountScope ?? latestConn.accountScope ?? null;
    if (
      epoch === getComposerDraftAuthEpoch() &&
      accountScope === latestAccountScope &&
      latestConn.auth !== "unauthorized"
    ) {
      fileCache.set(path, {
        at: cacheHit ? cached.at : Date.now(),
        epoch,
        accountScope,
        list,
      });
    }
    return rankMentions(list, query);
  };

  const client: CodeDenClient = {
    kind: "http",
    draftIdentity: httpDraftIdentity(origin),
    getSnapshot: () =>
      coalesceSnapshotRequest(client, async () => {
        const requestLifecycle = continuityLifecycle;
        const startedRevoked = requestLifecycle.snapshot().revoked;
        const token = requestLifecycle.captureRequestToken();
        const responseGuard = captureConnectionResponseGuard();
        const { snapshot, report } = await get("/snapshot", parseResilientSnapshot);
        let accepted = false;
        if (startedRevoked) {
          if (
            continuityLifecycle === requestLifecycle &&
            requestLifecycle.snapshot().permissionEpoch === token.permissionEpoch &&
            useConnectionStore.getState().auth !== "unauthorized"
          ) {
            continuityLifecycle = new RemoteContinuityLifecycle({ hostId: origin });
            revokedSawUnauthorized = false;
            continuityLifecycle.updateAvailability({ capabilities: snapshot.capabilities });
            accepted = true;
          }
        } else if (
          continuityLifecycle === requestLifecycle &&
          requestLifecycle.shouldAcceptResponse(token).accept &&
          isConnectionResponseGuardCurrent(responseGuard)
        ) {
          requestLifecycle.updateAvailability({ capabilities: snapshot.capabilities });
          accepted = true;
        }
        if (accepted) {
          useSnapshotDiagnosticsStore.getState().recordSnapshotReport(report);
        }
        return snapshot;
      }),
    getSessionSnapshot: (id, query = {}, opts) => {
      const params = new URLSearchParams();
      if (query.turns !== undefined) params.set("turns", String(query.turns));
      if (query.countEarlier === false) params.set("countEarlier", "false");
      if (query.before) params.set("before", query.before);
      if (query.item) params.set("item", query.item);
      const qs = params.size ? `?${params}` : "";
      return get(
        `/sessions/${enc(id)}/snapshot${qs}`,
        parseTranscriptSnapshot,
        opts?.signal ? { signal: opts.signal } : {},
      );
    },
    subscribe: (fromSeq, onMessage) => liveSocket.subscribe(fromSeq, onMessage),
    onConnectionChange: (listener) => liveSocket.onState(listener),
    clearConnectionId: () => liveSocket.clearConnectionId(),

    getSessionDetail: (id) => get(`/sessions/${enc(id)}`, (v) => SessionDetail.parse(v)),
    getSessions: (ids) => {
      const requestLifecycle = continuityLifecycle;
      const token = requestLifecycle.captureRequestToken();
      const responseGuard = captureConnectionResponseGuard();
      return get(`/sessions?${new URLSearchParams({ ids: ids.join(",") })}`, (v) => {
        const res = parseResilientSessionsFetch(v, ids);
        if (
          continuityLifecycle === requestLifecycle &&
          requestLifecycle.shouldAcceptResponse(token).accept &&
          isConnectionResponseGuardCurrent(responseGuard)
        ) {
          useSnapshotDiagnosticsStore
            .getState()
            .recordSessionsFetchReport(res.failedIds, res.resolvedIds, res.dropped === 0);
        }
        return res.items;
      });
    },
    listArchivedSessions: (projectId, { cursor, limit } = {}) => {
      const params = new URLSearchParams();
      if (cursor) params.set("cursor", cursor);
      if (limit) params.set("limit", String(limit));
      const qs = params.size ? `?${params}` : "";
      return get(`/projects/${enc(projectId)}/sessions/archived${qs}`, (v) =>
        ArchivedSessionsPage.parse(v),
      );
    },
    getToolOutput: (id, itemId) =>
      get(`/sessions/${enc(id)}/items/${enc(itemId)}/output`, (v) => ToolOutputResponse.parse(v)),
    async sendMessage(id, input, mode, opts) {
      const clientMessageId = resolveClientMessageId(opts?.clientMessageId);
      const body: SendMessageRequestInit = {
        input,
        whenBusy: whenBusy[mode],
        clientMessageId,
        ...(opts?.materialRef ? { materialRef: opts.materialRef } : {}),
        ...(opts?.clientMessageId ? { clientMessageId: opts.clientMessageId } : {}),
        ...(opts?.serviceTier !== undefined ? { serviceTier: opts.serviceTier } : {}),
      };
      recoverContinuityIfReauthenticated();
      const requestLifecycle = continuityLifecycle;
      const token = requestLifecycle.captureRequestToken();
      const registration = requestLifecycle.registerMutation(
        "send_message",
        clientMessageId,
        token,
      );
      if (!registration.accepted) {
        const status = registration.reason === "revoked" ? 401 : 409;
        throw new ApiRequestError(
          status,
          registration.reason,
          `Message send blocked: ${registration.reason}`,
        );
      }
      try {
        await post(`/sessions/${enc(id)}/messages`, body);
        requestLifecycle.settleMutation(
          "send_message",
          clientMessageId,
          token,
          registration.mutationKey,
        );
      } catch (err) {
        if (!(err instanceof ApiRequestError) || err.status === 0) {
          requestLifecycle.markMutationUnknown(registration.mutationKey);
        } else {
          requestLifecycle.releaseInFlightMutation(registration.mutationKey);
        }
        throw err;
      }
    },
    async interrupt(id) {
      await post(`/sessions/${enc(id)}/interrupt`);
    },
    restartResume: {
      isResumable: async (id) => {
        const { sessions } = await get("/sessions/resumable", (v) =>
          ResumableSessionsSchema.parse(v),
        );
        return sessions.some((session) => session.id === id);
      },
      resume: async (id) => {
        await post(`/sessions/${enc(id)}/resume-recovery`);
      },
    },
    cancelLimitResume: (id, body) =>
      post(`/sessions/${enc(id)}/limit-resume/cancel`, CancelLimitResumeRequest.parse(body), (v) =>
        LimitResumeMutationResponse.parse(v),
      ),
    changeLimitResume: (id, body) =>
      post(`/sessions/${enc(id)}/limit-resume/change`, ChangeLimitResumeRequest.parse(body), (v) =>
        LimitResumeMutationResponse.parse(v),
      ),
    stopSubagent(id, body) {
      const parsed = StopSubagentRequest.safeParse(body);
      if (
        !parsed.success ||
        parsed.data.controlId.trim() !== parsed.data.controlId ||
        parsed.data.itemId.trim().length === 0
      ) {
        return Promise.reject(
          new ApiRequestError(400, "invalid_request", "Invalid subagent stop target"),
        );
      }
      return post(`/sessions/${enc(id)}/subagents/stop`, parsed.data, (v) =>
        StopSubagentResponse.parse(v),
      );
    },
    compactSession: (id, body) =>
      post(`/sessions/${enc(id)}/compact`, body?.focus ? { focus: body.focus } : {}, (v) =>
        CompactSessionResponse.parse(v),
      ),
    async respond(id, requestId, response) {
      await post(`/sessions/${enc(id)}/respond`, { requestId, response });
    },
    // A 409 conflict is persisted by the server (`conflictId`) and listed by `listConflicts`.
    startSession: (input) => fetchStart(http, input),
    sessionPolicy: {
      evaluate: (input, callOpts) =>
        post(
          "/policy/evaluate",
          { ...input, surface: input.surface ?? "session" },
          (v) => ExecutionDecision.parse(v),
          callOpts,
        ),
      candidates: () =>
        get(
          "/settings",
          (v) =>
            z
              .object({
                providers: z.object({
                  allowlist: z.array(
                    z.object({ provider: z.string(), model: z.string(), account: z.string() }),
                  ),
                }),
              })
              .parse(v).providers.allowlist,
        ),
      installOriginRecovery: {
        inspect: (callOpts) =>
          get(
            "/settings/install-origin/recovery",
            (v) => InstallOriginRecoveryInspectionSchema.parse(v),
            callOpts?.signal ? { signal: callOpts.signal } : undefined,
          ),
        confirm: (input) =>
          post("/settings/install-origin/recovery", input, (v) =>
            InstallOriginRecoveryReportSchema.parse(v),
          ),
      },
    },
    starterIssues: {
      list: (projectId, opts = {}) => {
        const params = new URLSearchParams();
        if (opts.limit !== undefined) params.set("limit", String(opts.limit));
        const qs = params.size ? `?${params}` : "";
        return get(`/projects/${enc(projectId)}/starter-issues${qs}`, (v) =>
          StarterIssuesListResponse.parse(v),
        );
      },
      revalidate: (projectId, issueNumber, opts = {}) => {
        const params = new URLSearchParams();
        if (opts.repo) params.set("repo", opts.repo);
        if (opts.forSend !== undefined) params.set("forSend", opts.forSend ? "true" : "false");
        const qs = params.size ? `?${params}` : "";
        return get(`/projects/${enc(projectId)}/starter-issues/${issueNumber}${qs}`, (v) =>
          StarterIssueRevalidationResponse.parse(v),
        );
      },
    },
    projectMaterials: {
      list: (projectId, opts = {}, callOpts) => {
        const params = new URLSearchParams();
        if (opts.limit !== undefined) params.set("limit", String(opts.limit));
        if (opts.q !== undefined && opts.q.trim().length > 0) params.set("q", opts.q.trim());
        const qs = params.size ? `?${params}` : "";
        return get(
          `/projects/${enc(projectId)}/materials${qs}`,
          (v) => ProjectMaterialsListResponse.parse(v),
          callOpts?.signal ? { signal: callOpts.signal } : undefined,
        );
      },
      preview: (projectId, materialId, opts = {}) => {
        const params = new URLSearchParams();
        if (opts.forSend !== undefined) params.set("forSend", opts.forSend ? "true" : "false");
        const qs = params.size ? `?${params}` : "";
        return get(`/projects/${enc(projectId)}/materials/${enc(materialId)}${qs}`, (v) =>
          ProjectMaterialPreviewResponse.parse(v),
        );
      },
    },
    recall: {
      searchOwner: ({ q, projectId, role, includeArchived, cursor, limit }) => {
        const params = new URLSearchParams({ q, speaker: "owner" });
        if (projectId) params.set("projectId", projectId);
        if (role) params.set("role", role);
        if (includeArchived === false) params.set("includeArchived", "false");
        if (cursor) params.set("cursor", cursor);
        if (limit) params.set("limit", String(limit));
        return get(`/search/transcripts?${params}`, (v) => OwnerTranscriptSearchResponse.parse(v));
      },
      source: (sessionId, itemId) =>
        get(`/sessions/${enc(sessionId)}/items/${enc(itemId)}/source`, (v) =>
          OwnerItemSource.parse(v),
        ),
      listMemories: (opts = {}) => {
        const params = new URLSearchParams();
        if (opts.projectId) params.set("projectId", opts.projectId);
        if (opts.excludeMemoryIds?.length) {
          params.set("excludeMemoryIds", opts.excludeMemoryIds.join(","));
        }
        const qs = params.size ? `?${params}` : "";
        return get(`/recall/memories${qs}`, (v) => RecallMemoryListResponse.parse(v));
      },
      approveMemory: (body) =>
        post("/recall/memories", ApproveRecallMemoryRequest.parse(body), (v) =>
          ApproveRecallMemoryResponse.parse(v),
        ),
      revokeMemory: (memoryId) =>
        post(`/recall/memories/${enc(memoryId)}/revoke`, {}, (v) =>
          RevokeRecallMemoryResponse.parse(v),
        ),
    },
    async stopSession(id) {
      const response = await http.raw("POST", `/sessions/${enc(id)}/stop`);
      return response.status === 202 ? "pending" : undefined;
    },
    forkSession: (id, req) =>
      post(`/sessions/${enc(id)}/fork`, req ?? {}, (v) => ForkSessionResponse.parse(v)),
    previewFork: (id, req, opts) =>
      post(
        `/sessions/${enc(id)}/fork-preview`,
        req ?? {},
        (v) => ForkPreviewResponse.parse(v),
        opts?.signal ? { signal: opts.signal } : undefined,
      ),
    confirmFork: (id, req) =>
      post(`/sessions/${enc(id)}/fork-confirm`, req, (v) => ForkSessionResponse.parse(v)),
    handoffSession: (id, req) =>
      post(`/sessions/${enc(id)}/handoff`, req, (v) => HandoffSessionResponse.parse(v)),
    contextHandoffSession: (id, req) =>
      post(`/sessions/${enc(id)}/context-handoff`, req, (v) => ContextHandoffResponse.parse(v)),
    reviewSession: (id, req) =>
      post(`/sessions/${enc(id)}/review`, req, (v) => ReviewSessionResponse.parse(v)),
    startSideChat: (id, req) =>
      post(`/sessions/${enc(id)}/side-chat`, req ?? {}, (v) => StartSideChatResponse.parse(v)),
    promoteSession: (id, req) =>
      post(`/sessions/${enc(id)}/promote`, req, (v) => PromoteSessionResponse.parse(v)),
    exportSession: (id) =>
      get(`/sessions/${enc(id)}/export`, (v) => SessionTranscriptExport.parse(v)),
    queue: httpQueueApi(http),
    searchTranscripts: ({ q, projectId, role, includeArchived, cursor, limit }) => {
      const params = new URLSearchParams({ q });
      if (projectId) params.set("projectId", projectId);
      if (role) params.set("role", role);
      if (includeArchived === false) params.set("includeArchived", "false");
      if (cursor) params.set("cursor", cursor);
      if (limit) params.set("limit", String(limit));
      return get(`/search/transcripts?${params}`, (v) => TranscriptSearchResponse.parse(v));
    },

    ...httpSessionConflictApi(http),
    resolveInbox: (id, resolution) =>
      post(`/inbox/${enc(id)}/resolve`, resolution, (v) => InboxItem.parse(v)),
    retryInbox: (id) =>
      post(`/inbox/${enc(id)}/retry`, undefined, (v) => RetryInboxResponse.parse(v).item),
    dismissInbox: (ids) =>
      post("/inbox/dismiss", { ids }, (v) => {
        const { updated, skippedAfIds } = DismissInboxResponse.parse(v);
        return {
          dismissed: updated,
          ids: updated > 0 ? withoutSkipped(ids, skippedAfIds) : [],
          kept: skippedAfIds.length,
        };
      }),
    restoreInbox: (ids) =>
      post("/inbox/restore", { ids }, (v) => {
        const { updated, skippedAfIds } = RestoreInboxResponse.parse(v);
        return { restored: updated, ids: updated > 0 ? withoutSkipped(ids, skippedAfIds) : [] };
      }),

    createProject: (input) => post("/projects", input, (v) => CreateProjectResponse.parse(v)),
    createEmptyProject: async (input) => {
      const body: CreateEmptyProjectRequest = {
        name: input.name,
        ...(input.parentDir !== undefined ? { parentDir: input.parentDir } : {}),
        ...(input.projectMode !== undefined ? { projectMode: input.projectMode } : {}),
      };
      const res = await post("/projects/empty", body, CreateEmptyProjectResponse.parse);
      if ("code" in res) {
        throwIfAfResultFailed("project-add", res);
      }
      return res;
    },
    cloneProject: (input) => post("/projects/clone", input, (v) => CloneProjectResponse.parse(v)),
    updateProject: (id, patch) =>
      call("PATCH", `/projects/${enc(id)}`, patch, (v) => Project.parse(v)),
    executionBackends: ({ projectId, refresh } = {}) => {
      const params = new URLSearchParams();
      if (projectId) params.set("projectId", projectId);
      if (refresh) params.set("refresh", "true");
      return get(`/execution/backends?${params}`, (v) => ExecutionBackendsResponse.parse(v));
    },
    reorderProjects: (projectIds) =>
      call("PUT", "/projects/order", { projectIds }, (v) => ReorderProjectsResponse.parse(v)).then(
        (r) => r.projects,
      ),
    refreshProject: (id) =>
      post(`/projects/${enc(id)}/refresh`, {}, (v) => RefreshProjectResponse.parse(v)),
    disconnectGithub: (id) =>
      post(`/projects/${enc(id)}/disconnect-github`, {}, (v) => DisconnectGithubResponse.parse(v)),
    async archiveProject(id, opts) {
      await call(
        "DELETE",
        `/projects/${enc(id)}`,
        opts?.workTasks ? { workTasks: opts.workTasks } : undefined,
      );
    },
    getSessionWorkTasks: async (id) => {
      try {
        return await get(`/sessions/${enc(id)}/work-tasks`, (v) => WorkTasksViewSchema.parse(v));
      } catch (error) {
        if (
          error instanceof ApiRequestError &&
          ((error.status === 404 && error.code === "work_tasks_not_found") ||
            (error.status === 503 && error.code === "capability_unavailable"))
        ) {
          return null;
        }
        throw error;
      }
    },
    automations: httpAutomationsApi(http),
    factory: httpFactoryApi(http),

    updateSettings: (patch) => call("PATCH", "/settings", patch, (v) => Settings.parse(v)),
    getFeatureStatus: () =>
      get("/settings/feature-status", (v) => FeatureStatusResponseSchema.parse(v)),
    secrets: httpSecretsApi(http),
    network: httpNetworkApi(http),
    auth: httpAuthApi(origin),

    getSetupStatus: (o) => get(`/setup/status${o?.refresh ? "?refresh=1" : ""}`, parseSetupStatus),
    loginCommand: (tool) =>
      post(`/setup/login/${encodeURIComponent(tool)}`, {}, (raw) => {
        const login = parseLoginCommandResponse(raw);
        if (login.tool !== tool) {
          throw new Error(`Sign-in command is for "${login.tool}", not "${tool}"`);
        }
        if (!login.command.trim()) throw new Error(`"${tool}" has no sign-in command`);
        return login;
      }),
    refreshModels: (providerId) => {
      const requestLifecycle = continuityLifecycle;
      const token = requestLifecycle.captureRequestToken();
      const responseGuard = captureConnectionResponseGuard();
      const diagBefore = useSnapshotDiagnosticsStore.getState();
      const expectedSnapshotSeq = diagBefore.snapshotSeq;
      const expectedSnapshotRevision = diagBefore.snapshotRevision;
      return post(`/providers/${encodeURIComponent(providerId)}/refresh-models`, {}, (v) => {
        const parsed = parseResilientRefreshModels(v);
        if (
          parsed.response.status === "live" &&
          continuityLifecycle === requestLifecycle &&
          requestLifecycle.shouldAcceptResponse(token).accept &&
          isConnectionResponseGuardCurrent(responseGuard)
        ) {
          useSnapshotDiagnosticsStore
            .getState()
            .recordProviderRefreshReport(providerId, parsed.droppedInfo, parsed.unreadableModels, {
              expectedSnapshotSeq,
              expectedSnapshotRevision,
            });
        }
        return parsed.response;
      });
    },
    getProviderCliUpdate: (providerId) =>
      get(`/providers/${encodeURIComponent(providerId)}/update`, (v) =>
        ProviderCliUpdateStatus.parse(v),
      ),
    triggerProviderCliUpdate: (providerId) =>
      post(`/providers/${encodeURIComponent(providerId)}/update`, {}, (v) =>
        ProviderCliUpdateTriggerResponse.parse(v),
      ),
    getProviderHistory: (providerId) =>
      get(`/providers/${encodeURIComponent(providerId)}/history`, (v) =>
        ProviderHistoryResponse.parse(v),
      ),
    hideProviderHistory: (providerId) =>
      post(`/providers/${encodeURIComponent(providerId)}/history/hide`, { confirm: true }, (v) =>
        HideProviderHistoryResponse.parse(v),
      ),
    getClaudeSdkStatus: () => get("/setup/claude-sdk", parseClaudeSdkStatus),
    installClaudeSdk: () => post("/setup/claude-sdk/install", {}, parseClaudeSdkStatus),
    getUpdates: (o) =>
      get(`/updates${o?.refresh ? "?refresh=1" : ""}`, (v) => UpdateStatus.parse(v)),
    updates: httpUpdatesApi(http, origin),
    completionChecks: httpCompletionChecksApi(http),
    async completeSetup() {
      await post("/setup/complete", {}, parseSetupCompleteResponse);
    },
    listDirectory(path, o) {
      const params = new URLSearchParams();
      if (path) params.set("path", path);
      if (o?.showHidden) params.set("showHidden", "1");
      const qs = params.size ? `?${params}` : "";
      return get(`/fs/list${qs}`, (v) => FsListResponse.parse(v));
    },

    getDiff: (id, scope) =>
      post(`/sessions/${enc(id)}/diff`, scope, (v) => {
        const parsed = { ...DiffResult.parse(v), riskBriefing: parseRiskBriefing(v) };
        if (typeof v !== "object" || v === null || Array.isArray(v)) return parsed;
        const cp = parseCommentPolicyBoundary((v as Record<string, unknown>).commentPolicy);
        if (cp.status === "ok") return { ...parsed, commentPolicy: cp.report };
        if (cp.status === "error") return { ...parsed, commentPolicyError: cp.error };
        return parsed;
      }),
    restoreFiles: (id, req) =>
      post(`/sessions/${enc(id)}/restore`, req, (v) => RestoreFilesResponse.parse(v)),
    gitStatus: (id) => get(`/sessions/${enc(id)}/git/status`, (v) => GitStatusResponse.parse(v)),
    gitCommit: (id, req) =>
      post(`/sessions/${enc(id)}/git/commit`, req, (v) => GitCommitResponse.parse(v)),
    gitPush: (id, req) =>
      post(`/sessions/${enc(id)}/git/push`, req, (v) => GitPushResponse.parse(v)),
    listFiles: (id) => get(`/sessions/${enc(id)}/files`, parseFileList),
    readFile: (id, path) =>
      get(`/sessions/${enc(id)}/files/content?path=${enc(path)}`, (v) =>
        SessionFileContent.parse(v),
      ),
    searchMentions: (id, query, signal) =>
      mentionsFrom(`/sessions/${enc(id)}/files`, query, signal),
    listSlashCommands: (id, signal, provider) =>
      get(
        `/sessions/${enc(id)}/commands${provider ? `?provider=${enc(provider)}` : ""}`,
        (v) => SlashCommandList.parse(v),
        signal ? { signal } : {},
      ),
    searchProjectMentions: (id, query, signal) =>
      mentionsFrom(`/projects/${enc(id)}/files`, query, signal),
    listProjectSlashCommands: (id, provider, signal) =>
      get(
        `/projects/${enc(id)}/commands?provider=${enc(provider)}`,
        (v) => SlashCommandList.parse(v),
        signal ? { signal } : {},
      ),
    listGlobalSlashCommands: (provider, signal) =>
      get(
        `/commands${provider ? `?provider=${enc(provider)}` : ""}`,
        (v) => SlashCommandList.parse(v),
        signal ? { signal } : {},
      ),
    getProjectReviewOutcomes: (id, signal) =>
      get(
        `/projects/${enc(id)}/review-outcomes`,
        (v) => ProjectReviewOutcomes.parse(v),
        signal ? { signal } : {},
      ),
    listProjectChecks: (id) =>
      get(`/projects/${enc(id)}/checks`, (v) => ProjectChecksResponse.parse(v).checks),
    openTerminal: (o) => openTerminalSocket(wsBase, o),
    artifactUrl: (id) => `${origin}/api/artifacts/${enc(id)}`,
    remoteImageUrl: async (url) => {
      const grant = await post("/remote-image", { url }, (v) => RemoteImageGrant.parse(v));
      return `${origin}${remoteImagePath(grant.id)}`;
    },
    speechSummary: (text, signal) =>
      post(
        "/utility/speech-summary",
        { text },
        (v) => SpeechSummaryResponse.parse(v),
        signal ? { signal } : {},
      ),
    afOp: async (op, body) => {
      const res = await post(`/af/${enc(op)}`, body ?? {}, AfOperationResult.parse);
      const reportsPartial = [
        "abort",
        "abort-run",
        "resume",
        "hold",
        "hold-global",
        "reconcile",
        "close",
        "merge",
      ].includes(op);
      throwIfAfResultFailed(op, res, reportsPartial);
      if (op === "start") {
        const receipt = readStartReceipt(res);
        const card = (body as { card?: unknown } | null | undefined)?.card;
        if (
          !receipt?.success ||
          (receipt.data.origin.startsWith("desk:") &&
            receipt.data.origin !== `desk:${receipt.data.requested}`) ||
          (typeof card === "string" && receipt.data.origin !== `card:${card}`)
        ) {
          throw new Error("af start did not confirm the requested run");
        }
        return { ...res, ...receipt.data };
      }
      return res;
    },
    retryAfAttach: (input) =>
      post("/af/attach/retry", AfAttachRetryRequest.parse(input), AfAttachRetryResponse.parse),
    getHealth: () => get("/health", HealthResponse.parse),
    getHostStatus: () => get("/host/status", HostStatusResponse.parse),
    resumeHost: () => post("/host/resume", {}, HostResumeResponse.parse),
    incidents: httpIncidentsApi(http),
    qa: httpQaApi(http, origin),
    studios: httpStudiosApi(http),
    decisionMetrics: httpDecisionMetricsApi(http),
    botBackups: httpBotBackupsApi(http),
    selfImprovement: httpSelfImprovementApi(http),
    mobileAccess: httpMobileAccessApi(http),
    remoteWork: httpRemoteWorkApi(http),
    secretRequests: httpSecretRequestsApi(http),
    prFeedbackFix: httpPrFeedbackFixApi(http),
    turnTiming: httpTurnTimingApi(http),
    worktreeConflicts: httpWorktreeConflictsApi(http),
    diagnostics: httpDiagnosticsApi(
      http,
      origin,
      (signal) => probeTicketedRealtimeConnection(origin, signal),
      {
        onUnauthorized: opts.onUnauthorized,
        onAuthLoss: handleAuthLoss,
      },
    ),

    browser: httpBrowserApi(http, wsBase),
    agentConfig: httpAgentConfigApi(http),
    mcpMarketplace: httpMcpMarketplaceApi(http),
    images: httpImagesApi(http),
    voice: httpVoiceApi(http),
    orchestration: httpOrchestrationApi(http),
    github: httpGithubApi(http),
    ...httpAfCompositionsApi(http),

    listProviderBindings: () =>
      get("/bots/provider-bindings", (v) => ProviderBindingsListResponse.parse(v).bindings),
    upsertProviderBinding: (bindingId, body) =>
      call(
        "PUT",
        `/bots/provider-bindings/${enc(bindingId)}`,
        providerBindingRequestBody(bindingId, body),
        (v) => ProviderBindingSaveResponse.parse(v),
      ),
    previewProviderBinding: (bindingId, body) =>
      post(
        `/bots/provider-bindings/${enc(bindingId)}/preview`,
        providerBindingRequestBody(bindingId, body),
        (v) => AnswerChangesResponse.parse(v).answerChanges,
      ),
    previewBotBinding: (botId, body) =>
      post(
        `/bots/${enc(botId)}/binding/preview`,
        body,
        (v) => AnswerChangesResponse.parse(v).answerChanges,
      ),
    switchBotBinding: async (botId, body) => {
      await call("PUT", `/bots/${enc(botId)}/binding`, body, (v) => v);
    },
    listBotRouteSteps: (botId, routineKey): Promise<BotRouteStepRecord[]> => {
      const qs = routineKey ? `?${new URLSearchParams({ routineKey })}` : "";
      return get(
        `/bots/${enc(botId)}/route-steps${qs}`,
        (v) => BotRouteStepsResponse.parse(v).steps,
      );
    },
    setBotRouteSteps: (botId, body): Promise<BotRouteStepRecord[]> =>
      call(
        "PUT",
        `/bots/${enc(botId)}/route-steps`,
        body,
        (v) => BotRouteStepsResponse.parse(v).steps,
      ),
    providerAccounts: createHttpProviderAccountsApi(http),
  };
  return client;
}

/** `@` mention candidates: paths containing the query, shortest first. */
export function rankMentions(list: SessionFileList, query: string): MentionCandidate[] {
  const q = query.toLowerCase();
  return list.entries
    .filter((e) => e.path.toLowerCase().includes(q))
    .sort((a, b) => a.path.length - b.path.length)
    .slice(0, 8)
    .map((e) => ({ path: e.path, kind: e.kind }));
}

export type StartSessionErrorKind =
  | "headroom_changed"
  | "invalid_headroom_selection"
  | "account_selection_required";

export function classifyStartSessionError(error: unknown): StartSessionErrorKind | null {
  if (!(error instanceof ApiRequestError)) return null;
  if (error.status === 409 && error.code === "headroom_changed") return "headroom_changed";
  if (error.status === 400 && error.code === "invalid_headroom_selection") {
    return "invalid_headroom_selection";
  }
  if (error.status === 409 && error.code === "account_selection_required") {
    return "account_selection_required";
  }
  return null;
}

/** `POST /api/sessions` answers 409 for a conflict; that body is a result, not an error. */
async function fetchStart(http: Fetcher, input: unknown): Promise<StartSessionResponse> {
  const res = await http.raw("POST", "/sessions", {
    contentType: "application/json",
    body: JSON.stringify(input),
    acceptConflict: true,
  });
  const json: unknown = await res.json().catch(() => null);
  const parsed = StartSessionResponse.safeParse(json);
  if (parsed.success && (res.ok || parsed.data.status === "conflict")) return parsed.data;
  const record =
    json && typeof json === "object" && !Array.isArray(json)
      ? (json as {
          error?: string | { code?: string; message?: string };
          code?: string;
          message?: string;
        })
      : undefined;
  const errObj = record?.error;
  const errCode =
    (typeof errObj === "string" ? errObj : errObj?.code) ??
    (typeof record?.code === "string" ? record.code : undefined);
  const message =
    (typeof errObj === "object" && errObj !== null ? errObj.message : undefined) ??
    (typeof record?.message === "string" ? record.message : undefined) ??
    (typeof errObj === "string" ? errObj : undefined) ??
    `Couldn't start the session (${res.status})`;
  throw new ApiRequestError(
    res.status,
    errCode ?? (res.status === 404 ? "not_found" : "invalid_start_response"),
    message,
    capabilityDetails(json),
  );
}
