import type { Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Archive } from "lucide-react";
import { useRef } from "react";
import { Button } from "@/components/ui/button";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { useSessionActions } from "@/lib/session-actions";
import { useComposerBounds } from "@/lib/toast-placement";
import { getDraft, useComposerStore } from "@/stores/composer";

export const isRoleSession = ({ role }: Pick<Session, "role">) =>
  role === "orchestrator" || role === "pm";

export function ArchivedNotice({ session }: { session: Session }) {
  const { t } = useI18n();
  const { unarchive } = useSessionActions(session);
  const isMain = session.role === "orchestrator";
  const isPm = session.role === "pm";
  const orchestratorId = useSnapshotData((s) => s.roleSessions?.orchestrator ?? null, null);
  const draft = useComposerStore((s) => getDraft(s, session.id).text.trim());
  const box = useRef<HTMLDivElement>(null);
  useComposerBounds(box);
  return (
    <div className="mx-auto w-full max-w-[46rem] px-3 pb-3 sm:px-6 sm:pb-5">
      <div
        ref={box}
        role="status"
        data-testid="archived-notice"
        className="flex flex-wrap items-center gap-3 rounded-2xl border border-border bg-muted/40 px-4 py-3 text-sm text-muted-foreground"
      >
        <span className="flex min-w-0 flex-1 basis-64 items-start gap-3">
          <Archive className="mt-0.5 size-4 shrink-0" aria-hidden="true" />
          <span className="min-w-0">
            {t(isMain ? "thread.archivedRole" : "thread.archivedReadonly")}
            {draft ? ` ${t("thread.archivedDraft")}` : null}
          </span>
        </span>
        {draft ? (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void copyWithFeedback(draft, t("thread.draftCopied"))}
          >
            {t("thread.copyDraft")}
          </Button>
        ) : null}
        {isMain ? null : (
          <Button variant="outline" size="sm" onClick={unarchive}>
            {t("thread.unarchive")}
          </Button>
        )}
        {isPm && session.projectId ? (
          <Button asChild variant="outline" size="sm">
            <Link to="/projects/$projectId/pm" params={{ projectId: session.projectId }}>
              {t("thread.openCurrentPm")}
            </Link>
          </Button>
        ) : isMain && orchestratorId ? (
          <Button asChild variant="outline" size="sm">
            <Link to="/sessions/$sessionId" params={{ sessionId: orchestratorId }}>
              {t("thread.openCurrent")}
            </Link>
          </Button>
        ) : null}
      </div>
    </div>
  );
}
