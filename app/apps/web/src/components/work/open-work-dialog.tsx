import type { ReactNode } from "react";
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
import { useI18n } from "@/lib/i18n";
import { elapsedLabel, type OpenWork, taskLine } from "@/lib/work-tasks";
import { WorkStatusBadge } from "./work-status";

export interface OpenWorkAction {
  label: string;
  destructive?: boolean;
  onSelect: () => void;
}

export function OpenWorkDialog({
  open,
  onOpenChange,
  pending,
  work,
  title,
  body,
  actions,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  pending: boolean;
  work: OpenWork;
  title: string;
  body: ReactNode;
  actions: readonly OpenWorkAction[];
}) {
  const { t } = useI18n();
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
        {work.tasks.length > 0 && (
          <ul
            data-testid="open-work-tasks"
            className="grid max-h-[40vh] gap-[var(--s1u)] overflow-y-auto text-[length:var(--t-ui)] text-fg"
          >
            {work.tasks.map((task) => (
              <li
                key={task.id}
                className="flex min-w-0 items-center gap-2.5 rounded-[var(--r-md)] bg-s2 px-3 py-2"
              >
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate font-medium">{task.title}</span>
                  <span className="truncate text-2xs text-fg3">
                    {[
                      task.fromArchivedChat ? t("work.fromArchivedChat") : taskLine(task, t),
                      elapsedLabel(task, work.at, t),
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                  </span>
                </span>
                <WorkStatusBadge status={task.status} />
              </li>
            ))}
          </ul>
        )}
        {work.unread && work.tasks.length > 0 && (
          <p role="status" className="text-2xs text-fg3">
            {t("work.unread")}
          </p>
        )}
        {work.retried && (
          <p role="status" className="text-2xs text-fg3">
            {t("work.stillNotStopped")}
          </p>
        )}
        <AlertDialogFooter className="sm:flex-wrap">
          <AlertDialogCancel disabled={pending}>{t("work.cancel")}</AlertDialogCancel>
          {actions.map((action) => (
            <AlertDialogAction
              key={action.label}
              variant={action.destructive ? "destructive" : "default"}
              disabled={pending}
              onClick={(event) => {
                event.preventDefault();
                action.onSelect();
              }}
            >
              {action.label}
            </AlertDialogAction>
          ))}
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
