import {
  parseWorkTaskSkillEvidence,
  type Session,
  type WorkTaskSkillEvidence,
} from "@codeden/contracts";
import { z } from "zod";
import type { HostMode } from "@/generated/contracts";
import { serverOrigin } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

const WorkTaskOptionSchema = z.object({
  id: z.string(),
  title: z.string(),
});

const WorkTaskRequestSummarySchema = z.object({
  id: z.string(),
  type: z.string(),
  sessionId: z.string().nullable(),
  title: z.string(),
  options: z.array(WorkTaskOptionSchema),
  createdAt: z.string(),
});

const WorkTaskRequestDetailSchema = WorkTaskRequestSummarySchema.extend({
  content: z.record(z.string(), z.unknown()),
});

const WorkTaskResultSchema = z.object({
  type: z.string(),
  title: z.string(),
  content: z.record(z.string(), z.unknown()),
  choice: WorkTaskOptionSchema.nullable(),
});

const WorkTaskTodoSchema = z.object({
  done: z.number().int().nonnegative(),
  total: z.number().int().nonnegative(),
});

const WorkTaskWaitTargetSchema = z.object({
  ref: z.string(),
  title: z.string(),
});

const OptionalSkillEvidenceSchema = z
  .unknown()
  .optional()
  .transform((value) => parseWorkTaskSkillEvidence(value) ?? undefined);

const WorkTaskAttemptSchema = z.object({
  attempt: z.number().int().positive(),
  sessionId: z.string().nullable(),
  status: z.string(),
  reason: z.string().nullable(),
  startedAt: z.string().nullable(),
  endedAt: z.string().nullable(),
  skillEvidence: OptionalSkillEvidenceSchema,
});

const TeamChildrenCountsSchema = z.object({
  running: z.number().int().nonnegative(),
  waiting: z.number().int().nonnegative(),
  blocked: z.number().int().nonnegative(),
  done: z.number().int().nonnegative(),
  failed: z.number().int().nonnegative(),
  cancelled: z.number().int().nonnegative(),
  unconfirmed: z.number().int().nonnegative(),
});

const SessionTeamSummarySchema = z.object({
  state: z.string().min(1),
  stopReason: z.string().nullable().optional().default(null),
  usedTokens: z.number().int().nonnegative(),
  limitTokens: z.number().int().nonnegative(),
  usageComplete: z.boolean(),
});

const TeamChildItemSchema = z.object({
  id: z.string().min(1),
  parentId: z.string().nullable().optional().default(null),
  title: z.string().nullable().optional().default(null),
  role: z.string().nullable().optional().default(null),
  model: z.string().nullable().optional().default(null),
  status: z.string().min(1),
  waiting: z.string().nullable().optional().default(null),
  unconfirmed: z.boolean().optional().default(false),
  summary: z.string().nullable().optional().default(null),
  totalTokens: z.number().int().nonnegative().nullable().optional().default(null),
  startedAt: z.string().nullable().optional().default(null),
  endedAt: z.string().nullable().optional().default(null),
});

const WorkTaskItemSchema = z.object({
  id: z.string().min(1),
  ref: z.string(),
  batchId: z.string(),
  kind: z.string().nullable().optional(),
  title: z.string(),
  status: z.string().min(1),
  reason: z.string().nullable(),
  activity: z.string().nullable(),
  completion: z.string(),
  waitingFor: z.array(WorkTaskWaitTargetSchema),
  todo: WorkTaskTodoSchema.nullable(),
  provider: z.string().min(1),
  model: z.string().nullable(),
  effort: z.string().nullable(),
  attempt: z.number().int().positive(),
  sessionId: z.string().nullable(),
  runId: z.string().nullable(),
  changedFiles: z.number().int().nullable(),
  startedAt: z.string().nullable(),
  endedAt: z.string().nullable(),
  elapsedMs: z.number().int().nullable(),
  canPause: z.boolean(),
  canResume: z.boolean(),
  unblock: z.string().nullable().optional(),
  request: WorkTaskRequestSummarySchema.nullable(),
  skillEvidence: OptionalSkillEvidenceSchema,
  children: TeamChildrenCountsSchema.nullable().optional(),
  team: SessionTeamSummarySchema.nullable().optional(),
  unobserved: z.array(z.string()).optional(),
});

