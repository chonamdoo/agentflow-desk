import type { AutonomyLevel, ReasoningEffort } from "@codeden/contracts";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useState } from "react";
import { AUTONOMY, AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { useCapNote, useOwnerCap } from "@/lib/autonomy-cap";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { EffortGlyph } from "./effort-glyph";

export interface PickerPermissions {
  value: AutonomyLevel;
  effective?: AutonomyLevel;
  readOnlySupported?: boolean;
  lockedReason?: string;
  onChange: (level: AutonomyLevel) => void;
}

export interface PickerEffort {
  levels: ReasoningEffort[];
  value: ReasoningEffort | null;
  defaultEffort?: ReasoningEffort;
  onPick: (level: ReasoningEffort) => void;
}

type MobilePane = "main" | "effort" | "permissions";

function EffortSegmented({ levels, value, defaultEffort, onPick }: PickerEffort) {
  const { t } = useI18n();
  if (levels.length === 0 || value === null) return null;
  return (
    <div
      data-picker-effort-row=""
      className="flex min-w-0 items-center gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1u)]"
    >
      <span className="shrink-0 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
        {t("composer.effort.heading")}
      </span>
      <div
        role="radiogroup"
        aria-label={t("composer.effort.heading")}
        className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-[var(--s1u)] rounded-[var(--r-md)] bg-[var(--sunk)] p-[var(--s0_5u)]"
      >
        {levels.map((level, i) => {
          const checked = level === value;
          return (
            <button
              key={level}
              type="button"
              role="radio"
              aria-checked={checked}
              onClick={() => onPick(level)}
              title={level === defaultEffort ? t("composer.effort.default") : undefined}
              className={cn(
                "nara-focus-inset inline-flex min-h-7 items-center gap-[var(--s1u)] rounded-[var(--r-sm)] px-[var(--s2u)] text-[length:var(--t-2xs)] font-medium transition-colors",
                checked
                  ? "bg-[var(--card)] text-[var(--fg)] shadow-[var(--lift-1)]"
                  : "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
              )}
            >
              <EffortGlyph level={i + 1} of={levels.length} />
              <span>{t(`composer.effort.${level}`)}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

function PermissionsSegmented({
  value,
  effective = value,
  readOnlySupported = true,
  lockedReason,
  onChange,
}: PickerPermissions) {
  const { t } = useI18n();
  const cap = useOwnerCap();
  const capNote = useCapNote(cap);
  return (
    <div
      data-testid="permissions-menu"
      className="flex min-w-0 flex-col gap-[var(--s1u)] px-[var(--s2u)] py-[var(--s1u)]"
    >
      <div className="flex min-w-0 items-center gap-[var(--s2u)]">
        <span
          data-composer-picker="permissions"
          data-permission-level={effective}
          className="shrink-0 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]"
        >
          {t("composer.permissions")}
        </span>
        <div
          role="radiogroup"
          aria-label={t("composer.permissions")}
          className="flex min-w-0 flex-1 flex-wrap items-center justify-end gap-[var(--s1u)] rounded-[var(--r-md)] bg-[var(--sunk)] p-[var(--s0_5u)]"
        >
          {AUTONOMY_LEVELS.map((level) => {
            const option = AUTONOMY[level];
            const unavailable = level === "read_only" && !readOnlySupported;
            const disabled = unavailable || (lockedReason !== undefined && level !== "read_only");
            const checked = level === value;
            const lowered = capNote(level);
            return (
              <button
                key={level}
                type="button"
                role="radio"
                aria-checked={checked}
                disabled={disabled}
                title={
                  unavailable
                    ? t("composer.noReadOnly")
                    : lowered
                      ? `${t(`composer.levelHint.${level}`)} ${lowered}`
                      : t(`composer.levelHint.${level}`)
                }
                onClick={() => onChange(level)}
                className={cn(
                  "nara-focus-inset inline-flex min-h-7 items-center gap-[var(--s1u)] rounded-[var(--r-sm)] px-[var(--s2u)] text-[length:var(--t-2xs)] font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40",
                  checked
                    ? "bg-[var(--card)] text-[var(--fg)] shadow-[var(--lift-1)]"
                    : "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                )}
              >
                <option.icon aria-hidden="true" className={cn("size-3.5 shrink-0", option.tone)} />
                <span>{t(`composer.level.${level}`)}</span>
              </button>
            );
          })}
        </div>
      </div>
      {lockedReason && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">{lockedReason}</p>
      )}
      {effective !== value && (
        <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {t("composer.capLowers", { level: t(`composer.level.${effective}`) })}
        </p>
      )}
      {cap !== "full" && (
        <p
          className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
          data-testid="permissions-cap"
        >
          {t("composer.capNote", { level: t(`composer.level.${cap}`) })}
        </p>
      )}
    </div>
  );
}

export function PickerOptions({
  effort,
  permissions,
  compact = false,
}: {
  effort?: PickerEffort;
  permissions?: PickerPermissions;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const cap = useOwnerCap();
  const capNote = useCapNote(cap);
  const [pane, setPane] = useState<MobilePane>("main");
  const showEffort = effort !== undefined && effort.levels.length > 0 && effort.value !== null;
  if (!showEffort && !permissions) return null;

  if (compact) {
    if (pane === "effort" && showEffort) {
      return (
        <section
          data-testid="model-picker-options"
          aria-label={t("composer.effort.heading")}
          className="flex flex-col gap-[var(--s1u)] px-[var(--s3u)] pb-[var(--s3u)]"
        >
          <button
            type="button"
            onClick={() => setPane("main")}
            className="nara-focus-inset flex min-h-9 items-center gap-[var(--s1u)] rounded-[var(--r-md)] px-[var(--s1u)] text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <ChevronLeft className="size-4 shrink-0" aria-hidden="true" />
            <span>{t("composer.effort.heading")}</span>
          </button>
          <div
            role="radiogroup"
            aria-label={t("composer.effort.heading")}
            className="flex flex-col gap-[var(--s1u)] rounded-[var(--r-lg)] bg-[var(--hov)] p-[var(--s1u)]"
          >
            {effort.levels.map((level, i) => {
              const checked = level === effort.value;
              return (
                <button
                  key={level}
                  type="button"
                  role="radio"
                  aria-checked={checked}
                  onClick={() => {
                    effort.onPick(level);
                    setPane("main");
                  }}
                  className={cn(
                    "nara-focus-inset flex min-h-[var(--sz-control-lg)] items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s3u)] text-left text-[length:var(--t-ui)] transition-colors",
                    checked ? "bg-[var(--sel)] font-medium text-[var(--fg)]" : "text-[var(--fg2)] hover:bg-[var(--hov)]",
                  )}
                >
                  <EffortGlyph level={i + 1} of={effort.levels.length} />
                  <span className="min-w-0 flex-1">{t(`composer.effort.${level}`)}</span>
                  {level === effort.defaultEffort && (
                    <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {t("composer.effort.default")}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        </section>
      );
    }

    if (pane === "permissions" && permissions) {
      const effective = permissions.effective ?? permissions.value;
      return (
        <section
          data-testid="model-picker-options"
          aria-label={t("composer.permissions")}
          className="flex flex-col gap-[var(--s1u)] px-[var(--s3u)] pb-[var(--s3u)]"
        >
          <button
            type="button"
            onClick={() => setPane("main")}
            className="nara-focus-inset flex min-h-9 items-center gap-[var(--s1u)] rounded-[var(--r-md)] px-[var(--s1u)] text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <ChevronLeft className="size-4 shrink-0" aria-hidden="true" />
            <span>{t("composer.permissions")}</span>
          </button>
          <div
            data-testid="permissions-menu"
            role="radiogroup"
            aria-label={t("composer.permissions")}
            className="flex flex-col gap-[var(--s1u)] rounded-[var(--r-lg)] bg-[var(--hov)] p-[var(--s1u)]"
          >
            {permissions.lockedReason && (
              <p className="px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {permissions.lockedReason}
              </p>
            )}
            {effective !== permissions.value && (
              <p className="px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("composer.capLowers", { level: t(`composer.level.${effective}`) })}
              </p>
            )}
            {AUTONOMY_LEVELS.map((level) => {
              const option = AUTONOMY[level];
              const unavailable = level === "read_only" && permissions.readOnlySupported === false;
              const disabled =
                unavailable || (permissions.lockedReason !== undefined && level !== "read_only");
              const checked = level === permissions.value;
              const lowered = capNote(level);
              return (
                <button
                  key={level}
                  type="button"
                  role="radio"
                  aria-checked={checked}
                  disabled={disabled}
                  onClick={() => {
                    permissions.onChange(level);
                    setPane("main");
                  }}
                  className={cn(
                    "nara-focus-inset flex min-h-[var(--sz-control-lg)] items-start gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s3u)] py-[var(--s2u)] text-left transition-colors disabled:opacity-40",
                    checked ? "bg-[var(--sel)] text-[var(--fg)]" : "text-[var(--fg2)] hover:bg-[var(--hov)]",
                  )}
                >
                  <option.icon aria-hidden="true" className={cn("mt-0.5 size-4 shrink-0", option.tone)} />
                  <span className="min-w-0 flex-1">
                    <span className="block text-[length:var(--t-ui)] font-medium">
                      {t(`composer.level.${level}`)}
                    </span>
                    <span className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {unavailable ? t("composer.noReadOnly") : t(`composer.levelHint.${level}`)}
                    </span>
                    {lowered && (
                      <span className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {lowered}
                      </span>
                    )}
                  </span>
                </button>
              );
            })}
            {cap !== "full" && (
              <p
                className="px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
                data-testid="permissions-cap"
              >
                {t("composer.capNote", { level: t(`composer.level.${cap}`) })}
              </p>
            )}
          </div>
        </section>
      );
    }

    const currentPerm = permissions ? AUTONOMY[permissions.effective ?? permissions.value] : null;
    return (
      <section
        data-testid="model-picker-options"
        aria-label={t("composer.options")}
        className="px-[var(--s3u)] pb-[var(--s3u)]"
      >
        <h3 className="px-[var(--s1u)] pb-[var(--s1_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
          {t("composer.options")}
        </h3>
        <div className="flex flex-col rounded-[var(--r-lg)] bg-[var(--hov)] p-[var(--s1u)]">
          {showEffort && effort.value !== null && (
            <button
              type="button"
              data-picker-effort-row=""
              onClick={() => setPane("effort")}
              className="nara-focus-inset flex min-h-[var(--sz-control-lg)] w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s3u)] text-left text-[length:var(--t-ui)] hover:bg-[var(--hov)]"
            >
              <span className="min-w-0 flex-1 truncate text-[var(--fg)]">
                {t("composer.effort.heading")}
              </span>
              <span className="shrink-0 text-[var(--fg3)]">
                {t(`composer.effort.${effort.value}`)}
              </span>
              <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            </button>
          )}
          {permissions && currentPerm && (
            <button
              type="button"
              data-composer-picker="permissions"
              onClick={() => setPane("permissions")}
              className="nara-focus-inset flex min-h-[var(--sz-control-lg)] w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s3u)] text-left text-[length:var(--t-ui)] hover:bg-[var(--hov)]"
            >
              <span className="min-w-0 flex-1 truncate text-[var(--fg)]">
                {t("composer.permissions")}
              </span>
              <span className="flex shrink-0 items-center gap-[var(--s1_5u)] text-[var(--fg3)]">
                <currentPerm.icon
                  aria-hidden="true"
                  className={cn("size-3.5 shrink-0", currentPerm.tone)}
                />
                <span data-permission-level={permissions.effective ?? permissions.value}>
                  {t(`composer.level.${permissions.effective ?? permissions.value}`)}
                </span>
              </span>
              <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            </button>
          )}
        </div>
      </section>
    );
  }

  return (
    <section
      data-testid="model-picker-options"
      aria-label={t("composer.options")}
      className="flex flex-col gap-[var(--s1u)] px-[var(--s1_5u)] py-[var(--s2u)]"
    >
      {showEffort && <EffortSegmented {...effort} />}
      {permissions && <PermissionsSegmented {...permissions} />}
    </section>
  );
}
