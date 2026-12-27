import {
  type FactoryMergeChecks,
  type FactoryWorkItem,
  type MergeCheck,
  stoppedRetry,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  Check,
  Clock,
  GitMerge,
  Minus,
  ShieldAlert,
  Undo2,
  UserCheck,
  X,
} from "lucide-react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { factoryKeys } from "@/lib/factory";
import { ago } from "@/lib/format";
import { cn } from "@/lib/utils";
import { CHECK_HELP, CHECK_LABEL, STAGE_LABEL, stopReasonText } from "./meta";
import { PostMergeWatchBadge } from "./post-merge-watch";
import { RetryButton } from "./retry-button";

function Column({ title, count, children }: { title: string; count: number; children: ReactNode }) {
  return (
    <div className="lane min-w-0 p-0">
      <div className="flex items-center gap-2 border-b border-[var(--line)] px-3 py-2 text-3xs font-semibold uppercase tracking-[0.06em] text-fg4">
        {title} <span className="ml-auto font-mono tabular-nums">{count}</span>
      </div>
      <div className="space-y-0.5 p-1.5">
        {count === 0 ? (
          <p className="px-2 py-3 text-center text-3xs text-fg4">Nothing yet</p>
        ) : (
          children
        )}
      </div>
    </div>
  );
}

const rowCls =
  "flex items-center gap-2 rounded-md px-2 py-1.5 text-[length:var(--t-ui)] transition-colors hover:bg-[var(--s2)]";

function ItemLink({
  projectId,
  item,
  children,
}: {
  projectId: string;
  item: { id: string };
  children: ReactNode;
}) {
  return (
    <Link
      to="/projects/$projectId/factory/$itemId"
      params={{ projectId, itemId: item.id }}
      className={rowCls}
      data-testid="factory-item-link"
    >
      {children}
    </Link>
  );
}

