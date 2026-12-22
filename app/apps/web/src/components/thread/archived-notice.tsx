import type { Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Archive } from "lucide-react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useSessionActions } from "@/lib/session-actions";

export const isRoleSession = ({ role }: Pick<Session, "role">) =>
  role === "orchestrator" || role === "pm";

export function ArchivedNotice({ session }: { session: Session }) {
  const { t } = useI18n();
  const { unarchive } = useSessionActions(session);
  const role = isRoleSession(session);
  return (
    <div className="mx-auto w-full max-w-[46rem] px-3 pb-3 sm:px-6 sm:pb-5">
      <div
        role="status"
        data-testid="archived-notice"
        className="flex flex-wrap items-center gap-3 rounded-2xl border border-border bg-muted/40 px-4 py-3 text-sm text-muted-foreground"
      >
        <Archive className="size-4 shrink-0" aria-hidden="true" />
        <span className="min-w-0 flex-1">
          {t(role ? "thread.archivedRole" : "thread.archivedReadonly")}
        </span>
        {role ? (
          <Button asChild variant="outline" size="sm">
            {session.role === "pm" && session.projectId ? (
              <Link to="/projects/$projectId/pm" params={{ projectId: session.projectId }}>
                {t("thread.openCurrentPm")}
              </Link>
            ) : (
              <Link to="/">{t("thread.openCurrent")}</Link>
            )}
          </Button>
        ) : (
          <Button variant="outline" size="sm" onClick={unarchive}>
            {t("thread.unarchive")}
          </Button>
        )}
      </div>
    </div>
  );
}
