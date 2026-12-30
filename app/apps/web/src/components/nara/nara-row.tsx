import { Check } from "lucide-react";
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

export function NaraCheck({
  label,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <span className="relative grid size-[var(--s6u)] shrink-0 place-items-center">
      <input
        type="checkbox"
        aria-label={label}
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
        className="peer absolute inset-0 m-0 size-full cursor-pointer appearance-none rounded-[var(--r-pill)] shadow-[inset_0_0_0_var(--border-focus)_var(--fg4)] checked:bg-ember checked:shadow-none focus-visible:outline-[length:var(--border-thick)] focus-visible:outline-offset-[var(--border-thick)] focus-visible:outline-fg3 disabled:cursor-default disabled:bg-s2"
      />
      <Check
        aria-hidden="true"
        className="pointer-events-none invisible relative size-4 text-ember-ink peer-checked:visible peer-disabled:text-fg4"
      />
    </span>
  );
}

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
  const check = selectable && (
    <NaraCheck
      label={title}
      checked={checked}
      disabled={state === "unknown" || !onToggleCheck}
      onChange={(next) => onToggleCheck?.(next)}
    />
  );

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
        {check}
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
      {check}
      {content}
    </div>
  );
}