export const WorkTaskListResponseSchema = z.object({
  schema: z.literal("desk-work-tasks/1"),
  sessionId: z.string(),
  projectId: z.string(),
  revision: z.string(),
  pm: z.object({
    answerCount: z.number().int().nonnegative(),
    latestAnswerAt: z.string().nullable(),
    children: TeamChildrenCountsSchema.nullable().optional(),
    team: SessionTeamSummarySchema.nullable().optional(),
    unobserved: z.array(z.string()).optional(),
  }),
  tasks: z.array(WorkTaskItemSchema),
});

export const WorkTaskDetailResponseSchema = z.object({
  task: WorkTaskItemSchema,
  request: WorkTaskRequestDetailSchema.nullable(),
  result: WorkTaskResultSchema.nullable(),
  attempts: z.array(WorkTaskAttemptSchema).optional(),
  childItems: z.array(TeamChildItemSchema).optional(),
});

const WorkTaskMutationResponseSchema = z.object({
  task: WorkTaskItemSchema,
});

export type WorkTaskOption = z.infer<typeof WorkTaskOptionSchema>;
export type WorkTaskRequestDetail = z.infer<typeof WorkTaskRequestDetailSchema>;
export type WorkTaskResult = z.infer<typeof WorkTaskResultSchema>;
export type WorkTaskItem = z.infer<typeof WorkTaskItemSchema>;
export type WorkTaskListResponse = z.infer<typeof WorkTaskListResponseSchema>;
export type WorkTaskDetailResponse = z.infer<typeof WorkTaskDetailResponseSchema>;
export type WorkTaskMutationResponse = z.infer<typeof WorkTaskMutationResponseSchema>;
export type WorkTaskAttempt = z.infer<typeof WorkTaskAttemptSchema>;
export type TeamChildrenCounts = z.infer<typeof TeamChildrenCountsSchema>;
export type SessionTeamSummary = z.infer<typeof SessionTeamSummarySchema>;
export type TeamChildItem = z.infer<typeof TeamChildItemSchema>;

export const pmWorkTasksKeys = {
  all: (sessionId: string) => ["pm-work-tasks", sessionId] as const,
  list: (sessionId: string) => ["pm-work-tasks", sessionId, "list"] as const,
  detail: (sessionId: string, taskId: string) =>
    ["pm-work-tasks", sessionId, "detail", taskId] as const,
};

export function isWorkTaskSession(session: Pick<Session, "purpose"> | null | undefined): boolean {
  return session?.purpose === "work_task";
}

export function resolvePmWorkTasksParentId(
  session: Pick<Session, "id" | "role" | "projectId" | "purpose" | "parentSessionId"> | undefined,
): string | null {
  if (!session?.projectId) return null;
  if (session.role === "pm") return session.id;
  if (isWorkTaskSession(session) && session.parentSessionId) return session.parentSessionId;
  return null;
}

export type WorkTaskTone = "running" | "needs" | "done" | "failed" | "idle";
export type WorkTaskFilter = "all" | "needs_review" | "running";

export interface WorkTaskStatusMeta {
  readonly labelKo: string;
  readonly tone: WorkTaskTone;
}

const WORK_TASK_STATUS_META: Readonly<Record<string, WorkTaskStatusMeta>> = {
  not_started: { labelKo: "시작 전", tone: "idle" },
  waiting: { labelKo: "대기", tone: "idle" },
  running: { labelKo: "진행 중", tone: "running" },
  needs_review: { labelKo: "확인 필요", tone: "needs" },
  paused: { labelKo: "멈춤", tone: "idle" },
  done: { labelKo: "완료", tone: "done" },
  failed: { labelKo: "실패", tone: "failed" },
};

const BLOCKED_WORK_TASK_REASONS = ["worker_permission", "worker_not_attached"];

const KNOWN_WORK_TASK_REASONS = new Set([
  ...BLOCKED_WORK_TASK_REASONS,
  "plan_not_approved",
  "dependency",
  "slot",
  "host_hold",
  "result",
  "question",
  "send",
  "send_check",
  "no_result",
  "start_unknown",
  "run_needs_you",
  "run_blocked",
  "user",
  "estop",
  "server_restarted",
  "turn_interrupted",
  "turn_failed",
  "start_failed",
  "run_failed",
  "cancelled",
  "withdrawn",
  "provider_disabled",
  "unknown_provider",
  "unsupported_af_coding_provider",
  "provider_not_selected",
  "provider_mcp_unsupported",
]);

