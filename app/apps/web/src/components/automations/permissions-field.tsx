import type { AutonomyLevel } from "@codeden/contracts";
import { AlertTriangle } from "lucide-react";
import { AUTONOMY, AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { cn } from "@/lib/utils";

/**
 * Permissions of the sessions an automation starts (§11.2), as the ladder Read-only ->
 * Supervised -> Auto -> Full with one plain line each. Read-only is disabled when the chosen
 * provider cannot enforce it.
 */
export function PermissionsField({
  value,
  onChange,
  disabled,
  readOnlySupported = true,
}: {
  value: AutonomyLevel;
  onChange: (v: AutonomyLevel) => void;
  disabled?: boolean;
  readOnlySupported?: boolean;
}) {
  return (
    <div className="space-y-2">
      <fieldset
        aria-label="Permissions"
        className="grid gap-2 sm:grid-cols-2 xl:grid-cols-4"
        data-testid="permissions-field"
      >
        {AUTONOMY_LEVELS.map((level) => {
          const o = AUTONOMY[level];
          const unavailable = level === "read_only" && !readOnlySupported;
          const selected = level === value;
          return (
            <button
              key={level}
              type="button"
              aria-pressed={selected}
              disabled={disabled || unavailable}
              onClick={() => onChange(level)}
              className={cn(
                "flex flex-col items-start gap-1 rounded-[var(--r-lg,12px)] border border-border bg-[var(--s1,var(--card))] px-3.5 py-3 text-left transition-colors hover:border-[var(--line-2,var(--border))] hover:bg-[var(--s2,var(--accent))] disabled:pointer-events-none disabled:opacity-55",
                selected &&
                  "border-[color-mix(in_oklch,var(--ember,var(--primary))_52%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_7%,var(--s1,var(--card)))] shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]",
              )}
            >
              <span className="flex items-center gap-1.5 text-[13px] font-medium">
                <o.icon className={cn("size-3.5", o.tone)} /> {o.label}
              </span>
              <span className="text-3xs leading-snug text-muted-foreground">
                {unavailable ? "This provider can't enforce read-only." : o.description}
              </span>
            </button>
          );
        })}
      </fieldset>
      {value === "full" && (
        <p className="flex items-start gap-1.5 text-2xs text-status-waiting">
          <AlertTriangle className="mt-px size-3.5 shrink-0" />
          Full never asks before acting, even unattended. Use it only for work you trust.
        </p>
      )}
    </div>
  );
}
