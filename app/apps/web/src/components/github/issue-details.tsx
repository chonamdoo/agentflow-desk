import type { GithubIssue } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowUpRight,
  ChevronRight,
  CircleCheck,
  CircleDot,
  ExternalLink,
  MessageSquare,
  RefreshCw,
} from "lucide-react";
import type { CSSProperties } from "react";
import { Markdown } from "@/components/thread/markdown";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { cn } from "@/lib/utils";
import { LabelChip } from "./github-bits";

export function IssueDetailsView({
  projectId,
  issueNumber,
  onStartSession,
}: {
  projectId: string;
  issueNumber: number;
  onStartSession?: (issue: GithubIssue) => void;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const {
    data: detail,
    error,
    isLoading,
    isFetching,
    refetch,
  } = useQuery({
    queryKey: ["github", "issue", projectId, issueNumber],
    queryFn: () => client.github.issue(projectId, issueNumber),
    networkMode: "always",
    retry: false,
  });

  if (isLoading) {
    return (
      <div className="space-y-3" data-testid="issue-detail-loading">
        <Skeleton className="h-5 w-2/3" />
        <Skeleton className="h-24" />
      </div>
    );
  }

  const mismatched = Boolean(
    detail && (detail.number !== issueNumber || detail.projectId !== projectId),
  );

  if (error || !detail || mismatched) {
    return (
      <div
        role="alert"
        data-testid="issue-detail-error"
        className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--sunk)] p-4"
      >
        <div className="flex items-start gap-2.5">
          <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--failed)]" />
          <div className="min-w-0 flex-1 space-y-1">
            <p className="text-xs font-medium text-[var(--fg)]">
              {t("github.loadIssueFailed", { number: issueNumber })}
            </p>
            <p className="break-words text-2xs text-[var(--fg3)]">
              {error?.message ?? t("github.issueUnavailable")}
            </p>
            <p className="text-3xs text-[var(--fg4)]">
              {t("github.issueRetryHint", { number: issueNumber })}
            </p>
          </div>
        </div>
        <Button
          size="xs"
          variant="outline"
          data-testid="issue-detail-retry"
          disabled={isFetching}
          className="max-sm:min-h-11"
          onClick={() => {
            void refetch();
          }}
        >
          <RefreshCw className={cn("size-3.5", isFetching && "animate-spin")} />
          {t(isFetching ? "github.retrying" : "update.retry")}
        </Button>
      </div>
    );
  }

  const StateIcon = detail.state === "open" ? CircleDot : CircleCheck;
  const stateTone = detail.state === "open" ? "var(--needs)" : "var(--refusal)";

  return (
    <div className="space-y-5" data-testid="issue-details" data-issue-number={detail.number}>
      <div className="space-y-2.5">
        <button
          type="button"
          onClick={() => platform.openExternal(detail.url)}
          className="group flex w-full items-start gap-2 rounded-[var(--r-sm)] text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)]"
        >
          <span className="min-w-0 flex-1 break-words [overflow-wrap:anywhere] text-[length:var(--t-body)] font-medium text-[var(--fg)] group-hover:underline">
            {detail.title}{" "}
            <span className="font-mono font-normal text-[var(--fg3)]">#{detail.number}</span>
          </span>
          <ExternalLink className="mt-0.5 size-3.5 shrink-0 text-[var(--fg4)]" />
        </button>

        <div className="flex flex-wrap items-center gap-2 text-2xs text-[var(--fg3)]">
          <span className="badge" style={{ "--tone": stateTone } as CSSProperties}>
            <StateIcon className="size-3 shrink-0" />
            <span>{t(detail.state === "open" ? "status.issue.open" : "status.issue.closed")}</span>
          </span>
          <span className="font-mono text-3xs">{detail.author ?? t("github.unassigned")}</span>
          <span className="font-mono text-3xs tabular-nums">
            {t("time.updated", { ago: ago(detail.updatedAt, lang) })}
          </span>
          {detail.labels.map((label) => (
            <LabelChip key={label} name={label} />
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {onStartSession && (
            <Button
              size="xs"
              variant="outline"
              data-testid="issue-detail-start"
              className="max-sm:min-h-11"
              onClick={() => onStartSession(detail)}
            >
              <ChevronRight className="size-3" /> {t("github.start")}
            </Button>
          )}
          {detail.sessionIds.map((sessionId) => (
            <Link
              key={sessionId}
              to="/sessions/$sessionId"
              params={{ sessionId }}
              className="inline-flex items-center gap-1 text-2xs text-[var(--ember)] hover:underline"
            >
              {t("github.sessionShort", { id: sessionId.slice(0, 8) })}
              <ArrowUpRight className="size-3" />
            </Link>
          ))}
        </div>
      </div>

      <section className="space-y-2">
        <h3 className="text-2xs font-medium tracking-wider text-[var(--fg4)] uppercase">
          {t("github.description")}
        </h3>
        {detail.body?.trim() ? (
          <Markdown className="text-[length:var(--t-ui)]">{detail.body}</Markdown>
        ) : (
          <p className="text-xs text-[var(--fg3)]">{t("github.noDescription")}</p>
        )}
      </section>

      <section className="space-y-2">
        <h3 className="text-2xs font-medium tracking-wider text-[var(--fg4)] uppercase">
          {t("github.commentsCount", { count: detail.recentComments.length })}
        </h3>
        {detail.recentComments.length === 0 ? (
          <p className="text-xs text-[var(--fg3)]">{t("github.noComments")}</p>
        ) : (
          <div className="space-y-2">
            {detail.recentComments.map((comment) => (
              <div
                key={comment.id}
                className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2"
              >
                <div className="flex items-center gap-2 text-2xs">
                  <MessageSquare className="size-3 text-[var(--fg4)]" />
                  <span className="font-medium text-[var(--fg)]">
                    {comment.author ?? t("github.someone")}
                  </span>
                  <span className="ml-auto font-mono text-3xs text-[var(--fg4)]">
                    {ago(comment.createdAt, lang)}
                  </span>
                </div>
                <p className="mt-1 whitespace-pre-wrap break-words text-xs text-[var(--fg2)]">
                  {comment.body}
                </p>
              </div>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