export function IgnoredColumn({
  projectId,
  ignored,
}: {
  projectId: string;
  ignored: FactoryWorkItem[];
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const admit = useMutation({
    mutationFn: (itemId: string) => client.factory.admit(projectId, { itemId }),
    onSuccess: (item) => {
      toast.success("Let in", {
        description: `${item.title} runs through its pipeline; you merge the result.`,
      });
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
    },
    onError: (e: Error) => toast.error("Couldn't let it in", { description: e.message }),
  });
  return (
    <Column title="Ignored · untrusted authors" count={ignored.length}>
      {ignored.map((w) => (
        <div key={w.id} className={cn(rowCls, "pr-1")} data-testid="ignored-issue">
          <Link
            to="/projects/$projectId/factory/$itemId"
            params={{ projectId, itemId: w.id }}
            className="flex min-w-0 flex-1 items-center gap-2"
          >
            {w.issue && (
              <span className="shrink-0 font-mono text-3xs text-fg3">#{w.issue.number}</span>
            )}
            <span className="truncate text-fg3" title={w.title}>
              {w.title}
            </span>
            <span className="ml-auto shrink-0 text-3xs text-fg4">@{w.author ?? "unknown"}</span>
          </Link>
          <Button
            size="xs"
            variant="ghost"
            className="shrink-0"
            title="Let the factory take this on. A person merges the result."
            disabled={admit.isPending}
            onClick={() => admit.mutate(w.id)}
          >
            <UserCheck /> Let in
          </Button>
        </div>
      ))}
    </Column>
  );
}

const checkStyle = {
  pass: {
    icon: Check,
    cls: "border-[color-mix(in_oklch,var(--done)_34%,transparent)] bg-[color-mix(in_oklch,var(--done)_12%,transparent)] text-[var(--done)]",
  },
  fail: {
    icon: X,
    cls: "border-[color-mix(in_oklch,var(--failed)_34%,transparent)] bg-[color-mix(in_oklch,var(--failed)_12%,transparent)] text-[var(--failed)]",
  },
  pending: {
    icon: Clock,
    cls: "border-[var(--line)] bg-[var(--s2)] text-fg3",
  },
  skipped: {
    icon: Minus,
    cls: "border-[var(--line)] text-fg4",
  },
};

function isProtectedPathBoundary(check: MergeCheck): boolean {
  return check.name === "protected_paths" && (check.state === "fail" || check.escalate === true);
}

export function CheckPill({ check }: { check: MergeCheck }) {
  const s = checkStyle[check.state];
  const boundary = isProtectedPathBoundary(check);
  return (
    <span
      title={check.detail ?? CHECK_HELP[check.name]}
      className={cn(
        "inline-flex h-5 items-center gap-1 rounded-full border px-2 text-3xs font-medium",
        boundary
          ? "border-[color-mix(in_oklch,var(--refusal)_42%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_14%,transparent)] text-[var(--refusal)]"
          : check.escalate
            ? "border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_12%,transparent)] text-[var(--needs)]"
            : s.cls,
      )}
      data-check={check.name}
      data-state={check.state}
      data-boundary={boundary ? "refusal" : undefined}
    >
      {boundary ? (
        <ShieldAlert className="size-2.5" aria-hidden />
      ) : check.escalate ? (
        <AlertTriangle className="size-2.5" aria-hidden />
      ) : (
        <s.icon className="size-2.5" aria-hidden />
      )}
      {CHECK_LABEL[check.name]}
    </span>
  );
}

export function ChecksColumn({
  projectId,
  checks,
}: {
  projectId: string;
  checks: FactoryMergeChecks[];
}) {
  return (
    <Column title="Merge checks" count={checks.length}>
      {checks.map((pr) => (
        <Link
          key={pr.itemId}
          to="/projects/$projectId/factory/$itemId"
          params={{ projectId, itemId: pr.itemId }}
          className="block rounded-md px-2 py-1.5 transition-colors hover:bg-[var(--s2)]"
        >
          <div className="mb-1.5 flex items-center gap-1.5 text-[length:var(--t-ui)]">
            <span className="font-mono text-3xs text-fg3">#{pr.prNumber}</span>
            <span className="truncate">{pr.title}</span>
          </div>
          <div className="flex flex-wrap gap-1">
            {pr.checks.map((c) => (
              <CheckPill key={c.name} check={c} />
            ))}
          </div>
          {pr.reviewerProvider && (
            <p className="mt-1 text-3xs text-fg4">
              Reviewer: {pr.reviewerProvider}
              {pr.verdict && ` · ${pr.verdict.replace("_", " ")}`}
              {pr.reviewerNote && ` · ${pr.reviewerNote}`}
            </p>
          )}
        </Link>
      ))}
    </Column>
  );
}

const recentIcon = {
  merged: { icon: GitMerge, cls: "text-[var(--merged)]" },
  reverted: { icon: Undo2, cls: "text-[var(--failed)]" },
  failed: { icon: X, cls: "text-[var(--failed)]" },
  rejected: { icon: X, cls: "text-[var(--refusal)]" },
  escalated: { icon: AlertTriangle, cls: "text-[var(--needs)]" },
};

export function RecentColumn({
  projectId,
  recent,
}: {
  projectId: string;
  recent: FactoryWorkItem[];
}) {
  const watchAvailable = isCapabilityAvailable(useCapabilities(), "factory.regression_watch");
  return (
    <Column title="Recent merges & reverts" count={recent.length}>
      {recent.map((w) => {
        const s = recentIcon[w.stage as keyof typeof recentIcon] ?? recentIcon.merged;
        const why = stopReasonText(w.stage, w.reason);
        const row = (
          <>
            <s.icon className={cn("size-3.5 shrink-0", s.cls)} aria-hidden />
            <span
              className={cn("truncate", w.stage === "rejected" && "text-fg3")}
              title={[why, w.note].filter(Boolean).join(" · ") || undefined}
            >
              {w.title}
            </span>
            <span
              className={cn("ml-auto flex max-w-[60%] shrink-0 items-center gap-1 text-3xs", s.cls)}
            >
              {watchAvailable && w.postMerge && <PostMergeWatchBadge postMerge={w.postMerge} />}
              <span className="truncate" title={why ?? undefined} data-testid="factory-item-why">
                {why ?? STAGE_LABEL[w.stage].label.toLowerCase()}
              </span>
              <span className="shrink-0">· {ago(w.updatedAt, "en")}</span>
            </span>
          </>
        );
        if (!stoppedRetry(w)) {
          return (
            <ItemLink key={w.id} projectId={projectId} item={w}>
              {row}
            </ItemLink>
          );
        }
        return (
          <div key={w.id} className={cn(rowCls, "pr-1")} data-testid="factory-stopped-item">
            <Link
              to="/projects/$projectId/factory/$itemId"
              params={{ projectId, itemId: w.id }}
              className="flex min-w-0 flex-1 items-center gap-2"
              data-testid="factory-item-link"
            >
              {row}
            </Link>
            <RetryButton projectId={projectId} item={w} />
          </div>
        );
      })}
    </Column>
  );
}
