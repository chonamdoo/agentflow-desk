import type { Session, Snapshot } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useRouter } from "@tanstack/react-router";
import { Archive } from "lucide-react";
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
import { WorkStatusBadge } from "@/components/work/work-status";
import { useClient } from "@/lib/api";
import { notStoppedCount, type WorkTasksArchiveChoice } from "@/lib/api/work-tasks-api";
import { useI18n } from "@/lib/i18n";
import { snapshotKey, useProjectArchived, useSnapshotData } from "@/lib/queries";
import { withArchivedSession } from "@/lib/snapshot-reducer";
import { workTasksKey } from "@/lib/work-task-events";
import {
  elapsedLabel,
  findOpenWork,
  type OpenWork,
  taskLine,
  useWorkTasksAvailable,
} from "@/lib/work-tasks";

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

/** The role chat's own page: the project's PM, or the orchestrator's conversation. */
function useOpenRoleChat() {
  const navigate = useNavigate();
  const router = useRouter();
  return (session: Session) => {
    if (session.role === "pm" && session.projectId) {
      return navigate({ to: "/projects/$projectId/pm", params: { projectId: session.projectId } });
    }
    if (router.state.location.pathname !== "/home") {
      return navigate({ to: "/sessions/$sessionId", params: { sessionId: session.id } });
    }
  };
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
      void openRoleChat(freshSession);
      const { projectId } = session;
      if (openWork && projectId) {
        const { left, tasks } = openWork;
        const count = left === undefined ? tasks.length : workTasks === "stop" ? 0 : left;
        const note =
          workTasks === "stop"
            ? "work.freshStopped"
            : left === undefined
              ? "work.freshKept"
              : "work.freshLeft";
        toast.success(t("work.freshStarted"), {
          description: count > 0 ? t(note, { count }) : undefined,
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
      toast.success(`Started a fresh ${roleName(session)} conversation`, {
        description: "The earlier one is archived and read-only.",
        action: {
          label: "Open earlier",
          onClick: () =>
            void navigate({ to: "/sessions/$sessionId", params: { sessionId: archivedId } }),
        },
      });
    },
    onError: (error) => {
      const left = notStoppedCount(error);
      if (openWork && left !== null) {
        void queryClient.invalidateQueries({ queryKey: workTasksKey(session.id) });
        const retried = openWork.left !== undefined;
        setOpenWork({ tasks: [], unread: false, at: Date.now(), left, retried });
        return;
      }
      toast.error("Couldn't start fresh", {
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });
  const workOn = useWorkTasksAvailable();
  const lookUpWork = useMutation({
    mutationFn: () => findOpenWork(client.workTasks, session.id),
  });
  const pending = lookUpWork.isPending || mutation.isPending;
  const projectArchived = useProjectArchived(session.projectId);
  const available = isRole(session) && !session.archivedAt;
  return {
    /** Show "Start fresh": the role's current session. */
    available,
    /** Why it can't run right now (null when it can). */
    blocked: available
      ? pending
        ? "Starting fresh…"
        : projectArchived
          ? "The project is archived"
          : startFreshBlocked(session, running, openRequests)
      : null,
    open: () => {
      lookUpWork.reset();
      setOpenWork(null);
      setConfirming(true);
    },
    dialog: (
      <StartFreshDialog
        session={session}
        open={confirming}
        onOpenChange={(next) => {
          if (!next) lookUpWork.reset();
          setConfirming(next);
        }}
        pending={pending}
        openWork={openWork}
        onAsk={() =>
          session.role === "pm" && workOn
            ? lookUpWork.mutate(undefined, {
                onSuccess: (work) => {
                  if (work) setOpenWork(work);
                  else mutation.mutate(undefined);
                },
              })
            : mutation.mutate(undefined)
        }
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
  onAsk,
  onConfirm,
}: {
  session: Session;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  pending: boolean;
  openWork: OpenWork | null;
  onAsk: () => void;
  onConfirm: (workTasks?: WorkTasksArchiveChoice) => void;
}) {
  const { t } = useI18n();
  const name = roleName(session);
  if (openWork) {
    const { tasks, unread, left, retried, at } = openWork;
    const count = left ?? tasks.length;
    const [title, body] =
      left !== undefined
        ? [t("work.archiveLeftTitle", { count }), t("work.freshNotStarted")]
        : count === 0
          ? [t("work.unreadTitle"), t("work.unread")]
          : [t("work.archiveTitle", { count }), t("work.archiveBody")];
    return (
      <AlertDialog
        open={open}
        onOpenChange={(next) => {
          if (!pending) onOpenChange(next);
        }}
      >
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{title}</AlertDialogTitle>
            <AlertDialogDescription>{body}</AlertDialogDescription>
          </AlertDialogHeader>
          {tasks.length > 0 && (
            <ul
              data-testid="open-work-tasks"
              className="grid max-h-[40vh] gap-[var(--s1u)] overflow-y-auto text-[length:var(--t-ui)] text-fg"
            >
              {tasks.map((task) => (
                <li
                  key={task.id}
                  className="flex min-w-0 items-center gap-2.5 rounded-[var(--r-md)] bg-s2 px-3 py-2"
                >
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="truncate font-medium">{task.title}</span>
                    <span className="truncate text-2xs text-fg3">
                      {[taskLine(task, t), elapsedLabel(task, at, t)].filter(Boolean).join(" · ")}
                    </span>
                  </span>
                  <WorkStatusBadge status={task.status} />
                </li>
              ))}
            </ul>
          )}
          {unread && count > 0 && (
            <p role="status" className="text-2xs text-fg3">
              {t("work.unread")}
            </p>
          )}
          {retried && (
            <p role="status" className="text-2xs text-fg3">
              {t("work.stillNotStopped")}
            </p>
          )}
          <AlertDialogFooter>
            <AlertDialogCancel disabled={pending}>{t("work.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              variant={left === undefined ? "destructive" : "default"}
              disabled={pending}
              onClick={(event) => {
                event.preventDefault();
                onConfirm("stop");
              }}
            >
              {t(left === undefined ? "work.archiveStop" : "work.retryStop")}
            </AlertDialogAction>
            <AlertDialogAction
              disabled={pending}
              onClick={(event) => {
                event.preventDefault();
                onConfirm();
              }}
            >
              {t(left === undefined ? "work.archiveKeep" : "work.archiveLeftKeep")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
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
          <AlertDialogCancel disabled={pending}>{t("ambient.cancel")}</AlertDialogCancel>
          <AlertDialogAction
            disabled={pending}
            onClick={(e) => {
              // Closed by `onSuccess`, so a refusal keeps the dialog's context.
              e.preventDefault();
              onAsk();
            }}
          >
            Start fresh
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/**
 * In place of the composer on an archived orchestrator or PM conversation: it is read-only
 * (a newer session holds the role), with a link to the current one.
 */
export function ArchivedRoleNotice({ session }: { session: Session }) {
  const name = session.role === "pm" ? "project manager" : "orchestrator";
  const orchestratorId = useSnapshotData((s) => s.roleSessions?.orchestrator ?? null, null);
  return (
    <div className="mx-auto flex w-full max-w-[46rem] items-center gap-2.5 px-6 pb-4">
      <p className="flex flex-1 items-center gap-2 rounded-xl border border-dashed border-border px-3.5 py-2.5 text-xs text-muted-foreground">
        <Archive className="size-3.5 shrink-0" />
        <span className="min-w-0 flex-1">
          An earlier {name} conversation, archived and read-only.{" "}
          {session.role === "pm" && session.projectId ? (
            <Link
              to="/projects/$projectId/pm"
              params={{ projectId: session.projectId }}
              className="text-foreground underline-offset-2 hover:underline"
            >
              Open the current one
            </Link>
          ) : orchestratorId ? (
            <Link
              to="/sessions/$sessionId"
              params={{ sessionId: orchestratorId }}
              className="text-foreground underline-offset-2 hover:underline"
            >
              Open the current one
            </Link>
          ) : null}
        </span>
      </p>
    </div>
  );
}

/** An archived orchestrator or PM conversation: read-only (§8.1). */
export const isArchivedRole = (session: Pick<Session, "role" | "archivedAt">) =>
  isRole(session) && Boolean(session.archivedAt);
