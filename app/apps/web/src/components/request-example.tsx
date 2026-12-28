import type { LucideIcon } from "lucide-react";
import type { ComponentPropsWithoutRef, ReactNode } from "react";
import { cn } from "@/lib/utils";

export function RequestHeading({
  title,
  subtitle,
  badge,
}: {
  readonly title: ReactNode;
  readonly subtitle?: string;
  readonly icon?: ReactNode;
  readonly badge?: ReactNode;
}) {
  return (
    <div className="request-heading">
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
  className,
  children,
  ...props
}: ComponentPropsWithoutRef<"button"> & {
  readonly kind?: RequestKind;
  readonly icon?: LucideIcon | string;
  readonly summary?: string;
}) {
  return (
    <button type="button" data-kind={kind} className={cn("request-example", className)} {...props}>
      <span className="request-example-title">{children}</span>
    </button>
  );
}
