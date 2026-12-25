import type {
  GitHubPrRef,
  GithubChecksSummary,
  GithubConnection,
  ReviewDecision,
} from "@codeden/contracts";
import { GitPullRequest } from "lucide-react";
import type { ReactNode } from "react";
import {
  CHECK_STATES,
  checkState,
  checksBreakdown,
  summaryLabel,
  summaryState,
} from "@/lib/github-checks";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { CheckGlyph, checkToneClass } from "./check-glyph";

/** Thin segmented bar of a PR's checks: passed, failed, running, queued, then the rest. */
function ChecksBar({ checks }: { checks: GithubChecksSummary }) {
  const b = checksBreakdown(checks.checks);
  const segments = [
    { n: b.passed, cls: "bg-status-done" },
    { n: b.failed, cls: "bg-status-failed" },
    { n: b.running, cls: "bg-status-running motion-safe:animate-pulse" },
    { n: b.queued, cls: "bg-status-waiting/60" },
    { n: b.other, cls: "bg-muted-foreground/35" },
  ].filter((s) => s.n > 0);
  return (
    <span className="flex h-1 w-10 gap-px overflow-hidden rounded-full" aria-hidden>
      {segments.map((s) => (
        <span
          key={s.cls}
          className={cn("h-full transition-[flex-grow] duration-500", s.cls)}
          style={{ flexGrow: s.n }}
        />
      ))}
    </span>
  );
}

/**
 * Combined checks state: a spinner while any check runs, a tick or cross once they finish,
 * optionally with `3/4` and a small progress bar while they're not all green.
 */
export function ChecksBadge({
  checks,
  withCount = true,
  className,
}: {
  checks: GithubChecksSummary;
  withCount?: boolean;
  className?: string;
}) {
  useI18n();
  const state = summaryState(checks);
  const label = summaryLabel(checks);
  return (
    <span
      className={cn("inline-flex items-center gap-1.5 text-2xs tabular-nums", className)}
      title={label}
      data-checks={checks.state}
    >
      <CheckGlyph state={state} title={label} />
      {withCount && checks.total > 0 && (
        <>
          {checks.state !== "success" && checks.checks.length > 0 && <ChecksBar checks={checks} />}
          <span
            className={checks.state === "success" ? "text-status-done" : "text-muted-foreground"}
          >
            {checks.passed}/{checks.total}
          </span>
        </>
      )}
    </span>
  );
}

/** The icon for one check run or commit status. */
export function CheckIcon({ status, conclusion }: { status: string; conclusion: string | null }) {
  return <CheckGlyph state={checkState(status, conclusion)} />;
}

/** Short human label for one check ("Running", "Passed", "Timed out"), tinted by its state. */
export function CheckLabel({ status, conclusion }: { status: string; conclusion: string | null }) {
  const state = checkState(status, conclusion);
  const { t } = useI18n();
  const { label, tone } = CHECK_STATES[state];
  return (
    <span
      className={cn(
        "text-2xs whitespace-nowrap",
        tone === "running" || tone === "failed" ? checkToneClass(state) : "text-muted-foreground",
      )}
    >
      {t(label)}
    </span>
  );
}

const decisionKey: Record<ReviewDecision, MessageKey | null> = {
  none: null,
  review_required: "github.review.required",
  approved: "github.review.approved",
  changes_requested: "github.review.changesRequested",
};

export function ReviewDecisionBadge({ decision }: { decision: ReviewDecision }) {
  const { t } = useI18n();
  const key = decisionKey[decision];
  if (!key) return null;
  return (
    <span
      className={cn(
        "rounded-full border px-1.5 py-px text-3xs",
        decision === "approved" && "border-status-done/30 text-status-done",
        decision === "changes_requested" && "border-status-failed/30 text-status-failed",
        decision === "review_required" && "border-border text-muted-foreground",
      )}
    >
      {t(key)}
    </span>
  );
}

const stateTone: Record<GitHubPrRef["state"], string> = {
  draft: "border-[var(--line-2)] text-[var(--fg3)]",
  open: "border-[color-mix(in_oklch,var(--done)_34%,transparent)] bg-[color-mix(in_oklch,var(--done)_12%,transparent)] text-[var(--done)]",
  merged:
    "border-[color-mix(in_oklch,var(--merged)_34%,transparent)] bg-[color-mix(in_oklch,var(--merged)_12%,transparent)] text-[var(--merged)]",
  closed:
    "border-[color-mix(in_oklch,var(--refusal)_34%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_12%,transparent)] text-[var(--refusal)]",
};

const stateKey: Record<GitHubPrRef["state"], MessageKey> = {
  draft: "github.prState.draft",
  open: "github.prState.open",
  merged: "github.prState.merged",
  closed: "github.prState.closed",
};

export function PrStateBadge({ state }: { state: GitHubPrRef["state"] }) {
  const { t } = useI18n();
  return (
    <span className={cn("rounded-full border px-2 py-px text-3xs capitalize", stateTone[state])}>
      {t(stateKey[state])}
    </span>
  );
}

export function LabelChip({ name }: { name: string }) {
  return <span className="chip t-3xs whitespace-nowrap py-0.5">{name}</span>;
}

export function GithubUnavailable({
  connection,
  localOnly,
  className,
  action,
}: {
  connection?: GithubConnection | null;
  localOnly?: boolean;
  className?: string;
  action?: ReactNode;
}) {
  const { t } = useI18n();
  const title = t(localOnly ? "github.localOnlyTitle" : "github.notConnectedTitle");
  const body = localOnly
    ? t("github.localOnlyBody")
    : (connection?.message ?? t("github.notConnectedBody"));
  return (
    <div
      className={cn(
        "flex flex-col items-center gap-2 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-6 py-8 text-center",
        className,
      )}
      data-testid="github-unavailable"
    >
      <GitPullRequest className="size-5 text-[var(--fg4)]" />
      <p className="text-sm font-medium text-[var(--fg)]">{title}</p>
      <p className="max-w-sm text-xs leading-relaxed text-[var(--fg3)]">{body}</p>
      {action}
    </div>
  );
}
