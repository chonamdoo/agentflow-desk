import type { Role, UiLanguage } from "@codeden/contracts";
import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, CheckCircle2, CircleMinus } from "lucide-react";
import { type CSSProperties, useSyncExternalStore } from "react";
import { ProviderMark } from "@/components/common/bits";
import { NumberField } from "@/components/common/number-field";
import { resolveProviderDiscoverySummary } from "@/components/composer/model-picker/discovery-status";
import { PickerFooterChoice } from "@/components/composer/model-picker/footer";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { KillSwitchButton } from "@/components/factory/kill-switch";
import { ProviderCliUpdatePanel } from "@/components/setup/provider-cli-update-panel";
import { useBotsStatus } from "@/components/shell/bots-status";
import { Button, Input } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import {
  type ArchiveConnectionGuard,
  captureArchiveConnectionGuard,
  isArchiveServerIdentityCertain,
  isWorktreeSaveAborted,
} from "@/lib/api/http-orchestration";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useGlobalStopSetting } from "@/lib/factory";
import { useI18n } from "@/lib/i18n";
import {
  useEnabledProviders,
  useOptionalSnapshotData,
  useSetupStatus,
  useSnapshotData,
} from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { type ThemePreference, useThemeStore } from "@/stores/theme";
import { useUiStore } from "@/stores/ui";
import { AgentEnvironmentSettings } from "./agent-environment";
import { CompactionSettings } from "./compaction-settings";
import { CustomModelSettings } from "./custom-models";
import { GeneralFeatureControls, ProviderFeatureControls } from "./feature-controls";
import { HttpEndpointHostsSettings, ProviderSecretKeysSettings } from "./http-endpoint-settings";
import { LimitResumeSettings } from "./limit-resume-settings";
import { ModelVisibilitySettings } from "./model-visibility";
import { ProviderAccountsSettings, type ProviderSettingsTab } from "./provider-accounts";
import { ProviderDiagnosticsSection } from "./provider-diagnostics";
import { ProviderHistorySettings } from "./provider-history";
import { ResponseStyleSettingsSection } from "./response-style";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { SkillAutoLoadSetting } from "./skill-auto-load-setting";
import { TokenSaverSettingsSection } from "./token-saver";
import { UpdateModeSummaryRow } from "./update-mode";

function GlobalStopSettingRow() {
  const { data: state } = useGlobalStopSetting();
  const { t } = useI18n();
  return (
    <SettingRow
      label={t("settings.general.killSwitch")}
      help={t(
        !state
          ? "settings.general.killSwitchUnknownHelp"
          : state.killSwitch
            ? "settings.general.killSwitchOnHelp"
            : "settings.general.killSwitchOffHelp",
      )}
    >
      <KillSwitchButton
        scope="global"
        on={state?.killSwitch === true}
        revision={state?.killSwitchRevision}
        size="xs"
      />
    </SettingRow>
  );
}

function StopAllSettingRow() {
  const { t } = useI18n();
  const open = useUiStore((s) => s.setStopAllOpen);
  const botsStatus = useBotsStatus();
  const estopActive = botsStatus.data?.estop === true;
  const statusFailed = botsStatus.isError;
  if (!estopActive && !statusFailed) return null;
  return (
    <SettingRow
      label={t(estopActive ? "stopAll.activeTitle" : "stopAll.statusFailed")}
      help={t(statusFailed ? "stopAll.statusFailedBody" : "stopAll.activeBody")}
    >
      <Button type="button" variant="outline" size="xs" onClick={() => open(true)}>
        {t(estopActive ? "ambient.releaseEstop" : "stopAll.retry")}
      </Button>
    </SettingRow>
  );
}

type SaveWorktreeDays = ReturnType<typeof useSettings>["updateAsync"];

