import { isActiveSession, isWorkTaskSession, type Project, type Session } from "@codeden/contracts";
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
import { OpenWorkDialog } from "@/components/work/open-work-dialog";
import { useI18n } from "@/lib/i18n";
import { useProjectActions } from "@/lib/project-actions";
import { showsProject } from "@/lib/project-pages";
import { canStop } from "@/lib/session-availability";
import { type OpenWork, unconfirmedStart } from "@/lib/work-tasks";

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
  const { t } = useI18n();
  const [openWork, setOpenWork] = useState<OpenWork | null>(null);
  const active = sessions.filter((s) => isActiveSession(s) && !isWorkTaskSession(s));
  const working = active.length;
  // Stop is offered for a running or waiting session only; one that hasn't started is archived.
  const notStarted = active.some((s) => !canStop(s));
  const blockedByActiveSessions = !isAfProject && working > 0;

  function changeOpen(next: boolean) {
    if (!next) setOpenWork(null);
    onOpenChange(next);
  }

  async function archive(stopping?: OpenWork) {
    setBusy(true);
    const onProject = showsProject(pathname, project.id, sessions);
    const result = await actions.archive(project, { isAfProject, stopping });
    setBusy(false);
    if (result.openWork) setOpenWork(result.openWork);
    if (!result.removed) return;
    changeOpen(false);
    if (onProject) void navigate({ to: "/" });
  }

  if (openWork) {
    const { tasks, stopped, total } = openWork;
    const count = tasks.length;
    const halted = total - count;
    return (
      <OpenWorkDialog
        open={open}
        onOpenChange={changeOpen}
        pending={busy}
        work={openWork}
        title={t(stopped ? "work.projectLeftTitle" : "work.projectTitle", { count })}
        body={
          !stopped
            ? t("work.projectBody")
            : [
                t(unconfirmedStart(tasks) ? "work.projectLeftStart" : "work.projectLeftStop"),
                halted > 0 && t("work.projectHalted", { count: halted }),
                t("work.projectLeftNext"),
              ]
                .filter(Boolean)
                .join(" ")
        }
        actions={[
          {
            label: t(stopped ? "work.retryStop" : "work.projectStop"),
            destructive: !stopped,
            onSelect: () => void archive(openWork),
          },
        ]}
      />
    );
  }

  return (
    <AlertDialog open={open} onOpenChange={changeOpen}>
      <AlertDialogContent data-testid={`archive-project-dialog-${project.id}`}>
        <AlertDialogHeader>
          <AlertDialogTitle>프로젝트 제거</AlertDialogTitle>
          <AlertDialogDescription>
            이 작업은 <strong className="font-semibold text-foreground">{project.name}</strong>
            을(를) AgentFlow에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.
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
            제거
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