const UNKNOWN_WORK_TASK_META: WorkTaskStatusMeta = { labelKo: "확인 필요", tone: "needs" };
const BLOCKED_WORK_TASK_META: WorkTaskStatusMeta = { labelKo: "막힘", tone: "needs" };

export function workTaskStatusMeta(status: string, reason?: string | null): WorkTaskStatusMeta {
  if (!Object.hasOwn(WORK_TASK_STATUS_META, status)) return UNKNOWN_WORK_TASK_META;
  if (reason !== undefined && reason !== null && !KNOWN_WORK_TASK_REASONS.has(reason)) {
    return UNKNOWN_WORK_TASK_META;
  }
  if (reason && BLOCKED_WORK_TASK_REASONS.includes(reason)) return BLOCKED_WORK_TASK_META;
  return WORK_TASK_STATUS_META[status] ?? UNKNOWN_WORK_TASK_META;
}

export function matchesWorkTaskFilter(task: WorkTaskItem, filter: WorkTaskFilter): boolean {
  if (filter === "all") return true;
  const meta = workTaskStatusMeta(task.status, task.reason);
  if (filter === "needs_review") return meta.tone === "needs";
  return meta.tone === "running";
}

export function summarizeWorkTasks(tasks: readonly WorkTaskItem[]) {
  let activeCount = 0;
  let needsReviewCount = 0;
  let doneCount = 0;
  for (const task of tasks) {
    const meta = workTaskStatusMeta(task.status, task.reason);
    if (meta.tone === "needs") needsReviewCount += 1;
    else if (meta.tone === "running") activeCount += 1;
    else if (meta.tone === "done") doneCount += 1;
  }
  return { total: tasks.length, activeCount, needsReviewCount, doneCount };
}

export function formatWorkTaskElapsedKo(elapsedMs: number | null): string | null {
  if (elapsedMs === null || !Number.isFinite(elapsedMs) || elapsedMs < 0) return null;
  const totalSeconds = Math.floor(elapsedMs / 1000);
  if (totalSeconds < 60) return `${Math.max(1, totalSeconds)}초`;
  const totalMinutes = Math.floor(totalSeconds / 60);
  if (totalMinutes < 60) return `${totalMinutes}분`;
  const hours = Math.floor(totalMinutes / 60);
  const mins = totalMinutes % 60;
  return mins > 0 ? `${hours}시간 ${mins}분` : `${hours}시간`;
}

function currentConnectionScopePrefix(): string {
  const conn = useConnectionStore.getState();
  const host = conn.hostInstanceId ?? "default";
  const account = conn.draftScope?.accountScope ?? conn.accountScope ?? "default";
  return `${host}:${account}`;
}

const pmAnswerCountSeen = new Map<string, number>();

function pmAnswerSeenMemoryKey(pmSessionId: string): string {
  return `${currentConnectionScopePrefix()}:${pmSessionId}`;
}

function pmAnswerSeenStorageKey(pmSessionId: string): string {
  return `af:pm-answer-seen:${pmAnswerSeenMemoryKey(pmSessionId)}`;
}

export function readPmAnswerCountSeen(pmSessionId: string): number | null {
  const memKey = pmAnswerSeenMemoryKey(pmSessionId);
  const cached = pmAnswerCountSeen.get(memKey);
  if (cached !== undefined) return cached;
  try {
    const raw = globalThis.localStorage?.getItem(pmAnswerSeenStorageKey(pmSessionId));
    if (raw === null || raw === undefined) return null;
    const parsed = Number.parseInt(raw, 10);
    if (!Number.isFinite(parsed) || parsed < 0) return null;
    pmAnswerCountSeen.set(memKey, parsed);
    return parsed;
  } catch {
    return null;
  }
}

export function recordPmAnswerCountSeen(pmSessionId: string, answerCount: number): void {
  const safeCount = Math.max(0, Math.floor(answerCount));
  const memKey = pmAnswerSeenMemoryKey(pmSessionId);
  pmAnswerCountSeen.set(memKey, safeCount);
  try {
    globalThis.localStorage?.setItem(pmAnswerSeenStorageKey(pmSessionId), String(safeCount));
  } catch {
    return;
  }
}

export interface PmConversationScrollSnapshot {
  readonly scrollTop: number;
  readonly atEnd: boolean;
}

const pmConversationScrolls = new Map<string, PmConversationScrollSnapshot>();

function pmScrollMemoryKey(sessionId: string, threadId: string): string {
  return `${currentConnectionScopePrefix()}:${getComposerDraftAuthEpoch()}:${sessionId}:${threadId}`;
}