function createWorktreeDaysStore() {
  type Save = {
    scope: ArchiveConnectionGuard;
    days: number;
    update: SaveWorktreeDays;
    inFlight: boolean;
  };
  let pending: Save | null = null;
  const listeners = new Set<() => void>();
  let detach: (() => void) | undefined;
  function changed() {
    for (const listener of listeners) listener();
  }
  function clear() {
    pending = null;
    detach?.();
    detach = undefined;
    changed();
  }
  async function flush() {
    const save = pending;
    if (!save) return;
    if (isWorktreeSaveAborted(save.scope)) return clear();
    if (
      save.inFlight ||
      !isArchiveServerIdentityCertain(save.scope) ||
      useConnectionStore.getState().disconnected
    )
      return;
    save.inFlight = true;
    const afterDays = save.days;
    try {
      await save.update({ worktrees: { afterDays } });
    } catch {
      if (pending === save) clear();
      return;
    } finally {
      save.inFlight = false;
    }
    if (pending !== save) return;
    if (afterDays === save.days) return clear();
    await flush();
  }
  return {
    read: () => pending?.days ?? null,
    subscribe(onChange: () => void) {
      listeners.add(onChange);
      return () => {
        listeners.delete(onChange);
      };
    },
    save(days: number, update: SaveWorktreeDays) {
      if (pending && !isWorktreeSaveAborted(pending.scope)) {
        pending.days = days;
      } else {
        pending = { scope: captureArchiveConnectionGuard(), days, update, inFlight: false };
      }
      if (!detach) {
        const offConnection = useConnectionStore.subscribe(flush);
        const offEpoch = useComposerDraftAuthEpoch.subscribe(flush);
        detach = () => {
          offConnection();
          offEpoch();
        };
      }
      changed();
      return flush();
    },
  };
}

const daysByClient = new WeakMap<QueryClient, ReturnType<typeof createWorktreeDaysStore>>();

function useWorktreeDays(saved: number, update: SaveWorktreeDays) {
  const client = useQueryClient();
  let store = daysByClient.get(client);
  if (!store) {
    store = createWorktreeDaysStore();
    daysByClient.set(client, store);
  }
  const draft = useSyncExternalStore(store.subscribe, store.read, store.read);
  return [draft ?? saved, (days: number) => store.save(days, update)] as const;
}

function normalizeUtilityProviderKey(raw: string): string {
  const trimmed = raw.trim();
  return trimmed.length === 0 ? "auto" : trimmed.toLowerCase();
}

function followupHelpKey(
  showFollowups: boolean,
  jobEnabled: boolean,
  utilityProvider: string,
  providers: readonly { id: string; capabilities: { oneShot?: boolean; followups?: boolean } }[],
  disabledProviders: readonly string[],
) {
  if (!showFollowups && !jobEnabled) return "settings.general.followupsOffBothHelp" as const;
  if (!showFollowups) return "settings.general.followupsOffShowHelp" as const;
  if (!jobEnabled) return "settings.general.followupsOffJobHelp" as const;
  const normalized = normalizeUtilityProviderKey(utilityProvider);
  if (normalized === "none" || normalized === "off" || normalized === "disabled") {
    return "settings.general.followupsOffProviderHelp" as const;
  }
  if (normalized === "auto") return "settings.general.followupsAutoHelp" as const;
  if (
    disabledProviders.some((id) => {
      const key = id.trim();
      return key.length > 0 && !key.includes(":") && key.toLowerCase() === normalized;
    })
  ) {
    return "settings.general.followupsOffDisabledProviderHelp" as const;
  }
  const selected = providers.find((p) => p.id.trim().toLowerCase() === normalized);
  if (!selected) return "settings.general.followupsUnconfirmedHelp" as const;
  return selected.capabilities.oneShot === true && selected.capabilities.followups !== false
    ? ("settings.general.followupsReadyHelp" as const)
    : ("settings.general.followupsUnsupportedHelp" as const);
}

