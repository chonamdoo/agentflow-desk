import type { AutonomyLevel } from "@codeden/contracts";
import { AlertTriangle } from "lucide-react";
import { AUTONOMY } from "@/components/thread/autonomy";
import { levelsWithin, useOwnerCap, withinCap } from "@/lib/autonomy-cap";
import { useI18n } from "@/lib/i18n";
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
  const { t } = useI18n();
  const cap = useOwnerCap();
  const shown = withinCap(value, cap);
  return (
    <div className="space-y-2">
      <fieldset
        aria-label={t("composer.permissions")}
        className="grid gap-2 sm:grid-cols-2 xl:grid-cols-4"
        data-testid="permissions-field"
      >
        {levelsWithin(cap).map((level) => {
          const o = AUTONOMY[level];
          const unavailable = level === "read_only" && !readOnlySupported;
          const selected = level === shown;
          return (
            <button
              key={level}
              type="button"
              aria-pressed={selected}
              disabled={disabled || unavailable}
              onClick={() => onChange(level)}
              className="pick !flex flex-col items-start gap-1 !px-3.5 !py-3 transition-colors hover:bg-[var(--s2)] disabled:pointer-events-none disabled:opacity-55"
            >
              <span className="flex items-center gap-1.5 t-ui font-medium text-fg">
                <o.icon className={cn("size-3.5", o.tone)} /> {t(`composer.level.${level}`)}
              </span>
              <span className="t-3xs leading-snug ink3">
                {unavailable
                  ? t("composer.noReadOnly")
                  : t(`composer.levelHint.${level === "supervised" ? "unattended" : level}`)}
              </span>
            </button>
          );
        })}
      </fieldset>
      {shown === "full" && (
        <p className="flex items-start gap-1.5 text-2xs text-status-waiting">
          <AlertTriangle className="mt-px size-3.5 shrink-0" />
          {t("composer.levelFullUnattended")}
        </p>
      )}
    </div>
  );
}
