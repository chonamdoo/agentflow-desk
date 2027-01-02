import type { Session } from "@codeden/contracts";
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
import { listSessionSchedules } from "@/components/workbench/session-schedules-api";
import { useI18n } from "@/lib/i18n";
import type { useSessionActions } from "@/lib/session-actions";

const SCHEDULE_CASCADE_PREFIX = "session_has_schedules:";

export function DeleteSessionDialog({
  session,
  title,
  actions,
  onClose,
}: {
  session: Session;
  title: string;
  actions: Pick<
    ReturnType<typeof useSessionActions>,
    "deleting" | "deleteBlocked" | "deleteSession"
  >;
  onClose: () => void;
}) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const [error, setError] = useState<string | null>(null);
  const [cascadeRevision, setCascadeRevision] = useState<string | null>(null);
  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        if (!open && !actions.deleting) onClose();
      }}
    >
      <AlertDialogContent data-testid={`permanent-delete-dialog-${session.id}`}>
        <AlertDialogHeader>
          <AlertDialogTitle>{t("sessionMenu.deleteTitle")}</AlertDialogTitle>
          <AlertDialogDescription>
            <strong className="line-clamp-2 wrap-anywhere font-semibold text-foreground">
              {title}
            </strong>
            {t("sessionMenu.deleteBody")}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {cascadeRevision && (
          <p
            role="alert"
            data-testid="delete-session-cascade-schedules-warning"
            className="text-[length:var(--t-2xs)] text-[var(--needs)]"
          >
            {isKo
              ? "이 대화에 연결된 스레드 자동화 예약이 있습니다. 계속 삭제하면 연결된 예약도 함께 지워집니다."
              : "This conversation has thread schedules. Confirming will permanently delete those schedules too."}
          </p>
        )}
        {error ? (
          <p role="alert" className="text-[length:var(--t-2xs)] text-[var(--failed)]">
            {error}
          </p>
        ) : actions.deleteBlocked && !actions.deleting ? (
          <p role="status" className="text-[length:var(--t-2xs)] text-muted-foreground">
            {actions.deleteBlocked}
          </p>
        ) : null}
        <AlertDialogFooter>
          <AlertDialogCancel disabled={actions.deleting}>{t("ambient.cancel")}</AlertDialogCancel>
          <AlertDialogAction
            data-testid="confirm-permanent-delete-btn"
            disabled={actions.deleteBlocked !== null}
            onClick={(event) => {
              event.preventDefault();
              const req = cascadeRevision
                ? { cascadeSchedules: true, expectedSchedulesRevision: cascadeRevision }
                : undefined;
              void actions.deleteSession(req).then(async (failure) => {
                if (!failure) {
                  onClose();
                  return;
                }
                if (failure.startsWith(SCHEDULE_CASCADE_PREFIX)) {
                  const detail = failure.slice(SCHEDULE_CASCADE_PREFIX.length);
                  const latest = await listSessionSchedules(session.id).catch(() => null);
                  if (latest?.schedulesRevision) {
                    setCascadeRevision(latest.schedulesRevision);
                    setError(null);
                    return;
                  }
                  setError(detail);
                  return;
                }
                setError(failure);
              });
            }}
          >
            {actions.deleting
              ? t("sessionMenu.deleting")
              : cascadeRevision
                ? isKo
                  ? "예약까지 함께 삭제"
                  : "Delete with schedules"
                : t("sessionMenu.deleteConfirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
