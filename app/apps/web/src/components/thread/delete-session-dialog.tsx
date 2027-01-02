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

const SCHEDULE_CASCADE_PREFIXES = [
  "session_has_active_schedules:",
  "schedule_revision_conflict:",
] as const;

function stripScheduleCascadePrefix(failure: string): string | null {
  for (const prefix of SCHEDULE_CASCADE_PREFIXES) {
    if (failure.startsWith(prefix)) return failure.slice(prefix.length);
  }
  return null;
}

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
  const [cascadeInfo, setCascadeInfo] = useState<{
    readonly revision: string;
    readonly activeSchedules: readonly { readonly id: string; readonly title: string }[];
  } | null>(null);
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
        {cascadeInfo && (
          <div
            role="alert"
            data-testid="delete-session-cascade-schedules-warning"
            className="space-y-1 text-[length:var(--t-2xs)] text-[var(--needs)]"
          >
            <p>
              {isKo
                ? `이 대화에 켜져 있는 스레드 자동화 예약 ${cascadeInfo.activeSchedules.length}개가 있습니다. 계속 삭제하면 연결된 예약도 함께 지워집니다.`
                : `This conversation has ${cascadeInfo.activeSchedules.length} active thread schedule(s). Confirming will permanently delete them too.`}
            </p>
            {cascadeInfo.activeSchedules.length > 0 && (
              <ul className="list-disc pl-4 text-[var(--fg2)]">
                {cascadeInfo.activeSchedules.map((item) => (
                  <li key={item.id} className="truncate">
                    {item.title}
                  </li>
                ))}
              </ul>
            )}
          </div>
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
              const req = cascadeInfo
                ? { cascadeSchedules: true, expectedSchedulesRevision: cascadeInfo.revision }
                : undefined;
              void actions.deleteSession(req).then(async (failure) => {
                if (!failure) {
                  onClose();
                  return;
                }
                const cascadeDetail = stripScheduleCascadePrefix(failure);
                if (cascadeDetail !== null) {
                  const latest = await listSessionSchedules(session.id).catch(() => null);
                  if (latest?.schedulesRevision) {
                    const activeSchedules = latest.schedules
                      .filter((item) => item.state === "active")
                      .map((item) => ({ id: item.id, title: item.title }));
                    setCascadeInfo({
                      revision: latest.schedulesRevision,
                      activeSchedules,
                    });
                    setError(
                      failure.startsWith("schedule_revision_conflict:")
                        ? isKo
                          ? "예약 목록이 방금 바뀌어 최신 목록으로 다시 불러왔어요. 확인 후 한 번 더 눌러 주세요."
                          : "Schedules changed; refreshed the latest list. Review and confirm again."
                        : null,
                    );
                    return;
                  }
                  setError(cascadeDetail);
                  return;
                }
                setError(failure);
              });
            }}
          >
            {actions.deleting
              ? t("sessionMenu.deleting")
              : cascadeInfo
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
