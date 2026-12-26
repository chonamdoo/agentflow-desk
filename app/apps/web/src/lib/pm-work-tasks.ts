import type { Session } from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";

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

const WorkTaskAttemptSchema = z.object({
  attempt: z.number().int().positive(),
  sessionId: z.string().nullable(),
  status: z.string(),
  reason: z.string().nullable(),
  startedAt: z.string().nullable(),
  endedAt: z.string().nullable(),
});

const WorkTaskItemSchema = z.object({
  id: z.string().min(1),
  ref: z.string(),
  batchId: z.string(),
  kind: z.string(),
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
  request: WorkTaskRequestSummarySchema.nullable(),
});

export const WorkTaskListResponseSchema = z.object({
  schema: z.literal("desk-work-tasks/1"),
  sessionId: z.string(),
  projectId: z.string(),
  revision: z.string(),
  pm: z.object({
    answerCount: z.number().int().nonnegative(),
    latestAnswerAt: z.string().nullable(),
  }),
  tasks: z.array(WorkTaskItemSchema),
});

export const WorkTaskDetailResponseSchema = z.object({
  task: WorkTaskItemSchema,
  request: WorkTaskRequestDetailSchema.nullable(),
  result: WorkTaskResultSchema.nullable(),
  attempts: z.array(WorkTaskAttemptSchema).optional(),
});

const WorkTaskMutationResponseSchema = z.object({
  task: WorkTaskItemSchema,
});

export type WorkTaskItem = z.infer<typeof WorkTaskItemSchema>;
export type WorkTaskListResponse = z.infer<typeof WorkTaskListResponseSchema>;
export type WorkTaskDetailResponse = z.infer<typeof WorkTaskDetailResponseSchema>;
export type WorkTaskMutationResponse = z.infer<typeof WorkTaskMutationResponseSchema>;
export type WorkTaskAttempt = z.infer<typeof WorkTaskAttemptSchema>;

export const pmWorkTasksKeys = {
  all: (sessionId: string) => ["pm-work-tasks", sessionId] as const,
  list: (sessionId: string) => ["pm-work-tasks", sessionId, "list"] as const,
  detail: (sessionId: string, taskId: string) =>
    ["pm-work-tasks", sessionId, "detail", taskId] as const,
};

export function isWorkTaskSession(session: Pick<Session, "purpose"> | null | undefined): boolean {
  return session?.purpose === "work_task";
}

export type WorkTaskTone = "running" | "needs" | "done" | "failed" | "idle";

export interface WorkTaskStatusMeta {
  readonly labelKo: string;
  readonly tone: WorkTaskTone;
}

const WORK_TASK_STATUS_META: Readonly<Record<string, WorkTaskStatusMeta>> = {
  not_started: { labelKo: "시작 전", tone: "idle" },
  waiting: { labelKo: "기다리는 중", tone: "idle" },
  queued: { labelKo: "대기 중", tone: "idle" },
  running: { labelKo: "하는 중", tone: "running" },
  needs_review: { labelKo: "확인 필요", tone: "needs" },
  paused: { labelKo: "잠시 멈춤", tone: "idle" },
  done: { labelKo: "완료", tone: "done" },
  failed: { labelKo: "실패", tone: "failed" },
  cancelled: { labelKo: "취소됨", tone: "idle" },
  stopped: { labelKo: "멈춤", tone: "idle" },
};

export function workTaskStatusMeta(status: string): WorkTaskStatusMeta {
  return WORK_TASK_STATUS_META[status] ?? { labelKo: "상태 확인 필요", tone: "idle" };
}

export function summarizeWorkTasks(tasks: readonly WorkTaskItem[]) {
  let activeCount = 0;
  let needsReviewCount = 0;
  let doneCount = 0;
  for (const task of tasks) {
    if (task.status === "needs_review") needsReviewCount += 1;
    else if (task.status === "running") activeCount += 1;
    else if (task.status === "done") doneCount += 1;
  }
  return { total: tasks.length, activeCount, needsReviewCount, doneCount };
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
  const response = await fetch(`${serverOrigin}/api${path}`, {
    method: opts.method ?? "GET",
    credentials: "include",
    cache: "no-store",
    redirect: "error",
    signal: opts.signal,
  });
  const payload = await response.json().catch(() => null);
  opts.signal?.throwIfAborted();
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

export function workTaskErrorMessageKo(error: unknown): string {
  if (error instanceof PmWorkTaskError) {
    if (error.status === 403) return "보기만 권한에서는 작업 상태를 바꿀 수 없어요.";
    if (error.status === 404) return "이 작업 세션을 찾지 못했어요.";
    if (error.code === "task_already_done") return "이미 끝난 작업이에요.";
    if (error.code === "work_task_not_running") return "지금 바꿀 수 있는 상태가 아니에요.";
    if (error.code === "work_task_still_running") return "이전 실행이 아직 끝나지 않았어요.";
    if (error.status === 503) return "작업 세션 기능이 꺼져 있어요.";
  }
  return "작업 상태를 바꾸지 못했어요. 다시 시도해 주세요.";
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
