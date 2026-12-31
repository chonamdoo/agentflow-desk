import type { Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ArchiveRestore, FolderX, Loader2, Pin } from "lucide-react";
import { IssueBadge, PrBadge, ProviderMark } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useArchivedSessions } from "@/lib/archived-sessions";
import { ageShort } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSessionActions } from "@/lib/session-actions";
import { isSessionPinned } from "@/lib/session-filter";
import { cn } from "@/lib/utils";

function ArchivedSessionRowActions({
  session,
  allowUnarchive,
}: {
  session: Session;
  allowUnarchive: boolean;
}) {
  const actions = useSessionActions(session);
  const { t } = useI18n();
  const canReviewWorktreeRemoval =
    Boolean(session.worktreePath) && !session.worktreeRemovedAt && !session.id.startsWith("af:");
  const sessionLabel = session.title ?? session.purpose;

  return (
    <span className="relative z-10 flex flex-wrap items-center justify-end gap-1.5 sm:flex-nowrap">
      {!allowUnarchive && (
        <span className="text-right text-2xs text-[var(--fg4)]">{t("project.readOnly")}</span>
      )}
      {canReviewWorktreeRemoval && (
        <Button
          size="xs"
          variant="outline"
          onClick={actions.reviewWorktreeRemoval}
          data-testid={`review-worktree-removal-${session.id}`}
          aria-label={`${t("worktree.removal.review")} ${sessionLabel}`}
        >
          <FolderX /> {t("worktree.removal.review")}
        </Button>
      )}
      <Button size="xs" variant="outline" asChild>
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: session.id }}
          aria-label={`${t("project.openSession")} ${sessionLabel}`}
        >
          {t("project.openSession")}
        </Link>
      </Button>
      {allowUnarchive && (
        <Button
          size="xs"
          variant="outline"
          onClick={actions.unarchive}
          aria-label={`${t("sessionMenu.unarchive")} ${sessionLabel}`}
        >
          <ArchiveRestore /> {t("sessionMenu.unarchive")}
        </Button>
      )}
    </span>
  );
}

const emptyBox =
  "rounded-xl border border-dashed border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))] px-4 py-6 text-center text-xs text-[var(--fg3,var(--muted-foreground))]";

/**
 * A project's archived sessions (its agents and its PM's earlier conversations), most recently
 * archived first, paged from the server (the snapshot carries only the recent ones).
 */
export function ArchivedSessionsList({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const { data, error, isPending, hasNextPage, isFetchingNextPage, fetchNextPage } =
    useArchivedSessions(projectId);
  const sessions = data?.pages.flatMap((p) => p.sessions) ?? [];
  if (isPending) return <Skeleton className="h-24 rounded-xl" />;
  if (error && sessions.length === 0) {
    return <p className={emptyBox}>{t("project.archivedLoadError", { message: error.message })}</p>;
  }
  if (sessions.length === 0) {
    return <p className={emptyBox}>{t("project.noArchivedSessions")}</p>;
  }
  return (
    <>
      <SessionsList sessions={sessions} />
      {hasNextPage && (
        <div className="flex justify-center pt-3">
          <Button
            variant="outline"
            size="sm"
            onClick={() => void fetchNextPage()}
            disabled={isFetchingNextPage}
          >
            {isFetchingNextPage && <Loader2 className="animate-spin" />}
            {t("project.loadMore")}
          </Button>
        </div>
      )}
    </>
  );
}

export function SessionsList({ sessions }: { sessions: Session[] }) {
  const { lang, t } = useI18n();
  return (
    <div className="lst">
      {sessions.map((s) => (
        <div
          key={s.id}
          data-session-id={s.id}
          className={cn(
            "lrow relative text-[length:var(--t-ui)] transition-[background-color,transform] duration-[var(--dur-2)] ease-[var(--e-spring)] hover:bg-[var(--s2)]/70 active:scale-[0.995]",
            s.archivedAt && "flex flex-wrap items-center gap-x-3 gap-y-2 sm:grid",
          )}
        >
          <span className="g flex w-5 shrink-0 items-center justify-center sm:w-auto">
            <StatusDot status={s.status} />
          </span>
          <span className={cn("min-w-0", s.archivedAt && "flex-1")}>
            <span className="flex items-center gap-2">
              <Link
                to="/sessions/$sessionId"
                params={{ sessionId: s.id }}
                className="truncate font-medium text-[var(--fg)] outline-none after:absolute after:inset-0 focus-visible:after:rounded-md focus-visible:after:ring-2 focus-visible:after:ring-ring"
              >
                {s.title ?? s.purpose}
              </Link>
              {isSessionPinned(s) && (
                <Pin
                  data-testid={`project-session-pin-indicator-${s.id}`}
                  aria-label={t("nav.pinned")}
                  className="size-3 shrink-0 text-[var(--fg3)]"
                />
              )}
              {s.issue && <IssueBadge issue={s.issue} />}
              {s.pr && <PrBadge pr={s.pr} />}
            </span>
            <span className="mt-0.5 block truncate font-mono text-3xs text-[var(--fg4)]">
              {s.workKey}
              {s.branch && ` · ${s.branch}`}
              {s.archivedAt &&
                s.worktreeRemovedAt &&
                ` · ${t("worktree.removal.folderRemovedBadge")}`}
            </span>
          </span>
          <span
            className={cn(
              "flex shrink-0 items-center gap-3",
              s.archivedAt &&
                "w-full flex-wrap justify-end gap-x-3 gap-y-1.5 sm:w-auto sm:flex-nowrap",
            )}
          >
            <span className="hidden text-2xs text-[var(--fg3)] sm:inline">
              {t(`details.status.${s.status}`)}
            </span>
            <span className="hidden items-center gap-1.5 text-2xs text-[var(--fg4)] md:flex">
              <ProviderMark provider={s.provider} />{" "}
              {s.startedBy.kind === "pm" ? "PM" : t(`details.startedBy.${s.startedBy.kind}`)}
            </span>
            {s.archivedAt ? (
              <ArchivedSessionRowActions
                session={s}
                allowUnarchive={s.role !== "pm" && s.role !== "orchestrator"}
              />
            ) : (
              <span className="w-11 text-right font-mono text-2xs text-[var(--fg4)] tabular-nums">
                {ageShort(s.updatedAt, lang)}
              </span>
            )}
          </span>
        </div>
      ))}
    </div>
  );
}
