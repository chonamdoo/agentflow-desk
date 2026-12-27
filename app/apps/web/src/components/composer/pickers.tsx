import type { AutonomyLevel } from "@codeden/contracts";
import { Check, ChevronDown, ClipboardList } from "lucide-react";
import { useId } from "react";
import { useTapTooltip } from "@/components/common/tap-tooltip";
import { AUTONOMY, AUTONOMY_LEVELS } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useCapNote, useOwnerCap } from "@/lib/autonomy-cap";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { TRIGGER_CLASS } from "./model-picker/trigger";

/** Why Plan can't be used: the chosen provider doesn't report `capabilities.planMode`. */
export interface PlanUnavailable {
  /** The provider's name, as its runner info gives it (`ProviderInfo.displayName`). */
  provider: string;
  /** Plan was chosen before this provider was: it is off here, not forgotten. */
  wasOn: boolean;
  /** Another provider can still be picked (the New session draft), and Plan comes back there. */
  canSwitch?: boolean;
}

/**
 * Plan mode on or off: the agent explores and proposes a plan, and edits only once the plan is
 * approved. On a provider without `capabilities.planMode` it stays in place, disabled, and says
 * why (`unavailable`): on hover, keyboard focus, click or tap, and to assistive tech.
 */
export function PlanToggle({
  value,
  onChange,
  disabled,
  unavailable,
}: {
  value: boolean;
  onChange: (on: boolean) => void;
  disabled?: boolean;
  unavailable?: PlanUnavailable;
}) {
  const { t } = useI18n();
  if (unavailable) return <PlanUnavailableToggle {...unavailable} />;
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={cn(
            TRIGGER_CLASS,
            "nara-focus-inset",
            value && "bg-[var(--sel)] text-[var(--fg)] hover:text-[var(--fg)]",
          )}
          aria-label={t("composer.planMode")}
          aria-pressed={value}
          disabled={disabled}
          onClick={() => onChange(!value)}
        >
          <ClipboardList className="size-3.5" />
          {t("composer.plan")}
        </Button>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">
        {t(value ? "composer.planEnabled" : "composer.planHint")}
      </TooltipContent>
    </Tooltip>
  );
}

/**
 * Plan where the provider can't plan: never pressed, nothing to toggle. A click or a tap opens
 * the reason (the tooltip primitive ignores touch), and the reason is the button's description.
 * Plan chosen before shows struck through: it is off for this provider.
 */
function PlanUnavailableToggle(unavailable: PlanUnavailable) {
  const tip = useTapTooltip();
  const reasonId = useId();
  const { t } = useI18n();
  const { provider, wasOn, canSwitch } = unavailable;
  const unsupported = t("composer.noPlan", { provider });
  const status = wasOn ? t("composer.planPaused", { reason: unsupported }) : unsupported;
  const reason = canSwitch
    ? `${status} ${t(wasOn ? "composer.planResume" : "composer.planSwitch")}`
    : status;
  return (
    <>
      <Tooltip {...tip.root}>
        <TooltipTrigger asChild>
          <Button
            variant="ghost"
            size="sm"
            className={cn(
              TRIGGER_CLASS,
              "cursor-not-allowed opacity-50 hover:text-muted-foreground",
            )}
            aria-label={t("composer.planMode")}
            aria-pressed={false}
            aria-disabled
            aria-describedby={reasonId}
            {...tip.trigger}
          >
            <ClipboardList className="size-3.5" />
            <span className={cn(wasOn && "line-through")}>{t("composer.plan")}</span>
          </Button>
        </TooltipTrigger>
        <TooltipContent className="max-w-64">{reason}</TooltipContent>
      </Tooltip>
      <span id={reasonId} className="sr-only">
        {reason}
      </span>
    </>
  );
}

/**
 * Permissions picker (§11.2): Read-only, Supervised, Auto or Full, one plain line each.
 * Read-only is offered only when the provider enforces it (`readOnlySupported`). Provider,
 * model and effort live in `model-picker/`.
 */
export function AutonomyPicker({
  value,
  effective = value,
  onChange,
  readOnlySupported = true,
  heading,
  disabled,
  lockedReason,
}: {
  value: AutonomyLevel;
  effective?: AutonomyLevel;
  onChange: (v: AutonomyLevel) => void;
  /** False when the session's provider cannot enforce Read-only. */
  readOnlySupported?: boolean;
  heading?: string;
  disabled?: boolean;
  lockedReason?: string;
}) {
  const { t } = useI18n();
  const cap = useOwnerCap();
  const capNote = useCapNote(cap);
  const a = AUTONOMY[effective];
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={TRIGGER_CLASS}
          data-composer-picker="permissions"
          aria-label={t("composer.permissions")}
          disabled={disabled}
        >
          <a.icon className={cn("size-3.5", a.tone)} />
          {t(`composer.level.${effective}`)}
          <ChevronDown className="size-4" aria-hidden />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-80" data-testid="permissions-menu">
        <DropdownMenuLabel className="text-2xs">
          {heading ?? t("composer.sessionPermissions")}
        </DropdownMenuLabel>
        {lockedReason && (
          <p className="px-(--s2u) pb-(--s1u) text-2xs text-muted-foreground">{lockedReason}</p>
        )}
        {effective !== value && (
          <p className="px-(--s2u) pb-(--s1u) text-2xs text-muted-foreground">
            {t("composer.capLowers", { level: t(`composer.level.${effective}`) })}
          </p>
        )}
        {AUTONOMY_LEVELS.map((level) => {
          const o = AUTONOMY[level];
          const unavailable = level === "read_only" && !readOnlySupported;
          const lowered = capNote(level);
          return (
            <DropdownMenuItem
              key={level}
              disabled={unavailable || (lockedReason !== undefined && level !== "read_only")}
              onSelect={() => onChange(level)}
              className="items-start py-1.5"
            >
              <o.icon className={cn("mt-0.5 size-4", o.tone)} />
              <span className="min-w-0 flex-1">
                <span className="block text-[length:var(--t-ui)]">
                  {t(`composer.level.${level}`)}
                </span>
                <span className="block text-2xs text-muted-foreground">
                  {unavailable ? t("composer.noReadOnly") : t(`composer.levelHint.${level}`)}
                </span>
                {lowered && <span className="block text-2xs text-muted-foreground">{lowered}</span>}
              </span>
              {level === value && <Check className="mt-0.5 size-3.5" />}
            </DropdownMenuItem>
          );
        })}
        {cap !== "full" && (
          <p className="px-2 py-1.5 text-2xs text-muted-foreground" data-testid="permissions-cap">
            {t("composer.capNote", { level: t(`composer.level.${cap}`) })}
          </p>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
