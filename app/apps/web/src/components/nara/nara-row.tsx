import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraRowState =
  | "default"
  | "waiting"
  | "running"
  | "failed"
  | "unknown"
  | "done"
  | "offline";

export function NaraRow({
  leading,
  title,
  subtitle,
  trailing,
  selected = false,
  waiting = false,
  state = "default",
  selectable = false,
  checked = false,
  disabled = false,
  testId,
  ariaExpanded,
  onSelect,
  onToggleCheck,
  className,
}: {
  leading?: ReactNode;
  title: string;
  subtitle?: string;
  trailing?: ReactNode;
  selected?: boolean;
  waiting?: boolean;
  state?: NaraRowState;
  selectable?: boolean;
  checked?: boolean;
  disabled?: boolean;
  testId?: string;
  ariaExpanded?: boolean;
  onSelect?: () => void;
  onToggleCheck?: (next: boolean) => void;
  className?: string;
}) {
  const isWaiting = waiting || state === "waiting";
  const content = (
    <>
      {leading}
      <span className="min-w-0 flex-1">
        <b
          title={title}
          className={cn("block truncate font-medium", state === "done" && "text-[var(--fg3)]")}
        >
          {title}
        </b>
        {subtitle && (
          <small
            title={subtitle}
            className="block truncate text-[length:var(--t-ui)] text-[var(--fg3)]"
          >
            {subtitle}
          </small>
        )}
      </span>
      {state === "unknown" && (
        <span
          data-testid="nara-row-unknown"
          className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          결과 모름
        </span>
      )}
      {trailing && (
        <span
          className={cn(
            "shrink-0 text-[length:var(--t-ui)]",
            state === "failed"
              ? "text-[var(--failed)]"
              : isWaiting
                ? "font-semibold text-[var(--needs)]"
                : "text-[var(--fg3)]",
          )}
        >
          {trailing}
        </span>
      )}
    </>
  );

  const classes = cn("nara-row", subtitle && "min-h-12", className);

  if (selectable && onSelect) {
    return (
      <div
        data-part="row"
        data-testid={testId}
        data-state={state}
        data-waiting={isWaiting ? "true" : undefined}
        data-selected={selected ? "true" : undefined}
        aria-current={selected ? "true" : undefined}
        className={classes}
      >
        <input
          type="checkbox"
          checked={checked}
          disabled={state === "unknown"}
          onChange={(event) => onToggleCheck?.(event.target.checked)}
          aria-label={title}
          className="size-4 shrink-0"
        />
        <button
          type="button"
          onClick={onSelect}
          className="nara-focus-inset flex min-w-0 flex-1 items-center gap-3 rounded-[var(--r-sm)] text-left"
        >
          {content}
        </button>
      </div>
    );
  }

  if (onSelect) {
    return (
      <button
        type="button"
        data-part="row"
        data-testid={testId}
        data-state={state}
        data-waiting={isWaiting ? "true" : undefined}
        data-selected={selected ? "true" : undefined}
        aria-current={selected ? "true" : undefined}
        aria-expanded={ariaExpanded}
        disabled={disabled}
        onClick={onSelect}
        className={classes}
      >
        {content}
      </button>
    );
  }

  return (
    <div
      data-part="row"
      data-testid={testId}
      data-state={state}
      data-waiting={isWaiting ? "true" : undefined}
      data-selected={selected ? "true" : undefined}
      aria-current={selected ? "true" : undefined}
      className={classes}
    >
      {selectable && (
        <input
          type="checkbox"
          checked={checked}
          disabled={state === "unknown"}
          onChange={(event) => onToggleCheck?.(event.target.checked)}
          aria-label={title}
          className="size-4 shrink-0"
        />
      )}
      {content}
    </div>
  );
}
