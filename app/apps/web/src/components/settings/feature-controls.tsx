import {
  type Capabilities,
  type CapabilityId,
  type CapabilityState,
  type CapabilityUnavailableReason,
  capabilityState,
  type FeatureSettingReason,
  type FeatureSettingSource,
  type FeatureSettingStatus,
  type SettingsPatch,
} from "@codeden/contracts";
import { useState } from "react";
import { Switch } from "@/components/ui/switch";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { workTasksCapability } from "@/lib/work-tasks";
import { SettingRow, SettingsSection, useFeatureStatus, useSettings } from "./settings-ui";

type Translate = (key: MessageKey, params?: Record<string, string | number>) => string;
type KnownUnavailableReason = CapabilityUnavailableReason | FeatureSettingReason;

export function formatFeatureReason(t: Translate, reason: KnownUnavailableReason): string {
  switch (reason) {
    case "disabled":
      return t("settings.features.reasonDisabled");
    case "not_built":
      return t("settings.features.reasonNotBuilt");
    case "class_b_off":
      return t("settings.features.reasonClassBOff");
    case "lsp_off":
      return t("settings.features.reasonLspOff");
    case "missing_runtime":
    case "missing_dependency":
      return t("settings.features.reasonMissingRuntime");
    case "unsupported_platform":
      return t("settings.features.reasonUnsupportedPlatform");
    case "release_prerequisite_unmet":
      return t("settings.features.reasonReleasePrerequisiteUnmet");
  }
}

function sourceText(t: Translate, source: FeatureSettingSource): string {
  switch (source) {
    case "settings":
      return t("settings.features.sourceSettings");
    case "environment":
      return t("settings.features.sourceEnvironment");
    case "default":
      return t("settings.features.sourceDefault");
  }
}

function configuredPreferenceText(
  t: Translate,
  value: boolean | null | undefined,
  opts: { inheritWhenUnset?: boolean; envEnabled?: boolean } = {},
): string {
  if (value === true) return t("settings.features.prefEnabled");
  if (value === false) return t("settings.features.prefDisabled");
  if (opts.envEnabled) return t("settings.features.prefEnvEnabled");
  return opts.inheritWhenUnset
    ? t("settings.features.prefInherit")
    : t("settings.features.prefDefault");
}

function capabilityStatusSummary(
  t: Translate,
  capabilities: Capabilities | undefined,
  capabilityId: CapabilityId,
  configured: boolean | null | undefined,
  opts: { inheritWhenUnset?: boolean; envFallback?: boolean } = {},
): string {
  return stateSummary(
    t,
    capabilities === undefined ? undefined : capabilityState(capabilities, capabilityId),
    configured,
    opts,
  );
}

function stateSummary(
  t: Translate,
  state: CapabilityState | undefined,
  configured: boolean | null | undefined,
  opts: { inheritWhenUnset?: boolean; envFallback?: boolean } = {},
): string {
  const envEnabled =
    opts.envFallback === true &&
    (configured === undefined || configured === null) &&
    state?.state === "available";
  const pref = configuredPreferenceText(t, configured, {
    inheritWhenUnset: opts.inheritWhenUnset,
    envEnabled,
  });
  if (state === undefined) {
    return `${pref} · ${t("settings.features.statusUnavailable")}`;
  }
  if (state.state === "available") {
    return `${pref} · ${t("settings.features.effectiveAvailable")}`;
  }
  const detail = t("settings.features.effectiveUnavailableWithReason", {
    reason: formatFeatureReason(t, state.reason),
  });
  return `${pref} · ${detail}`;
}

function featureStatusSummary(
  t: Translate,
  status: FeatureSettingStatus | undefined,
  configured: boolean | null | undefined,
  queryFailedOrPending: boolean,
): string {
  const envEnabled =
    !queryFailedOrPending &&
    (configured === undefined || configured === null) &&
    status?.source === "environment" &&
    status.requested === true;
  const pref = configuredPreferenceText(t, configured, { envEnabled });
  if (queryFailedOrPending || !status) {
    return `${pref} · ${t("settings.features.statusUnavailable")}`;
  }
  const effective = status.effective
    ? t("settings.features.effectiveActive")
    : status.reason
      ? t("settings.features.effectiveUnavailableWithReason", {
          reason: formatFeatureReason(t, status.reason),
        })
      : t("settings.features.effectiveInactive");
  return `${pref} · ${effective} · ${sourceText(t, status.source)}`;
}

function FeatureToggleRow({
  controlKey,
  label,
  help,
  statusLine,
  extraLine,
  checked,
  disabled,
  onToggle,
}: {
  controlKey: string;
  label: string;
  help: string;
  statusLine: string;
  extraLine?: string;
  checked: boolean;
  disabled: boolean;
  onToggle: (next: boolean) => void;
}) {
  return (
    <SettingRow
      label={label}
      help={
        <div className="space-y-1">
          <p>{help}</p>
          <p
            data-testid={`feature-status-${controlKey}`}
            className="text-foreground/80 font-medium"
          >
            {statusLine}
          </p>
          {extraLine && (
            <p data-testid={`feature-extra-${controlKey}`} className="text-muted-foreground">
              {extraLine}
            </p>
          )}
        </div>
      }
    >
      <Switch
        aria-label={label}
        data-testid={`feature-toggle-${controlKey}`}
        checked={checked}
        disabled={disabled}
        onCheckedChange={onToggle}
      />
    </SettingRow>
  );
}

