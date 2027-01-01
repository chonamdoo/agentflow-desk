import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, ListChecks, Pause, Play, X } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { NaraSheet } from "@/components/nara";
import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetTitle,
} from "@/components/ui/sheet";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  createOfflineApiError,
  isClientDisconnected,
  useClientDisconnected,
} from "@/lib/offline-guard";
import {
  fetchPmWorkTaskDetail,
  fetchPmWorkTasks,
  formatRequestContentSummary,
  formatWorkTaskElapsedKo,
  matchesWorkTaskFilter,
  pausePmWorkTask,
  pmWorkTasksKeys,
  recordPmAnswerCountSeen,
  resumePmWorkTask,
  summarizeWorkTasks,
  type WorkTaskFilter,
  type WorkTaskItem,
  type WorkTaskTone,
  workTaskErrorMessageKo,
  workTaskReadErrorMessageKo,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import { useSession } from "@/lib/queries";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { cn } from "@/lib/utils";
import { useResponsiveSnapshot, useVirtualViewport } from "@/lib/viewport";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
import { UnblockLink } from "./unblock-link";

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

function WorkTaskDetailBody({
  sessionId,
  taskId,
  onOpenTask,
}: {
  sessionId: string;
  taskId: string;
  onOpenTask: () => void;
}) {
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
                      onClick={onOpenTask}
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
  projectId,
  task,
  active,
  compact,
  locked,
  busyTaskId,
  expanded,
  onOpenTask,
  onToggleDetail,
  onPause,
  onResume,
}: {
  sessionId: string;
  projectId: string;
  task: WorkTaskItem;
  active: boolean;
  compact: boolean;
  locked: boolean;
  busyTaskId: string | null;
  expanded: boolean;
  onOpenTask: () => void;
  onToggleDetail: () => void;
  onPause: () => void;
  onResume: () => void;
}) {
  const meta = workTaskStatusMeta(task.status, task.reason);
  const elapsed = formatWorkTaskElapsedKo(task.elapsedMs);
  const busy = busyTaskId === task.id;
  const disabled = locked || busyTaskId !== null;

  return (
    <li
      data-testid={`pm-work-task-row-${task.id}`}
      data-active={active ? "true" : "false"}
      className={cn(
        "min-w-0 space-y-2 border-b border-[var(--line,var(--border))] last:border-b-0",
        compact
          ? "rounded-[var(--r-md)] px-2 py-2.5 transition-colors hover:bg-[var(--hov)]"
          : "rounded-[var(--r-md)] border bg-[var(--paper,var(--background))] p-2.5",
        active && "bg-[var(--sel)]",
      )}
    >
      <div
        className={cn(
          "flex min-w-0 flex-col gap-1.5",
          !compact && "sm:flex-row sm:items-start sm:justify-between",
        )}
      >
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex min-w-0 items-center justify-between gap-2">
            {task.sessionId ? (
              <Link
                to="/sessions/$sessionId"
                params={{ sessionId: task.sessionId }}
                data-testid={`pm-work-task-open-${task.id}`}
                aria-current={active ? "page" : undefined}
                onClick={onOpenTask}
                className="nara-focus-inset min-w-0 flex-1 truncate rounded-[var(--r-sm)] text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))] hover:underline"
              >
                {task.title}
              </Link>
            ) : (
              <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))]">
                {task.title}
              </span>
            )}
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
            <p className="line-clamp-2 break-words text-[length:var(--t-2xs)] text-[var(--fg2,var(--muted-foreground))]">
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
            {elapsed ? <span className="tabular-nums">{elapsed}</span> : null}
            {task.changedFiles !== null ? (
              <span className="tabular-nums">바뀐 파일 {task.changedFiles}</span>
            ) : null}
            {task.waitingFor.length > 0 ? (
              <span className="break-words">
                기다림: {task.waitingFor.map((item) => item.title).join(", ")}
              </span>
            ) : null}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1">
          <UnblockLink unblock={task.unblock} projectId={projectId} />
          {task.canPause ? (
            <Button
              type="button"
              variant="outline"
              size="xs"
              className="min-h-8 pointer-coarse:min-h-11"
              data-testid={`pm-work-task-pause-${task.id}`}
              disabled={disabled}
              onClick={onPause}
            >
              <Pause className="size-3" aria-hidden="true" />
              {busy ? "멈추는 중…" : "멈추기"}
            </Button>
          ) : null}
          {task.canResume ? (
            <Button
              type="button"
              variant="outline"
              size="xs"
              className="min-h-8 pointer-coarse:min-h-11"
              data-testid={`pm-work-task-resume-${task.id}`}
              disabled={disabled}
              onClick={onResume}
            >
              <Play className="size-3" aria-hidden="true" />
              {busy ? "이어 가는 중…" : "이어 가기"}
            </Button>
          ) : null}
          <Button
            type="button"
            variant="ghost"
            size="xs"
            className="min-h-8 pointer-coarse:min-h-11"
            data-testid={`pm-work-task-detail-toggle-${task.id}`}
            aria-expanded={expanded}
            onClick={onToggleDetail}
          >
            {expanded ? "접기" : "자세히"}
          </Button>
        </div>
      </div>

      {expanded ? (
        <WorkTaskDetailBody sessionId={sessionId} taskId={task.id} onOpenTask={onOpenTask} />
      ) : null}
    </li>
  );
}

