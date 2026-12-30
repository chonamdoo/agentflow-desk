import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, Pause, Play } from "lucide-react";
import { useState } from "react";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { Button } from "@/components/ui/button";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  fetchPmWorkTaskDetail,
  fetchPmWorkTasks,
  formatRequestContentSummary,
  pausePmWorkTask,
  pmWorkTasksKeys,
  recordPmAnswerCountSeen,
  resumePmWorkTask,
  summarizeWorkTasks,
  type WorkTaskItem,
  type WorkTaskTone,
  workTaskErrorMessageKo,
  workTaskReadErrorMessageKo,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import { useSession } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

function statusToneClass(tone: WorkTaskTone): string {
  if (tone === "needs") {
    return "border-[var(--needs,var(--status-waiting))]/40 bg-[var(--needs,var(--status-waiting))]/10 text-[var(--needs,var(--status-waiting))]";
  }
  if (tone === "running") {
    return "border-[var(--running,var(--status-running))]/40 bg-[var(--running,var(--status-running))]/10 text-[var(--running,var(--status-running))]";
  }
  if (tone === "done") {
    return "border-[var(--done,var(--status-done))]/40 bg-[var(--done,var(--status-done))]/10 text-[var(--done,var(--status-done))]";
  }
  if (tone === "failed") {
    return "border-[var(--failed,var(--status-failed))]/40 bg-[var(--failed,var(--status-failed))]/10 text-[var(--failed,var(--status-failed))]";
  }
  return "border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--fg2,var(--muted-foreground))]";
}