export function GeneralSettings() {
  const { settings, update, updateAsync } = useSettings();
  const [days, changeDays] = useWorktreeDays(settings.worktrees.afterDays, updateAsync);
  const afState = useSnapshotData((s) => s.af, undefined);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const providers = useEnabledProviders();
  const showPrFeedback = isCapabilityAvailable(capabilities, "sessions.pr_feedback");
  const showUtilityModel = isCapabilityAvailable(capabilities, "settings.utility_model");
  const utilityAuto = normalizeUtilityProviderKey(settings.utilityModel.provider) === "auto";
  const followupStatusKey = followupHelpKey(
    settings.followups.enabled,
    settings.utilityModel.jobs.followups,
    settings.utilityModel.provider,
    providers,
    settings.providers.disabled,
  );
  const preference = useThemeStore((s) => s.preference);
  const setPreference = useThemeStore((s) => s.setPreference);
  const { lang, t } = useI18n();
  return (
    <>
      <SettingsSection title={t("settings.general.appearance")}>
        <SettingRow label={t("settings.general.theme")} help={t("settings.general.themeHelp")}>
          <Segmented<ThemePreference>
            value={preference}
            onChange={(v) => {
              setPreference(v);
              update({ appearance: { theme: v } });
            }}
            options={[
              { value: "dark", label: t("settings.general.themeDark") },
              { value: "light", label: t("settings.general.themeLight") },
              { value: "system", label: t("settings.general.themeSystem") },
            ]}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.general.language")}
          help={t("settings.general.languageHelp")}
        >
          <Segmented<UiLanguage>
            testId="language-selector"
            value={lang}
            onChange={(v) => update({ appearance: { language: v } })}
            options={[
              { value: "en", label: t("settings.general.languageEn") },
              { value: "ko", label: t("settings.general.languageKo") },
            ]}
          />
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title={t("settings.general.followupsTitle")}
        description={t("settings.general.followupsDesc")}
      >
        <SettingRow
          label={t("settings.general.followupsShow")}
          help={
            <span
              data-testid={
                utilityAuto ? "settings-followups-auto-help" : "settings-followups-state-help"
              }
              className="flex flex-wrap items-center gap-x-[var(--s2u)] gap-y-[var(--s1u)]"
            >
              <span>{t(followupStatusKey)}</span>
              {showUtilityModel && (
                <Link
                  to="/settings/$section"
                  params={{ section: "utility" }}
                  replace
                  data-testid="settings-followups-utility-link"
                  className="inline-flex items-center font-medium text-foreground underline underline-offset-2 hover:text-fg2 pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  {t("settings.general.followupsAutoLink")}
                </Link>
              )}
            </span>
          }
        >
          <Switch
            checked={settings.followups.enabled}
            onCheckedChange={(v) => update({ followups: { enabled: v } })}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.general.followupsSend")}
          help={t("settings.general.followupsSendHelp")}
        >
          <Switch
            checked={settings.followups.sendOnClick}
            onCheckedChange={(v) => update({ followups: { sendOnClick: v } })}
          />
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title={t("settings.general.sessionsTitle")}
        description={t("settings.general.sessionsDesc")}
      >
        {showPrFeedback && (
          <div data-testid="settings-pr-feedback-row">
            <SettingRow
              label={t("settings.general.prFeedback")}
              help={t("settings.general.prFeedbackHelp")}
            >
              <Switch
                aria-label={t("settings.general.prFeedback")}
                checked={settings.sessions.prFeedback}
                onCheckedChange={(v) => update({ sessions: { prFeedback: v } })}
              />
            </SettingRow>
          </div>
        )}
        {settings.sessions.continueAfterRestart !== undefined && (
          <div data-testid="settings-continue-after-restart-row">
            <SettingRow
              label={t("settings.general.continueAfterRestart")}
              help={t("settings.general.continueAfterRestartHelp")}
            >
              <Switch
                aria-label={t("settings.general.continueAfterRestart")}
                checked={settings.sessions.continueAfterRestart}
                onCheckedChange={(v) => update({ sessions: { continueAfterRestart: v } })}
              />
            </SettingRow>
          </div>
        )}
        <LimitResumeSettings />
        <CompactionSettings />
      </SettingsSection>
      <SkillAutoLoadSetting />
      <GeneralFeatureControls />
      <ResponseStyleSettingsSection />
      <TokenSaverSettingsSection />
      <AgentEnvironmentSettings />
      <SettingsSection title={t("settings.general.backgroundTitle")}>
        <SettingRow
          label={t("settings.general.automations")}
          help={t("settings.general.automationsHelp")}
        >
          <Switch
            checked={settings.automations.enabled}
            onCheckedChange={(v) => update({ automations: { enabled: v } })}
          />
        </SettingRow>
        <GlobalStopSettingRow />
        <StopAllSettingRow />
        <UpdateModeSummaryRow />
      </SettingsSection>
      <SettingsSection title={t("settings.general.worktreesTitle")}>
        <SettingRow
          label={t("settings.general.worktreesImmediateTitle")}
          help={t("settings.general.worktreesImmediateHelp")}
        />
        <SettingRow
          label={t("settings.general.worktreesCleanup")}
          help={t("settings.general.worktreesCleanupHelp")}
        >
          <Switch
            aria-label={t("settings.general.worktreesCleanup")}
            checked={settings.worktrees.cleanup}
            onCheckedChange={(v) => update({ worktrees: { cleanup: v } })}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.general.inactiveFor")}
          help={t("settings.general.inactiveForHelp")}
        >
          <div className="flex items-center gap-[var(--s1_5u)] text-xs text-muted-foreground">
            <Button
              type="button"
              variant="outline"
              size="icon-sm"
              aria-label={t("settings.general.daysDecrease")}
              title={t("settings.general.daysDecrease")}
              disabled={!settings.worktrees.cleanup || days <= 1}
              onClick={() => void changeDays(Math.max(1, days - 1))}
            >
              −
            </Button>
            <NumberField
              min={1}
              max={365}
              aria-label={t("settings.general.daysBeforeCleanup")}
              disabled={!settings.worktrees.cleanup}
              value={days}
              onChange={changeDays}
              wrapperClassName="w-20"
              className="h-8 text-xs"
            />
            <span>{t("settings.general.days")}</span>
            <Button
              type="button"
              variant="outline"
              size="icon-sm"
              aria-label={t("settings.general.daysIncrease")}
              title={t("settings.general.daysIncrease")}
              disabled={!settings.worktrees.cleanup || days >= 365}
              onClick={() => void changeDays(Math.min(365, days + 1))}
            >
              +
            </Button>
          </div>
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title="Nara 데이터 폴더"
        description="작업 기록과 앱 상태가 저장되는 기본 폴더입니다."
      >
        {afState?.state_root_mismatch && (
          <div
            data-testid="af-state-root-mismatch"
            className="mx-[var(--s4u)] mt-3.5 flex items-center gap-[var(--s2u)] rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--status-waiting)_35%,transparent)] bg-[color-mix(in_oklch,var(--status-waiting)_10%,transparent)] p-[var(--s3u)] text-xs text-status-waiting"
          >
            <AlertTriangle className="size-4 shrink-0" />
            <span>
              {afState.state_root_warning || "앱과 CLI가 서로 다른 데이터 폴더를 보고 있습니다."}
            </span>
          </div>
        )}
        <SettingRow label="데이터 폴더 경로" help="앱과 CLI가 함께 쓰는 폴더입니다 (읽기 전용).">
          <Input
            readOnly
            data-testid="af-state-root"
            value={afState?.state_root ?? afState?.host_state_root ?? "설정되지 않음"}
            className="mono h-auto min-h-[var(--sz-control-sm)] w-full text-muted-foreground outline-none sm:w-80"
          />
        </SettingRow>
      </SettingsSection>
    </>
  );
}

