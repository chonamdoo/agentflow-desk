import { z } from "zod";

export const WORK_TASKS_SCHEMA = "desk-work-tasks/1";
export const WORK_TASKS_CAPABILITY = "sessions.pm_work_tasks";
export const WORK_TASK_PURPOSE = "work_task";
export const WORK_TASKS_NOT_STOPPED_CODE = "work_tasks_not_stopped";
export const WORK_TASK_DONE_CODE = "task_already_done";

export const WorkTaskStatus = z.enum([
  "not_started",
  "waiting",
  "running",
  "needs_review",
  "paused",
  "failed",
  "done",
]);
export type WorkTaskStatus = z.infer<typeof WorkTaskStatus>;

export const WorkTaskRequest = z.object({
  id: z.string(),
  type: z.string(),
  sessionId: z.string(),
  title: z.string().nullish(),
  options: z.array(z.object({ id: z.string(), title: z.string().nullish() })).default([]),
  createdAt: z.string().nullish(),
});
export type WorkTaskRequest = z.infer<typeof WorkTaskRequest>;

const KNOWN_REASONS: Record<WorkTaskStatus, readonly string[]> = {
  not_started: ["plan_not_approved"],
  waiting: ["dependency", "slot", "host_hold"],
  running: [],
  needs_review: [
    "result",
    "question",
    "send",
    "send_check",
    "no_result",
    "start_unknown",
    "run_needs_you",
    "run_blocked",
  ],
  paused: ["user", "estop", "server_restarted", "turn_interrupted"],
  failed: ["turn_failed", "start_failed", "run_failed", "cancelled", "withdrawn"],
  done: [],
};

const WorkTaskFields = z.object({
  id: z.string(),
  ref: z.string(),
  batchId: z.string(),
  kind: z.string().nullish(),
  title: z.string(),
  status: WorkTaskStatus.catch("needs_review"),
  reason: z.string().nullish(),
  activity: z.string().nullish(),
  completion: z.string().nullish(),
  waitingFor: z.array(z.object({ ref: z.string(), title: z.string().nullish() })).default([]),
  todo: z.object({ done: z.number(), total: z.number() }).nullish(),
  provider: z.string().nullish(),
  model: z.string().nullish(),
  effort: z.string().nullish(),
  attempt: z.number().nullish(),
  sessionId: z.string().nullish(),
  parentSessionId: z.string().nullish(),
  parentArchived: z.boolean().nullish(),
  runId: z.string().nullish(),
  changedFiles: z.number().nullish(),
  startedAt: z.string().nullish(),
  endedAt: z.string().nullish(),
  elapsedMs: z.number().nullish(),
  canPause: z.boolean().default(false),
  canResume: z.boolean().default(false),
  request: WorkTaskRequest.nullish(),
});

export const WorkTask = WorkTaskFields.transform((task) =>
  !task.reason || KNOWN_REASONS[task.status].includes(task.reason)
    ? task
    : { ...task, status: "needs_review" as WorkTaskStatus },
);
export type WorkTask = z.infer<typeof WorkTask>;

export const WorkTaskBoard = z.object({
  schema: z.literal(WORK_TASKS_SCHEMA),
  sessionId: z.string(),
  projectId: z.string(),
  revision: z.string(),
  pm: z.object({
    answerCount: z.number().int().nonnegative(),
    latestAnswerAt: z.string().nullish(),
  }),
  tasks: z.array(WorkTask),
});
export type WorkTaskBoard = z.infer<typeof WorkTaskBoard>;

export const WorkTaskResult = z.looseObject({
  summary: z.string().nullish(),
  format: z.string().nullish(),
  content: z.string().nullish(),
  options: z
    .array(
      z.looseObject({
        id: z.string().nullish(),
        title: z.string().nullish(),
        content: z.string().nullish(),
        format: z.string().nullish(),
      }),
    )
    .nullish(),
});
export type WorkTaskResult = z.infer<typeof WorkTaskResult>;

export const WorkTaskSend = z.looseObject({
  accountLabel: z.string().nullish(),
  recipients: z.array(z.string()).nullish(),
  subject: z.string().nullish(),
  body: z.string().nullish(),
});
export type WorkTaskSend = z.infer<typeof WorkTaskSend>;

export const WorkTaskQuestion = z.looseObject({ context: z.string().nullish() });
export type WorkTaskQuestion = z.infer<typeof WorkTaskQuestion>;

export const WorkTaskDetail = z.object({
  task: WorkTask,
  request: WorkTaskRequest.extend({ content: z.unknown() }).nullish(),
  result: z.unknown(),
});
export type WorkTaskDetail = z.infer<typeof WorkTaskDetail>;

export const WorkTasksNotStoppedBody = z.looseObject({ openCount: z.number().int().positive() });
export type WorkTasksNotStoppedBody = z.infer<typeof WorkTasksNotStoppedBody>;

export const WorkTaskResponse = z.object({ task: WorkTask });
export type WorkTaskResponse = z.infer<typeof WorkTaskResponse>;

export const WorkTasksUpdatedMessage = z.object({
  type: z.literal("work_tasks"),
  action: z.string(),
  projectId: z.string(),
  sessionId: z.string(),
  revision: z.string(),
  at: z.string().nullish(),
});
export type WorkTasksUpdatedMessage = z.infer<typeof WorkTasksUpdatedMessage>;

export const isWorkTaskSession = (session: {
  purpose: string;
  parentSessionId?: string | null;
}): boolean => session.purpose === WORK_TASK_PURPOSE && Boolean(session.parentSessionId);