export function GeneralFeatureControls() {
  const { settings, updateAsync, isPending } = useSettings();
  const capabilities = useCapabilities();
  const featureStatus = useFeatureStatus();
  const { t } = useI18n();
  const [pendingKey, setPendingKey] = useState<string | null>(null);

  const lspManagerAvailable = isCapabilityAvailable(capabilities, "lsp.manager");
  const lspEnabledValue = settings.lsp?.enabled;
  const lspBridgeValue = settings.lsp?.bridgeEnabled;
  const lspDirectDownloadValue = settings.lsp?.directDownload;
  const conversationQuoteValue = settings.sessions.conversationQuote;
  const approvedRecallValue = settings.sessions.approvedRecall;
  const workTasks = workTasksCapability(capabilities);
  const workTasksValue = settings.sessions.pmWorkTasks;
  const memoryRestoreReviewValue = settings.bots?.memoryRestoreReview;

  const featureStatusUnavailable = featureStatus.isError || featureStatus.isPending;
  const lspDirectStatus = featureStatusUnavailable
    ? undefined
    : featureStatus.data?.lspDirectDownload;

  const lspEnabledChecked = lspEnabledValue !== undefined ? lspEnabledValue : lspManagerAvailable;
  const lspDirectChecked =
    lspDirectDownloadValue !== undefined
      ? lspDirectDownloadValue
      : lspDirectStatus?.source === "environment" && lspDirectStatus.requested === true;

  const commit = async (key: string, patch: SettingsPatch) => {
    if (pendingKey !== null || isPending) return;
    setPendingKey(key);
    try {
      await updateAsync(patch);
    } catch {
      return;
    } finally {
      setPendingKey((current) => (current === key ? null : current));
    }
  };

  const sectionBusy = isPending || pendingKey !== null;

  return (
    <SettingsSection
      testId="settings-optin-general"
      title={t("settings.features.generalTitle")}
      description={t("settings.features.generalDesc")}
    >
      <FeatureToggleRow
        controlKey="lsp.enabled"
        label={t("settings.features.lspEnabled")}
        help={t("settings.features.lspEnabledHelp")}
        statusLine={capabilityStatusSummary(t, capabilities, "lsp.manager", lspEnabledValue, {
          envFallback: true,
        })}
        checked={lspEnabledChecked}
        disabled={sectionBusy}
        onToggle={(v) => void commit("lsp.enabled", { lsp: { enabled: v } })}
      />
      <FeatureToggleRow
        controlKey="lsp.bridgeEnabled"
        label={t("settings.features.lspBridgeEnabled")}
        help={t("settings.features.lspBridgeEnabledHelp")}
        statusLine={capabilityStatusSummary(t, capabilities, "lsp.bridge", lspBridgeValue, {
          inheritWhenUnset: true,
        })}
        checked={lspBridgeValue ?? lspManagerAvailable}
        disabled={!lspManagerAvailable || sectionBusy}
        onToggle={(v) => void commit("lsp.bridgeEnabled", { lsp: { bridgeEnabled: v } })}
      />
      <FeatureToggleRow
        controlKey="lsp.directDownload"
        label={t("settings.features.lspDirectDownload")}
        help={t("settings.features.lspDirectDownloadHelp")}
        statusLine={featureStatusSummary(
          t,
          lspDirectStatus,
          lspDirectDownloadValue,
          featureStatusUnavailable,
        )}
        checked={lspDirectChecked}
        disabled={sectionBusy}
        onToggle={(v) => void commit("lsp.directDownload", { lsp: { directDownload: v } })}
      />
      <FeatureToggleRow
        controlKey="sessions.conversationQuote"
        label={t("settings.features.conversationQuote")}
        help={t("settings.features.conversationQuoteHelp")}
        statusLine={capabilityStatusSummary(
          t,
          capabilities,
          "sessions.conversation_quote",
          conversationQuoteValue,
        )}
        checked={conversationQuoteValue === true}
        disabled={sectionBusy}
        onToggle={(v) =>
          void commit("sessions.conversationQuote", { sessions: { conversationQuote: v } })
        }
      />
      <FeatureToggleRow
        controlKey="sessions.approvedRecall"
        label={t("settings.features.approvedRecall")}
        help={t("settings.features.approvedRecallHelp")}
        statusLine={capabilityStatusSummary(
          t,
          capabilities,
          "sessions.approved_recall",
          approvedRecallValue,
        )}
        checked={approvedRecallValue === true}
        disabled={sectionBusy}
        onToggle={(v) =>
          void commit("sessions.approvedRecall", { sessions: { approvedRecall: v } })
        }
      />
      {workTasks ? (
        <FeatureToggleRow
          controlKey="sessions.pmWorkTasks"
          label={t("work.settingLabel")}
          help={t("work.settingHelp")}
          statusLine={stateSummary(t, workTasks, workTasksValue)}
          checked={workTasksValue === true}
          disabled={sectionBusy}
          onToggle={(v) => void commit("sessions.pmWorkTasks", { sessions: { pmWorkTasks: v } })}
        />
      ) : null}
      <FeatureToggleRow
        controlKey="bots.memoryRestoreReview"
        label={t("settings.features.memoryRestoreReview")}
        help={t("settings.features.memoryRestoreReviewHelp")}
        statusLine={capabilityStatusSummary(
          t,
          capabilities,
          "bots.memory_restore_review",
          memoryRestoreReviewValue,
        )}
        extraLine={t("settings.features.memoryRestoreBoundary")}
        checked={memoryRestoreReviewValue === true}
        disabled={sectionBusy}
        onToggle={(v) =>
          void commit("bots.memoryRestoreReview", { bots: { memoryRestoreReview: v } })
        }
      />
    </SettingsSection>
  );
}

