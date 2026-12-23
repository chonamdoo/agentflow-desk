import {
  ArchiveSessionResponse,
  ConflictRecord,
  GithubConnection,
  GithubIssueDetails,
  GithubIssuesResponse,
  GithubPrDetails,
  GithubPrDiff,
  GithubPrsResponse,
  GithubSyncStatus,
  MergePrResponse,
  Notice,
  Overview,
  PlannedWorkflow,
  ProjectStatus,
  ProposedSwarmBatches,
  RemoveSessionWorktreeRequest,
  RemoveSessionWorktreeResponse,
  ResolveConflictResponse,
  RoleMessageResponse,
  RoleSessionResponse,
  Session,
  SessionGithubResponse,
  StartFreshRoleResponse,
  SwarmBatchDecision,
  WorktreeRemovalTarget,
} from "@codeden/contracts";
import { z } from "zod";
import { resolveHomeProjectChoiceSurface } from "../home-project-choice";
import type { CodeDenClient } from "./client";
import type {
  ConfirmHomeProjectRequestInput,
  GithubApi,
  HomeProjectCandidate,
  HomeProjectChoiceSurface,
  HomeProjectRequestInput,
  HomeProjectRequestResult,
  OrchestrationApi,
  OrchestrationRole,
  SwarmBatchRetrySliceOutcome,
} from "./feature-apis";
import type { Fetcher } from "./http";
import { qs } from "./http-features";

export type {
  ConfirmHomeProjectRequestInput,
  HomeProjectAmbiguousResult,
  HomeProjectCandidate,
  HomeProjectChoiceSurface,
  HomeProjectDeliveredResult,
  HomeProjectRequestInput,
  HomeProjectRequestResult,
} from "./feature-apis";

const enc = encodeURIComponent;

const SwarmBatchSliceStatusSchema = z.enum([
  "proposed",
  "running",
  "done",
  "merged",
  "failed",
  "withdrawn",
  "cancelled",
  "unknown",
]);

const SwarmBatchStateSchema = z.enum([
  "proposed",
  "active",
  "partial_failure",
  "conflict",
  "completed",
  "rejected",
]);

const SwarmBatchSliceDetailSchema = z.object({
  ref: z.string(),
  composition: PlannedWorkflow.nullable().optional(),
  sliceId: z.string(),
  attemptCount: z.number().int().nonnegative(),
  state: z.string(),
  status: SwarmBatchSliceStatusSchema,
  task: z.string().min(1).optional(),
  ownedPaths: z.array(z.string()),
  acceptanceCommand: z.string(),
  provider: z.string(),
  model: z.string(),
  observedModel: z.string().nullable().optional(),
  modelObservationStatus: z.string().optional(),
  effort: z
    .string()
    .nullable()
    .optional()
    .transform((v) => v ?? null),
  afRunId: z
    .string()
    .nullable()
    .optional()
    .transform((v) => v ?? null),
  boardProvider: z.string().nullable().optional(),
  boardCardState: z.string().nullable().optional(),
  boardDesired: z.string().nullable().optional(),
  completedAt: z.string().nullable().optional(),
  declaredOwnedPaths: z.array(z.string()).optional(),
  actualChangedPaths: z.array(z.string()).optional(),
  scopeMatchesApproved: z.boolean().optional(),
  scopeDrift: z.array(z.unknown()).optional(),
  includedInIntegration: z.boolean().optional(),
  retryable: z.boolean(),
});

const SwarmBatchDetailSchema = z.object({
  batchId: z.string(),
  planSha: z.string(),
  state: SwarmBatchStateSchema,
  baseOid: z.string(),
  boardAvailable: z.boolean().optional(),
  approvedAt: z.string().nullable().optional(),
  consumedAt: z.string().nullable().optional(),
  createdAt: z.string().optional(),
  updatedAt: z.string().optional(),
  slices: z.array(SwarmBatchSliceDetailSchema),
  scope: z
    .object({
      conflicts: z.array(z.unknown()),
      scopeDrift: z.array(z.unknown()),
      completionWithheld: z.boolean(),
      degraded: z.string().nullable(),
    })
    .optional(),
  integration: z
    .object({
      ready: z.boolean(),
      completionWithheld: z.boolean(),
      includedSliceIds: z.array(z.string()),
      excludedCancelledSliceIds: z.array(z.string()),
      runningSliceIds: z.array(z.string()),
      failedSliceIds: z.array(z.string()),
      unknownSliceIds: z.array(z.string()),
    })
    .optional(),
});

const SwarmBatchListResponseSchema = z.object({
  batches: z.array(SwarmBatchDetailSchema),
});

