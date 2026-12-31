import { isActiveSession, type Project, type Session } from "@codeden/contracts";
import { skipToken, useQuery } from "@tanstack/react-query";
import { useNavigate, useRouterState } from "@tanstack/react-router";
import { type RefObject, useState } from "react";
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
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useProjectActions } from "@/lib/project-actions";
import { showsProject } from "@/lib/project-pages";
import { useSnapshotData } from "@/lib/queries";
import { canStop } from "@/lib/session-availability";
import {
  ArchiveOpenWorkList,
  fetchOpenWorkTasksForSession,
  filterUnstoppedWorkTasks,
  type OpenWorkTaskItem,
  useArchiveDialogFocus,
} from "./archive-open-work-list";

const MAX_ARCHIVED_PM_PAGES = 10;

async function fetchArchivedPmSessions(
  client: ReturnType<typeof useClient>,
  projectId: string,
): Promise<Session[]> {
  const archived: Session[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < MAX_ARCHIVED_PM_PAGES; page++) {
    const res = await client.listArchivedSessions(
      projectId,
      cursor ? { cursor, limit: 100 } : { limit: 100 },
    );
    for (const session of res.sessions) {
      if (session.role === "pm") archived.push(session);
    }
    if (!res.nextCursor) break;
    cursor = res.nextCursor;
  }
  return archived;
}

export function ArchiveProjectDialog({
  project,
  sessions,
  isAfProject = false,
  open,
  onOpenChange,
  returnFocusTo,
}: {
  project: Project;
  sessions: Session[];
  isAfProject?: boolean;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
}) {
  const client = useClient();
  const capabilities = useCapabilities();
  const workTasksAvailable = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const actions = useProjectActions();
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const { onOpenAutoFocus, onCloseAutoFocus, skipNextReturnFocus } =
    useArchiveDialogFocus(returnFocusTo);
  const [busy, setBusy] = useState(false);
  const [notStoppedCount, setNotStoppedCount] = useState<number | null>(null);
  const snapshotSessions = useSnapshotData((s) => s.sessions, []);
  const pmSessionsById = new Map<string, Session>();
  for (const s of snapshotSessions) {
    if (s.projectId === project.id && s.role === "pm") {
      pmSessionsById.set(s.id, s);
    }
  }
  for (const s of sessions) {
    if (s.role === "pm") {
      pmSessionsById.set(s.id, s);
    }
  }
  const basePmSessions = Array.from(pmSessionsById.values());
  const openTasksQuery = useQuery({
    queryKey: ["project-open-work-tasks", project.id, basePmSessions.map((s) => s.id).join(",")],
    queryFn:
      open && workTasksAvailable
        ? async (): Promise<OpenWorkTaskItem[]> => {
            const merged = new Map<string, Session>();
            for (const s of basePmSessions) merged.set(s.id, s);
            const archivedPmSessions = await fetchArchivedPmSessions(client, project.id);
            for (const s of archivedPmSessions) merged.set(s.id, s);
            const allPmSessions = Array.from(merged.values());
            if (allPmSessions.length === 0) return [];
            const lists = await Promise.all(
              allPmSessions.map((s) =>
                fetchOpenWorkTasksForSession(client, s.id, Boolean(s.archivedAt)),
              ),
            );
            return lists.flat();
          }
        : skipToken,
    staleTime: 0,
    retry: false,
  });
  const checkingOpenWork =
    workTasksAvailable && (openTasksQuery.isLoading || openTasksQuery.isFetching);
  const checkError = workTasksAvailable && openTasksQuery.isError;
  const rawOpenWorkTasks = openTasksQuery.data ?? [];
  const openWorkTasks = filterUnstoppedWorkTasks(rawOpenWorkTasks, notStoppedCount !== null);
  const hasOpenWorkTasks = openWorkTasks.length > 0 || notStoppedCount !== null;
  const active = sessions.filter(isActiveSession);
  const working = active.length;
  const notStarted = active.some((s) => !canStop(s));
  const blockedByActiveSessions = !isAfProject && working > 0;
  const actionsDisabled = busy || blockedByActiveSessions || checkingOpenWork || checkError;

  async function archive(workTasks?: "stop") {
    if (actionsDisabled) return;
    setBusy(true);
    const onProject = showsProject(pathname, project.id, sessions);
    let stoppedConflict = false;
    const done = await actions.archive(project, {
      isAfProject,
      workTasks,
      onWorkTasksNotStopped: (openCount) => {
        stoppedConflict = true;
        setNotStoppedCount(openCount ?? 0);
      },
    });
    if (stoppedConflict) {
      await openTasksQuery.refetch();
    }
    setBusy(false);
    if (!done) return;
    skipNextReturnFocus();
    setNotStoppedCount(null);
    onOpenChange(false);
    if (onProject) void navigate({ to: "/" });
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
        data-testid={`archive-project-dialog-${project.id}`}
        onOpenAutoFocus={onOpenAutoFocus}
        onCloseAutoFocus={onCloseAutoFocus}
      >
        <AlertDialogHeader>
          <AlertDialogTitle>프로젝트 제거</AlertDialogTitle>
          <AlertDialogDescription>
            이 작업은 <strong className="font-semibold text-foreground">{project.name}</strong>
            을(를) Nara에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {(hasOpenWorkTasks || checkError) && (
          <ArchiveOpenWorkList
            tasks={openWorkTasks}
            notStoppedCount={notStoppedCount}
            checkError={checkError}
            onRetryCheck={() => void openTasksQuery.refetch()}
            testId="archive-project-open-work-list"
          />
        )}
        {blockedByActiveSessions && (
          <p className="text-sm text-status-waiting" role="status">
            {working === 1
              ? "진행 중이거나 대기 중인 대화가 1개 있습니다. 먼저 중지해 주세요."
              : `진행 중이거나 대기 중인 대화가 ${working}개 있습니다. 먼저 중지해 주세요.`}
            {notStarted && " 아직 시작되지 않은 대화는 먼저 삭제해 주세요."}
          </p>
        )}
        <AlertDialogFooter className="flex-wrap sm:flex-wrap">
          <AlertDialogCancel disabled={busy}>취소</AlertDialogCancel>
          {notStoppedCount !== null ? (
            <AlertDialogAction
              data-testid="archive-project-retry-stop-btn"
              disabled={actionsDisabled}
              onClick={(event) => {
                event.preventDefault();
                void archive("stop");
              }}
            >
              다시 시도
            </AlertDialogAction>
          ) : hasOpenWorkTasks ? (
            <AlertDialogAction
              data-testid="archive-project-stop-work-tasks-btn"
              disabled={actionsDisabled}
              onClick={(event) => {
                event.preventDefault();
                void archive("stop");
              }}
            >
              모두 멈추고 프로젝트 제거하기
            </AlertDialogAction>
          ) : (
            <AlertDialogAction
              data-testid={`archive-project-confirm-${project.id}`}
              disabled={actionsDisabled}
              onClick={(event) => {
                event.preventDefault();
                void archive();
              }}
            >
              제거
            </AlertDialogAction>
          )}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