export function ProviderFeatureControls() {
  const { settings, updateAsync, isPending } = useSettings();
  const capabilities = useCapabilities();
  const featureStatus = useFeatureStatus();
  const { t } = useI18n();
  const [pendingKey, setPendingKey] = useState<string | null>(null);

  const multiAccountValue = settings.providers.multiAccountLogin;
  const agySandboxValue = settings.providers.agyReadOnlySandbox;
  const claudeForceLiveValue = settings.providers.claudeForceLivePreflight;

  const featureStatusUnavailable = featureStatus.isError || featureStatus.isPending;
  const claudeForceStatus = featureStatusUnavailable
    ? undefined
    : featureStatus.data?.claudeForceLivePreflight;
  const verificationRequired = featureStatusUnavailable
    ? null
    : (featureStatus.data?.claudeSubscriptionVerificationRequired ?? null);

  const multiAccountChecked =
    multiAccountValue !== undefined
      ? multiAccountValue
      : isCapabilityAvailable(capabilities, "providers.multi_account_login");
  const agySandboxChecked =
    agySandboxValue !== undefined && agySandboxValue !== null
      ? agySandboxValue
      : isCapabilityAvailable(capabilities, "providers.agy_read_only");
  const claudeForceChecked =
    claudeForceLiveValue !== undefined
      ? claudeForceLiveValue
      : claudeForceStatus?.source === "environment" && claudeForceStatus.requested === true;

  const commit = async (key: string, patch: SettingsPatch) => {
    if (pendingKey !== null || isPending) return;
    setPendingKey(key);
    try {
      await updateAsync(patch);
    } catch {
      return;
    } finally {
      setPendingKey((current) => (current === key ? null : current));
    }
  };

  const sectionBusy = isPending || pendingKey !== null;

  return (
    <SettingsSection
      testId="settings-optin-providers"
      title={t("settings.features.providerTitle")}
      description={t("settings.features.providerDesc")}
    >
      <FeatureToggleRow
        controlKey="providers.multiAccountLogin"
        label={t("settings.features.multiAccountLogin")}
        help={t("settings.features.multiAccountLoginHelp")}
        statusLine={capabilityStatusSummary(
          t,
          capabilities,
          "providers.multi_account_login",
          multiAccountValue,
          { envFallback: true },
        )}
        checked={multiAccountChecked}
        disabled={sectionBusy}
        onToggle={(v) =>
          void commit("providers.multiAccountLogin", { providers: { multiAccountLogin: v } })
        }
      />
      <FeatureToggleRow
        controlKey="providers.agyReadOnlySandbox"
        label={t("settings.features.agyReadOnlySandbox")}
        help={t("settings.features.agyReadOnlySandboxHelp")}
        statusLine={capabilityStatusSummary(
          t,
          capabilities,
          "providers.agy_read_only",
          agySandboxValue,
          { envFallback: true },
        )}
        checked={agySandboxChecked}
        disabled={sectionBusy}
        onToggle={(v) =>
          void commit("providers.agyReadOnlySandbox", { providers: { agyReadOnlySandbox: v } })
        }
      />
      <FeatureToggleRow
        controlKey="providers.claudeForceLivePreflight"
        label={t("settings.features.claudeForceLivePreflight")}
        help={t("settings.features.claudeForceLivePreflightHelp")}
        statusLine={featureStatusSummary(
          t,
          claudeForceStatus,
          claudeForceLiveValue,
          featureStatusUnavailable,
        )}
        extraLine={
          verificationRequired === null
            ? t("settings.features.statusUnavailable")
            : verificationRequired
              ? t("settings.features.mandatoryVerificationActive")
              : t("settings.features.mandatoryVerificationRelaxed")
        }
        checked={claudeForceChecked}
        disabled={sectionBusy}
        onToggle={(v) =>
          void commit("providers.claudeForceLivePreflight", {
            providers: { claudeForceLivePreflight: v },
          })
        }
      />
    </SettingsSection>
  );
}
