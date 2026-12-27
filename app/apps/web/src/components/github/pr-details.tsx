import type { GithubPrDetails } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowUpRight,
  ExternalLink,
  GitMerge,
  MessageSquare,
  RefreshCw,
} from "lucide-react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { Markdown } from "@/components/thread/markdown";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { useSession } from "@/lib/queries";
import { cn } from "@/lib/utils";
import {
  CheckIcon,
  CheckLabel,
  ChecksBadge,
  PrStateBadge,
  ReviewDecisionBadge,
} from "./github-bits";
import { PrFiles, PrFilesToggle, useOpenFiles } from "./pr-files";

function Section({
  title,
  action,
  children,
}: {
  title: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="space-y-2">
      <div className="flex min-h-5 items-center gap-2">
        <h3 className="flex-1 text-2xs font-medium tracking-wider text-muted-foreground uppercase">
          {title}
        </h3>
        {action}
      </div>
      {children}
    </section>
  );
}

/** Merge (squash) when the PR is open, not conflicting and checks did not fail. */
function MergeButton({ pr }: { pr: GithubPrDetails }) {
  const { t } = useI18n();
  const client = useClient();
  const queryClient = useQueryClient();
  const headSha = pr.headSha?.trim() || null;
  const merge = useMutation({
    mutationFn: () => {
      if (!headSha) throw new Error(t("github.missingHeadSha"));
      return client.github.merge(pr.id, { method: "squash", sha: headSha });
    },
    onSuccess: (r) => {
      if (r.merged) toast.success(t("github.merged", { number: pr.number }));
      else toast.error(t("github.mergeRefused"));
      void queryClient.invalidateQueries({ queryKey: ["github"] });
    },
    onError: (e) => toast.error(t("github.mergeFailed"), { description: e.message }),
  });
  if (pr.state !== "open") return null;
  const blocked =
    !headSha ||
    pr.mergeable === "conflicting" ||
    pr.checks.state === "failure" ||
    pr.checks.state === "pending";
  const why = !headSha
    ? t("github.missingHeadSha")
    : pr.mergeable === "conflicting"
      ? t("github.hasConflicts")
      : pr.checks.state === "failure"
        ? t("github.checksFailed")
        : pr.checks.state === "pending"
          ? t("github.checksRunning")
          : t("github.squashAndMerge");
  return (
    <Button
      size="sm"
      className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
      onClick={() => merge.mutate()}
      disabled={blocked || merge.isPending}
      title={why}
    >
      <GitMerge /> {t(merge.isPending ? "github.merging" : "github.squashAndMerge")}
    </Button>
  );
}

function LinkedSession({ sessionId }: { sessionId: string }) {
  const { t } = useI18n();
  const session = useSession(sessionId);
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId }}
      className="inline-flex items-center gap-1 text-2xs text-primary hover:underline"
    >
      {t("github.sessionNamed", {
        name: session?.title ?? session?.purpose ?? sessionId.slice(0, 8),
      })}
      <ArrowUpRight className="size-3" />
    </Link>
  );
}

/**
 * Live PR details (§9): state, checks, reviews, files changed (each with its diff), linked
 * session and merge.
 */