export function readPmConversationScroll(
  sessionId: string,
  threadId: string,
): PmConversationScrollSnapshot | null {
  return pmConversationScrolls.get(pmScrollMemoryKey(sessionId, threadId)) ?? null;
}

export function writePmConversationScroll(
  sessionId: string,
  threadId: string,
  snapshot: PmConversationScrollSnapshot,
): void {
  pmConversationScrolls.set(pmScrollMemoryKey(sessionId, threadId), {
    scrollTop: Math.max(0, snapshot.scrollTop),
    atEnd: snapshot.atEnd,
  });
}

export function clearPmWorkTasksClientState(): void {
  pmAnswerCountSeen.clear();
  pmConversationScrolls.clear();
}

export type WorkTaskWriteBlockReason =
  | "capability_disabled"
  | "missing_parent"
  | "parent_not_pm"
  | "project_mismatch"
  | "pm_mismatch"
  | "loading"
  | "lookup_error"
  | "prior_attempt"
  | "session_archived"
  | "project_archived"
  | "view_only"
  | "offline"
  | "host_locked";

export interface WorkTaskSessionAccess {
  readonly verifiedTask: WorkTaskItem | null;
  readonly isPriorAttempt: boolean;
  readonly canSend: boolean;
  readonly canMutate: boolean;
  readonly blockReason: WorkTaskWriteBlockReason | null;
  readonly readOnlyNotice: string | null;
  readonly inlineBlockMessage: string | null;
}

export function resolveWorkTaskSessionAccess(input: {
  readonly session: Pick<
    Session,
    "id" | "projectId" | "purpose" | "parentSessionId" | "archivedAt"
  >;
  readonly parentSession?: Pick<Session, "id" | "role" | "projectId"> | undefined;
  readonly capabilityAvailable: boolean;
  readonly listStatus: "idle" | "loading" | "error" | "success";
  readonly listData?: WorkTaskListResponse | undefined;
  readonly viewOnly: boolean;
  readonly offline: boolean;
  readonly hostMode: HostMode;
  readonly draftsLocked: boolean;
  readonly projectArchived: boolean;
}): WorkTaskSessionAccess {
  if (!input.capabilityAvailable) {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "capability_disabled",
      readOnlyNotice: "작업 세션 기능이 꺼져 있거나 현재 서버에서 지원하지 않아요.",
      inlineBlockMessage: "작업 세션 기능이 꺼져 있어요.",
    };
  }
  if (!input.session.parentSessionId || !input.session.projectId) {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "missing_parent",
      readOnlyNotice: "연결된 PM 대화를 확인할 수 없어 읽기 전용으로 열렸어요.",
      inlineBlockMessage: "연결된 PM 대화를 확인할 수 없어요.",
    };
  }
  if (input.parentSession && input.parentSession.role !== "pm") {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "parent_not_pm",
      readOnlyNotice: "상위 대화가 PM 세션이 아니어서 읽기 전용으로 열렸어요.",
      inlineBlockMessage: "상위 대화가 PM 세션이 아니에요.",
    };
  }
  if (input.parentSession && input.parentSession.projectId !== input.session.projectId) {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "project_mismatch",
      readOnlyNotice: "프로젝트가 일치하지 않아 메시지를 보낼 수 없어요.",
      inlineBlockMessage: "프로젝트가 일치하지 않아요.",
    };
  }
  if (input.listStatus === "idle" || input.listStatus === "loading") {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "loading",
      readOnlyNotice: null,
      inlineBlockMessage: "작업 상태를 확인하는 중이에요. 잠시 후 다시 보내 주세요.",
    };
  }
  if (input.listStatus === "error" || !input.listData) {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "lookup_error",
      readOnlyNotice: null,
      inlineBlockMessage: "작업 목록을 확인하지 못해 전송을 막았어요. 다시 불러온 뒤 보내 주세요.",
    };
  }
  if (input.listData.sessionId !== input.session.parentSessionId) {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "pm_mismatch",
      readOnlyNotice: "다른 PM 대화의 작업 목록이라 메시지를 보낼 수 없어요.",
      inlineBlockMessage: "다른 PM 대화의 작업이에요.",
    };
  }
  if (input.listData.projectId !== input.session.projectId) {
    return {
      verifiedTask: null,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "project_mismatch",
      readOnlyNotice: "다른 프로젝트의 작업 목록이라 메시지를 보낼 수 없어요.",
      inlineBlockMessage: "다른 프로젝트의 작업이에요.",
    };
  }
  const matched = input.listData.tasks.find((task) => task.sessionId === input.session.id) ?? null;
  if (!matched) {
    return {
      verifiedTask: null,
      isPriorAttempt: true,
      canSend: false,
      canMutate: false,
      blockReason: "prior_attempt",
      readOnlyNotice:
        "지난 시도의 대화는 읽기만 할 수 있어요. 새 말, 답, 멈춤, 이어 가기는 최신 시도에서 해 주세요.",
      inlineBlockMessage: "지난 시도의 대화는 읽기만 할 수 있어요.",
    };
  }
  if (input.session.archivedAt) {
    return {
      verifiedTask: matched,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "session_archived",
      readOnlyNotice: null,
      inlineBlockMessage: "보관된 대화에서는 보낼 수 없어요.",
    };
  }
  if (input.projectArchived) {
    return {
      verifiedTask: matched,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "project_archived",
      readOnlyNotice: null,
      inlineBlockMessage: "보관된 프로젝트에서는 보낼 수 없어요.",
    };
  }
  if (input.offline) {
    return {
      verifiedTask: matched,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "offline",
      readOnlyNotice: null,
      inlineBlockMessage: "오프라인 상태에서는 전송할 수 없어요.",
    };
  }
  if (input.viewOnly) {
    return {
      verifiedTask: matched,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "view_only",
      readOnlyNotice: null,
      inlineBlockMessage: "보기만 권한에서는 전송할 수 없어요.",
    };
  }
  if (input.hostMode !== "normal" || input.draftsLocked) {
    return {
      verifiedTask: matched,
      isPriorAttempt: false,
      canSend: false,
      canMutate: false,
      blockReason: "host_locked",
      readOnlyNotice: null,
      inlineBlockMessage: "지금 호스트 상태에서는 전송할 수 없어요.",
    };
  }
  return {
    verifiedTask: matched,
    isPriorAttempt: false,
    canSend: true,
    canMutate: true,
    blockReason: null,
    readOnlyNotice: null,
    inlineBlockMessage: null,
  };
}