const roles: { role: Exclude<Role, "worker">; label: string; help: string }[] = [
  { role: "orchestrator", label: "Orchestrator", help: "Your front door across projects." },
  { role: "pm", label: "Project managers", help: "Triage, planning and follow-up per project." },
  { role: "agent", label: "Agent sessions", help: "Default for new coding sessions." },
];

const roleCopy = {
  orchestrator: ["총괄", "여러 프로젝트의 요청을 한곳에서 조율합니다."],
  pm: ["프로젝트 매니저", "프로젝트별로 계획과 작업을 맡습니다."],
  agent: ["에이전트", "새 코딩 대화에서 사용할 모델입니다."],
} as const;

export function ProviderSettings({
  initialTab = "accounts",
}: {
  initialTab?: ProviderSettingsTab;
} = {}) {
  const ko = useI18n().lang === "ko";
  const { settings, update } = useSettings();
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const disabledSet = new Set(settings.providers.disabled);
  const enabledProviders = providers.filter((p) => !disabledSet.has(p.id));
  const toggleProvider = (providerId: string, enabled: boolean) => {
    const next = enabled
      ? settings.providers.disabled.filter((id) => id !== providerId)
      : settings.providers.disabled.includes(providerId)
        ? settings.providers.disabled
        : [...settings.providers.disabled, providerId];
    update({ providers: { disabled: next } });
  };
  // The same checks as the setup checklist, so the two screens never disagree.
  const checks = useSetupStatus({ staleTime: 60_000 }).data?.checks;
  const roleRow = ({ role, label, help }: (typeof roles)[number]) => {
    const current = settings.providers[role];
    const auto = current.provider === "auto";
    return (
      <SettingRow
        key={role}
        label={ko ? roleCopy[role][0] : label}
        help={ko ? roleCopy[role][1] : help}
      >
        <div className="set-model">
          <ModelPicker
            providers={enabledProviders}
            requireReadOnly={role !== "agent"}
            triggerVariant="field"
            align="end"
            placeholder={ko ? "기본 모델" : "Auto"}
            value={
              auto
                ? null
                : { provider: current.provider, model: current.model, effort: current.effort }
            }
            onChange={(next) => update({ providers: { [role]: next } })}
            footer={(close) => (
              <div className="flex w-full min-w-0 flex-col gap-1">
                {role !== "agent" && (
                  <p className="t-2xs ink3 px-[var(--s2u)]">
                    {ko
                      ? "프로바이더를 바꾸면 다음 메시지부터 새 대화가 시작됩니다."
                      : "Changing providers starts a new conversation with your next message."}
                  </p>
                )}
                <PickerFooterChoice
                  active={auto}
                  onClick={() => {
                    update({
                      providers: { [role]: { provider: "auto", model: null, effort: null } },
                    });
                    close();
                  }}
                >
                  {ko
                    ? "사용 가능한 첫 프로바이더의 기본 모델"
                    : "Auto: the first ready provider and its default model"}
                </PickerFooterChoice>
              </div>
            )}
          />
        </div>
      </SettingRow>
    );
  };

  return (
    <>
      <SettingsSection
        rows
        testId="settings-default-roles"
        title={ko ? "역할별 기본 모델" : "Defaults per role"}
      >
        {roles.filter((item) => item.role !== "agent").map(roleRow)}
      </SettingsSection>
      <ProviderAccountsSettings
        disabledProviders={disabledSet}
        initialTab={initialTab}
        cliUpdatesSlot={<ProviderCliUpdatePanel />}
      >
        <SettingsSection rows title={ko ? "설치된 프로바이더" : "Installed providers"}>
          {providers.map((p) => {
            const availability = providerAvailability(p.id, checks);
            const disabled = disabledSet.has(p.id);
            const discovery = resolveProviderDiscoverySummary(p.capabilities, ko ? "ko" : "en");
            const discoveryFailed =
              discovery.kind === "auth_required" ||
              discovery.kind === "all_omitted" ||
              discovery.kind === "unavailable";
            const ready = availability.ready && !discoveryFailed;
            const statusReason = !availability.ready
              ? availability.reason
              : discoveryFailed
                ? discovery.title
                : null;
            const helpText = disabled
              ? ko
                ? "새 대화에서 제외됩니다."
                : "Disabled for new sessions."
              : !availability.ready
                ? (availability.detail ?? undefined)
                : discoveryFailed
                  ? discovery.detail
                  : discovery.kind === "partial_omitted"
                    ? ko
                      ? `모델 ${p.models.length}개 · ${discovery.omittedCount}개 제외됨${discovery.reasonsText ? ` (${discovery.reasonsText})` : ""}`
                      : `${p.models.length} models · ${discovery.omittedCount} omitted${discovery.reasonsText ? ` (${discovery.reasonsText})` : ""}`
                    : ko
                      ? `모델 ${p.models.length}개 · 사용 가능`
                      : `${p.models.length} models · ${Object.entries(p.capabilities).filter(([, v]) => v).length} capabilities`;
            return (
              <SettingRow key={p.id} label={p.displayName} help={helpText}>
                <div className="flex items-center gap-[var(--s2_5u)]">
                  <span
                    className="mk shrink-0"
                    data-r={disabled ? "idle" : ready ? "ok" : "warn"}
                    aria-hidden="true"
                  >
                    {disabled ? (
                      <CircleMinus className="size-[var(--s3_5u)]" />
                    ) : ready ? (
                      <CheckCircle2 className="size-[var(--s4u)]" />
                    ) : (
                      <AlertTriangle className="size-[var(--s3_5u)]" />
                    )}
                  </span>
                  <ProviderMark
                    provider={p.id}
                    className={cn(
                      "size-[var(--sz-icon-lg)]",
                      disabled && "opacity-[var(--op-muted)]",
                    )}
                  />
                  {disabled ? (
                    <span className="chip t-2xs">{ko ? "꺼짐" : "Disabled"}</span>
                  ) : ready ? (
                    <span className="badge" style={{ "--tone": "var(--done)" } as CSSProperties}>
                      {ko ? "사용 가능" : "Ready"}
                    </span>
                  ) : (
                    <span className="badge" style={{ "--tone": "var(--needs)" } as CSSProperties}>
                      {statusReason}
                    </span>
                  )}
                  <Switch
                    checked={!disabled}
                    onCheckedChange={(checked) => toggleProvider(p.id, checked)}
                    aria-label={ko ? `${p.displayName} 사용` : `Enable ${p.displayName}`}
                    data-testid={`provider-toggle-${p.id}`}
                  />
                </div>
              </SettingRow>
            );
          })}
        </SettingsSection>
      </ProviderAccountsSettings>
      <SettingsSection
        rows
        testId="settings-agent-default"
        title={ko ? "코딩 대화" : "Coding sessions"}
      >
        {roles.filter((item) => item.role === "agent").map(roleRow)}
      </SettingsSection>
      <ModelVisibilitySettings />
      <CustomModelSettings />
      <HttpEndpointHostsSettings />
      <ProviderSecretKeysSettings />
      <ProviderHistorySettings />
      <ProviderFeatureControls />
      <ProviderDiagnosticsSection defaultExpanded={false} />
    </>
  );
}