export function PrDetailsView({
  prId,
  showSession = true,
}: {
  prId: string;
  showSession?: boolean;
}) {
  const { lang, t } = useI18n();
  const client = useClient();
  const files = useOpenFiles();
  const {
    data: pr,
    error,
    isLoading,
    isFetching,
    refetch,
  } = useQuery({
    queryKey: ["github", "pr", prId],
    queryFn: () => client.github.pr(prId),
    refetchInterval: 30_000,
    networkMode: "always",
    retry: false,
  });
  if (isLoading)
    return (
      <div className="space-y-2" data-testid="pr-detail-loading">
        <Skeleton className="h-5 w-2/3" />
        <Skeleton className="h-24" />
      </div>
    );
  const mismatched = Boolean(pr && pr.id !== prId);
  if (error || !pr || mismatched)
    return (
      <div
        role="alert"
        data-testid="pr-detail-error"
        className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line-2)] bg-[var(--sunk)] p-4"
      >
        <div className="flex items-start gap-2.5">
          <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--failed)]" />
          <div className="min-w-0 flex-1 space-y-1">
            <p className="text-xs font-medium text-[var(--fg)]">{t("github.loadPrFailed")}</p>
            <p className="break-words text-2xs text-[var(--fg3)]">
              {error?.message ?? t("github.prNotFound")}
            </p>
            <p className="text-3xs text-[var(--fg4)]">{t("github.prRetryHint")}</p>
          </div>
        </div>
        <Button
          size="xs"
          variant="outline"
          data-testid="pr-detail-retry"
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

  return (
    <div className="space-y-5" data-testid="pr-details">
      <div className="space-y-2">
        <button
          type="button"
          onClick={() => platform.openExternal(pr.url)}
          className="group flex w-full items-start gap-2 text-left"
        >
          <span className="flex-1 text-[length:var(--t-body)] font-medium group-hover:underline">
            {pr.title} <span className="font-normal text-muted-foreground">#{pr.number}</span>
          </span>
          <ExternalLink className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" />
        </button>
        <div className="flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
          <PrStateBadge state={pr.state} />
          <ChecksBadge checks={pr.checks} />
          <ReviewDecisionBadge decision={pr.reviewDecision} />
          <span className="text-diff-add">+{pr.additions}</span>
          <span className="text-diff-del">−{pr.deletions}</span>
          <code className="truncate font-mono text-3xs">
            {pr.headBranch} → {pr.baseBranch}
          </code>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <MergeButton pr={pr} />
          {pr.mergeable === "conflicting" && (
            <span className="text-2xs text-status-failed">{t("github.mergeConflicts")}</span>
          )}
          {showSession && pr.sessionId && <LinkedSession sessionId={pr.sessionId} />}
          {pr.linkedIssues.length > 0 && (
            <span className="text-2xs text-muted-foreground">
              {t("github.closes", { issues: pr.linkedIssues.map((n) => `#${n}`).join(", ") })}
            </span>
          )}
        </div>
      </div>

      <Section title={t("github.checksCount", { count: pr.checks.total })}>
        {pr.checks.total === 0 ? (
          <p className="text-xs text-muted-foreground">{t("github.noChecks")}</p>
        ) : (
          <div className="divide-y divide-border rounded-lg border border-border">
            {pr.checks.checks.map((c) => (
              <button
                key={c.name}
                type="button"
                disabled={!c.url}
                onClick={() => c.url && platform.openExternal(c.url)}
                className="flex w-full items-center gap-2 px-3 py-1.5 text-left text-[length:var(--t-ui)] enabled:hover:bg-accent/40"
              >
                <CheckIcon status={c.status} conclusion={c.conclusion} />
                <span className="flex-1 truncate font-mono text-[length:var(--t-2xs)]">
                  {c.name}
                </span>
                <CheckLabel status={c.status} conclusion={c.conclusion} />
              </button>
            ))}
          </div>
        )}
      </Section>

      <Section title={t("github.reviewsCount", { count: pr.reviews.length })}>
        {pr.reviews.length === 0 ? (
          <p className="text-xs text-muted-foreground">{t("github.noReviews")}</p>
        ) : (
          <div className="space-y-2">
            {pr.reviews.map((r) => (
              <div key={r.id} className="rounded-lg border border-border px-3 py-2">
                <div className="flex items-center gap-2 text-2xs">
                  <MessageSquare className="size-3 text-muted-foreground" />
                  <span className="font-medium">{r.author ?? t("github.someone")}</span>
                  <span
                    className={cn(
                      "text-muted-foreground",
                      r.state === "approved" && "text-status-done",
                      r.state === "changes_requested" && "text-status-failed",
                    )}
                  >
                    {r.state.replace("_", " ")}
                  </span>
                  {r.submittedAt && (
                    <span className="ml-auto text-muted-foreground">
                      {ago(r.submittedAt, lang)}
                    </span>
                  )}
                </div>
                {r.body && <p className="mt-1 text-xs text-muted-foreground">{r.body}</p>}
              </div>
            ))}
          </div>
        )}
      </Section>

      <Section
        title={t("github.filesChangedCount", { count: pr.changedFiles })}
        action={<PrFilesToggle pr={pr} open={files.open} onChange={files.setOpen} />}
      >
        <PrFiles pr={pr} open={files.open} onToggle={files.toggle} />
      </Section>

      {pr.body.trim() && (
        <Section title={t("github.description")}>
          <Markdown className="text-[length:var(--t-ui)]">{pr.body}</Markdown>
        </Section>
      )}
    </div>
  );
}