export interface WorkTaskChoiceOptionContent {
  readonly id: string;
  readonly title: string;
  readonly format: "markdown" | "html" | "svg";
  readonly content: string;
}

export interface WorkTaskSendContent {
  readonly connectorId: string;
  readonly kind: string;
  readonly accountLabel: string;
  readonly recipients: readonly string[];
  readonly subject: string | null;
  readonly body: string;
  readonly threadId: string | null;
}

export type WorkTaskDecisionModel =
  | {
      readonly kind: "result_choice";
      readonly title: string;
      readonly summary: string | null;
      readonly options: readonly WorkTaskChoiceOptionContent[];
    }
  | {
      readonly kind: "result_approval";
      readonly title: string;
      readonly summary: string | null;
      readonly format: "markdown" | "html" | "svg";
      readonly content: string;
    }
  | {
      readonly kind: "question";
      readonly title: string;
      readonly context: string | null;
      readonly options: readonly WorkTaskOption[];
    }
  | {
      readonly kind: "send";
      readonly title: string;
      readonly send: WorkTaskSendContent;
    }
  | {
      readonly kind: "send_check";
      readonly title: string;
      readonly send: WorkTaskSendContent;
      readonly options: readonly WorkTaskOption[];
    };

function nonEmptyString(value: unknown): string | null {
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : null;
}

function normalizeFormat(value: unknown): "markdown" | "html" | "svg" {
  if (value === "html" || value === "svg") return value;
  return "markdown";
}

function parseSendContent(content: Record<string, unknown>): WorkTaskSendContent {
  const recipients = Array.isArray(content.recipients)
    ? content.recipients.filter((entry): entry is string => typeof entry === "string")
    : [];
  return {
    connectorId: typeof content.connectorId === "string" ? content.connectorId : "",
    kind: typeof content.kind === "string" ? content.kind : "",
    accountLabel: typeof content.accountLabel === "string" ? content.accountLabel : "",
    recipients,
    subject: nonEmptyString(content.subject),
    body: typeof content.body === "string" ? content.body : "",
    threadId: nonEmptyString(content.threadId),
  };
}

