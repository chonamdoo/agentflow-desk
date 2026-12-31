import type { Capabilities, LimitResumeMode, Settings } from "@codeden/contracts";
import { AlertTriangle, Check, ChevronRight, Info } from "lucide-react";
import { useState } from "react";
import { Switch } from "@/components/ui/switch";
import { ApiRequestError } from "@/lib/api/http";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
} from "@/lib/api/http-orchestration";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { hasSettingsServerSwitched, SettingRow, useSettings } from "./settings-ui";

const LIMIT_MODE_CHOICES: readonly {
  readonly mode: LimitResumeMode;
  readonly labelKey: MessageKey;
  readonly descKey: MessageKey;
}[] = [
  {
    mode: "manual",
    labelKey: "settings.sessions.mode.manual",
    descKey: "settings.sessions.mode.manualDesc",
  },
  {
    mode: "notify",
    labelKey: "settings.sessions.mode.notify",
    descKey: "settings.sessions.mode.notifyDesc",
  },
  {
    mode: "auto_resume",
    labelKey: "settings.sessions.mode.auto_resume",
    descKey: "settings.sessions.mode.auto_resumeDesc",
  },
];

export function supportsLimitResumeSplit(
  capabilities: Capabilities | undefined,
  settings: Settings | undefined,
): boolean {
  return (
    isCapabilityAvailable(capabilities, "sessions.limit_resume_policy") &&
    isCapabilityAvailable(capabilities, "sessions.limit_reset_notify") &&
    settings?.sessions.limitResumeMode !== undefined
  );
}

