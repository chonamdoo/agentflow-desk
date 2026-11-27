import { isActiveSession, type Project, type Session } from "@codeden/contracts";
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
import { useProjectActions } from "@/lib/project-actions";
import { showsProject } from "@/lib/project-pages";
import { canStop } from "@/lib/session-availability";

/**
 * Confirms removing a project from AgentFlow, opened from its row menu or hover delete button.
 * Legacy projects with active sessions must stop them first; registered projects delegate to
 * `POST /api/af/project-remove`. After removal, any page belonging to the project navigates to `/`.
 */
export function ArchiveProjectDialog({
  project,
  sessions,
  isAfProject = false,
  open,
  onOpenChange,
}: {
  project: Project;
  /** The project's sessions, as the sidebar has them. */
  sessions: Session[];
  /** Whether this project is registered in the AgentFlow core project registry. */
  isAfProject?: boolean;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const actions = useProjectActions();
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const [busy, setBusy] = useState(false);
  const active = sessions.filter(isActiveSession);
  const working = active.length;
  // Stop is offered for a running or waiting session only; one that hasn't started is archived.
  const notStarted = active.some((s) => !canStop(s));
  const blockedByActiveSessions = !isAfProject && working > 0;

  async function archive() {
    setBusy(true);
    const onProject = showsProject(pathname, project.id, sessions);
    const done = await actions.archive(project, { isAfProject });
    setBusy(false);
    if (!done) return;
    onOpenChange(false);
    if (onProject) void navigate({ to: "/" });
  }

  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent data-testid={`archive-project-dialog-${project.id}`}>
        <AlertDialogHeader>
          <AlertDialogTitle>{project.name} 프로젝트를 삭제할까요?</AlertDialogTitle>
          <AlertDialogDescription>
            AgentFlow 목록에서만 제거되며 로컬 폴더 파일은 삭제되지 않습니다. (
            <span className="font-mono break-all">{project.path}</span>) 같은 폴더를 다시 추가하면
            언제든 다시 연결할 수 있습니다.
          </AlertDialogDescription>
        </AlertDialogHeader>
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
          <AlertDialogAction
            variant="destructive"
            data-testid={`archive-project-confirm-${project.id}`}
            disabled={busy || blockedByActiveSessions}
            onClick={(event) => {
              // Stay open until the server has answered; a failure keeps the dialog.
              event.preventDefault();
              void archive();
            }}
          >
            프로젝트 삭제
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