export function extractWorkTaskDecisionModel(
  task: Pick<WorkTaskItem, "completion">,
  request: WorkTaskRequestDetail,
): WorkTaskDecisionModel | null {
  const content = request.content;
  if (request.type === "send") {
    return {
      kind: "send",
      title: request.title,
      send: parseSendContent(content),
    };
  }
  if (request.type === "send_check") {
    return {
      kind: "send_check",
      title: request.title,
      send: parseSendContent(content),
      options:
        request.options.length > 0
          ? request.options
          : [
              { id: "sent", title: "보내졌어요" },
              { id: "not_sent", title: "보내지지 않았어요" },
            ],
    };
  }
  if (request.type === "question") {
    return {
      kind: "question",
      title: request.title,
      context: nonEmptyString(content.context),
      options: request.options,
    };
  }
  if (request.type === "result") {
    if (task.completion === "human_choice") {
      const contentOptions = Array.isArray(content.options) ? content.options : [];
      const optionById = new Map<string, Record<string, unknown>>();
      for (const entry of contentOptions) {
        if (entry && typeof entry === "object" && "id" in entry && typeof entry.id === "string") {
          optionById.set(entry.id, entry as Record<string, unknown>);
        }
      }
      const options: WorkTaskChoiceOptionContent[] = request.options.map((opt) => {
        const raw = optionById.get(opt.id);
        return {
          id: opt.id,
          title: opt.title,
          format: normalizeFormat(raw?.format),
          content: typeof raw?.content === "string" ? raw.content : "",
        };
      });
      return {
        kind: "result_choice",
        title: request.title,
        summary: nonEmptyString(content.summary),
        options,
      };
    }
    return {
      kind: "result_approval",
      title: request.title,
      summary: nonEmptyString(content.summary),
      format: normalizeFormat(content.format),
      content: typeof content.content === "string" ? content.content : "",
    };
  }
  return null;
}

class PmWorkTaskError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = "PmWorkTaskError";
    this.status = status;
    this.code = code;
  }
}

async function requestWorkTaskJson<T>(
  path: string,
  schema: z.ZodType<T>,
  opts: { method?: "GET" | "POST"; signal?: AbortSignal } = {},
): Promise<T> {
  const method = opts.method ?? "GET";
  if (method === "POST" && isClientDisconnected()) {
    throw createOfflineApiError("ko");
  }
  const guard = captureConnectionResponseGuard();
  const response = await fetch(`${serverOrigin}/api${path}`, {
    method,
    credentials: "include",
    cache: "no-store",
    redirect: "error",
    signal: opts.signal,
  });
  const payload = await response.json().catch(() => null);
  opts.signal?.throwIfAborted();
  if (!isConnectionResponseGuardCurrent(guard)) {
    const { hostInstanceId } = useConnectionStore.getState();
    if (
      method === "GET" &&
      response.ok &&
      guard.hostInstanceId === null &&
      hostInstanceId &&
      isConnectionResponseGuardCurrent({ ...guard, hostInstanceId })
    ) {
      return requestWorkTaskJson(path, schema, opts);
    }
    throw new DOMException("Connection changed while reading work tasks", "AbortError");
  }
  if (!response.ok) {
    const errObj =
      payload && typeof payload === "object" && "error" in payload
        ? (payload.error as { code?: string; message?: string } | null)
        : null;
    const code =
      typeof errObj?.code === "string" && errObj.code.length > 0
        ? errObj.code
        : `http_${response.status}`;
    const message =
      typeof errObj?.message === "string" && errObj.message.length > 0 ? errObj.message : code;
    throw new PmWorkTaskError(response.status, code, message);
  }
  return schema.parse(payload);
}

export function fetchPmWorkTasks(
  sessionId: string,
  signal?: AbortSignal,
): Promise<WorkTaskListResponse> {
  return requestWorkTaskJson(
    `/sessions/${encodeURIComponent(sessionId)}/work-tasks`,
    WorkTaskListResponseSchema,
    { signal },
  );
}

export function fetchPmWorkTaskDetail(
  sessionId: string,
  taskId: string,
  signal?: AbortSignal,
): Promise<WorkTaskDetailResponse> {
  return requestWorkTaskJson(
    `/sessions/${encodeURIComponent(sessionId)}/work-tasks/${encodeURIComponent(taskId)}`,
    WorkTaskDetailResponseSchema,
    { signal },
  );
}

