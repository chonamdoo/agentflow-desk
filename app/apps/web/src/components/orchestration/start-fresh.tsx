import type { Session, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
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
import { OpenWorkDialog } from "@/components/work/open-work-dialog";
import { useClient } from "@/lib/api";
import { openWorkTasks, type WorkTasksArchiveChoice } from "@/lib/api/work-tasks-api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useProjectArchived, useSnapshotData } from "@/lib/queries";
import { withArchivedSession } from "@/lib/snapshot-reducer";
import { workTasksKey } from "@/lib/work-task-events";
import { nextOpenWork, type OpenWork, unconfirmedStart } from "@/lib/work-tasks";

const isRole = ({ role }: Pick<Session, "role">) => role === "orchestrator" || role === "pm";

const roleName = (session: Session) => (session.role === "pm" ? "PM" : "orchestrator");

/**
 * Why "Start fresh" can't run now, or null when it can. The server refuses the same: archiving
 * the session would cut off its turn or drop a question the person hasn't answered.
 */
export function startFreshBlocked(
  session: Pick<Session, "role" | "status">,
  running: boolean,
  openRequests: number,
): string | null {
  const name = session.role === "pm" ? "PM" : "orchestrator";
  if (session.status === "waiting" || openRequests > 0) {
    return `Answer the ${name}'s open question or approval first`;
  }
  if (running || session.status === "running") return `Wait for the ${name}'s turn to finish`;
  if (session.status === "created" || session.status === "queued" || session.status === "starting")
    return `The ${name} is still starting`;
  return null;
}

/** The role chat's own page: the orchestrator's home or the project's PM. */
function useOpenRoleChat() {
  const navigate = useNavigate();
  return (session: Session) =>
    session.role === "pm" && session.projectId
      ? navigate({ to: "/projects/$projectId/pm", params: { projectId: session.projectId } })
      : navigate({ to: "/" });
}

/**
 * "Start fresh" for the orchestrator's or a PM's thread menu (§8.1): whether it shows, why it
 * is disabled, and the confirmation dialog it opens. Only for the role's current session.
 */
export function useStartFresh(session: Session, running: boolean) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const openRoleChat = useOpenRoleChat();
  const { t } = useI18n();
  const [confirming, setConfirming] = useState(false);
  const [openWork, setOpenWork] = useState<OpenWork | null>(null);
  const openRequests = useSnapshotData(
    (s) =>
      s.inbox.filter(
        (i) =>
          i.sessionId === session.id &&
          i.status === "open" &&
          (i.kind === "question" || i.kind === "approval"),
      ).length,
    0,
  );
  const mutation = useMutation({
    mutationFn: (workTasks?: WorkTasksArchiveChoice) =>
      client.orchestration.startFresh(
        session.role === "pm" ? "pm" : "orchestrator",
        session.projectId,
        session.id,
        workTasks,
      ),
    onSuccess: ({ session: freshSession, archivedSessionId }, workTasks) => {
      const archivedId = archivedSessionId ?? session.id;
      const archivedAt = new Date().toISOString();
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
        if (!s) return s;
        const archivedSnap = withArchivedSession(s, archivedId, { archivedAt });
        const sessions = archivedSnap.sessions.some((item) => item.id === freshSession.id)
          ? archivedSnap.sessions
          : [...archivedSnap.sessions, freshSession];
        const roleSessions =
          session.role === "pm" && session.projectId
            ? {
                orchestrator: archivedSnap.roleSessions?.orchestrator ?? null,
                pms: {
                  ...(archivedSnap.roleSessions?.pms ?? {}),
                  [session.projectId]: freshSession.id,
                },
              }
            : session.role === "orchestrator"
              ? {
                  orchestrator: freshSession.id,
                  pms: archivedSnap.roleSessions?.pms ?? {},
                }
              : archivedSnap.roleSessions;
        return { ...archivedSnap, sessions, roleSessions };
      });
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      setConfirming(false);
      void openRoleChat(session);
      const { projectId } = session;
      if (session.role === "pm" && projectId) {
        const note = openWork?.stopped
          ? "work.freshLeft"
          : workTasks === "stop"
            ? "work.freshStopped"
            : "work.freshKept";
        toast.success(t("work.freshStarted"), {
          description: openWork ? t(note, { count: openWork.tasks.length }) : undefined,
          action: {
            label: t("work.openArchive"),
            onClick: () =>
              void navigate({
                to: "/projects/$projectId",
                params: { projectId },
                search: { tab: "work", archived: true },
              }),
          },
        });
        return;
      }
      toast.success(t("thread.freshHome"), {
        description: t("thread.freshHomeNote"),
        action: {
          label: t("thread.openEarlier"),
          onClick: () =>
            void navigate({ to: "/sessions/$sessionId", params: { sessionId: archivedId } }),
        },
      });
    },
    onError: (error, workTasks) => {
      const tasks = openWorkTasks(error);
      if (tasks) {
        const stopped = workTasks === "stop";
        if (stopped) void queryClient.invalidateQueries({ queryKey: workTasksKey(session.id) });
        setOpenWork(nextOpenWork(tasks, stopped, openWork));
        return;
      }
      toast.error("Couldn't start fresh", {
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });
  const projectArchived = useProjectArchived(session.projectId);
  const available = isRole(session) && !session.archivedAt;
  return {
    /** Show "Start fresh": the role's current session. */
    available,
    /** Why it can't run right now (null when it can). */
    blocked: available
      ? mutation.isPending
        ? "Starting fresh…"
        : projectArchived
          ? "The project is archived"
          : startFreshBlocked(session, running, openRequests)
      : null,
    open: () => {
      setOpenWork(null);
      setConfirming(true);
    },
    dialog: (
      <StartFreshDialog
        session={session}
        open={confirming}
        onOpenChange={setConfirming}
        pending={mutation.isPending}
        openWork={openWork}
        onConfirm={(workTasks) => mutation.mutate(workTasks)}
      />
    ),
  };
}

function StartFreshDialog({
  session,
  open,
  onOpenChange,
  pending,
  openWork,
  onConfirm,
}: {
  session: Session;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  pending: boolean;
  openWork: OpenWork | null;
  onConfirm: (workTasks?: WorkTasksArchiveChoice) => void;
}) {
  const { t } = useI18n();
  const name = roleName(session);
  if (openWork) {
    const { tasks, stopped } = openWork;
    const count = tasks.length;
    const body = !stopped
      ? "work.archiveBody"
      : unconfirmedStart(tasks)
        ? "work.archiveLeftStart"
        : "work.archiveLeftStop";
    const keep = !stopped
      ? "work.archiveKeep"
      : count > 1
        ? "work.archiveLeftKeepMany"
        : "work.archiveLeftKeep";
    const stopAction = {
      label: t("work.archiveStop"),
      destructive: true,
      onSelect: () => onConfirm("stop"),
    };
    const keepAction = { label: t(keep), onSelect: () => onConfirm("keep") };
    return (
      <OpenWorkDialog
        open={open}
        onOpenChange={onOpenChange}
        pending={pending}
        work={openWork}
        title={t(stopped ? "work.archiveLeftTitle" : "work.archiveTitle", { count })}
        body={t(body)}
        actions={stopped ? [keepAction] : [stopAction, keepAction]}
      />
    );
  }
  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>Start a fresh {name} conversation?</AlertDialogTitle>
          <AlertDialogDescription>
            This conversation is archived and stays readable, but can't be continued. The new one
            starts empty, on the provider and model chosen in settings. Project notes, scheduled
            wake-ups, inbox items and the work the {name} follows carry over.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={pending}>Cancel</AlertDialogCancel>
          <AlertDialogAction
            disabled={pending}
            onClick={(e) => {
              // Closed by `onSuccess`, so a refusal keeps the dialog's context.
              e.preventDefault();
              onConfirm();
            }}
          >
            Start fresh
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
