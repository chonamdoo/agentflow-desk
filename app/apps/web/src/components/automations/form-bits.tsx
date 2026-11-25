import type { ReactNode } from "react";
import { InfoHint } from "@/components/common/info-hint";
import { Label } from "@/components/ui/label";
import { cn } from "@/lib/utils";

/** A labelled form field with optional help text, and an optional "?" hint by the label. */
export function Field({
  label,
  htmlFor,
  help,
  hint,
  children,
  className,
}: {
  label: string;
  htmlFor?: string;
  help?: ReactNode;
  /** A sentence or two explaining the field, shown from a "?" next to the label. */
  hint?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn("space-y-1.5", className)}>
      {hint ? (
        <div className="flex items-center gap-1">
          <Label htmlFor={htmlFor} className="text-xs">
            {label}
          </Label>
          <InfoHint label={label}>{hint}</InfoHint>
        </div>
      ) : (
        <Label htmlFor={htmlFor} className="text-xs">
          {label}
        </Label>
      )}
      {children}
      {help && <p className="text-3xs leading-relaxed text-muted-foreground">{help}</p>}
    </div>
  );
}

/** A small segmented control (one choice of a few). */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  disabled,
  label,
}: {
  value: T;
  options: { id: T; label: string; icon?: ReactNode }[];
  onChange: (v: T) => void;
  disabled?: boolean;
  label: string;
}) {
  return (
    <fieldset
      aria-label={label}
      className="inline-flex w-fit min-w-0 items-center gap-0.5 rounded-full bg-[var(--sunk,var(--muted))] p-[3px] text-xs shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
    >
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          aria-pressed={value === o.id}
          disabled={disabled}
          onClick={() => onChange(o.id)}
          className={cn(
            "flex h-[26px] items-center gap-1.5 rounded-full px-3 text-muted-foreground transition-colors hover:text-foreground disabled:pointer-events-none [&_svg]:size-3.5",
            value === o.id &&
              "bg-[var(--s2,var(--card))] font-medium text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_1px_2px_oklch(0_0_0/24%)]",
          )}
        >
          {o.icon}
          {o.label}
        </button>
      ))}
    </fieldset>
  );
}

/** A titled card section of the automation editor. */
export function EditorSection({
  title,
  description,
  children,
  aside,
}: {
  title: string;
  description?: string;
  children: ReactNode;
  aside?: ReactNode;
}) {
  return (
    <section className="rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
      <header className="flex items-start gap-3 border-b border-border px-4 py-3">
        <div className="min-w-0 flex-1">
          <h2 className="text-[13.5px] font-semibold tracking-[-0.006em]">{title}</h2>
          {description && <p className="mt-0.5 text-3xs text-muted-foreground">{description}</p>}
        </div>
        {aside}
      </header>
      <div className="space-y-4 p-4">{children}</div>
    </section>
  );
}