export function pausePmWorkTask(
  sessionId: string,
  taskId: string,
): Promise<WorkTaskMutationResponse> {
  return requestWorkTaskJson(
    `/sessions/${encodeURIComponent(sessionId)}/work-tasks/${encodeURIComponent(taskId)}/pause`,
    WorkTaskMutationResponseSchema,
    { method: "POST" },
  );
}

export function resumePmWorkTask(
  sessionId: string,
  taskId: string,
): Promise<WorkTaskMutationResponse> {
  return requestWorkTaskJson(
    `/sessions/${encodeURIComponent(sessionId)}/work-tasks/${encodeURIComponent(taskId)}/resume`,
    WorkTaskMutationResponseSchema,
    { method: "POST" },
  );
}

export function workTaskReadErrorMessageKo(error: unknown): string {
  if (error instanceof PmWorkTaskError) {
    if (error.status === 404) return "이 작업 세션을 찾지 못했어요.";
    if (error.status === 503) return "작업 세션 기능이 꺼져 있어요.";
  }
  return "작업 정보를 불러오지 못했어요. 다시 시도해 주세요.";
}

export function workTaskErrorMessageKo(error: unknown): string {
  if (error instanceof ApiRequestError && error.code === "offline") {
    return error.message;
  }
  if (error instanceof PmWorkTaskError) {
    if (error.status === 403) return "보기만 권한에서는 작업 상태를 바꿀 수 없어요.";
    if (error.status === 404) return "이 작업 세션을 찾지 못했어요.";
    if (error.code === "task_already_done") return "이미 끝난 작업이에요.";
    if (error.code === "work_task_not_running") return "지금 바꿀 수 있는 상태가 아니에요.";
    if (error.code === "work_task_still_running") return "이전 실행이 아직 끝나지 않았어요.";
    if (error.code === "estop_active") return "비상 정지 중에는 작업을 이어 갈 수 없어요.";
    if (error.code === "work_session_archived")
      return "보관된 작업 대화는 보관을 풀어야 이어 갈 수 있어요.";
    if (error.code === "project_archived") return "보관된 프로젝트의 작업은 이어 갈 수 없어요.";
    if (error.code === "provider_mcp_unsupported")
      return "이 프로바이더는 결과 제출 도구를 지원하지 않아 이어 갈 수 없어요.";
    if (error.code === "work_task_not_resumable")
      return "지금 상태에서는 작업을 이어 갈 수 없어요.";
    if (error.code === "session_read_only") return "지난 시도의 대화는 읽기만 할 수 있어요.";
    if (error.status === 503) return "작업 세션 기능이 꺼져 있어요.";
  }
  return "작업 상태를 바꾸지 못했어요. 다시 시도해 주세요.";
}

export function workTaskRespondErrorMessageKo(error: unknown): string {
  if (error instanceof ApiRequestError) {
    if (error.code === "offline") return error.message;
    if (error.status === 403 || error.code === "owner_required") {
      return "보기만 권한에서는 답하거나 승인할 수 없어요.";
    }
    if (error.code === "request_already_settled") return "이미 처리된 요청이에요.";
    if (error.code === "estop_active") return "비상 정지 중에는 발송을 승인할 수 없어요.";
    if (error.code === "session_read_only") return "지난 시도의 대화는 읽기만 할 수 있어요.";
    if (error.code === "project_forbidden" || error.status === 404) {
      return "이 작업 요청을 찾지 못했어요.";
    }
    if (error.status === 503) return "작업 세션 기능이 꺼져 있어요.";
  }
  return "요청을 처리하지 못했어요. 다시 시도해 주세요.";
}

export function resolveScopedSkillEvidence(input: {
  readonly evidence: WorkTaskSkillEvidence | undefined;
  readonly expectedAttempt: number;
  readonly expectedSessionId: string | null;
  readonly completion: string;
  readonly scopeMatches: boolean;
  readonly connectionStale: boolean;
}): WorkTaskSkillEvidence | null {
  if (
    !input.evidence ||
    !input.scopeMatches ||
    input.connectionStale ||
    input.completion === "checks" ||
    !input.expectedSessionId ||
    input.evidence.attempt !== input.expectedAttempt
  ) {
    return null;
  }
  return input.evidence;
}

export function formatRequestContentSummary(content: Record<string, unknown>): string | null {
  const summary = content.summary;
  if (typeof summary === "string" && summary.trim().length > 0) return summary.trim();
  const context = content.context;
  if (typeof context === "string" && context.trim().length > 0) return context.trim();
  const body = content.body;
  if (typeof body === "string" && body.trim().length > 0) return body.trim();
  const raw = content.content;
  if (typeof raw === "string" && raw.trim().length > 0) return raw.trim();
  return null;
}

