import {
  extractWorkTasksNotStoppedCount,
  isUnfinishedWorkTask,
  type Session,
  type Snapshot,
  type WorkTaskSummary,
} from "@codeden/contracts";
import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { type RefObject, useRef, useState } from "react";
import { toast } from "sonner";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import {
  ApiRequestError,
  type ArchiveSessionResult,
  type CodeDenClient,
  useClient,
} from "@/lib/api";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
} from "@/lib/api/http-orchestration";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { hasOpenModalDialog, isFocusLostToDocument, isSafelyFocusable } from "@/lib/focus-safety";
import { useI18n } from "@/lib/i18n";
import { isClientDisconnected, offlineActionErrorMessage } from "@/lib/offline-guard";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import {
  type ArchiveExecutionOutcome,
  announceArchive,
  announceArchiveStatusUnknown,
  formatArchiveErrorMessage,
  isViewingSession,
  recheckArchivedSession,
  runArchiveWithRecovery,
} from "@/lib/session-actions";
import { withArchivedSession } from "@/lib/snapshot-reducer";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";

const WORK_TASK_STATUS_LABELS: Readonly<Record<string, string>> = {
  running: "진행 중",
  waiting: "대기 중",
  needs_review: "확인 필요",
  paused: "잠시 멈춤",
  approved: "실행 대기",
  draft: "초안",
  starting: "시작 중",
  queued: "대기열",
  failed: "실패",
  done: "완료",
  completed: "완료",
  not_started: "시작 전",
};

export function workTaskStatusLabel(status: string): string {
  const key = status.trim().toLowerCase();
  return Object.hasOwn(WORK_TASK_STATUS_LABELS, key)
    ? (WORK_TASK_STATUS_LABELS[key] ?? "상태 확인 필요")
    : "상태 확인 필요";
}

export function filterUnstoppedWorkTasks<T extends { readonly status: string }>(
  tasks: readonly T[],
  notStoppedMode: boolean,
): T[] {
  if (!notStoppedMode) return [...tasks];
  return tasks.filter((task) => task.status.trim().toLowerCase() !== "paused");
}

export interface OpenWorkTaskItem extends WorkTaskSummary {
  readonly parentSessionId: string;
  readonly parentArchived: boolean;
}