const SwarmBatchRevisionSchema = z.object({ batchId: z.string(), planSha: z.string().min(1) });

const SwarmBatchRetrySliceOutcomeSchema = z.object({
  sliceId: z.string(),
  state: z.string(),
  afRunId: z
    .string()
    .nullable()
    .optional()
    .transform((v) => v ?? null),
  requestId: z.string().optional(),
});

const SwarmBatchRetryResponseSchema = z.object({
  slices: z
    .array(SwarmBatchRetrySliceOutcomeSchema.nullable())
    .transform((items) =>
      items.filter((item): item is SwarmBatchRetrySliceOutcome => item !== null),
    ),
  retried: z.array(SwarmBatchRetrySliceOutcomeSchema),
  preserved: z.array(SwarmBatchRetrySliceOutcomeSchema),
  unknown: z.array(SwarmBatchRetrySliceOutcomeSchema),
  excludedCancelled: z.array(SwarmBatchRetrySliceOutcomeSchema),
  dispatchError: z.object({ code: z.string(), message: z.string() }).optional(),
});

const rolePath = (role: OrchestrationRole, projectId: string | null) =>
  role === "orchestrator"
    ? "/orchestration/orchestrator"
    : `/orchestration/projects/${enc(projectId ?? "")}/pm`;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function nonEmptyString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function parseHomeProjectCandidate(raw: unknown): HomeProjectCandidate {
  if (!isRecord(raw)) {
    throw new Error("Invalid home project candidate payload");
  }
  const projectId = nonEmptyString(raw.projectId);
  const projectName = nonEmptyString(raw.projectName) ?? nonEmptyString(raw.name);
  const targetEpoch = nonEmptyString(raw.targetEpoch);
  if (!projectId || !projectName || !targetEpoch) {
    throw new Error("Home project candidate requires projectId, name, and targetEpoch");
  }
  return { projectId, projectName, targetEpoch };
}

function parseHomeProjectRequestResult(raw: unknown): HomeProjectRequestResult {
  if (!isRecord(raw)) {
    throw new Error("Invalid home project request response");
  }
  const kind = nonEmptyString(raw.kind);
  if (kind === "ambiguous_project_target") {
    const bindingId = nonEmptyString(raw.bindingId);
    if (!bindingId || !Array.isArray(raw.candidates)) {
      throw new Error("Ambiguous home project response requires bindingId and candidates");
    }
    const candidates = raw.candidates.map(parseHomeProjectCandidate);
    const hasA2Ui = Object.hasOwn(raw, "a2ui") && raw.a2ui !== undefined;
    let a2ui: HomeProjectChoiceSurface | undefined;
    if (hasA2Ui) {
      const resolved = resolveHomeProjectChoiceSurface(raw.a2ui, candidates);
      if (!resolved) {
        throw new Error("Invalid home project choice surface payload");
      }
      a2ui = resolved.surface;
    }
    return {
      kind: "ambiguous_project_target",
      bindingId,
      homeMessageId: typeof raw.homeMessageId === "string" ? raw.homeMessageId : "",
      reason: nonEmptyString(raw.reason) ?? "no_match",
      candidates,
      wakes: typeof raw.wakes === "number" ? raw.wakes : 0,
      ...(a2ui ? { a2ui } : {}),
    };
  }
  if (kind === "delivered" || kind === "direct_routed" || kind === null) {
    const projectId = nonEmptyString(raw.projectId);
    const sessionId = nonEmptyString(raw.sessionId);
    if (!projectId || !sessionId) {
      throw new Error("Delivered home project response requires projectId and sessionId");
    }
    return {
      kind: "delivered",
      bindingId: typeof raw.bindingId === "string" ? raw.bindingId : "",
      homeMessageId: typeof raw.homeMessageId === "string" ? raw.homeMessageId : "",
      projectId,
      sessionId,
      wake: isRecord(raw.wake) ? raw.wake : undefined,
      turn: isRecord(raw.turn) ? raw.turn : undefined,
    };
  }
  throw new Error(`Unexpected home project request response kind: ${kind}`);
}

