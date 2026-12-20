import type { Role, UiLanguage } from "@codeden/contracts";
import { AlertTriangle, CheckCircle2, CircleMinus } from "lucide-react";
import { type CSSProperties, useState } from "react";
import { ProviderMark } from "@/components/common/bits";
import { NumberField } from "@/components/common/number-field";
import { PickerFooterChoice } from "@/components/composer/model-picker/footer";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { KillSwitchButton } from "@/components/factory/kill-switch";
import { ProviderCliUpdatePanel } from "@/components/setup/provider-cli-update-panel";
import { AUTONOMY } from "@/components/thread/autonomy";
import { Button, Input } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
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
import { type ThemePreference, useThemeStore } from "@/stores/theme";
import { AgentEnvironmentSettings } from "./agent-environment";
import { CustomModelSettings } from "./custom-models";
import { FailoverChainEditor } from "./failover-chain-editor";
import { HttpEndpointHostsSettings, ProviderSecretKeysSettings } from "./http-endpoint-settings";
import { ModelVisibilitySettings } from "./model-visibility";
import { ProviderAccountsSettings } from "./provider-accounts";
import { ProviderHistorySettings } from "./provider-history";
import { ResponseStyleSettingsSection } from "./response-style";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { TokenSaverSettingsSection } from "./token-saver";
import { UpdateModeSetting } from "./update-mode";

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

function parseCompactionThresholdPercent(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const value = Number(trimmed);
  if (!Number.isSafeInteger(value) || value < 1 || value > 100) return null;
  return value;
}

function GlobalCompactionSettingRow() {
  const { settings, update } = useSettings();
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const current = settings.compaction?.autoCompactThresholdPercent ?? null;
  const serverThreshold = current !== null ? String(current) : "50";
  const [draftState, setDraftState] = useState<{ base: string; value: string }>({
    base: serverThreshold,
    value: serverThreshold,
  });
  const draft = draftState.base === serverThreshold ? draftState.value : serverThreshold;
  const parsed = parseCompactionThresholdPercent(draft);
  const valid = parsed !== null;
  return (
    <div data-testid="global-compaction-setting">
      <SettingRow
        label={isKo ? "자동 컨텍스트 압축" : "Auto-compact threshold"}
        help={
          current !== null
            ? isKo
              ? `컨텍스트가 ${current}%에 도달하면 자동 압축을 실행합니다. 세션별로 개별 덮어쓰기 또는 해제할 수 있습니다.`
              : `Auto-compact sessions when context reaches ${current}%. Individual sessions can override or release.`
            : isKo
              ? "현재 프로바이더 기본 압축 정책에 위임 중입니다."
              : "Currently delegated to each provider's default compaction policy."
        }
      >
        <div className="flex flex-wrap items-center gap-(--s1_5u)">
          <Input
            type="number"
            min={1}
            max={100}
            step={1}
            aria-label={isKo ? "전역 자동 압축 임계값(%)" : "Global auto-compact threshold (%)"}
            data-testid="global-compaction-input"
            value={draft}
            onChange={(e) => setDraftState({ base: serverThreshold, value: e.target.value })}
            className="h-8 w-16 px-(--s2u) py-0 text-xs tabular-nums md:text-xs"
          />
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="global-compaction-apply"
            disabled={!valid}
            onClick={() => {
              if (parsed === null) return;
              update({ compaction: { autoCompactThresholdPercent: parsed } });
            }}
          >
            {isKo ? "적용" : "Apply"}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="ghost"
            data-testid="global-compaction-clear"
            disabled={current === null}
            onClick={() => update({ compaction: { autoCompactThresholdPercent: null } })}
          >
            {isKo ? "해제" : "Reset"}
          </Button>
        </div>
      </SettingRow>
    </div>
  );
}

