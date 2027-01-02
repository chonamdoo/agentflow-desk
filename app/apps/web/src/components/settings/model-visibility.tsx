import { AlertTriangle, Eye, EyeOff, RefreshCw, Search } from "lucide-react";
import { useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { isCustom, withCustomModels } from "@/components/composer/model-picker/custom";
import { resolveProviderDiscoverySummary } from "@/components/composer/model-picker/discovery-status";
import { isHidden } from "@/components/composer/model-picker/hidden";
import {
  useCustomModels,
  useHiddenModels,
} from "@/components/composer/model-picker/use-model-settings";
import { useRefreshModels } from "@/components/composer/model-picker/use-refresh-models";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useI18n } from "@/lib/i18n";
import { useEnabledProviders } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { SettingRow, SettingsSection } from "./settings-ui";

export function ModelVisibilitySettings() {
  const listedProviders = useEnabledProviders();
  const { custom } = useCustomModels();
  const providers = withCustomModels(listedProviders, custom);
  const { hidden, toggle } = useHiddenModels();
  const { refresh, asking, refreshing } = useRefreshModels();
  const { lang, t } = useI18n();
  const [query, setQuery] = useState("");
  if (providers.length === 0) return null;
  const trimmed = query.trim().toLowerCase();
  const tokens = trimmed.split(/\s+/).filter(Boolean);
  const matchesModel = (
    providerName: string,
    model: { id: string; label: string; description?: string },
  ) => {
    if (tokens.length === 0) return true;
    const haystack =
      `${providerName} ${model.label} ${model.id} ${model.description ?? ""}`.toLowerCase();
    return tokens.every((token) => haystack.includes(token));
  };
  return (
    <SettingsSection title={t("models.title")} description={t("models.desc")}>
      <div className="px-[var(--s4u)] py-[var(--s3u)]">
        <div className="relative max-w-sm">
          <Search
            className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
            aria-hidden
          />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("composer.model.searchPlaceholder")}
            aria-label={t("composer.model.searchAria")}
            data-testid="model-visibility-search"
            className="h-8 pl-8 text-xs"
          />
        </div>
      </div>
      {providers.map((p) => {
        const listed = listedProviders.find((entry) => entry.id === p.id);
        const hiddenCount = p.models.filter((m) => isHidden(hidden, p.id, m.id)).length;
        const filteredModels = p.models.filter((m) => matchesModel(p.displayName, m));
        const discovery = resolveProviderDiscoverySummary(p.capabilities, lang);
        const isFailureNotice =
          discovery.kind === "auth_required" ||
          discovery.kind === "all_omitted" ||
          discovery.kind === "unavailable";
        return (
          <SettingRow
            key={p.id}
            label={p.displayName}
            help={
              <span className="inline-flex items-center gap-[var(--s1_5u)]">
                <ProviderMark provider={p.id} className="size-3.5 shrink-0" />
                <span>
                  {p.models.length > 0
                    ? t("models.shown", {
                        shown: p.models.length - hiddenCount,
                        total: p.models.length,
                      })
                    : isFailureNotice
                      ? discovery.title
                      : t("models.none")}
                </span>
              </span>
            }
            stacked
          >
            {discovery.kind !== "none" ? (
              <div
                role={isFailureNotice ? "alert" : "status"}
                data-testid={`model-visibility-discovery-${p.id}`}
                data-discovery-kind={discovery.kind}
                data-discovery-failure-kind={
                  "failureKind" in discovery ? discovery.failureKind : undefined
                }
                data-omitted-count={
                  "omittedCount" in discovery ? discovery.omittedCount : undefined
                }
                className={cn(
                  "mb-[var(--s2u)] flex items-start gap-[var(--s1_5u)] rounded-[var(--r-md)] border px-[var(--s2_5u)] py-[var(--s1_5u)] text-2xs",
                  isFailureNotice
                    ? "border-status-waiting/30 bg-status-waiting/[0.06] text-foreground"
                    : "border-[var(--line)] bg-[var(--s2)] text-[var(--fg2)]",
                )}
              >
                {isFailureNotice ? (
                  <AlertTriangle
                    className="mt-0.5 size-3.5 shrink-0 text-status-waiting"
                    aria-hidden
                  />
                ) : null}
                <div className="min-w-0 space-y-0.5">
                  <p className="font-medium text-foreground">{discovery.title}</p>
                  {discovery.detail ? (
                    <p className="break-words text-[var(--fg3)]">{discovery.detail}</p>
                  ) : null}
                </div>
              </div>
            ) : null}
            <div className="flex flex-wrap gap-1.5" data-testid={`model-visibility-${p.id}`}>
              {filteredModels.length === 0 && trimmed ? (
                <span className="text-2xs text-muted-foreground">
                  {t("composer.model.noMatch", { query: query.trim() })}
                </span>
              ) : (
                filteredModels.map((m) => {
                  const shown = !isHidden(hidden, p.id, m.id);
                  const customModel = isCustom(custom, listed, p.id, m.id);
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
                      <span>{m.label}</span>
                      {customModel && (
                        <span className="rounded bg-[var(--s2)] px-1 text-3xs text-muted-foreground">
                          {t("composer.model.badgeCustom")}
                        </span>
                      )}
                    </button>
                  );
                })
              )}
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
