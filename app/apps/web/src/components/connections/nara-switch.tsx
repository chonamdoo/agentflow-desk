import { cn } from "@/lib/utils";

export function NaraSwitch({
  checked,
  disabled = false,
  ariaLabel,
  testId,
  onCheckedChange,
}: {
  readonly checked: boolean;
  readonly disabled?: boolean;
  readonly ariaLabel: string;
  readonly testId?: string;
  readonly onCheckedChange?: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      data-testid={testId}
      disabled={disabled}
      onClick={(event) => {
        event.stopPropagation();
        if (!disabled) onCheckedChange?.(!checked);
      }}
      className={cn(
        "relative inline-flex h-6 w-10 shrink-0 items-center rounded-[var(--r-pill)] p-0.5 transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
        checked ? "bg-[var(--action)]" : "bg-[var(--s3)]",
        disabled ? "cursor-default opacity-60" : "cursor-pointer",
      )}
    >
      <span
        aria-hidden="true"
        className={cn(
          "block size-5 rounded-[var(--r-pill)] transition-transform",
          checked
            ? "translate-x-4 bg-[var(--action-ink)]"
            : "translate-x-0 bg-[var(--fg2)]",
        )}
      />
    </button>
  );
}
