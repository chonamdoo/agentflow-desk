import { cn } from "@/lib/utils";

export function ComposerDropCaret({
  left,
  top,
  height = 20,
}: {
  left: number;
  top: number;
  height?: number;
}) {
  return (
    <span
      aria-hidden="true"
      data-composer-drop-caret=""
      data-testid="composer-drop-caret"
      className="composer-drop-caret pointer-events-none absolute z-10 w-[var(--border-thick)] rounded-full bg-[var(--fg)]"
      style={{
        left: `${Math.round(left - 1)}px`,
        top: `${Math.round(top)}px`,
        height: `${height}px`,
      }}
    />
  );
}

export function ComposerEffortKeycap({
  label,
  title,
  className,
}: {
  label: string;
  title?: string;
  className?: string;
}) {
  return (
    <kbd
      data-composer-effort-keycap=""
      data-testid="composer-effort-keycap"
      title={title}
      className={cn(
        "composer-effort-keycap ml-[var(--s1_5u)] inline-flex h-5 shrink-0 items-center justify-center rounded-[var(--r-xs)] bg-[var(--s2)] px-[var(--s1u)] font-sans text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] font-medium text-[var(--fg2)]",
        className,
      )}
    >
      {label}
    </kbd>
  );
}
