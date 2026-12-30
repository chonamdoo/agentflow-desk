import { Check, CircleAlert, type LucideIcon, X } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraMarkState = "empty" | "checked" | "warning" | "failed" | "busy";

const MARK_TONE: Record<NaraMarkState, string> = {
  empty:
    "shadow-[inset_0_0_0_var(--border-hairline)_color-mix(in_srgb,var(--fg4)_60%,transparent)]",
  checked: "bg-current/16 text-[var(--diff-add)]",
  warning: "bg-current/16 text-[var(--amb)]",
  failed: "bg-current/16 text-[var(--failed)]",
  busy: "scale-84 animate-spin border-[length:var(--border-thick)] border-[var(--edge)] border-t-fg2",
};

export function NaraMark({ state }: { state: NaraMarkState }) {
  return (
    <span
      data-part="mark"
      data-state={state}
      aria-hidden="true"
      className={cn(
        "grid size-[var(--s6u)] shrink-0 place-items-center rounded-[var(--r-pill)]",
        MARK_TONE[state],
      )}
    >
      {state === "checked" ? (
        <Check className="size-3.5" strokeWidth={2.25} />
      ) : state === "warning" ? (
        <CircleAlert className="size-4" />
      ) : state === "failed" ? (
        <X className="size-4" />
      ) : null}
    </span>
  );
}

export function NaraList({ className, ...props }: ComponentProps<"ul">) {
  return (
    <ul
      data-part="list"
      data-surface="lift"
      className={cn("overflow-hidden rounded-[var(--r-lg)] bg-lift", className)}
      {...props}
    />
  );
}

export function NaraItem({
  lead,
  icon: Icon,
  title,
  titleId,
  sub,
  subId,
  subTestId,
  tone,
  action,
  more,
  moreId,
  moreTestId,
  className,
  ...props
}: Omit<ComponentProps<"li">, "title" | "children"> & {
  lead?: ReactNode;
  icon?: LucideIcon;
  title: ReactNode;
  titleId?: string;
  sub?: ReactNode;
  subId?: string;
  subTestId?: string;
  tone?: "warning" | "failed";
  action?: ReactNode;
  more?: ReactNode;
  moreId?: string;
  moreTestId?: string;
}) {
  return (
    <li
      data-part="item"
      className={cn(
        "not-first:border-t-[length:var(--border-hairline)] not-first:border-line",
        className,
      )}
      {...props}
    >
      <div className="flex min-h-[calc(var(--s8u)+var(--s2u)-var(--border-hairline))] items-center gap-[var(--s3u)] px-[var(--s3_5u)] py-[var(--s1_5u)]">
        {Icon ? (
          <span className="grid size-5 shrink-0 place-items-center text-fg3">
            <Icon className="size-4" aria-hidden="true" />
          </span>
        ) : (
          lead
        )}
        <div className="grid min-w-0 flex-1 wrap-anywhere">
          <b id={titleId} className="font-semibold text-fg">
            {title}
          </b>
          {sub ? (
            <small
              id={subId}
              data-testid={subTestId}
              className={cn(
                "text-[length:var(--t-2xs)]",
                tone === "warning"
                  ? "text-[var(--amb)]"
                  : tone === "failed"
                    ? "text-[var(--failed)]"
                    : "text-fg3",
              )}
            >
              {sub}
            </small>
          ) : null}
        </div>
        {action}
      </div>
      {more ? (
        <div
          id={moreId}
          data-testid={moreTestId}
          className={cn(
            "grid gap-[var(--s2u)] pr-[var(--s3_5u)] pb-[var(--s3_5u)] text-[length:var(--t-ui)] text-fg2 max-[599px]:pl-[var(--s3_5u)]",
            Icon
              ? "pl-[calc(var(--s3_5u)_+_var(--s5u)_+_var(--s3u))]"
              : "pl-[calc(var(--s3_5u)_+_var(--s6u)_+_var(--s3u))]",
          )}
        >
          {more}
        </div>
      ) : null}
    </li>
  );
}

export function NaraCommand({
  value,
  testId,
  children,
}: {
  value: string;
  testId?: string;
  children: ReactNode;
}) {
  return (
    <div className="flex flex-wrap items-center gap-[var(--s2u)] rounded-[var(--r-md)] bg-well px-[var(--s3u)] py-[var(--s2_5u)]">
      <code
        data-testid={testId}
        className="min-w-0 flex-[1_1_calc(var(--s9u)*3)] text-[length:var(--t-2xs)] wrap-anywhere text-fg"
      >
        {value}
      </code>
      <div className="flex flex-wrap gap-[var(--s2u)]">{children}</div>
    </div>
  );
}