function WorkTaskDetailBody({ sessionId, taskId }: { sessionId: string; taskId: string }) {
  const detailQuery = useQuery({
    queryKey: pmWorkTasksKeys.detail(sessionId, taskId),
    queryFn: ({ signal }) => fetchPmWorkTaskDetail(sessionId, taskId, signal),
    retry: false,
  });

  if (detailQuery.isLoading) {
    return (
      <p className="text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]">
        자세히 불러오는 중이에요…
      </p>
    );
  }
  if (detailQuery.isError || !detailQuery.data) {
    return (
      <p
        role="alert"
        className="text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
      >
        {workTaskReadErrorMessageKo(detailQuery.error)}
      </p>
    );
  }

  const { request, result, attempts } = detailQuery.data;
  const requestSummary = request ? formatRequestContentSummary(request.content) : null;
  const resultSummary = result ? formatRequestContentSummary(result.content) : null;

  return (
    <div
      data-testid={`pm-work-task-detail-${taskId}`}
      className="space-y-2 rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] p-2.5 text-[length:var(--t-2xs)] text-[var(--fg2,var(--muted-foreground))]"
    >
      {request ? (
        <div className="space-y-0.5">
          <p className="font-medium text-[var(--fg,var(--foreground))]">{request.title}</p>
          {requestSummary ? <p className="break-words">{requestSummary}</p> : null}
        </div>
      ) : null}
      {result ? (
        <div className="space-y-0.5">
          <p className="font-medium text-[var(--fg,var(--foreground))]">
            {result.choice ? `고른 항목: ${result.choice.title}` : result.title}
          </p>
          {resultSummary ? <p className="break-words">{resultSummary}</p> : null}
        </div>
      ) : null}
      {attempts && attempts.length > 0 ? (
        <div data-testid={`pm-work-task-attempts-${taskId}`} className="space-y-1">
          <p className="font-medium text-[var(--fg,var(--foreground))]">지난 시도</p>
          <ul className="space-y-1">
            {attempts.map((attempt) => {
              const meta = workTaskStatusMeta(attempt.status, attempt.reason);
              return (
                <li
                  key={`${attempt.attempt}-${attempt.sessionId ?? "none"}`}
                  className="flex flex-wrap items-center justify-between gap-2"
                >
                  <span className="tabular-nums">
                    {attempt.attempt}번째 · {meta.labelKo}
                  </span>
                  {attempt.sessionId ? (
                    <Link
                      to="/sessions/$sessionId"
                      params={{ sessionId: attempt.sessionId }}
                      className="text-[var(--fg,var(--foreground))] underline underline-offset-2"
                    >
                      대화 보기
                    </Link>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}
      {!request && !result && (!attempts || attempts.length === 0) ? (
        <p>아직 표시할 상세 정보가 없어요.</p>
      ) : null}
    </div>
  );
}

function WorkTaskRow({
  sessionId,
  task,
  locked,
  busyTaskId,
  expanded,
  onOpenTask,
  onToggleDetail,
  onPause,
  onResume,
}: {
  sessionId: string;
  task: WorkTaskItem;
  locked: boolean;
  busyTaskId: string | null;
  expanded: boolean;
  onOpenTask: () => void;
  onToggleDetail: () => void;
  onPause: () => void;
  onResume: () => void;
}) {
  const meta = workTaskStatusMeta(task.status, task.reason);
  const busy = busyTaskId === task.id;
  const disabled = locked || busyTaskId !== null;

  return (
    <li
      data-testid={`pm-work-task-row-${task.id}`}
      className="min-w-0 space-y-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] p-2.5"
    >
      <div className="flex min-w-0 flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="break-words text-[length:var(--t-ui)] font-medium text-[var(--fg,var(--foreground))]">
              {task.title}
            </span>
            <span
              data-testid={`pm-work-task-status-${task.id}`}
              className={cn(
                "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 text-[length:var(--t-3xs)] font-medium",
                statusToneClass(meta.tone),
              )}
            >
              {meta.labelKo}
            </span>
          </div>
          {task.activity ? (
            <p className="break-words text-[length:var(--t-2xs)] text-[var(--fg2,var(--muted-foreground))]">
              {task.activity}
            </p>
          ) : null}
          <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
            <span data-testid={`pm-work-task-provider-${task.id}`}>{task.provider}</span>
            {task.todo ? (
              <span className="tabular-nums">
                할 일 {task.todo.done}/{task.todo.total}
              </span>
            ) : null}
            {task.changedFiles !== null ? (
              <span className="tabular-nums">바뀐 파일 {task.changedFiles}</span>
            ) : null}
            {task.waitingFor.length > 0 ? (
              <span>기다림: {task.waitingFor.map((item) => item.title).join(", ")}</span>
            ) : null}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          {task.canPause ? (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="min-h-9 pointer-coarse:min-h-11"
              data-testid={`pm-work-task-pause-${task.id}`}
              disabled={disabled}
              onClick={onPause}
            >
              <Pause className="size-3.5" aria-hidden="true" />
              {busy ? "멈추는 중…" : "멈추기"}
            </Button>
          ) : null}
          {task.canResume ? (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="min-h-9 pointer-coarse:min-h-11"
              data-testid={`pm-work-task-resume-${task.id}`}
              disabled={disabled}
              onClick={onResume}
            >
              <Play className="size-3.5" aria-hidden="true" />
              {busy ? "이어 가는 중…" : "이어 가기"}
            </Button>
          ) : null}
          {task.sessionId ? (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: task.sessionId }}
              data-testid={`pm-work-task-open-${task.id}`}
              onClick={onOpenTask}
              className="inline-flex min-h-9 items-center rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg,var(--foreground))] transition-colors hover:border-[var(--line-2,var(--border))] pointer-coarse:min-h-11"
            >
              대화 열기
            </Link>
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="min-h-9 pointer-coarse:min-h-11"
            data-testid={`pm-work-task-detail-toggle-${task.id}`}
            aria-expanded={expanded}
            onClick={onToggleDetail}
          >
            {expanded ? "접기" : "자세히"}
          </Button>
        </div>
      </div>

      {expanded ? <WorkTaskDetailBody sessionId={sessionId} taskId={task.id} /> : null}
    </li>
  );
}

export function PmWorkTasksPanel({ sessionId }: { sessionId: string }) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const session = useSession(sessionId);
  if (!enabled || (session && (session.role !== "pm" || !session.projectId))) return null;
  return <PmWorkTasksPanelEnabled sessionId={sessionId} />;
}

function PmWorkTasksPanelEnabled({ sessionId }: { sessionId: string }) {
  const queryClient = useQueryClient();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const locked = viewOnly || hostMode !== "normal";
  const [open, setOpen] = useState(true);
  const [expandedTaskId, setExpandedTaskId] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyTaskId, setBusyTaskId] = useState<string | null>(null);

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  const actionMutation = useMutation({
    mutationFn: ({ taskId, mode }: { taskId: string; mode: "pause" | "resume" }) =>
      mode === "pause" ? pausePmWorkTask(sessionId, taskId) : resumePmWorkTask(sessionId, taskId),
    onMutate: ({ taskId }) => {
      setActionError(null);
      setBusyTaskId(taskId);
    },
    onSuccess: async (_data, { taskId }) => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.list(sessionId) }),
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.detail(sessionId, taskId) }),
      ]);
    },
    onError: (error) => {
      setActionError(workTaskErrorMessageKo(error));
    },
    onSettled: () => {
      setBusyTaskId(null);
    },
  });

  const failed = listQueryFailed(listQuery);
  const data = listQuery.data;
  if (!data || data.tasks.length === 0) {
    if (!failed) return null;
    return (
      <section
        aria-label="작업 세션"
        className="shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2 sm:px-4"
      >
        <QueryErrorAlert
          testId="pm-work-tasks-error"
          title={workTaskReadErrorMessageKo(listQuery.error)}
          hint="아래 버튼으로 목록을 다시 확인할 수 있어요."
          retryLabel="작업 목록 다시 불러오기"
          retrying={listQuery.isFetching}
          onRetry={() => void listQuery.refetch()}
        />
      </section>
    );
  }
  const { tasks, pm } = data;
  const summary = summarizeWorkTasks(tasks);
  const visibleError =
    actionError ?? (listQuery.isError ? workTaskReadErrorMessageKo(listQuery.error) : null);

  return (
    <section
      data-testid="pm-work-tasks-panel"
      aria-label="작업 세션"
      className="shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2 sm:px-4"
    >
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
        <button
          type="button"
          data-testid="pm-work-tasks-toggle"
          aria-expanded={open}
          onClick={() => setOpen((prev) => !prev)}
          className="flex min-h-9 min-w-0 flex-1 items-center gap-1.5 text-left text-[length:var(--t-ui)] font-medium text-[var(--fg,var(--foreground))] pointer-coarse:min-h-11"
        >
          {open ? (
            <ChevronDown className="size-4 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
          ) : (
            <ChevronRight className="size-4 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
          )}
          <span className="truncate">작업 세션</span>
          <span className="shrink-0 tabular-nums text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]">
            {summary.total}개
          </span>
        </button>
        <div className="flex shrink-0 flex-wrap items-center gap-1.5 text-[length:var(--t-3xs)] tabular-nums text-[var(--fg2,var(--muted-foreground))]">
          {summary.activeCount > 0 ? <span>진행 중 {summary.activeCount}</span> : null}
          {summary.needsReviewCount > 0 ? (
            <span className="font-medium text-[var(--needs,var(--status-waiting))]">
              확인 필요 {summary.needsReviewCount}
            </span>
          ) : null}
          {summary.doneCount > 0 ? <span>완료 {summary.doneCount}</span> : null}
        </div>
      </div>

      {visibleError ? (
        <p
          role="alert"
          data-testid="pm-work-tasks-error"
          className="mt-2 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {visibleError}
        </p>
      ) : null}

      {open ? (
        <ul className="mt-2 max-h-64 space-y-2 overflow-y-auto pr-0.5">
          {tasks.map((task) => (
            <WorkTaskRow
              key={task.id}
              sessionId={sessionId}
              task={task}
              locked={locked}
              busyTaskId={busyTaskId}
              expanded={expandedTaskId === task.id}
              onOpenTask={() => recordPmAnswerCountSeen(sessionId, pm.answerCount)}
              onToggleDetail={() =>
                setExpandedTaskId((prev) => (prev === task.id ? null : task.id))
              }
              onPause={() => actionMutation.mutate({ taskId: task.id, mode: "pause" })}
              onResume={() => actionMutation.mutate({ taskId: task.id, mode: "resume" })}
            />
          ))}
        </ul>
      ) : null}
    </section>
  );
}
