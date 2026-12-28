import { ClipboardList } from "lucide-react";
import { useId } from "react";
import { useTapTooltip } from "@/components/common/tap-tooltip";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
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
