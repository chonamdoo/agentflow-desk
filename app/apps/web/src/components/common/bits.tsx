import type { GitHubIssueRef, GitHubPrRef } from "@codeden/contracts";
import { CircleDot, GitMerge, GitPullRequest, GitPullRequestDraft } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";
import { providerHue, providerLogo } from "./provider-logos";

/** Small uppercase section label used in sidebars and panels. */
export function SectionLabel({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cn("t-3xs caps font-bold text-fg4", className)}>{children}</div>;
}

export function EmptyState({
  icon,
  title,
  children,
  action,
  tone,
  className,
}: {
  icon: ReactNode;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
  tone?: "done" | "action";
  className?: string;
}) {
  return (
    <div
      data-empty-state=""
      className={cn(
        "flex flex-col items-center justify-center gap-2.5 p-8 text-center",
        tone &&
          "gap-[calc(var(--s3u)-var(--border-hairline))] px-3.5 font-[family-name:var(--set-font)] tracking-[var(--set-tracking)]",
        className,
      )}
    >
      <div
        data-empty-state-icon=""
        className={cn(
          "mb-1 flex items-center justify-center [&_svg]:size-4.5",
          !tone &&
            "size-10 rounded-[var(--r-lg)] border border-line bg-s1 text-fg3 shadow-[var(--lift-1)]",
          tone && "size-12",
          tone === "done" && "rounded-full bg-done/10 text-done",
          tone === "action" && "rounded-[var(--r-xl)] bg-[var(--tile-bg)] text-[var(--tile-fg)]",
        )}
      >
        {icon}
      </div>
      <p
        data-empty-state-title=""
        className={cn(
          "text-fg",
          tone
            ? "mb-1.5 text-[length:var(--t-message)] tracking-[var(--interface-heading-tracking)] leading-6 font-bold"
            : "t-title",
        )}
      >
        {title}
      </p>
      {children && (
        <div
          data-empty-state-body=""
          className={cn(
            "text-fg3",
            tone
              ? "max-w-full text-[length:var(--set-help-size)] leading-[var(--set-subtitle-leading)]"
              : "max-w-72 t-2xs leading-relaxed",
          )}
        >
          {children}
        </div>
      )}
      {action && <div className={cn(!tone && "mt-2")}>{action}</div>}
    </div>
  );
}

/**
 * Provider mark: the provider's logo when one is bundled, otherwise a monogram tile.
 * Decorative only; behaviour never depends on the id.
 */
export function ProviderMark({ provider, className }: { provider: string; className?: string }) {
  const Logo = providerLogo(provider);
  if (Logo) {
    return (
      <span
        className={cn("inline-flex size-4 shrink-0 items-center justify-center text-fg", className)}
        aria-hidden
      >
        <Logo className="size-full" />
      </span>
    );
  }
  const hue = providerHue(provider);
  return (
    <span
      className={cn(
        "inline-flex size-4 shrink-0 items-center justify-center rounded-[var(--r-xs)] text-3xs font-semibold uppercase",
        className,
      )}
      style={{
        background: `oklch(0.72 0.12 ${hue} / 0.18)`,
        color: `oklch(0.72 0.14 ${hue})`,
      }}
      aria-hidden
    >
      {provider.charAt(0)}
    </span>
  );
}

/** GitHub issue badge: `#142`. */
export function IssueBadge({ issue, className }: { issue: GitHubIssueRef; className?: string }) {
  return (
    <span
      className={cn(
        "inline-flex h-4.5 items-center gap-1 rounded-full border border-line bg-s2 px-1.5 font-mono text-3xs text-fg3 tabular-nums shadow-[inset_0_1px_0_var(--hl)]",
        className,
      )}
      title={issue.title}
    >
      <CircleDot className="size-2.5 text-done" />
      {issue.number}
    </span>
  );
}

const prIcon = {
  draft: GitPullRequestDraft,
  open: GitPullRequest,
  merged: GitMerge,
  closed: GitPullRequest,
};
const prColor = {
  draft: "text-fg3",
  open: "text-human",
  merged: "text-merged",
  closed: "text-failed",
};

export function PrBadge({ pr, className }: { pr: GitHubPrRef; className?: string }) {
  const Icon = prIcon[pr.state];
  return (
    <span
      className={cn(
        "inline-flex h-4.5 items-center gap-1 rounded-full border border-line bg-s2 px-1.5 font-mono text-3xs text-fg3 tabular-nums shadow-[inset_0_1px_0_var(--hl)]",
        className,
      )}
      title={`${pr.title ?? "Pull request"} (${pr.state})`}
    >
      <Icon className={cn("size-2.5", prColor[pr.state])} />
      {pr.number}
    </span>
  );
}

export function Hotkey({ keys, className }: { keys: string; className?: string }) {
  return (
    <span className={cn("inline-flex items-center gap-0.5", className)}>
      {keys.split(" ").map((k) => (
        <kbd key={k} className="kbd min-w-5 justify-center">
          {k}
        </kbd>
      ))}
    </span>
  );
}
