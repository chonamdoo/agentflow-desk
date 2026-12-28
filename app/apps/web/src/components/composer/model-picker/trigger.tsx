import type { AutonomyLevel, ProviderInfo, ReasoningEffort } from "@codeden/contracts";
import { ChevronDown, SlidersHorizontal, Sparkles } from "lucide-react";
import type { ComponentProps } from "react";
import { ProviderMark } from "@/components/common/bits";
import { AUTONOMY } from "@/components/thread/autonomy";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { EffortGlyph } from "./effort-glyph";
import { DEFAULT_MODEL_ID, modelName, type ResolvedModel, triggerText } from "./logic";

export const TRIGGER_CLASS =
  "h-7 gap-1.5 px-2 text-xs font-normal text-muted-foreground hover:text-foreground data-[state=open]:bg-accent data-[state=open]:text-foreground";

export function PickerTrigger({
  providerId,
  accountLabel,
  provider,
  resolved,
  modelId,
  effort,
  levels,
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
  provider: ProviderInfo | undefined;
  resolved: ResolvedModel;
  modelId: string | null;
  effort: ReasoningEffort | null;
  levels: ReasoningEffort[];
  placeholder: string;
  ready: boolean;
}) {
  const field = triggerVariant === "field";
  const { lang, t } = useI18n();
  const localizeModelLabel = (raw: string): string => {
    if (lang !== "ko") return raw;
    if (raw === "Default (recommended)") return t("composer.model.defaultRecommended");
    if (raw === "Default") return t("composer.model.defaultShort");
    if (raw.startsWith("Default (") && raw.endsWith(")")) {
      return t("composer.model.defaultWithName", { name: raw.slice("Default (".length, -1) });
    }
    return raw;
  };
  const unlisted =
    modelId === null || modelId === DEFAULT_MODEL_ID
      ? `${providerId} · ${t("composer.defaultModel")}`
      : modelId;
  const resolvedModelName = modelName(resolved);
  const localizedModelName = resolvedModelName ? localizeModelLabel(resolvedModelName) : null;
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
  const fullAccess = permission === "full";
  const FullAccessIcon = AUTONOMY.full.icon;
  const title = [
    name,
    accountLabel,
    effortName && t("composer.effortLabel", { level: effortName }),
    fullAccess && t("composer.level.full"),
    !ready && t("composer.notReady"),
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <Button
      data-composer-picker="model"
      variant={triggerVariant}
      size={field ? "default" : "sm"}
      aria-label={t("composer.modelLabel", { name: title })}
      title={title}
      className={cn(field ? "model-field" : TRIGGER_CLASS, "min-w-0 shrink", className)}
      {...props}
    >
      {!field && <SlidersHorizontal className="model-compact-icon" aria-hidden />}
      {providerId ? (
        <span data-model-meta={ready ? "" : undefined} className="relative flex shrink-0 grayscale">
          <ProviderMark provider={providerId} className="size-3.5" />
          {!ready && (
            <span
              aria-hidden
              className="absolute -right-0.5 -bottom-0.5 size-1.5 rounded-full bg-status-waiting ring-1 ring-background"
            />
          )}
        </span>
      ) : (
        !field && <Sparkles data-model-meta="" className="size-3.5 shrink-0" aria-hidden />
      )}
      <span className="min-w-0 max-w-44 truncate text-foreground/85">
        {showProvider && <span data-model-meta="">{provider.displayName} · </span>}
        {text}
      </span>
      {accountLabel && (
        <span
          data-model-meta=""
          className="shrink-0 rounded bg-muted px-[var(--s1_5u)] py-[var(--box-stroke)] font-mono text-[length:var(--t-3xs)] text-muted-foreground"
        >
          {accountLabel}
        </span>
      )}
      {effort && effortName && (
        <span data-model-meta="" className="flex shrink-0 items-center gap-1.5 pl-0.5">
          <EffortGlyph level={levels.indexOf(effort) + 1} of={levels.length} />
          {effortName}
        </span>
      )}
      {fullAccess && (
        <FullAccessIcon
          data-testid="model-full-access"
          className={cn("size-3.5 shrink-0", AUTONOMY.full.tone)}
          aria-hidden
        />
      )}
      <ChevronDown
        className={field ? "size-[var(--sz-icon-md)] shrink-0" : "size-3 shrink-0 opacity-50"}
        aria-hidden
      />
    </Button>
  );
}
