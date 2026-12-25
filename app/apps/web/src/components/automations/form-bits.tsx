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
  disabled,
  children,
  className,
}: {
  label: string;
  htmlFor?: string;
  help?: ReactNode;
  /** A sentence or two explaining the field, shown from a "?" next to the label. */
  hint?: ReactNode;
  disabled?: boolean;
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
      {disabled ? (
        <fieldset disabled className="m-0 min-w-0 space-y-1.5 border-0 p-0">
          {children}
        </fieldset>
      ) : (
        children
      )}
      {help && <p className="text-3xs leading-relaxed text-muted-foreground">{help}</p>}
    </div>
  );
}

export function ToggleSwitch({
  checked,
  onCheckedChange,
  disabled,
  className,
  "aria-label": ariaLabel,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  className?: string;
  "aria-label": string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      data-on={checked ? "" : undefined}
      onClick={() => onCheckedChange(!checked)}
      className={cn("tgl", disabled && "cursor-not-allowed opacity-45", className)}
    />
  );
}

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
      className="seg w-fit max-w-full min-w-0 flex-wrap items-center gap-0.5 max-sm:rounded-[var(--r-lg)]"
    >
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          aria-pressed={value === o.id}
          disabled={disabled}
          onClick={() => onChange(o.id)}
          className="inline-flex items-center gap-1.5 transition-colors hover:text-fg disabled:pointer-events-none disabled:opacity-45 [&_svg]:size-3.5"
        >
          {o.icon}
          {o.label}
        </button>
      ))}
    </fieldset>
  );
}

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
    <section className="card">
      <header className="flex items-start gap-3 border-b border-line px-4 py-3">
        <div className="min-w-0 flex-1">
          <h2 className="t-ui font-semibold text-fg">{title}</h2>
          {description && <p className="mt-0.5 t-3xs ink3">{description}</p>}
        </div>
        {aside}
      </header>
      <div className="space-y-4 p-4">{children}</div>
    </section>
  );
}