export function LimitResumeSettings() {
  const { settings, updateAsync, isPending } = useSettings();
  const snapshotLoaded = useOptionalSnapshotData(() => true, false);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const offline = useConnectionStore((s) => s.disconnected);
  const serverConfirmed = snapshotLoaded && !offline;
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const { t } = useI18n();
  const [saveError, setSaveError] = useState<{
    serverGuard: ArchiveConnectionGuard;
    message: string;
  } | null>(null);
  const activeError =
    saveError &&
    (saveError.serverGuard.hostInstanceId !== null
      ? saveError.serverGuard.hostInstanceId === hostInstanceId
      : saveError.serverGuard.connectionPeriod === connectionPeriod) &&
    saveError.serverGuard.accountScope === accountScope &&
    !hasSettingsServerSwitched(saveError.serverGuard)
      ? saveError.message
      : null;
  const splitSupported = supportsLimitResumeSplit(capabilities, settings);
  const limitResumeMode = settings.sessions.limitResumeMode;
  const disabled = isPending || !serverConfirmed;

  const commit = async (patch: Parameters<typeof updateAsync>[0]) => {
    if (disabled) return;
    const serverGuard = captureArchiveConnectionGuard();
    setSaveError(null);
    try {
      await updateAsync(patch);
    } catch (error) {
      if (hasSettingsServerSwitched(serverGuard)) return;
      const message =
        error instanceof ApiRequestError && error.code === "owner_required"
          ? t("settings.sessions.ownerRequiredError")
          : error instanceof ApiRequestError && error.code === "settings_unreadable"
            ? t("settings.sessions.unreadableError")
            : t("settings.sessions.saveFailedInline");
      setSaveError({ serverGuard, message });
    }
  };

  if (!splitSupported || !limitResumeMode) {
    return (
      <div data-testid="limit-policy-legacy">
        <div
          role="note"
          data-testid="limit-policy-legacy-notice"
          className="mx-[var(--s4u)] mt-[var(--s3u)] flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--warn-line,var(--line))] bg-[var(--warn-bg,var(--s2))] px-[var(--s3u)] py-[var(--s2_5u)] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
        >
          <AlertTriangle aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-[var(--warn)]" />
          <div className="min-w-0 space-y-1">
            <div className="font-medium text-[var(--fg)]">
              {t(
                serverConfirmed
                  ? "settings.sessions.legacyBadge"
                  : "settings.sessions.unconfirmedBadge",
              )}
            </div>
            <p>
              {t(
                serverConfirmed
                  ? "settings.sessions.legacyNotice"
                  : "settings.sessions.unconfirmedNotice",
              )}
            </p>
          </div>
        </div>
        <SettingRow
          label={t("settings.general.autoRetry")}
          help={t("settings.general.autoRetryHelp")}
        >
          <Switch
            aria-label={t("settings.general.autoRetry")}
            data-testid="limit-policy-legacy-switch"
            checked={settings.sessions.autoRetry}
            disabled={disabled}
            onCheckedChange={(v) => void commit({ sessions: { autoRetry: v } })}
          />
        </SettingRow>
        {activeError && (
          <p
            role="alert"
            data-testid="limit-policy-save-error"
            className="mx-[var(--s4u)] mb-[var(--s3u)] text-[length:var(--t-2xs)] text-failed"
          >
            {activeError}
          </p>
        )}
      </div>
    );
  }

  return (
    <div
      data-testid="limit-policy-supported"
      className="divide-y divide-[var(--line,var(--border))]"
    >
      <SettingRow
        stacked
        label={t("settings.sessions.limitModeLabel")}
        help={
          <span className="flex flex-wrap items-center gap-x-[var(--s2u)] gap-y-[var(--s1u)]">
            <span>{t("settings.sessions.limitModeHelp")}</span>
            <span className="rounded-full bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
              {t("settings.sessions.serverScope")}
            </span>
          </span>
        }
      >
        <fieldset
          aria-label={t("settings.sessions.limitModeLabel")}
          className="grid gap-[var(--s2u)] sm:grid-cols-3"
        >
          {LIMIT_MODE_CHOICES.map((choice) => {
            const selected = limitResumeMode === choice.mode;
            return (
              <button
                key={choice.mode}
                type="button"
                aria-pressed={selected}
                disabled={disabled}
                data-testid={`limit-policy-choice-${choice.mode}`}
                onClick={() => {
                  if (!selected) {
                    void commit({ sessions: { limitResumeMode: choice.mode } });
                  }
                }}
                className={cn(
                  "nara-focus-inset flex min-h-11 flex-col gap-[var(--s1u)] rounded-[var(--r-md)] border px-[var(--s3u)] py-[var(--s2_5u)] text-left transition-colors disabled:cursor-not-allowed disabled:opacity-[var(--op-muted)]",
                  selected
                    ? "border-[var(--ring)] bg-[var(--sel)] text-[var(--fg)]"
                    : "border-[var(--line)] bg-[var(--s2)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                )}
              >
                <span className="flex items-center gap-[var(--s1_5u)] text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                  <span
                    aria-hidden="true"
                    className={cn(
                      "inline-flex size-4 shrink-0 items-center justify-center rounded-full border",
                      selected
                        ? "border-[var(--action)] bg-[var(--action)] text-[var(--action-ink)]"
                        : "border-[var(--fg3)]",
                    )}
                  >
                    {selected && <Check className="size-2.5" />}
                  </span>
                  <span>{t(choice.labelKey)}</span>
                </span>
                <span className="text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
                  {t(choice.descKey)}
                </span>
              </button>
            );
          })}
        </fieldset>
        {limitResumeMode === "auto_resume" ? (
          <div
            role="note"
            data-testid="limit-policy-auto-warning"
            className="flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--warn-line,var(--line))] bg-[var(--warn-bg,var(--s2))] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
          >
            <AlertTriangle
              aria-hidden="true"
              className="mt-0.5 size-4 shrink-0 text-[var(--warn)]"
            />
            <span>{t("settings.sessions.autoResumeWarning")}</span>
          </div>
        ) : (
          <div
            role="note"
            data-testid="limit-policy-notif-note"
            className="flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]"
          >
            <Info aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
            <span>{t("settings.sessions.notifyFallbackNote")}</span>
          </div>
        )}
        {activeError && (
          <p
            role="alert"
            data-testid="limit-policy-save-error"
            className="text-[length:var(--t-2xs)] text-failed"
          >
            {activeError}
          </p>
        )}
      </SettingRow>
      <details data-testid="limit-policy-advanced" className="group">
        <summary className="flex min-h-11 cursor-pointer list-none items-center justify-between gap-[var(--s2u)] px-[var(--s4u)] py-[var(--s3u)] text-[length:var(--t-body)] font-medium text-[var(--fg)] hover:bg-[var(--hov)]">
          <span className="flex items-center gap-[var(--s1_5u)]">
            <ChevronRight
              aria-hidden="true"
              className="size-4 text-[var(--fg3)] transition-transform group-open:rotate-90"
            />
            <span>{t("settings.sessions.advancedSummary")}</span>
          </span>
          <span className="rounded-full bg-[var(--s2)] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
            {t("settings.sessions.advancedBadge")}
          </span>
        </summary>
        <div className="border-t border-[var(--line)]">
          <SettingRow
            label={t("settings.sessions.transientRetry")}
            help={t("settings.sessions.transientRetryHelp")}
          >
            <Switch
              aria-label={t("settings.sessions.transientRetry")}
              data-testid="limit-policy-transient-switch"
              checked={settings.sessions.autoRetry}
              disabled={disabled}
              onCheckedChange={(v) =>
                void commit(
                  v
                    ? { sessions: { autoRetry: true } }
                    : { sessions: { autoRetry: false, limitResumeMode } },
                )
              }
            />
          </SettingRow>
        </div>
      </details>
    </div>
  );
}
