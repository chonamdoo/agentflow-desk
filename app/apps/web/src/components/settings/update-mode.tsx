import type { UpdateMode } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { updatesKey } from "@/lib/updates";
import { useBrowserOnline } from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";
import { Segmented, SettingRow, useSettings } from "./settings-ui";

export function updateModeLabelKey(mode: UpdateMode): MessageKey {
  switch (mode) {
    case "off":
      return "settings.updates.off";
    case "notify":
      return "settings.updates.notify";
    case "auto":
      return "settings.updates.auto";
  }
}

export function updateModeHelpKey(mode: UpdateMode): MessageKey {
  switch (mode) {
    case "off":
      return "settings.updates.offHelp";
    case "notify":
      return "settings.updates.notifyHelp";
    case "auto":
      return "settings.updates.autoHelp";
  }
}

export function UpdateModeSetting() {
  const { settings, updateAsync, isPending: savingSettings } = useSettings();
  const queryClient = useQueryClient();
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostOnline = online && !connectionLost;
  const { t } = useI18n();
  const mode = settings.updates.mode;
  const disabled = savingSettings || viewOnly || !hostOnline;

  const handleChange = (next: UpdateMode) => {
    if (next === mode || disabled) return;
    void updateAsync({ updates: { mode: next } })
      .then(() => queryClient.invalidateQueries({ queryKey: updatesKey }))
      .catch(() => {});
  };

  return (
    <div className="flex min-h-[var(--s9u)] flex-wrap items-center justify-between gap-[var(--s4u)] border-b border-[var(--line-2,var(--border))] py-[var(--s4u)] sm:flex-nowrap">
      <div className="min-w-0 flex-1">
        <b className="block text-[length:var(--t-title)] font-semibold text-[var(--fg,var(--foreground))]">
          {t("settings.updates.modeLabel")}
        </b>
        <small className="mt-[var(--s1u)] block text-[length:var(--t-ui)] leading-[var(--lh-ui)] text-[var(--fg3,var(--muted-foreground))]">
          {t(updateModeHelpKey(mode))}
        </small>
      </div>
      <div className="max-w-full shrink-0">
        <Segmented<UpdateMode>
          testId="update-mode"
          wrap
          value={mode}
          onChange={handleChange}
          options={[
            { value: "off", label: t("settings.updates.off"), disabled },
            { value: "notify", label: t("settings.updates.notify"), disabled },
            { value: "auto", label: t("settings.updates.auto"), disabled },
          ]}
        />
      </div>
    </div>
  );
}

export function UpdateModeSummaryRow() {
  const { settings } = useSettings();
  const { t } = useI18n();
  const mode = settings.updates.mode;

  return (
    <SettingRow
      label={t("settings.updates.modeLabel")}
      help={t("settings.updates.editOnlyInUpdatesHelp")}
    >
      <div className="flex flex-wrap items-center gap-[var(--s3u)]">
        <span
          data-testid="update-mode-readonly-value"
          className="text-[length:var(--t-body)] font-medium text-[var(--fg)]"
        >
          {t(updateModeLabelKey(mode))}
        </span>
        <Link
          to="/settings/$section"
          params={{ section: "updates" }}
          replace
          className="nara-focus-inset inline-flex min-h-[var(--sz-control-sm)] items-center rounded-[var(--r-md)] border border-[var(--line-2,var(--border))] px-[var(--s3u)] text-[length:var(--t-ui)] font-medium text-[var(--fg)] transition-colors hover:bg-[var(--s1)] pointer-coarse:min-h-[var(--sz-control-lg)]"
        >
          {t("settings.updates.openUpdatesAction")}
        </Link>
      </div>
    </SettingRow>
  );
}