export function UtilitySettings() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const providers = useEnabledProviders();
  if (!isCapabilityAvailable(capabilities, "settings.utility_model")) {
    return null;
  }
  const jobs = [
    [
      "followups",
      t("settings.utility.job.followups.label"),
      t("settings.utility.job.followups.help"),
    ],
    [
      "sessionTitles",
      t("settings.utility.job.sessionTitles.label"),
      t("settings.utility.job.sessionTitles.help"),
    ],
    [
      "noticeSummaries",
      t("settings.utility.job.noticeSummaries.label"),
      t("settings.utility.job.noticeSummaries.help"),
    ],
    [
      "handoffSummaries",
      t("settings.utility.job.handoffSummaries.label"),
      t("settings.utility.job.handoffSummaries.help"),
    ],
  ] as const;
  const utilityAuto = normalizeUtilityProviderKey(settings.utilityModel.provider) === "auto";
  const followupStatusKey = followupHelpKey(
    settings.followups.enabled,
    settings.utilityModel.jobs.followups,
    settings.utilityModel.provider,
    providers,
    settings.providers.disabled,
  );
  const capable = providers.filter((p) => p.capabilities.oneShot === true);
  const hasConnectedNonOneShot = providers.length > 0 && capable.length === 0;
  const incapable = providers.find(
    (p) => p.id === settings.utilityModel.provider && p.capabilities.oneShot !== true,
  );
  return (
    <div data-testid="settings-utility-model-section">
      <SettingsSection title={t("settings.utility.title")} description={t("settings.utility.desc")}>
        <SettingRow
          label={t("settings.utility.model")}
          help={
            incapable ? (
              <span
                role="alert"
                data-testid="settings-utility-incapable-warning"
                className="mt-[var(--s1_5u)] flex items-start gap-[var(--s1_5u)] rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--status-waiting)_35%,transparent)] bg-[color-mix(in_oklch,var(--status-waiting)_10%,transparent)] px-[var(--s2_5u)] py-[var(--s2u)] text-status-waiting"
              >
                <AlertTriangle className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
                <span>
                  {t("settings.utility.incapableWarning", { provider: incapable.displayName })}
                </span>
              </span>
            ) : (
              t("settings.utility.modelHelp")
            )
          }
        >
          <div className="rounded-lg border border-border px-[var(--s1u)] py-0.5">
            <ModelPicker
              providers={providers}
              providerDisabledReason={(candidate) =>
                candidate.capabilities.oneShot === true
                  ? null
                  : t("settings.utility.oneShotProviderUnsupported", {
                      provider: candidate.displayName,
                    })
              }
              align="end"
              effort={false}
              placeholder={t("settings.utility.autoPlaceholder")}
              emptyState={
                hasConnectedNonOneShot
                  ? {
                      message: t("settings.utility.noCapableProviders"),
                      hideConnectShortcut: true,
                    }
                  : undefined
              }
              value={
                utilityAuto
                  ? null
                  : {
                      provider: settings.utilityModel.provider,
                      model: settings.utilityModel.model,
                      effort: null,
                    }
              }
              onChange={(next) =>
                update({ utilityModel: { provider: next.provider, model: next.model } })
              }
              footer={(close) => (
                <PickerFooterChoice
                  active={utilityAuto}
                  onClick={() => {
                    update({ utilityModel: { provider: "auto", model: null } });
                    close();
                  }}
                >
                  {t("settings.utility.autoFooter")}
                </PickerFooterChoice>
              )}
            />
          </div>
        </SettingRow>
        {jobs.map(([key, label, help]) => (
          <SettingRow
            key={key}
            label={label}
            help={
              key === "followups" ? (
                <span className="flex flex-col gap-[var(--s1u)]">
                  <span>{help}</span>
                  <span data-testid="settings-utility-followups-status">
                    {t(followupStatusKey)}
                  </span>
                </span>
              ) : (
                help
              )
            }
          >
            <Switch
              aria-label={label}
              checked={settings.utilityModel.jobs[key]}
              onCheckedChange={(v) => update({ utilityModel: { jobs: { [key]: v } } })}
            />
          </SettingRow>
        ))}
      </SettingsSection>
    </div>
  );
}