export function sendHomeProjectRequest(
  http: Fetcher,
  req: HomeProjectRequestInput,
): Promise<HomeProjectRequestResult> {
  const content = req.content.trim();
  if (!content) {
    return Promise.reject(new Error("Message content is required"));
  }
  const targetProjectId = req.targetProjectId?.trim() || undefined;
  const projectName = req.projectName?.trim() || undefined;
  if (!targetProjectId && !projectName) {
    return Promise.reject(new Error("targetProjectId or projectName is required"));
  }
  const body: Record<string, unknown> = { content };
  if (targetProjectId) body.targetProjectId = targetProjectId;
  if (projectName) body.projectName = projectName;
  const targetEpoch = req.targetEpoch?.trim();
  if (targetEpoch) body.targetEpoch = targetEpoch;
  const homeMessageId = req.homeMessageId?.trim();
  if (homeMessageId) body.homeMessageId = homeMessageId;
  const requestId = req.requestId?.trim();
  if (requestId) body.requestId = requestId;
  if (req.whenBusy) body.whenBusy = req.whenBusy;
  if (req.materialRef) body.materialRef = req.materialRef;
  return http.post("/orchestration/home/project-request", body, parseHomeProjectRequestResult);
}

export function confirmHomeProjectRequest(
  http: Fetcher,
  bindingId: string,
  req: ConfirmHomeProjectRequestInput,
): Promise<HomeProjectRequestResult> {
  const cleanBindingId = bindingId.trim();
  if (
    !cleanBindingId ||
    cleanBindingId.includes("/") ||
    cleanBindingId.includes("\\") ||
    cleanBindingId.includes("..")
  ) {
    return Promise.reject(new Error("Invalid bindingId"));
  }
  const targetProjectId = req.targetProjectId.trim();
  const targetEpoch = req.targetEpoch.trim();
  const content = req.content.trim();
  if (!content) {
    return Promise.reject(new Error("Message content is required"));
  }
  if (!targetProjectId || !targetEpoch) {
    return Promise.reject(new Error("targetProjectId and targetEpoch are required"));
  }
  const body: Record<string, unknown> = { content, targetProjectId, targetEpoch };
  return http.post(
    `/orchestration/home/project-request/${enc(cleanBindingId)}/confirm`,
    body,
    parseHomeProjectRequestResult,
  );
}

/** `/api/orchestration/*`: role sessions, messages, digests and notices (§8). */
export function httpOrchestrationApi(http: Fetcher): OrchestrationApi {
  const { get, post } = http;
  return {
    proposedBatches: (projectId) =>
      get(`/projects/${enc(projectId)}/swarm/batches`, (v) => ProposedSwarmBatches.parse(v)),
    listBatches: (projectId, opts = {}) =>
      get(
        `/projects/${enc(projectId)}/swarm/batches${qs({ state: opts.state ?? "all", limit: opts.limit })}`,
        (v) => SwarmBatchListResponseSchema.parse(v),
      ),
    inspectBatch: (projectId, batchId) =>
      get(`/projects/${enc(projectId)}/swarm/batches/${enc(batchId)}`, (v) =>
        SwarmBatchDetailSchema.parse(v),
      ),
    decideBatch: (projectId, batchId, planSha, decision, shown) =>
      post(
        `/projects/${enc(projectId)}/swarm/batches/${enc(batchId)}/${decision}`,
        { planSha, ...shown },
        (v) => SwarmBatchDecision.parse(v),
      ),
    reviseBatch: (projectId, batchId, planSha, slices) =>
      http.call(
        "PATCH",
        `/projects/${enc(projectId)}/swarm/batches/${enc(batchId)}`,
        { planSha, slices },
        (v) => SwarmBatchRevisionSchema.parse(v),
      ),
    retryBatch: (projectId, batchId, planSha, sliceRefs) => {
      const cleanedRefs = sliceRefs.map((ref) => ref.trim());
      if (cleanedRefs.length === 0 || cleanedRefs.some((ref) => ref.length === 0)) {
        return Promise.reject(new Error("sliceRefs must list at least one non-empty slice ref"));
      }
      return post(
        `/projects/${enc(projectId)}/swarm/batches/${enc(batchId)}/retry`,
        { planSha, sliceRefs: cleanedRefs },
        (v) => SwarmBatchRetryResponseSchema.parse(v),
      );
    },
    ensure: (role, projectId) =>
      post(rolePath(role, projectId), {}, (v) => RoleSessionResponse.parse(v).session),
    send: (role, projectId, input, whenBusy = "queue") =>
      post(`${rolePath(role, projectId)}/messages`, { input, whenBusy }, (v) =>
        RoleMessageResponse.parse(v),
      ),
    sendHomeProjectRequest: (req) => sendHomeProjectRequest(http, req),
    confirmHomeProjectRequest: (bindingId, req) => confirmHomeProjectRequest(http, bindingId, req),
    startFresh: (role, projectId, sessionId) =>
      post(`${rolePath(role, projectId)}/start-fresh`, { sessionId }, (v) =>
        StartFreshRoleResponse.parse(v),
      ),
    projectStatus: (id) =>
      get(`/orchestration/projects/${enc(id)}/status`, (v) => ProjectStatus.parse(v)),
    overview: () => get("/orchestration/overview", (v) => Overview.parse(v)),
    notices: (q = {}) => get(`/orchestration/notices${qs(q)}`, (v) => Notice.array().parse(v)),
  };
}