function isWorkTasksNotStoppedError(error: unknown):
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
  checkError = false,
  onRetryCheck,
  testId,
}: {
  readonly tasks: readonly OpenWorkTaskItem[];
  readonly notStoppedCount: number | null;
  readonly checkError?: boolean;
  readonly onRetryCheck?: () => void;
  readonly testId: string;
}) {
  return (
    <div data-testid={testId} className="space-y-2 text-xs">
      {checkError && (
        <div
          role="alert"
          data-testid={`${testId}-check-error`}
          className="flex flex-wrap items-center justify-between gap-2 py-2 text-destructive"
        >
          <span className="font-medium">남은 작업을 확인하지 못했어요.</span>
          {onRetryCheck && (
            <button
              type="button"
              data-testid={`${testId}-retry-check-btn`}
              className="underline underline-offset-2"
              onClick={onRetryCheck}
            >
              다시 확인
            </button>
          )}
        </div>
      )}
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
                <span className="text-[length:var(--t-2xs)] text-muted-foreground">
                  {workTaskStatusLabel(task.status)}
                </span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function useArchiveDialogFocus(returnFocusTo?: RefObject<HTMLElement | null>) {
  const capturedOpenerRef = useRef<HTMLElement | null>(null);
  const skipReturnFocusRef = useRef(false);

  const onOpenAutoFocus = (event: Event) => {
    skipReturnFocusRef.current = false;
    const active = typeof document !== "undefined" ? document.activeElement : null;
    const content = event.currentTarget;
    if (active instanceof Node && content instanceof Node && content.contains(active)) {
      return;
    }
    capturedOpenerRef.current =
      active instanceof HTMLElement &&
      active !== document.body &&
      active !== document.documentElement
        ? active
        : null;
  };

  const onCloseAutoFocus = (event: Event) => {
    const content = event.currentTarget;
    if (
      content instanceof Element &&
      content.isConnected &&
      content.getAttribute("data-state") !== "closed"
    ) {
      return;
    }
    const skip = skipReturnFocusRef.current;
    skipReturnFocusRef.current = false;
    const target = returnFocusTo ? returnFocusTo.current : capturedOpenerRef.current;
    capturedOpenerRef.current = null;
    if (returnFocusTo) {
      returnFocusTo.current = null;
    }
    event.preventDefault();
    if (skip) return;
    const inside = content instanceof Element ? content : null;
    if (hasOpenModalDialog(inside)) return;
    const active = typeof document !== "undefined" ? document.activeElement : null;
    const focusInClosing = inside !== null && active instanceof Node && inside.contains(active);
    if (!isFocusLostToDocument() && !focusInClosing) return;
    if (isSafelyFocusable(target)) {
      target.focus({ preventScroll: true });
    }
  };

  const skipNextReturnFocus = () => {
    skipReturnFocusRef.current = true;
  };

  return { onOpenAutoFocus, onCloseAutoFocus, skipNextReturnFocus };
}

export function ArchiveSessionDialog({
  sessionId,
  projectId,
  title,
  session,
  active = false,
  open,
  onOpenChange,
  returnFocusTo,
}: {
  readonly sessionId: string;
  readonly projectId: string | null;
  readonly title: string;
  readonly session?: Session;
  readonly active?: boolean;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly returnFocusTo?: RefObject<HTMLElement | null>;
}) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const setWorktreeRemovalSessionId = useUiStore((s) => s.setWorktreeRemovalSessionId);
  const { onOpenAutoFocus, onCloseAutoFocus, skipNextReturnFocus } =
    useArchiveDialogFocus(returnFocusTo);
  const [busy, setBusy] = useState(false);
  const [notStoppedCount, setNotStoppedCount] = useState<number | null>(null);
  const capabilities = useCapabilities();
  const workTasksAvailable = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const snapshotSessions = useSnapshotData((s) => s.sessions, []);
  const resolvedSession = session ?? snapshotSessions.find((item) => item.id === sessionId);
  const workTaskParentId =
    resolvedSession &&
    resolvedSession.role !== "pm" &&
    "parentSessionId" in resolvedSession &&
    typeof resolvedSession.parentSessionId === "string" &&
    resolvedSession.parentSessionId.length > 0
      ? resolvedSession.parentSessionId
      : null;
  const targetWorkSessionId = workTaskParentId ?? sessionId;
  const openTasksQuery = useQuery({
    queryKey: ["session-open-work-tasks", sessionId, targetWorkSessionId],
    queryFn:
      open && workTasksAvailable
        ? () =>
            fetchOpenWorkTasksForSession(
              client,
              targetWorkSessionId,
              Boolean(
                workTaskParentId &&
                  snapshotSessions.find((item) => item.id === workTaskParentId)?.archivedAt,
              ),
            )
        : skipToken,
    staleTime: 0,
    retry: false,
  });
  const checkingOpenWork =
    workTasksAvailable && (openTasksQuery.isLoading || openTasksQuery.isFetching);
  const checkError = workTasksAvailable && openTasksQuery.isError;
  const allOpenTasks = openTasksQuery.data ?? [];
  const filteredBySession = workTaskParentId
    ? allOpenTasks.filter((item) => item.sessionId === sessionId)
    : allOpenTasks;
  const openWorkTasks = filterUnstoppedWorkTasks(filteredBySession, notStoppedCount !== null);
  const hasOpenWorkTasks = openWorkTasks.length > 0 || notStoppedCount !== null;
  const actionsDisabled = busy || checkingOpenWork || checkError;

  function applyArchivedResult(archived: ArchiveSessionResult, workTasks?: "stop") {
    const archivedAt = archived?.session?.archivedAt ?? new Date().toISOString();
    queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
      s
        ? withArchivedSession(
            s,
            sessionId,
            archived?.session ? { ...archived.session, archivedAt } : { archivedAt },
          )
        : s,
    );
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
    announceArchive(archived, {
      archiveDone: {
        title: t("sidebar.archiveChatDone"),
        openArchive: projectId
          ? () =>
              void navigate({
                to: "/projects/$projectId",
                params: { projectId },
                search: { tab: "work", archived: true },
              })
          : undefined,
      },
      undo: (event) => {
        if (isClientDisconnected()) {
          event?.preventDefault?.();
          toast.error(offlineActionErrorMessage());
          return;
        }
        if (useConnectionStore.getState().viewOnly) {
          toast.error(t("connection.viewOnlyReadonly"));
          return;
        }
        void client.unarchiveSession(sessionId).then(
          (restored) => {
            void queryClient.invalidateQueries({ queryKey: snapshotKey });
            void queryClient.invalidateQueries({ queryKey: ["session", sessionId] });
            toast.success(
              t("sessionMenu.unarchiveDone"),
              restored?.worktreeRemovedAt || archived.worktree.status === "removed"
                ? { description: t("sessionMenu.unarchiveRemovedWorktreeNote") }
                : undefined,
            );
          },
          (error: unknown) => {
            toast.error(error instanceof Error ? error.message : String(error));
          },
        );
      },
      retry: () => void rerunArchive(false, workTasks),
      requestRemoval: () => setWorktreeRemovalSessionId(sessionId),
      forceContainer: () => void rerunArchive(true, workTasks),
      push: () => {
        const branch = archived.worktree?.unpushed?.current;
        void client.gitPush(sessionId, branch ? { branch } : {}).then(
          () => rerunArchive(false, workTasks),
          (error: unknown) => {
            toast.error("Couldn't push the branch", {
              description: error instanceof Error ? error.message : String(error),
            });
          },
        );
      },
    });
  }

  function navigateAfterArchive() {
    if (!active) return;
    const pathname = router?.state.location.pathname;
    if (pathname !== undefined && !isViewingSession(pathname, sessionId)) {
      return;
    }
    if (projectId) {
      void navigate({ to: "/projects/$projectId", params: { projectId } });
    } else {
      void navigate({ to: "/" });
    }
  }

  function handleStatusUnknown(
    guard: ArchiveConnectionGuard,
    wasArchived: boolean,
    workTasks: "stop" | undefined,
    navigateOnRecover: boolean,
    error: unknown,
  ) {
    announceArchiveStatusUnknown(() => {
      void recheckArchivedSession({
        client,
        queryClient,
        sessionId,
        guard,
        wasArchived,
        error,
      }).then((rechecked) => {
        if (rechecked.kind === "recovered_archived") {
          applyArchivedResult(rechecked.result, workTasks);
          if (navigateOnRecover) navigateAfterArchive();
          return;
        }
        if (rechecked.kind === "server_switched") {
          toast.warning(t("sidebar.archiveChatServerSwitched"));
          return;
        }
        if (rechecked.kind === "recovered_unarchived") {
          toast(t("sidebar.archiveChatNotArchived"));
          return;
        }
        handleStatusUnknown(guard, wasArchived, workTasks, navigateOnRecover, rechecked.error);
      });
    });
  }

  async function rerunArchive(force: boolean, workTasks?: "stop") {
    const guard = captureArchiveConnectionGuard();
    const wasArchived = true;
    const outcome: ArchiveExecutionOutcome = await runArchiveWithRecovery({
      client,
      queryClient,
      sessionId,
      opts: workTasks ? { force, workTasks } : { force },
      guard,
      wasArchived,
    });
    switch (outcome.kind) {
      case "archived":
      case "recovered_archived":
        applyArchivedResult(outcome.result, workTasks);
        return;
      case "server_switched":
        toast.warning(t("sidebar.archiveChatServerSwitched"));
        return;
      case "status_unknown":
        handleStatusUnknown(guard, wasArchived, workTasks, false, outcome.error);
        return;
      case "recovered_unarchived":
      case "rejected":
        toast.error(t("sidebar.archiveChatFailed"), {
          description: formatArchiveErrorMessage(outcome.error),
        });
        return;
    }
  }

  async function handleArchive(workTasks?: "stop") {
    if (actionsDisabled) return;
    setBusy(true);
    try {
      const guard = captureArchiveConnectionGuard();
      const wasArchived = Boolean(resolvedSession?.archivedAt);
      const outcome = await runArchiveWithRecovery({
        client,
        queryClient,
        sessionId,
        opts: workTasks ? { force: false, workTasks } : { force: false },
        guard,
        wasArchived,
      });
      switch (outcome.kind) {
        case "archived":
        case "recovered_archived":
          skipNextReturnFocus();
          setNotStoppedCount(null);
          onOpenChange(false);
          applyArchivedResult(outcome.result, workTasks);
          navigateAfterArchive();
          return;
        case "server_switched":
          skipNextReturnFocus();
          setNotStoppedCount(null);
          onOpenChange(false);
          toast.warning(t("sidebar.archiveChatServerSwitched"));
          return;
        case "status_unknown":
          skipNextReturnFocus();
          setNotStoppedCount(null);
          onOpenChange(false);
          handleStatusUnknown(guard, wasArchived, workTasks, true, outcome.error);
          return;
        case "recovered_unarchived":
          toast.error(t("sidebar.archiveChatFailed"), {
            description: formatArchiveErrorMessage(outcome.error),
          });
          setNotStoppedCount(null);
          onOpenChange(false);
          return;
        case "rejected": {
          const notStopped = isWorkTasksNotStoppedError(outcome.error);
          if (notStopped.matched) {
            setNotStoppedCount(notStopped.openCount ?? 0);
            await openTasksQuery.refetch();
            return;
          }
          toast.error(t("sidebar.archiveChatFailed"), {
            description: formatArchiveErrorMessage(outcome.error),
          });
          setNotStoppedCount(null);
          onOpenChange(false);
          return;
        }
      }
    } finally {
      setBusy(false);
    }
  }

  return (
    <AlertDialog
      open={open}
      onOpenChange={(nextOpen) => {
        if (!busy) {
          if (!nextOpen) setNotStoppedCount(null);
          onOpenChange(nextOpen);
        }
      }}
    >
      <AlertDialogContent
        className="sm:max-w-lg"
        data-testid={`delete-task-dialog-${sessionId}`}
        onOpenAutoFocus={onOpenAutoFocus}
        onCloseAutoFocus={onCloseAutoFocus}
      >
        <AlertDialogHeader>
          <AlertDialogTitle>{t("sidebar.archiveChat")}</AlertDialogTitle>
          <AlertDialogDescription>
            <strong className="line-clamp-2 wrap-anywhere font-semibold text-foreground">
              {title}
            </strong>
            {t("sidebar.archiveChatBody")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {(hasOpenWorkTasks || checkError) && (
          <ArchiveOpenWorkList
            tasks={openWorkTasks}
            notStoppedCount={notStoppedCount}
            checkError={checkError}
            onRetryCheck={() => void openTasksQuery.refetch()}
            testId="archive-session-open-work-list"
          />
        )}
        <AlertDialogFooter className="flex-wrap sm:flex-wrap">
          <AlertDialogCancel disabled={busy}>{t("project.modeCancel")}</AlertDialogCancel>
          {notStoppedCount !== null ? (
            <AlertDialogAction
              data-testid="archive-retry-stop-btn"
              disabled={actionsDisabled}
              onClick={(event) => {
                event.preventDefault();
                void handleArchive("stop");
              }}
            >
              다시 시도
            </AlertDialogAction>
          ) : hasOpenWorkTasks ? (
            <>
              <AlertDialogAction
                variant="outline"
                data-testid="archive-keep-work-tasks-btn"
                disabled={actionsDisabled}
                onClick={(event) => {
                  event.preventDefault();
                  void handleArchive();
                }}
              >
                작업은 두고 보관하기
              </AlertDialogAction>
              <AlertDialogAction
                data-testid="archive-stop-work-tasks-btn"
                disabled={actionsDisabled}
                onClick={(event) => {
                  event.preventDefault();
                  void handleArchive("stop");
                }}
              >
                작업을 멈추고 보관하기
              </AlertDialogAction>
            </>
          ) : (
            <AlertDialogAction
              data-testid="confirm-task-delete-btn"
              disabled={actionsDisabled}
              onClick={(event) => {
                event.preventDefault();
                void handleArchive();
              }}
            >
              {t("sidebar.archiveChatConfirm")}
            </AlertDialogAction>
          )}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