export function PmWorkTasksPanel({
  sessionId,
  activeTaskSessionId,
  variant = "inline",
  hideHeading = false,
  onTaskOpened,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
  variant?: "inline" | "rail" | "sheet";
  hideHeading?: boolean;
  onTaskOpened?: () => void;
}) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const session = useSession(sessionId);
  if (!enabled || (session && (session.role !== "pm" || !session.projectId))) return null;
  return (
    <PmWorkTasksPanelEnabled
      sessionId={sessionId}
      activeTaskSessionId={activeTaskSessionId}
      variant={variant}
      hideHeading={hideHeading}
      onTaskOpened={onTaskOpened}
    />
  );
}

function PmWorkTasksPanelEnabled({
  sessionId,
  activeTaskSessionId,
  variant,
  hideHeading,
  onTaskOpened,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
  variant: "inline" | "rail" | "sheet";
  hideHeading: boolean;
  onTaskOpened?: () => void;
}) {
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const offline = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const isDraftLocked = useConnectionStore((s) => draftsLocked(s));
  const locked = offline || viewOnly || hostMode !== "normal" || isDraftLocked;
  const [open, setOpen] = useState(true);
  const [filter, setFilter] = useState<WorkTaskFilter>("all");
  const [expandedTaskId, setExpandedTaskId] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyTaskId, setBusyTaskId] = useState<string | null>(null);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);
  const activeSessionRef = useRef(sessionId);
  activeSessionRef.current = sessionId;

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    setFilter("all");
    setExpandedTaskId(null);
    setActionError(null);
    setBusyTaskId(null);
  }

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  const data = listQuery.data;
  const targetMismatch = Boolean(
    session &&
      data &&
      (data.sessionId !== sessionId || (session.projectId && data.projectId !== session.projectId)),
  );

  const answerCount = data?.pm.answerCount;
  const markPmVisible = useCallback(
    (node: HTMLElement | null) => {
      if (!node || activeTaskSessionId || targetMismatch || answerCount === undefined) return;
      recordPmAnswerCountSeen(sessionId, answerCount);
    },
    [activeTaskSessionId, answerCount, sessionId, targetMismatch],
  );

  const actionMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      taskId,
      mode,
      targetSessionId,
      guard,
    }: {
      taskId: string;
      mode: "pause" | "resume";
      targetSessionId: string;
      guard: ReturnType<typeof captureConnectionResponseGuard>;
    }) => {
      const conn = useConnectionStore.getState();
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError("ko"));
      }
      if (conn.viewOnly || conn.hostMode !== "normal" || draftsLocked(conn)) {
        return Promise.reject(new Error("지금 상태에서는 작업 상태를 바꿀 수 없어요."));
      }
      if (!isConnectionResponseGuardCurrent(guard) || activeSessionRef.current !== targetSessionId) {
        return Promise.reject(new DOMException("Target session changed", "AbortError"));
      }
      return mode === "pause"
        ? pausePmWorkTask(targetSessionId, taskId)
        : resumePmWorkTask(targetSessionId, taskId);
    },
    onMutate: ({ taskId }) => {
      setActionError(null);
      setBusyTaskId(taskId);
    },
    onSuccess: async (_data, { taskId, targetSessionId, guard }) => {
      if (!isConnectionResponseGuardCurrent(guard)) return;
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.list(targetSessionId) }),
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.detail(targetSessionId, taskId) }),
      ]);
    },
    onError: (error, { targetSessionId, guard }) => {
      if (!isConnectionResponseGuardCurrent(guard) || activeSessionRef.current !== targetSessionId) {
        return;
      }
      if (error instanceof DOMException && error.name === "AbortError") return;
      setActionError(workTaskErrorMessageKo(error));
    },
    onSettled: (_data, _error, { targetSessionId }) => {
      if (activeSessionRef.current === targetSessionId) {
        setBusyTaskId(null);
      }
    },
  });

  const failed = listQueryFailed(listQuery);
  if (!data || data.tasks.length === 0) {
    if (!failed) return null;
    return (
      <section
        aria-label="작업 목록"
        className={cn(
          "shrink-0",
          variant === "inline" &&
            "border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2 sm:px-4",
          variant === "rail" && "p-2",
        )}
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
  const filteredTasks = tasks.filter((task) => matchesWorkTaskFilter(task, filter));
  const visibleError =
    actionError ?? (listQuery.isError ? workTaskReadErrorMessageKo(listQuery.error) : null);
  const isCompact = variant !== "inline";
  const filters: readonly { readonly id: WorkTaskFilter; readonly label: string }[] = [
    { id: "all", label: `전체 ${summary.total}` },
    { id: "needs_review", label: `확인 필요 ${summary.needsReviewCount}` },
    { id: "running", label: `진행 중 ${summary.activeCount}` },
  ];

  const triggerAction = (taskId: string, mode: "pause" | "resume") => {
    if (locked || targetMismatch || busyTaskId !== null) return;
    actionMutation.mutate({
      taskId,
      mode,
      targetSessionId: sessionId,
      guard: captureConnectionResponseGuard(),
    });
  };

  return (
    <section
      ref={markPmVisible}
      data-testid="pm-work-tasks-panel"
      data-variant={variant}
      aria-label="작업 목록"
      className={cn(
        "flex min-w-0 flex-col",
        variant === "inline" &&
          "shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2 sm:px-4",
        variant === "rail" && "gap-2 px-1 py-1",
        variant === "sheet" && "gap-2 pb-2",
      )}
    >
      {!hideHeading &&
        (variant === "inline" ? (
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
              <span className="truncate">작업 목록</span>
              <span className="shrink-0 tabular-nums text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]">
                {summary.total}
              </span>
            </button>
          </div>
        ) : (
          <div className="flex min-w-0 items-center justify-between gap-2 px-1">
            <h2 className="truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
              작업 목록
            </h2>
            <span className="shrink-0 tabular-nums text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {summary.total}
            </span>
          </div>
        ))}

      {visibleError ? (
        <p
          role="alert"
          data-testid="pm-work-tasks-error"
          className="text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {visibleError}
        </p>
      ) : null}

      {(variant !== "inline" || open) && (
        <>
          <div
            role="group"
            aria-label="작업 상태 필터"
            data-testid="pm-work-tasks-filters"
            className="flex flex-wrap gap-1 border-b border-[var(--line,var(--border))] pb-2"
          >
            {filters.map((entry) => (
              <button
                key={entry.id}
                type="button"
                data-pm-filter={entry.id}
                data-testid={`pm-work-tasks-filter-${entry.id}`}
                aria-pressed={filter === entry.id}
                onClick={() => setFilter(entry.id)}
                className={cn(
                  "nara-focus-inset min-h-7 rounded-[var(--r-pill)] px-2 text-[length:var(--t-2xs)] font-medium whitespace-nowrap transition-colors pointer-coarse:min-h-11",
                  filter === entry.id
                    ? "bg-[var(--sel)] font-semibold text-[var(--fg)]"
                    : "bg-transparent text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                )}
              >
                {entry.label}
              </button>
            ))}
          </div>

          {filteredTasks.length === 0 ? (
            <p className="px-1 py-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              선택한 상태의 작업이 없어요.
            </p>
          ) : (
            <ul
              className={cn(
                "min-w-0",
                variant === "inline" && "mt-2 max-h-64 space-y-2 overflow-y-auto pr-0.5",
                variant === "rail" && "flex flex-col",
                variant === "sheet" && "flex flex-col",
              )}
            >
              {filteredTasks.map((task) => (
                <WorkTaskRow
                  key={task.id}
                  sessionId={sessionId}
                  projectId={data.projectId}
                  task={task}
                  active={Boolean(activeTaskSessionId && task.sessionId === activeTaskSessionId)}
                  compact={isCompact}
                  locked={locked || targetMismatch}
                  busyTaskId={busyTaskId}
                  expanded={expandedTaskId === task.id}
                  onOpenTask={() => {
                    recordPmAnswerCountSeen(sessionId, pm.answerCount);
                    onTaskOpened?.();
                  }}
                  onToggleDetail={() =>
                    setExpandedTaskId((prev) => (prev === task.id ? null : task.id))
                  }
                  onPause={() => triggerAction(task.id, "pause")}
                  onResume={() => triggerAction(task.id, "resume")}
                />
              ))}
            </ul>
          )}
        </>
      )}
    </section>
  );
}

export function PmWorkTasksNarrowToggle({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const responsive = useResponsiveSnapshot();
  const session = useSession(sessionId);
  const showNarrow = !responsive.isPhone && !responsive.showRightOverview;
  if (!enabled || !showNarrow || (session && (session.role !== "pm" || !session.projectId))) {
    return null;
  }
  return (
    <PmWorkTasksNarrowToggleEnabled
      sessionId={sessionId}
      activeTaskSessionId={activeTaskSessionId}
    />
  );
}

function PmWorkTasksNarrowToggleEnabled({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);
  const triggerRef = useRef<HTMLButtonElement | null>(null);

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    if (drawerOpen) setDrawerOpen(false);
  }

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  const data = listQuery.data;
  const failed = listQueryFailed(listQuery);
  if ((!data || data.tasks.length === 0) && !failed) return null;

  const summary = data ? summarizeWorkTasks(data.tasks) : null;

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        data-testid="pm-work-tasks-toggle"
        aria-haspopup="dialog"
        aria-expanded={drawerOpen}
        onClick={() => setDrawerOpen((prev) => !prev)}
        className="nara-focus-inset inline-flex min-h-8 shrink-0 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] transition-colors hover:bg-[var(--hov)] pointer-coarse:min-h-11"
      >
        <ListChecks className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span className="tabular-nums">
          {data ? `작업 ${data.tasks.length}` : "작업 확인"}
        </span>
        {summary && summary.needsReviewCount > 0 ? (
          <span
            aria-hidden="true"
            className="size-1.5 shrink-0 rounded-full bg-[var(--needs,var(--status-waiting))]"
          />
        ) : null}
      </button>
      <Sheet
        open={drawerOpen}
        onOpenChange={(next) => {
          setDrawerOpen(next);
          if (!next) {
            requestAnimationFrame(() => triggerRef.current?.focus({ preventScroll: true }));
          }
        }}
      >
        <SheetContent
          side="right"
          showCloseButton={false}
          data-testid="pm-work-tasks-drawer"
          className="gap-0 p-0 data-[side=right]:w-[min(400px,85vw)] data-[side=right]:sm:max-w-none"
        >
          <SheetTitle className="sr-only">작업 목록</SheetTitle>
          <SheetDescription className="sr-only">PM 작업 세션 목록</SheetDescription>
          <div className="flex h-full min-h-0 flex-col bg-[var(--card)]">
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line)] px-4 py-3">
              <h2 className="text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
                작업 목록
              </h2>
              <button
                type="button"
                aria-label="닫기"
                onClick={() => setDrawerOpen(false)}
                className="nara-focus-inset grid size-8 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:size-11"
              >
                <X className="size-4" aria-hidden="true" />
              </button>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto p-3 scroll-thin">
              <PmWorkTasksPanel
                sessionId={sessionId}
                activeTaskSessionId={activeTaskSessionId}
                variant="sheet"
                hideHeading
                onTaskOpened={() => setDrawerOpen(false)}
              />
            </div>
          </div>
        </SheetContent>
      </Sheet>
    </>
  );
}

