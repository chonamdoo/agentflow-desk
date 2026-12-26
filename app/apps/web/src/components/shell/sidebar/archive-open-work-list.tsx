import {
  extractWorkTasksNotStoppedCount,
  isUnfinishedWorkTask,
  type WorkTaskSummary,
} from "@codeden/contracts";
import { ApiRequestError, type CodeDenClient } from "@/lib/api";

export interface OpenWorkTaskItem extends WorkTaskSummary {
  readonly parentSessionId: string;
  readonly parentArchived: boolean;
}

export function isWorkTasksNotStoppedError(error: unknown):
  | {
      readonly matched: true;
      readonly openCount: number | null;
    }
  | {
      readonly matched: false;
    } {
  if (!(error instanceof ApiRequestError)) return { matched: false };
  if (error.status !== 409 || error.code !== "work_tasks_not_stopped") {
    return { matched: false };
  }
  return {
    matched: true,
    openCount: extractWorkTasksNotStoppedCount(error.conflictBody),
  };
}

export async function fetchOpenWorkTasksForSession(
  client: CodeDenClient,
  sessionId: string,
  parentArchived = false,
): Promise<OpenWorkTaskItem[]> {
  const view = await client.getSessionWorkTasks(sessionId);
  if (!view) return [];
  return view.tasks.filter(isUnfinishedWorkTask).map((task) => ({
    ...task,
    parentSessionId: sessionId,
    parentArchived: task.parentArchived ?? parentArchived,
  }));
}

export function ArchiveOpenWorkList({
  tasks,
  notStoppedCount,
  testId,
}: {
  readonly tasks: readonly OpenWorkTaskItem[];
  readonly notStoppedCount: number | null;
  readonly testId: string;
}) {
  return (
    <div data-testid={testId} className="space-y-2 text-xs">
      {notStoppedCount !== null && (
        <p role="alert" data-testid={`${testId}-error`} className="font-medium text-destructive">
          {notStoppedCount > 0
            ? `멈추지 못한 작업이 ${notStoppedCount}개 남았습니다. 다시 시도하거나 취소하세요.`
            : "멈추지 못한 작업이 남아 있습니다. 다시 시도하거나 취소하세요."}
        </p>
      )}
      {tasks.length > 0 && (
        <ul className="max-h-40 space-y-1.5 overflow-y-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-2">
          {tasks.map((task) => (
            <li
              key={`${task.parentSessionId}:${task.id}`}
              data-testid={`open-work-task-${task.id}`}
              className="flex flex-wrap items-center justify-between gap-2 text-foreground"
            >
              <span className="min-w-0 flex-1 truncate font-medium">{task.title}</span>
              <span className="flex shrink-0 items-center gap-1.5">
                {task.parentArchived && (
                  <span
                    data-testid={`open-work-task-parent-archived-${task.id}`}
                    className="rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--s1)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground"
                  >
                    보관한 대화의 작업
                  </span>
                )}
                <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                  {task.status}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
