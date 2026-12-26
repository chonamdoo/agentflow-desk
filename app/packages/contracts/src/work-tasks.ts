import { z } from "zod";

export const WORK_TASKS_SCHEMA = "desk-work-tasks/1" as const;

export const WorkTaskSummarySchema = z.looseObject({
  id: z.string().min(1),
  title: z.string().min(1),
  status: z.string().min(1),
  reason: z.string().nullable().optional(),
  sessionId: z.string().nullable().optional(),
  runId: z.string().nullable().optional(),
  canPause: z.boolean().optional(),
  canResume: z.boolean().optional(),
  parentArchived: z.boolean().optional(),
});
export type WorkTaskSummary = z.infer<typeof WorkTaskSummarySchema>;

export const WorkTasksViewSchema = z.looseObject({
  schema: z.literal(WORK_TASKS_SCHEMA),
  sessionId: z.string().min(1),
  projectId: z.string().min(1),
  revision: z.string().min(1),
  tasks: z.array(WorkTaskSummarySchema),
});
export type WorkTasksView = z.infer<typeof WorkTasksViewSchema>;

const FINISHED_WORK_TASK_STATUSES = new Set([
  "done",
  "not_started",
  "completed",
  "cancelled",
  "canceled",
  "rejected",
  "withdrawn",
]);

const OVER_WORK_TASK_REASONS = new Set(["withdrawn", "start_failed", "run_failed", "cancelled"]);

export function isUnfinishedWorkTask(task: Pick<WorkTaskSummary, "status" | "reason">): boolean {
  const status = task.status.trim().toLowerCase();
  if (FINISHED_WORK_TASK_STATUSES.has(status)) return false;
  const reason = task.reason?.trim().toLowerCase();
  if (reason && OVER_WORK_TASK_REASONS.has(reason)) return false;
  return true;
}

export function extractWorkTasksNotStoppedCount(conflictBody: unknown): number | null {
  if (typeof conflictBody !== "object" || conflictBody === null) return null;
  if (!("openCount" in conflictBody)) return null;
  const value = conflictBody.openCount;
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : null;
}