/** `/api/github/connection`, `/api/projects/:id/github/*`, `/api/prs/:id` (§9). */
export function httpGithubApi(http: Fetcher): GithubApi {
  const { get, post } = http;
  const project = (id: string) => `/projects/${enc(id)}/github`;
  return {
    connection: () => get("/github/connection", (v) => GithubConnection.parse(v)),
    issues: (id, state = "open") =>
      get(`${project(id)}/issues${qs({ state })}`, (v) => GithubIssuesResponse.parse(v)),
    prs: (id, state = "open") =>
      get(`${project(id)}/prs${qs({ state })}`, (v) => GithubPrsResponse.parse(v)),
    issue: (id, number) =>
      get(`${project(id)}/issues/${number}`, (v) => GithubIssueDetails.parse(v)),
    sync: (id) => post(`${project(id)}/sync`, {}, (v) => GithubSyncStatus.parse(v)),
    pr: (prId) => get(`/prs/${enc(prId)}`, (v) => GithubPrDetails.parse(v)),
    prDiff: (prId) => get(`/prs/${enc(prId)}/diff`, (v) => GithubPrDiff.parse(v)),
    merge: (prId, req = {}) =>
      post(`/prs/${enc(prId)}/merge`, req, (v) => MergePrResponse.parse(v)),
    session: (id) => get(`/sessions/${enc(id)}/github`, (v) => SessionGithubResponse.parse(v)),
  };
}

type SessionAndConflictApi = Pick<
  CodeDenClient,
  | "updateSession"
  | "setSessionAccount"
  | "archiveSession"
  | "unarchiveSession"
  | "getSessionWorktreeRemoval"
  | "removeSessionWorktree"
  | "listConflicts"
  | "resolveConflict"
>;

const UnarchiveSessionResponse = z.union([
  Session,
  z.object({ session: Session }).transform((value) => value.session),
]);

const ConflictListResponse = z.union([
  ConflictRecord.array(),
  z.object({ conflicts: ConflictRecord.array() }).transform((value) => value.conflicts),
]);

/** `PATCH /api/sessions/:id` and `/api/conflicts` (§8.4). */
export function httpSessionConflictApi(http: Fetcher): SessionAndConflictApi {
  return {
    updateSession: (id, patch) =>
      http.call("PATCH", `/sessions/${enc(id)}`, patch, (v) => Session.parse(v)),
    setSessionAccount: async (id, accountId, opts) => {
      const path = `/sessions/${enc(id)}`;
      const body: Record<string, unknown> = { accountId };
      if (opts?.expectedVersion !== undefined) body.expectedVersion = opts.expectedVersion;
      if (opts?.startNewSession !== undefined) body.startNewSession = opts.startNewSession;
      const result = await http.post(`${path}/switch-account`, body, (v) =>
        z
          .object({
            session: Session,
            turn: z.null(),
            preservedSourceSessionId: z.string().nullable().optional(),
          })
          .parse(v),
      );
      const matchesSession = result.session.id === id || result.preservedSourceSessionId === id;
      if (!matchesSession || result.session.accountId !== accountId) {
        throw new Error("저장된 세션과 계정을 다시 확인해 주세요.");
      }
      return result.session;
    },
    archiveSession: (id, opts) =>
      http.post(`/sessions/${enc(id)}/archive`, opts ?? {}, (v) => ArchiveSessionResponse.parse(v)),
    unarchiveSession: (id) =>
      http.post(`/sessions/${enc(id)}/unarchive`, {}, (v) => UnarchiveSessionResponse.parse(v)),
    getSessionWorktreeRemoval: (id) =>
      http.get(`/sessions/${enc(id)}/worktree-removal`, (v) => WorktreeRemovalTarget.parse(v)),
    removeSessionWorktree: (id, request) =>
      http.post(
        `/sessions/${enc(id)}/worktree-removal`,
        RemoveSessionWorktreeRequest.parse(request),
        (v) => RemoveSessionWorktreeResponse.parse(v),
      ),
    listConflicts: (q = {}) => http.get(`/conflicts${qs(q)}`, (v) => ConflictListResponse.parse(v)),
    resolveConflict: (id, request) =>
      http.post(`/conflicts/${enc(id)}/resolve`, request, (v) => ResolveConflictResponse.parse(v)),
  };
}