export function GeneralSettings() {
  const { settings, update } = useSettings();
  const afState = useSnapshotData((s) => s.af, undefined);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const showPrFeedback = isCapabilityAvailable(capabilities, "sessions.pr_feedback");
  const preference = useThemeStore((s) => s.preference);
  const setPreference = useThemeStore((s) => s.setPreference);
  const { lang, setLanguage, t } = useI18n();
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
            onChange={(v) => {
              setLanguage(v);
              update({ appearance: { language: v } });
            }}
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
        <SettingRow label={t("settings.general.followupsShow")}>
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
                checked={settings.sessions.prFeedback}
                onCheckedChange={(v) => update({ sessions: { prFeedback: v } })}
              />
            </SettingRow>
          </div>
        )}
        <SettingRow
          label={t("settings.general.autoRetry")}
          help={t("settings.general.autoRetryHelp")}
        >
          <Switch
            checked={settings.sessions.autoRetry}
            onCheckedChange={(v) => update({ sessions: { autoRetry: v } })}
          />
        </SettingRow>
        <GlobalCompactionSettingRow />
      </SettingsSection>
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
        <UpdateModeSetting />
      </SettingsSection>
      <SettingsSection
        title={t("settings.general.worktreesTitle")}
        description={t("settings.general.worktreesDesc")}
      >
        <SettingRow
          label={t("settings.general.worktreesCleanup")}
          help={t("settings.general.worktreesCleanupHelp")}
        >
          <Switch
            checked={settings.worktrees.cleanup}
            onCheckedChange={(v) => update({ worktrees: { cleanup: v } })}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.general.inactiveFor")}
          help={t("settings.general.inactiveForHelp")}
        >
          <div className="flex items-baseline gap-[var(--s2u)] text-xs text-muted-foreground">
            <NumberField
              min={1}
              max={365}
              aria-label={t("settings.general.daysBeforeCleanup")}
              disabled={!settings.worktrees.cleanup}
              value={settings.worktrees.afterDays}
              onChange={(afterDays) => update({ worktrees: { afterDays } })}
              wrapperClassName="w-20"
              className="h-8 text-xs"
            />
            {t("settings.general.days")}
          </div>
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title="AgentFlow 상태 뿌리"
        description="AgentFlow 작업 기록 및 상태가 저장되는 루트 디렉터리입니다."
      >
        {afState?.state_root_mismatch && (
          <div
            data-testid="af-state-root-mismatch"
            className="mx-[var(--s4u)] mt-3.5 flex items-center gap-[var(--s2u)] rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--status-waiting)_35%,transparent)] bg-[color-mix(in_oklch,var(--status-waiting)_10%,transparent)] p-[var(--s3u)] text-xs text-status-waiting"
          >
            <AlertTriangle className="size-4 shrink-0" />
            <span>
              {afState.state_root_warning || "호스트 상태 뿌리와 af 상태 뿌리가 일치하지 않습니다."}
            </span>
          </div>
        )}
        <SettingRow
          label="상태 뿌리 경로"
          help="호스트 및 CLI가 참조하는 상태 저장소 디렉터리입니다 (읽기 전용)."
        >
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
  orchestrator: ["총괄", "홈에서 여러 프로젝트의 요청을 조율합니다."],
  pm: ["프로젝트 매니저", "프로젝트별로 계획과 작업을 맡습니다."],
  agent: ["에이전트", "새 코딩 대화에서 사용할 모델입니다."],
} as const;