export function PmWorkTasksMobileTrigger({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const responsive = useResponsiveSnapshot();
  const session = useSession(sessionId);
  if (
    !enabled ||
    !responsive.isPhone ||
    (session && (session.role !== "pm" || !session.projectId))
  ) {
    return null;
  }
  return (
    <PmWorkTasksMobileTriggerEnabled
      sessionId={sessionId}
      activeTaskSessionId={activeTaskSessionId}
    />
  );
}

function PmWorkTasksMobileTriggerEnabled({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const { keyboardOpen } = useVirtualViewport();
  const [sheetOpen, setSheetOpen] = useState(false);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    if (sheetOpen) setSheetOpen(false);
  }

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  if (keyboardOpen) return null;

  const data = listQuery.data;
  const failed = listQueryFailed(listQuery);
  if (!data || data.tasks.length === 0) {
    if (!failed) return null;
    return (
      <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-3 pb-2">
        <QueryErrorAlert
          testId="pm-work-tasks-error"
          title={workTaskReadErrorMessageKo(listQuery.error)}
          hint="아래 버튼으로 목록을 다시 확인할 수 있어요."
          retryLabel="작업 목록 다시 불러오기"
          retrying={listQuery.isFetching}
          onRetry={() => void listQuery.refetch()}
        />
      </div>
    );
  }

  const summary = summarizeWorkTasks(data.tasks);

  return (
    <>
      <div
        data-testid="pm-work-tasks-mobile-line"
        className="mx-auto flex w-full max-w-[var(--sz-composer-max-width)] items-center justify-center px-3 pb-2"
      >
        <button
          type="button"
          data-testid="pm-work-tasks-mobile-trigger"
          aria-haspopup="dialog"
          aria-expanded={sheetOpen}
          onClick={() => setSheetOpen(true)}
          className="nara-focus-inset inline-flex min-h-11 items-center gap-2 rounded-[var(--r-pill)] bg-[var(--lift)] px-4 text-[length:var(--t-ui)] font-medium text-[var(--fg)] shadow-[var(--lift-1)] transition-colors hover:bg-[var(--hov)]"
        >
          <ListChecks className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="tabular-nums">작업 {data.tasks.length}</span>
          {summary.needsReviewCount > 0 ? (
            <span className="tabular-nums text-[length:var(--t-2xs)] font-semibold text-[var(--needs,var(--status-waiting))]">
              확인 {summary.needsReviewCount}
            </span>
          ) : null}
        </button>
      </div>
      {sheetOpen && typeof document !== "undefined"
        ? createPortal(
            <NaraSheet
              open
              title="작업 목록"
              closeLabel="닫기"
              onClose={() => setSheetOpen(false)}
            >
              <PmWorkTasksPanel
                sessionId={sessionId}
                activeTaskSessionId={activeTaskSessionId}
                variant="sheet"
                hideHeading
                onTaskOpened={() => setSheetOpen(false)}
              />
            </NaraSheet>,
            document.body,
          )
        : null}
    </>
  );
}
