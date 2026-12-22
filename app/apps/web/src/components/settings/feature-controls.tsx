import {
  type Capabilities,
  type CapabilityId,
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
import { SettingRow, SettingsSection, useFeatureStatus, useSettings } from "./settings-ui";

type Translate = (key: MessageKey, params?: Record<string, string | number>) => string;

function reasonText(t: Translate, reason: string | null | undefined): string {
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
      return t("settings.features.reasonMissingRuntime");
    case "unsupported_platform":
      return t("settings.features.reasonUnsupportedPlatform");
    case "release_prerequisite_unmet":
      return t("settings.features.reasonReleasePrerequisiteUnmet");
    default:
      return t("settings.features.reasonUnknown");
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
  inheritWhenUnset = false,
): string {
  if (value === true) return t("settings.features.prefEnabled");
  if (value === false) return t("settings.features.prefDisabled");
  return inheritWhenUnset ? t("settings.features.prefInherit") : t("settings.features.prefDefault");
}

function capabilityStatusSummary(
  t: Translate,
  capabilities: Capabilities | undefined,
  capabilityId: CapabilityId,
  configured: boolean | null | undefined,
  inheritWhenUnset = false,
): string {
  const pref = configuredPreferenceText(t, configured, inheritWhenUnset);
  const state = capabilityState(capabilities, capabilityId);
  if (state.state === "available") {
    return `${pref} · ${t("settings.features.effectiveAvailable")}`;
  }
  const detail = state.reason
    ? t("settings.features.effectiveUnavailableWithReason", {
        reason: reasonText(t, state.reason),
      })
    : t("settings.features.effectiveUnavailable");
  return `${pref} · ${detail}`;
}

function featureStatusSummary(
  t: Translate,
  status: FeatureSettingStatus | undefined,
  configured: boolean | null | undefined,
  fallbackUnavailable: boolean,
): string {
  const pref = configuredPreferenceText(t, configured);
  if (!status) {
    return fallbackUnavailable ? `${pref} · ${t("settings.features.statusUnavailable")}` : pref;
  }
  const effective = status.effective
    ? t("settings.features.effectiveActive")
    : status.reason
      ? t("settings.features.effectiveUnavailableWithReason", {
          reason: reasonText(t, status.reason as FeatureSettingReason),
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
  const memoryRestoreReviewValue = settings.bots?.memoryRestoreReview;

  const commit = async (key: string, patch: SettingsPatch) => {
    if (pendingKey !== null) return;
    setPendingKey(key);
    try {
      await updateAsync(patch);
    } catch {
      return;
    } finally {
      setPendingKey((current) => (current === key ? null : current));
    }
  };

  const rowBusy = (key: string) => isPending && pendingKey === key;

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
        statusLine={capabilityStatusSummary(t, capabilities, "lsp.manager", lspEnabledValue)}
        checked={lspEnabledValue === true}
        disabled={rowBusy("lsp.enabled")}
        onToggle={(v) => void commit("lsp.enabled", { lsp: { enabled: v } })}
      />
      <FeatureToggleRow
        controlKey="lsp.bridgeEnabled"
        label={t("settings.features.lspBridgeEnabled")}
        help={t("settings.features.lspBridgeEnabledHelp")}
        statusLine={capabilityStatusSummary(t, capabilities, "lsp.bridge", lspBridgeValue, true)}
        checked={lspBridgeValue ?? lspManagerAvailable}
        disabled={!lspManagerAvailable || rowBusy("lsp.bridgeEnabled")}
        onToggle={(v) => void commit("lsp.bridgeEnabled", { lsp: { bridgeEnabled: v } })}
      />
      <FeatureToggleRow
        controlKey="lsp.directDownload"
        label={t("settings.features.lspDirectDownload")}
        help={t("settings.features.lspDirectDownloadHelp")}
        statusLine={featureStatusSummary(
          t,
          featureStatus.data?.lspDirectDownload,
          lspDirectDownloadValue,
          featureStatus.isError,
        )}
        checked={lspDirectDownloadValue === true}
        disabled={rowBusy("lsp.directDownload")}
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
        disabled={rowBusy("sessions.conversationQuote")}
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
        disabled={rowBusy("sessions.approvedRecall")}
        onToggle={(v) =>
          void commit("sessions.approvedRecall", { sessions: { approvedRecall: v } })
        }
      />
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
        checked={memoryRestoreReviewValue === true}
        disabled={rowBusy("bots.memoryRestoreReview")}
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
  const verificationRequired = featureStatus.data?.claudeSubscriptionVerificationRequired ?? true;

  const commit = async (key: string, patch: SettingsPatch) => {
    if (pendingKey !== null) return;
    setPendingKey(key);
    try {
      await updateAsync(patch);
    } catch {
      return;
    } finally {
      setPendingKey((current) => (current === key ? null : current));
    }
  };

  const rowBusy = (key: string) => isPending && pendingKey === key;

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
        )}
        checked={multiAccountValue === true}
        disabled={rowBusy("providers.multiAccountLogin")}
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
        )}
        checked={agySandboxValue === true}
        disabled={rowBusy("providers.agyReadOnlySandbox")}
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
          featureStatus.data?.claudeForceLivePreflight,
          claudeForceLiveValue,
          featureStatus.isError,
        )}
        extraLine={
          verificationRequired
            ? t("settings.features.mandatoryVerificationActive")
            : t("settings.features.mandatoryVerificationRelaxed")
        }
        checked={claudeForceLiveValue === true}
        disabled={rowBusy("providers.claudeForceLivePreflight")}
        onToggle={(v) =>
          void commit("providers.claudeForceLivePreflight", {
            providers: { claudeForceLivePreflight: v },
          })
        }
      />
    </SettingsSection>
  );
}
