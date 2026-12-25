import type { Session } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, ChevronUp } from "lucide-react";
import { toast } from "sonner";
import { ProviderMark } from "@/components/common/bits";
import { Button } from "@/components/ui/design-system";
import { useClient } from "@/lib/api";
import { isWorkTaskDoneError } from "@/lib/api/work-tasks-api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import { useRightPanelView } from "@/lib/right-panel";
import { workTasksKey } from "@/lib/work-task-events";
import {
  hasStartedTasks,
  kindLabel,
  stripSummary,
  taskForSession,
  taskLine,
  useUnreadAnswers,
} from "@/lib/work-tasks";
import { useLayoutStore } from "@/stores/layout";
import { PmChatLink } from "./work-link";
import { ToneDot, WorkStatusBadge } from "./work-status";

export function WorkSessionHeader({ session }: { session: Session }) {
  const { lang, t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const { work, open } = useRightPanelView(session);
  const { ownerId, board } = work;
  const unread = useUnreadAnswers(board, session.id === ownerId);
  const task = taskForSession(board, session.id);
  const taskId = task?.id;
  const capabilities = useCapabilities();
  const available = isCapabilityAvailable(capabilities, "sessions.pm_work_tasks");
  const resume = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: () => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      if (!available || !client.workTasks || !ownerId || !taskId) {
        return Promise.reject(new Error(t("work.loadError")));
      }
      return client.workTasks.resume(ownerId, taskId);
    },
    onError: (error) => {
      if (isWorkTaskDoneError(error)) toast(t("work.alreadyDone"));
      else toast.error(t("work.resumeError"), { description: error.message });
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: workTasksKey(ownerId ?? "") }),
  });
  if (!board || !task || session.id === ownerId) return null;
  const kind = kindLabel(task.kind, t);
  const assigned = kind ? t("work.assignedKind", { kind }) : t("work.assigned");
  return (
    <div className="mx-auto flex w-full max-w-[46rem] shrink-0 flex-col gap-2 px-3 pt-3 sm:px-6">
      {open ? null : (
        <PmChatLink
          projectId={board.projectId}
          data-testid="work-back-to-pm"
          className="flex w-fit items-center gap-1.5 rounded-[var(--r-md)] px-2 py-1 text-[length:var(--t-ui)] font-medium text-fg2 hover:bg-s2 hover:text-fg pointer-coarse:min-h-[var(--sz-control-lg)]"
        >
          <ArrowLeft className="size-4" aria-hidden="true" />
          {unread > 0 ? t("work.backToPmNew", { count: unread }) : t("work.backToPm")}
        </PmChatLink>
      )}
      <section
        aria-label={t("work.assigned")}
        data-testid="work-assigned"
        className="flex items-center gap-3 rounded-[var(--r-xl)] border border-line bg-s1 px-4 py-3"
      >
        {task.provider ? <ProviderMark provider={task.provider} className="size-5" /> : null}
        <div className="min-w-0 flex-1">
          <h2 className="truncate text-sm font-semibold text-fg">{task.title}</h2>
          <p className="truncate text-2xs text-fg3">
            {[assigned, task.model, taskLine(task, t)].filter(Boolean).join(" · ")}
          </p>
        </div>
        {task.status === "paused" && task.canResume ? (
          <Button size="sm" disabled={resume.isPending} onClick={() => resume.mutate()}>
            {t("work.resume")}
          </Button>
        ) : null}
        <WorkStatusBadge status={task.status} />
      </section>
    </div>
  );
}

export function WorkStrip({ session }: { session: Session }) {
  const { t } = useI18n();
  const { work, open } = useRightPanelView(session);
  const openTab = useLayoutStore((s) => s.openRightTab);
  const { board } = work;
  if (open || !board || !hasStartedTasks(board)) return null;
  const { tone, text } = stripSummary(board.tasks, t);
  return (
    <div className="mx-auto w-full max-w-[46rem] px-3 pb-2 sm:px-6">
      <button
        type="button"
        data-testid="work-strip"
        aria-label={t("work.openList", { summary: text })}
        onClick={() => openTab("work")}
        className="flex w-full items-center gap-2 rounded-[var(--r-lg)] border border-line bg-s1 px-3 py-2 text-left text-[length:var(--t-ui)] text-fg shadow-[var(--lift-1)] transition-colors hover:bg-s2 pointer-coarse:min-h-[var(--sz-control-lg)]"
      >
        <ToneDot tone={tone} />
        <span className="min-w-0 flex-1 truncate">{text}</span>
        <ChevronUp className="size-4 text-fg3" aria-hidden="true" />
      </button>
    </div>
  );
}