const TEAM_STATE_META: Readonly<Record<string, WorkTaskStatusMeta>> = {
  running: { labelKo: "팀 진행 중", tone: "running" },
  stopping: { labelKo: "팀 멈추는 중", tone: "needs" },
  stopped: { labelKo: "팀 멈춤", tone: "idle" },
  finished: { labelKo: "팀 완료", tone: "done" },
};

const TEAM_STOP_REASON_LABELS: Readonly<Record<string, string>> = {
  user: "사용자가 멈춤",
  estop: "비상 정지",
  budget: "사용량 상한 도달",
  timeout: "시간 상한 도달",
  server_restarted: "서버 재시작으로 중단",
  denied: "승인 거절",
};

export function teamStateMeta(state: string): WorkTaskStatusMeta {
  return Object.hasOwn(TEAM_STATE_META, state)
    ? (TEAM_STATE_META[state] ?? { labelKo: "확인할 수 없음", tone: "needs" })
    : { labelKo: "확인할 수 없음", tone: "needs" };
}

export function teamStopReasonLabelKo(reason: string | null | undefined): string | null {
  if (!reason) return null;
  return Object.hasOwn(TEAM_STOP_REASON_LABELS, reason)
    ? (TEAM_STOP_REASON_LABELS[reason] ?? "확인할 수 없음")
    : "확인할 수 없음";
}

export function isTeamLimitStopped(team: SessionTeamSummary | null | undefined): boolean {
  return Boolean(
    team &&
      team.state === "stopped" &&
      (team.stopReason === "budget" || team.stopReason === "timeout"),
  );
}

export function formatTeamTokensKo(team: SessionTeamSummary): string {
  const used = team.usedTokens.toLocaleString("ko-KR");
  const limit = team.limitTokens.toLocaleString("ko-KR");
  return team.usageComplete ? `${used} / ${limit} 토큰` : `약 ${used} / ${limit} 토큰 (미확정)`;
}

export function hasUnobservedField(
  unobserved: readonly string[] | undefined,
  field: "todo" | "children" | "changedFiles",
): boolean {
  return Boolean(unobserved?.includes(field));
}

export function summarizeTeamChildrenParts(
  children: TeamChildrenCounts | null | undefined,
  unobserved?: readonly string[],
): string[] {
  if (hasUnobservedField(unobserved, "children")) {
    return ["확인할 수 없음"];
  }
  if (!children) return [];
  const entries: readonly [string, number][] = [
    ["진행", children.running],
    ["대기", children.waiting],
    ["한도 막힘", children.blocked],
    ["완료", children.done],
    ["실패", children.failed],
    ["취소", children.cancelled],
    ["확인할 수 없음", children.unconfirmed],
  ];
  return entries.filter(([, count]) => count > 0).map(([label, count]) => `${label} ${count}`);
}

export function hasVisibleTeamState(
  target:
    | {
        readonly team?: SessionTeamSummary | null;
        readonly children?: TeamChildrenCounts | null;
        readonly unobserved?: readonly string[];
      }
    | null
    | undefined,
): boolean {
  if (!target) return false;
  if (target.team) return true;
  if (hasUnobservedField(target.unobserved, "children")) return true;
  return summarizeTeamChildrenParts(target.children, target.unobserved).length > 0;
}

export function teamMemberStatusMeta(
  member: Pick<TeamChildItem, "status" | "waiting" | "unconfirmed">,
): WorkTaskStatusMeta {
  if (member.unconfirmed) {
    return { labelKo: "확인할 수 없음", tone: "needs" };
  }
  if (member.status === "in_progress") {
    if (member.waiting === "approval") return { labelKo: "승인 대기", tone: "needs" };
    if (member.waiting === "usage_limit") return { labelKo: "한도 대기", tone: "needs" };
    if (member.waiting === "turn") return { labelKo: "차례 대기", tone: "needs" };
    return { labelKo: "진행 중", tone: "running" };
  }
  if (member.status === "completed") return { labelKo: "완료", tone: "done" };
  if (member.status === "failed") return { labelKo: "실패", tone: "failed" };
  if (member.status === "cancelled") return { labelKo: "취소됨", tone: "idle" };
  return { labelKo: "확인할 수 없음", tone: "needs" };
}
