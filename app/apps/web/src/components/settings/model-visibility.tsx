import { Eye, EyeOff, RefreshCw } from "lucide-react";
import { isHidden } from "@/components/composer/model-picker/hidden";
import { useHiddenModels } from "@/components/composer/model-picker/use-model-settings";
import { useRefreshModels } from "@/components/composer/model-picker/use-refresh-models";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useEnabledProviders } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { SettingRow, SettingsSection } from "./settings-ui";

/**
 * Which models the picker lists, per provider (`settings.models.hidden`). Each chip toggles one
 * model; the picker can also hide models from a row and reveal hidden ones per provider.
 */
export function ModelVisibilitySettings() {
  const providers = useEnabledProviders();
  const { hidden, toggle } = useHiddenModels();
  const { refresh, asking, refreshing } = useRefreshModels();
  const { t } = useI18n();
  if (providers.length === 0) return null;
  return (
    <SettingsSection title={t("models.title")} description={t("models.desc")}>
      {providers.map((p) => {
        const hiddenCount = p.models.filter((m) => isHidden(hidden, p.id, m.id)).length;
        return (
          <SettingRow
            key={p.id}
            label={p.displayName}
            help={
              p.models.length > 0
                ? t("models.shown", {
                    shown: p.models.length - hiddenCount,
                    total: p.models.length,
                  })
                : t("models.none")
            }
            stacked
          >
            <div className="flex flex-wrap gap-1.5" data-testid={`model-visibility-${p.id}`}>
              {p.models.map((m) => {
                const shown = !isHidden(hidden, p.id, m.id);
                return (
                  <button
                    key={m.id}
                    type="button"
                    aria-pressed={shown}
                    aria-label={t("models.show", { name: m.label })}
                    title={m.description}
                    onClick={() => toggle(p.id, m.id)}
                    className={cn(
                      "inline-flex h-7 items-center gap-1.5 rounded-md border px-2 text-xs transition-colors",
                      shown
                        ? "border-border bg-background text-foreground hover:bg-accent"
                        : "border-dashed border-border text-muted-foreground line-through hover:bg-accent",
                    )}
                  >
                    {shown ? (
                      <Eye className="size-3" aria-hidden />
                    ) : (
                      <EyeOff className="size-3" aria-hidden />
                    )}
                    {m.label}
                  </button>
                );
              })}
            </div>
            <Button
              variant="outline"
              size="sm"
              className="mt-[var(--s3u)]"
              disabled={refreshing}
              aria-busy={asking.includes(p.id)}
              aria-label={t("models.refreshNamed", { name: p.displayName })}
              onClick={() => void refresh([p.id])}
            >
              <RefreshCw className={cn(asking.includes(p.id) && "animate-spin")} aria-hidden />
              {t(asking.includes(p.id) ? "models.refreshing" : "models.refresh")}
            </Button>
          </SettingRow>
        );
      })}
    </SettingsSection>
  );
}
