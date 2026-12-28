import type { AutonomyLevel, ReasoningEffort } from "@codeden/contracts";
import { Check, ChevronDown } from "lucide-react";
import type { ComponentProps, ReactNode } from "react";
import { AUTONOMY, AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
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

const MENU_CLASS = "w-80 max-w-(--radix-dropdown-menu-content-available-width)";

function OptionTrigger({
  label,
  value,
  ...props
}: Omit<ComponentProps<"button">, "value"> & { label: string; value: ReactNode }) {
  return (
    <button
      type="button"
      aria-label={label}
      className="nara-focus-inset flex min-h-9 w-full min-w-0 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s3u)] text-left text-[length:var(--t-ui)] outline-none hover:bg-[var(--hov)] data-[state=open]:bg-[var(--sel)] max-sm:min-h-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)]"
      {...props}
    >
      <span aria-hidden="true" className="min-w-0 flex-1 truncate text-[var(--fg)]">
        {label}
      </span>
      <span className="flex min-w-0 shrink-0 items-center gap-[var(--s1_5u)] text-[var(--fg3)]">
        {value}
      </span>
      <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
    </button>
  );
}

function EffortRow({ levels, value, defaultEffort, onPick }: PickerEffort) {
  const { t } = useI18n();
  if (levels.length === 0 || value === null) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <OptionTrigger
          data-picker-effort-row=""
          label={t("composer.effort.heading")}
          value={t(`composer.effort.${value}`)}
        />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" collisionPadding={8} className={MENU_CLASS}>
        <DropdownMenuRadioGroup
          value={value}
          onValueChange={(next) => {
            const level = levels.find((candidate) => candidate === next);
            if (level) onPick(level);
          }}
        >
          {levels.map((level, i) => (
            <DropdownMenuRadioItem key={level} value={level}>
              <EffortGlyph level={i + 1} of={levels.length} />
              <span className="min-w-0 flex-1">{t(`composer.effort.${level}`)}</span>
              {level === defaultEffort && (
                <span className="text-2xs text-muted-foreground">
                  {t("composer.effort.default")}
                </span>
              )}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function PermissionsRow({
  value,
  effective = value,
  readOnlySupported = true,
  lockedReason,
  onChange,
}: PickerPermissions) {
  const { t } = useI18n();
  const cap = useOwnerCap();
  const capNote = useCapNote(cap);
  const current = AUTONOMY[effective];
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <OptionTrigger
          data-composer-picker="permissions"
          label={t("composer.permissions")}
          value={
            <>
              <current.icon aria-hidden="true" className={cn("size-3.5 shrink-0", current.tone)} />
              <span data-permission-level={effective}>{t(`composer.level.${effective}`)}</span>
            </>
          }
        />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        collisionPadding={8}
        className={MENU_CLASS}
        data-testid="permissions-menu"
      >
        {lockedReason && (
          <p className="px-(--s2u) py-(--s1u) text-2xs text-muted-foreground">{lockedReason}</p>
        )}
        {effective !== value && (
          <p className="px-(--s2u) py-(--s1u) text-2xs text-muted-foreground">
            {t("composer.capLowers", { level: t(`composer.level.${effective}`) })}
          </p>
        )}
        {AUTONOMY_LEVELS.map((level) => {
          const option = AUTONOMY[level];
          const unavailable = level === "read_only" && !readOnlySupported;
          const lowered = capNote(level);
          return (
            <DropdownMenuItem
              key={level}
              disabled={unavailable || (lockedReason !== undefined && level !== "read_only")}
              onSelect={() => onChange(level)}
              className="items-start py-(--s1_5u)"
            >
              <option.icon aria-hidden="true" className={cn("mt-(--s0_5u) size-4", option.tone)} />
              <span className="min-w-0 flex-1">
                <span className="block text-[length:var(--t-ui)]">
                  {t(`composer.level.${level}`)}
                </span>
                <span className="block text-2xs text-muted-foreground">
                  {unavailable ? t("composer.noReadOnly") : t(`composer.levelHint.${level}`)}
                </span>
                {lowered && <span className="block text-2xs text-muted-foreground">{lowered}</span>}
              </span>
              {level === value && <Check aria-hidden="true" className="mt-(--s0_5u) size-3.5" />}
            </DropdownMenuItem>
          );
        })}
        {cap !== "full" && (
          <p
            className="px-(--s2u) py-(--s1_5u) text-2xs text-muted-foreground"
            data-testid="permissions-cap"
          >
            {t("composer.capNote", { level: t(`composer.level.${cap}`) })}
          </p>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export function PickerOptions({
  effort,
  permissions,
}: {
  effort?: PickerEffort;
  permissions?: PickerPermissions;
}) {
  const { t } = useI18n();
  const showEffort = effort !== undefined && effort.levels.length > 0 && effort.value !== null;
  if (!showEffort && !permissions) return null;
  return (
    <section
      data-testid="model-picker-options"
      aria-label={t("composer.options")}
      className="p-[var(--s1_5u)] max-sm:px-[var(--s3u)] max-sm:pb-[var(--s3u)]"
    >
      <h3 className="px-[var(--s1u)] pb-[var(--s1_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] sm:hidden">
        {t("composer.options")}
      </h3>
      <div className="flex flex-col max-sm:rounded-[var(--r-lg)] max-sm:bg-[var(--hov)] max-sm:p-[var(--s1u)]">
        {showEffort && <EffortRow {...effort} />}
        {permissions && <PermissionsRow {...permissions} />}
      </div>
    </section>
  );
}
