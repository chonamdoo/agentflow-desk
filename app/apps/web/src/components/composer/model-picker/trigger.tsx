import type {
  AutonomyLevel,
  ProviderInfo,
  ReasoningEffort,
  ServiceTierInfo,
} from "@codeden/contracts";
import { ChevronDown, SlidersHorizontal, Sparkles } from "lucide-react";
import type { ComponentProps } from "react";
import { ProviderMark } from "@/components/common/bits";
import { AUTONOMY } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import { ComposerEffortKeycap } from "@/components/ui/composer-inline-chip";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import {
  type AccountBadgeState,
  clampServiceTier,
  DEFAULT_MODEL_ID,
  localizeModelLabel,
  modelName,
  type ResolvedModel,
  speedTierLabel,
  triggerText,
} from "./logic";

export function AccountCornerBadge({
  badge,
  surface = "card",
}: {
  badge: AccountBadgeState;
  surface?: "card" | "s1";
}) {
  return (
    <span
      data-account-corner-badge=""
      data-badge-kind={badge.kind}
      aria-hidden
      className={cn(
        "pointer-events-none absolute -right-1.5 -bottom-0.5 min-w-[var(--s4u)] rounded-[var(--r-xs)] px-[var(--s1u)] text-center text-[length:var(--t-3xs)] leading-tight font-semibold tracking-normal",
        surface === "s1"
          ? "shadow-[0_0_0_var(--border-focus)_var(--s1)]"
          : "shadow-[0_0_0_var(--border-focus)_var(--card)]",
        badge.kind === "unknown"
          ? "bg-[var(--ambs)] text-[var(--amb)]"
          : "bg-[var(--s3)] text-[var(--fg)]",
      )}
    >
      {badge.text}
    </span>
  );
}

export const TRIGGER_CLASS =
  "h-7 gap-1.5 px-2 text-xs font-normal text-muted-foreground hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground";

export function PickerTrigger({
  providerId,
  accountLabel,
  accountBadge,
  provider,
  resolved,
  modelId,
  effort,
  levels,
  effortShortcutLabel,
  serviceTier,
  serviceTiers = [],
  placeholder,
  ready,
  className,
  triggerVariant = "ghost",
  permission,
  ...props
}: ComponentProps<"button"> & {
  triggerVariant?: "ghost" | "field";
  permission?: AutonomyLevel;
  providerId: string | null;
  accountLabel?: string | null;
  accountBadge?: AccountBadgeState | null;
  provider: ProviderInfo | undefined;
  resolved: ResolvedModel;
  modelId: string | null;
  effort: ReasoningEffort | null;
  levels: ReasoningEffort[];
  effortShortcutLabel?: string | null;
  serviceTier?: string | null;
  serviceTiers?: readonly ServiceTierInfo[];
  placeholder: string;
  ready: boolean;
}) {
  const field = triggerVariant === "field";
  const { lang, t } = useI18n();
  const unlisted =
    modelId === null || modelId === DEFAULT_MODEL_ID
      ? `${providerId} · ${t("composer.defaultModel")}`
      : modelId;
  const resolvedModelName = modelName(resolved);
  const localizedModelName = resolvedModelName
    ? localizeModelLabel(resolvedModelName, lang, t)
    : null;
  const showProvider =
    provider && provider.models.length <= 1 && !resolved.missing && localizedModelName;
  const text = providerId
    ? provider
      ? (localizedModelName ?? triggerText(provider, resolved))
      : unlisted
    : placeholder;
  const name = providerId
    ? provider
      ? [provider.displayName, localizedModelName].filter(Boolean).join(" ")
      : unlisted
    : placeholder;
  const effortName = effort && t(`composer.effort.${effort}`);
  const activeServiceTier = clampServiceTier(serviceTiers, serviceTier);
  const speedName = activeServiceTier
    ? speedTierLabel(activeServiceTier, serviceTiers, lang)
    : null;
  const fullAccess = permission === "full";
  const FullAccessIcon = AUTONOMY.full.icon;
  const title = [
    name,
    accountLabel,
    effortName && t("composer.effortLabel", { level: effortName }),
    speedName && t("composer.speed.label", { level: speedName }),
    fullAccess && t("composer.level.full"),
    !ready && t("composer.notReady"),
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <Button
      data-composer-picker="model"
      data-has-account-badge={accountBadge ? accountBadge.kind : undefined}
      variant={triggerVariant}
      size={field ? "default" : "sm"}
      aria-label={t("composer.modelLabel", { name: title })}
      title={title}
      className={cn(field ? "model-field" : TRIGGER_CLASS, "min-w-0 shrink", className)}
      {...props}
    >
      {!field && <SlidersHorizontal className="model-compact-icon" aria-hidden />}
      {providerId ? (
        <span
          data-model-meta={ready && !accountBadge ? "" : undefined}
          data-account-badge-wrap={accountBadge ? "" : undefined}
          className={cn("relative flex shrink-0", accountBadge && "mr-1")}
        >
          <ProviderMark provider={providerId} className="size-4" />
          {accountBadge && <AccountCornerBadge badge={accountBadge} />}
          {!ready && (
            <span
              aria-hidden
              className={cn(
                "absolute -right-0.5 size-1.5 rounded-full bg-status-waiting ring-1 ring-background",
                accountBadge ? "-top-0.5" : "-bottom-0.5",
              )}
            />
          )}
        </span>
      ) : (
        !field && <Sparkles data-model-meta="" className="size-4 shrink-0" aria-hidden />
      )}
      <span className="min-w-0 max-w-44 truncate text-[length:var(--t-ui)] font-medium text-[var(--fg2)]">
        {showProvider && <span data-model-meta="">{provider.displayName} · </span>}
        {text}
      </span>
      {accountLabel && (
        <span
          data-model-meta=""
          data-account-trigger-label=""
          className={cn(
            accountBadge
              ? "min-w-0 max-w-28 text-[length:var(--t-ui)] text-[var(--fg3)]"
              : "shrink-0 rounded bg-muted px-[var(--s1_5u)] py-[var(--box-stroke)] font-mono text-[length:var(--t-3xs)] text-muted-foreground",
            accountBadge?.kind === "unknown" && "text-[var(--amb)]",
          )}
        >
          {accountBadge ? (
            <span className="block min-w-0 truncate">· {accountLabel}</span>
          ) : (
            accountLabel
          )}
        </span>
      )}
      {effort && effortName && (
        <span
          data-model-meta=""
          className="flex shrink-0 items-center text-[length:var(--t-ui)] text-[var(--fg3)]"
        >
          · {effortName}
          {effortShortcutLabel && levels.length >= 2 && (
            <ComposerEffortKeycap
              label={effortShortcutLabel}
              title={
                lang === "ko"
                  ? "빈 입력창에서 생각하는 정도 변경"
                  : "Cycle reasoning effort in empty composer"
              }
            />
          )}
        </span>
      )}
      {speedName && (
        <span
          data-model-meta=""
          data-testid="model-speed-suffix"
          className="flex shrink-0 items-center text-[length:var(--t-ui)] text-[var(--fg3)]"
        >
          · {speedName}
        </span>
      )}
      {fullAccess && (
        <FullAccessIcon
          data-testid="model-full-access"
          className={cn("size-4 shrink-0", AUTONOMY.full.tone)}
          aria-hidden
        />
      )}
      {field && <ChevronDown className="size-[var(--sz-icon-md)] shrink-0" aria-hidden />}
    </Button>
  );
}
