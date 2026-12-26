import { ArrowRight, ArrowUpRight, ChevronRight, type LucideIcon } from "lucide-react";
import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { Logo } from "@/components/shell/logo";
import { shellMetrics } from "@/lib/shell-metrics";
import { cn } from "@/lib/utils";

export function RequestHeading({
  title,
  subtitle,
  icon,
  badge,
}: {
  readonly title: ReactNode;
  readonly subtitle?: string;
  readonly icon?: ReactNode;
  readonly badge?: ReactNode;
}) {
  return (
    <div className="request-heading">
      {icon === undefined ? (
        <Logo tile size={shellMetrics.homeLogo} className="mb-[var(--s4u)]" />
      ) : (
        icon
      )}
      <div className="flex max-w-full items-center justify-center gap-2">
        <h2 className="min-w-0">{title}</h2>
        {badge}
      </div>
      {subtitle ? <p className="request-subtitle">{subtitle}</p> : null}
    </div>
  );
}

export type RequestKind = "writing" | "todo" | "project";

export function RequestExample({
  kind,
  icon: Icon,
  summary,
  className,
  children,
  ...props
}: ComponentPropsWithoutRef<"button"> & {
  readonly kind?: RequestKind;
  readonly icon: LucideIcon | string;
  readonly summary?: string;
}) {
  const Arrow = kind === "project" ? ChevronRight : kind ? ArrowUpRight : ArrowRight;
  return (
    <button type="button" data-kind={kind} className={cn("request-example", className)} {...props}>
      <span aria-hidden="true" className="request-example-icon">
        {typeof Icon === "string" ? (
          <svg
            aria-hidden="true"
            width="18"
            height="18"
            viewBox="0 0 24 24"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
          >
            <path d={Icon} />
          </svg>
        ) : (
          <Icon size={18} strokeWidth={1.8} />
        )}
      </span>
      <span className="request-example-body">
        <span className="request-example-title">{children}</span>
        {summary ? <span className="request-example-summary">{summary}</span> : null}
      </span>
      <Arrow aria-hidden="true" className="request-example-arrow" />
    </button>
  );
}