export function ProviderSettings({
  initialTab = "accounts",
}: {
  initialTab?: "accounts" | "cli-updates";
} = {}) {
  const ko = useI18n().lang === "ko";
  const [tabOverride, setTabOverride] = useState<{
    base: "accounts" | "cli-updates";
    selected: "accounts" | "cli-updates";
  } | null>(null);
  const activeTab = tabOverride?.base === initialTab ? tabOverride.selected : initialTab;
  const setActiveTab = (selected: "accounts" | "cli-updates") => {
    setTabOverride({ base: initialTab, selected });
  };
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
              <>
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
              </>
            )}
          />
        </div>
      </SettingRow>
    );
  };

  return (
    <>
      <div
        role="tablist"
        aria-label={ko ? "모델 및 계정 하위 탭" : "Model and account tabs"}
        data-testid="provider-settings-tabs"
        className="mb-[var(--s4u)] flex items-center gap-[var(--s4u)] border-b border-[var(--line)]"
      >
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === "accounts"}
          data-testid="provider-settings-tab-accounts"
          onClick={() => setActiveTab("accounts")}
          className={cn(
            "min-h-[var(--sz-control-md)] border-b-2 px-0 py-[var(--s2u)] text-[length:var(--t-body)] transition-colors",
            activeTab === "accounts"
              ? "border-[var(--brand)] font-semibold text-[var(--tile-fg)]"
              : "border-transparent font-medium text-[var(--fg3)] hover:text-foreground",
          )}
        >
          {ko ? "연결 계정" : "Connected accounts"}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={activeTab === "cli-updates"}
          data-testid="provider-settings-tab-cli-updates"
          onClick={() => setActiveTab("cli-updates")}
          className={cn(
            "min-h-[var(--sz-control-md)] border-b-2 px-0 py-[var(--s2u)] text-[length:var(--t-body)] transition-colors",
            activeTab === "cli-updates"
              ? "border-[var(--brand)] font-semibold text-[var(--tile-fg)]"
              : "border-transparent font-medium text-[var(--fg3)] hover:text-foreground",
          )}
        >
          {ko ? "CLI 업데이트" : "CLI updates"}
        </button>
      </div>
      {activeTab === "cli-updates" ? (
        <ProviderCliUpdatePanel />
      ) : (
        <>
          <SettingsSection
            rows
            testId="settings-default-roles"
            title={ko ? "역할별 기본 모델" : "Defaults per role"}
          >
            {roles.filter((item) => item.role !== "agent").map(roleRow)}
          </SettingsSection>
          <ProviderAccountsSettings disabledProviders={disabledSet}>
            <SettingsSection rows title={ko ? "설치된 프로바이더" : "Installed providers"}>
              {providers.map((p) => {
                const availability = providerAvailability(p.id, checks);
                const disabled = disabledSet.has(p.id);
                return (
                  <SettingRow
                    key={p.id}
                    label={p.displayName}
                    help={
                      disabled
                        ? ko
                          ? "새 대화와 자동 전환에서 제외됩니다."
                          : "Disabled for new sessions, auto-selection and fallbacks."
                        : availability.ready
                          ? ko
                            ? `모델 ${p.models.length}개 · 사용 가능`
                            : `${p.models.length} models · ${Object.entries(p.capabilities).filter(([, v]) => v).length} capabilities`
                          : (availability.detail ?? undefined)
                    }
                  >
                    <div className="flex items-center gap-[var(--s2_5u)]">
                      <span
                        className="mk shrink-0"
                        data-r={disabled ? "idle" : availability.ready ? "ok" : "warn"}
                        aria-hidden="true"
                      >
                        {disabled ? (
                          <CircleMinus className="size-[var(--s3_5u)]" />
                        ) : availability.ready ? (
                          <CheckCircle2 className="size-[var(--s3_5u)]" />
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
                      ) : availability.ready ? (
                        <span
                          className="badge"
                          style={{ "--tone": "var(--done)" } as CSSProperties}
                        >
                          {ko ? "사용 가능" : "Ready"}
                        </span>
                      ) : (
                        <span
                          className="badge"
                          style={{ "--tone": "var(--needs)" } as CSSProperties}
                        >
                          {availability.reason}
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
          <SettingsSection title={ko ? "자동 전환" : "Automatic switching"}>
            <SettingRow
              label={
                ko
                  ? "한도 도달 시 프로바이더 자동 전환"
                  : "Switch provider automatically when a limit is hit"
              }
              help={
                ko
                  ? "한도에 도달하면 사용 가능한 프로바이더로 메시지를 다시 보냅니다. 한도가 초기화되면 원래 프로바이더로 돌아갑니다. 끄면 요청이 실패하고 재시도를 기다립니다."
                  : "When the orchestrator's or a project manager's provider reaches its usage limit, AgentFlow moves them to another ready provider, sends your message again and says so in their chat and the inbox. They move back once the limit has reset. Off: the turn fails and waits for you."
              }
            >
              <Switch
                checked={settings.providers.autoSwitchOnLimit}
                onCheckedChange={(v) => update({ providers: { autoSwitchOnLimit: v } })}
              />
            </SettingRow>
          </SettingsSection>
          <FailoverChainEditor />
          <ModelVisibilitySettings />
          <CustomModelSettings />
          <HttpEndpointHostsSettings />
          <ProviderSecretKeysSettings />
          <ProviderHistorySettings />
        </>
      )}
    </>
  );
}

export function AutonomySettings() {
  const { settings, update } = useSettings();
  return (
    <SettingsSection
      title="Default permissions"
      description="From Read-only to Full, mapped onto each provider's native enforcement. Override per project, per session and per automation."
    >
      <div
        className="grid gap-[var(--s3u)] p-[var(--s4u)] sm:grid-cols-2"
        data-testid="autonomy-cards"
      >
        {(Object.keys(AUTONOMY) as (keyof typeof AUTONOMY)[]).map((level) => {
          const a = AUTONOMY[level];
          const active = settings.autonomy.default === level;
          return (
            <Button
              key={level}
              type="button"
              variant="unstyled"
              size="unstyled"
              aria-pressed={active}
              data-autonomy-level={level}
              onClick={() => update({ autonomy: { default: level } })}
              className="pick flex-col items-stretch justify-start whitespace-normal font-normal transition-colors hover:bg-[var(--s2)]"
            >
              <span className="flex w-full items-center gap-[var(--s2_5u)]">
                <a.icon
                  className={cn("ic size-[18px] shrink-0", active ? "text-[var(--ember)]" : a.tone)}
                  aria-hidden="true"
                />
                <span className="t-ui flex-1 font-semibold text-foreground">{a.label}</span>
                {level === "auto" && (
                  <span className="chip t-3xs py-[var(--s0_5u)] px-[var(--s2u)]">recommended</span>
                )}
              </span>
              <span className="t-2xs ink3 mt-[var(--s2u)] block leading-relaxed">
                {a.description}
              </span>
              <code className="t-3xs ink4 mono mt-[var(--s2u)] block">{level}</code>
            </Button>
          );
        })}
      </div>
      <SettingRow
        label="Risky actions"
        help="Writes outside the worktree, force pushes, deleting branches, global installs, unlisted network hosts and secrets access always go to your inbox in Auto."
      >
        <span className="t-ui text-foreground">Always ask</span>
      </SettingRow>
    </SettingsSection>
  );
}

export function UtilitySettings() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const { settings, update } = useSettings();
  const providers = useEnabledProviders();
  if (!isCapabilityAvailable(capabilities, "settings.utility_model")) {
    return null;
  }
  const jobs = [
    ["followups", "Follow-up suggestions", "When the agent didn't suggest any itself."],
    ["sessionTitles", "Session titles", "Short titles from the first message."],
    ["noticeSummaries", "Notice summaries", "One-line summaries in PM wake-ups."],
    [
      "handoffSummaries",
      "Handoff summaries",
      "What a session did, in the brief of a handoff. Off: its last reply.",
    ],
  ] as const;
  const utilityAuto = settings.utilityModel.provider === "auto";
  return (
    <div data-testid="settings-utility-model-section">
      <SettingsSection
        title="Utility model"
        description="One small, cheap model for side jobs. Runs through an installed provider, no extra API key. It also writes read-aloud TL;DRs, chosen in Voice."
      >
        <SettingRow label="Model">
          <div className="rounded-lg border border-border px-[var(--s1u)] py-0.5">
            <ModelPicker
              providers={providers}
              align="end"
              effort={false}
              placeholder="Auto (smallest available)"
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
                  Auto: the smallest available model
                </PickerFooterChoice>
              )}
            />
          </div>
        </SettingRow>
        {jobs.map(([key, label, help]) => (
          <SettingRow key={key} label={label} help={help}>
            <Switch
              checked={settings.utilityModel.jobs[key]}
              onCheckedChange={(v) => update({ utilityModel: { jobs: { [key]: v } } })}
            />
          </SettingRow>
        ))}
      </SettingsSection>
    </div>
  );
}
