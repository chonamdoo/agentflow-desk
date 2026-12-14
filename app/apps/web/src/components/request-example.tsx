import { ArrowRight, type LucideIcon } from "lucide-react";
import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { Logo } from "@/components/shell/logo";
import { cn } from "@/lib/utils";

export function RequestHeading({
  title,
  subtitle,
  icon,
}: {
  readonly title: string;
  readonly subtitle?: string;
  readonly icon?: ReactNode;
}) {
  return (
    <div className="request-heading">
      {icon ?? <Logo tile className="size-11" />}
      <h2>{title}</h2>
      {subtitle ? <p className="request-subtitle">{subtitle}</p> : null}
    </div>
  );
}

export function RequestExample({
  icon: Icon,
  summary,
  className,
  children,
  ...props
}: ComponentPropsWithoutRef<"button"> & {
  readonly icon: LucideIcon | string;
  readonly summary?: string;
}) {
  return (
    <button type="button" className={cn("request-example", className)} {...props}>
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
      <ArrowRight aria-hidden="true" className="request-example-arrow" />
    </button>
  );
}
