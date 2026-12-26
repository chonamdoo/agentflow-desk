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
import { useI18n } from "@/lib/i18n";
import type { useSessionActions } from "@/lib/session-actions";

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
  const { t } = useI18n();
  const [error, setError] = useState<string | null>(null);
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
            variant="destructive"
            data-testid="confirm-permanent-delete-btn"
            disabled={actions.deleteBlocked !== null}
            onClick={(event) => {
              event.preventDefault();
              void actions.deleteSession().then((failure) => {
                if (failure) setError(failure);
                else onClose();
              });
            }}
          >
            {actions.deleting ? t("sessionMenu.deleting") : t("sessionMenu.deleteConfirm")}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
