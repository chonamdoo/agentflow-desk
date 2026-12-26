import { isActiveSession, type Project, type Session } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useNavigate, useRouterState } from "@tanstack/react-router";
import { useState } from "react";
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
  type OpenWorkTaskItem,
} from "./archive-open-work-list";

export function ArchiveProjectDialog({
  project,
  sessions,
  isAfProject = false,
  open,
  onOpenChange,
}: {
  project: Project;
  sessions: Session[];
  isAfProject?: boolean;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const client = useClient();
  const capabilities = useCapabilities();
  const workTasksAvailable = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const actions = useProjectActions();
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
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
  const pmSessions = Array.from(pmSessionsById.values());
  const openTasksQuery = useQuery({
    queryKey: ["project-open-work-tasks", project.id, pmSessions.map((s) => s.id).join(",")],
    queryFn: async (): Promise<OpenWorkTaskItem[]> => {
      const lists = await Promise.all(
        pmSessions.map((s) => fetchOpenWorkTasksForSession(client, s.id, Boolean(s.archivedAt))),
      );
      return lists.flat();
    },
    enabled: open && workTasksAvailable && pmSessions.length > 0,
    staleTime: 0,
  });
  const openWorkTasks = openTasksQuery.data ?? [];
  const hasOpenWorkTasks = openWorkTasks.length > 0 || notStoppedCount !== null;
  const active = sessions.filter(isActiveSession);
  const working = active.length;
  const notStarted = active.some((s) => !canStop(s));
  const blockedByActiveSessions = !isAfProject && working > 0;

  async function archive(workTasks?: "stop") {
    setBusy(true);
    const onProject = showsProject(pathname, project.id, sessions);
    const done = await actions.archive(project, {
      isAfProject,
      workTasks,
      onWorkTasksNotStopped: (openCount) => {
        setNotStoppedCount(openCount ?? 0);
      },
    });
    setBusy(false);
    if (!done) return;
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
      <AlertDialogContent data-testid={`archive-project-dialog-${project.id}`}>
        <AlertDialogHeader>
          <AlertDialogTitle>프로젝트 제거</AlertDialogTitle>
          <AlertDialogDescription>
            이 작업은 <strong className="font-semibold text-foreground">{project.name}</strong>
            을(를) Nara에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.
          </AlertDialogDescription>
        </AlertDialogHeader>
        {hasOpenWorkTasks && (
          <ArchiveOpenWorkList
            tasks={openWorkTasks}
            notStoppedCount={notStoppedCount}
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
        <AlertDialogFooter>
          <AlertDialogCancel disabled={busy}>취소</AlertDialogCancel>
          {notStoppedCount !== null ? (
            <AlertDialogAction
              variant="destructive"
              data-testid="archive-project-retry-stop-btn"
              disabled={busy || blockedByActiveSessions}
              onClick={(event) => {
                event.preventDefault();
                void archive("stop");
              }}
            >
              다시 시도
            </AlertDialogAction>
          ) : hasOpenWorkTasks ? (
            <AlertDialogAction
              variant="destructive"
              data-testid="archive-project-stop-work-tasks-btn"
              disabled={busy || blockedByActiveSessions}
              onClick={(event) => {
                event.preventDefault();
                void archive("stop");
              }}
            >
              모두 멈추고 프로젝트 제거하기
            </AlertDialogAction>
          ) : (
            <AlertDialogAction
              variant="destructive"
              data-testid={`archive-project-confirm-${project.id}`}
              disabled={busy || blockedByActiveSessions}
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
