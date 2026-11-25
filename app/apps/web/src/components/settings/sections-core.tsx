import type { Role } from "@codeden/contracts";
import { AlertTriangle } from "lucide-react";
import { ProviderMark } from "@/components/common/bits";
import { NumberField } from "@/components/common/number-field";
import { PickerFooterChoice } from "@/components/composer/model-picker/footer";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import { ModelPicker } from "@/components/composer/model-picker/model-picker";
import { KillSwitchButton } from "@/components/factory/kill-switch";
import { AUTONOMY } from "@/components/thread/autonomy";
import { Switch } from "@/components/ui/switch";
import { useEnabledProviders, useSetupStatus, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { type ThemePreference, useThemeStore } from "@/stores/theme";
import { AgentEnvironmentSettings } from "./agent-environment";
import { CustomModelSettings } from "./custom-models";
import { ModelVisibilitySettings } from "./model-visibility";
import { ProviderHistorySettings } from "./provider-history";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { TokenSaverSettingsSection } from "./token-saver";
import { UpdateModeSetting } from "./update-mode";

export function GeneralSettings() {
  const { settings, update } = useSettings();
  const afState = useSnapshotData((s) => s.af, undefined);
  const preference = useThemeStore((s) => s.preference);
  const setPreference = useThemeStore((s) => s.setPreference);
  return (
    <>
      <SettingsSection title="Appearance">
        <SettingRow label="Theme" help="Dark is the default; light mirrors it.">
          <Segmented<ThemePreference>
            value={preference}
            onChange={(v) => {
              setPreference(v);
              update({ appearance: { theme: v } });
            }}
            options={[
              { value: "dark", label: "Dark" },
              { value: "light", label: "Light" },
              { value: "system", label: "System" },
            ]}
          />
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title="Follow-up prompts"
        description="Suggested next prompts appear as chips when a turn completes."
      >
        <SettingRow label="Show follow-up chips">
          <Switch
            checked={settings.followups.enabled}
            onCheckedChange={(v) => update({ followups: { enabled: v } })}
          />
        </SettingRow>
        <SettingRow
          label="Send on click"
          help="Off: a click fills the composer so you can edit first."
        >
          <Switch
            checked={settings.followups.sendOnClick}
            onCheckedChange={(v) => update({ followups: { sendOnClick: v } })}
          />
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title="Agent sessions"
        description="What AgentFlow does by itself to keep agent sessions going."
      >
        <SettingRow
          label="Pass on pull request feedback"
          help="In sessions you start, tells the agent when its pull request's checks fail, a reviewer requests changes or it has merge conflicts. Once per commit, up to three times per pull request. The project manager follows up on work it started."
        >
          <Switch
            checked={settings.sessions.prFeedback}
            onCheckedChange={(v) => update({ sessions: { prFeedback: v } })}
          />
        </SettingRow>
        <SettingRow
          label="Retry after passing failures"
          help="When a turn fails because the API was overloaded or the connection dropped, continue after 20 s, 90 s and 5 min; after a usage limit, continue once it resets. Applies to every agent session."
        >
          <Switch
            checked={settings.sessions.autoRetry}
            onCheckedChange={(v) => update({ sessions: { autoRetry: v } })}
          />
        </SettingRow>
      </SettingsSection>
      <TokenSaverSettingsSection />
      <AgentEnvironmentSettings />
      <SettingsSection title="Background work">
        <SettingRow
          label="Automations"
          help="Master switch. Each automation is still off until you enable it."
        >
          <Switch
            checked={settings.automations.enabled}
            onCheckedChange={(v) => update({ automations: { enabled: v } })}
          />
        </SettingRow>
        <SettingRow
          label="Global factory kill switch"
          help={
            settings.factory.killSwitch
              ? "On: no project's factory loop runs."
              : "Stops every project's factory loop and all factory sessions at once."
          }
        >
          <KillSwitchButton scope="global" on={settings.factory.killSwitch} size="xs" />
        </SettingRow>
        <UpdateModeSetting />
      </SettingsSection>
      <SettingsSection
        title="Worktrees"
        description="Archiving a session removes its worktree unless it has uncommitted changes. Branches and checkpoints are kept, and a cleaned-up worktree is recreated when you message the session again."
      >
        <SettingRow
          label="Clean up inactive worktrees"
          help="Skips sessions with an open pull request and worktrees with uncommitted changes."
        >
          <Switch
            checked={settings.worktrees.cleanup}
            onCheckedChange={(v) => update({ worktrees: { cleanup: v } })}
          />
        </SettingRow>
        <SettingRow label="Inactive for" help="Days without activity before cleanup.">
          <div className="flex items-baseline gap-2 text-xs text-muted-foreground">
            <NumberField
              min={1}
              max={365}
              aria-label="Days before cleanup"
              disabled={!settings.worktrees.cleanup}
              value={settings.worktrees.afterDays}
              onChange={(afterDays) => update({ worktrees: { afterDays } })}
              wrapperClassName="w-20"
              className="h-8 text-xs"
            />
            days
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
            className="mx-4 mt-3.5 flex items-center gap-2 rounded-[var(--r-md,9px)] border border-[color-mix(in_oklch,var(--status-waiting)_35%,transparent)] bg-[color-mix(in_oklch,var(--status-waiting)_10%,transparent)] p-3 text-xs text-status-waiting"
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
          <input
            readOnly
            data-testid="af-state-root"
            value={afState?.state_root ?? afState?.host_state_root ?? "설정되지 않음"}
            className="w-full rounded-[var(--r-md,9px)] bg-[var(--sunk,var(--muted))] px-3 py-1.5 font-mono text-xs text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))] outline-none"
          />
        </SettingRow>
      </SettingsSection>
    </>
  );
}

const roles: { role: Role; label: string; help: string }[] = [
  { role: "orchestrator", label: "Orchestrator", help: "Your front door across projects." },
  { role: "pm", label: "Project managers", help: "Triage, planning and follow-up per project." },
  { role: "agent", label: "Agent sessions", help: "Default for new coding sessions." },
];

export function ProviderSettings() {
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
  return (
    <>
      <SettingsSection
        title="Installed providers"
        description="Detected on this machine and reused with their own logins. Disable any provider you don't want offered or auto-selected."
      >
        {providers.map((p) => {
          const availability = providerAvailability(p.id, checks);
          const disabled = disabledSet.has(p.id);
          return (
            <SettingRow
              key={p.id}
              label={p.displayName}
              help={
                disabled
                  ? "Disabled for new sessions, auto-selection and fallbacks."
                  : availability.ready
                    ? `${p.models.length} models · ${Object.entries(p.capabilities).filter(([, v]) => v).length} capabilities`
                    : (availability.detail ?? undefined)
              }
            >
              <div className="flex items-center gap-2.5">
                <ProviderMark provider={p.id} className={cn("size-5", disabled && "opacity-40")} />
                <span
                  className={cn(
                    "inline-flex items-center rounded-full px-2.5 py-0.5 text-2xs font-medium",
                    disabled
                      ? "bg-[var(--s2,var(--muted))] text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
                      : availability.ready
                        ? "bg-status-done/12 text-status-done shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-done)_28%,transparent)]"
                        : "bg-status-waiting/12 text-status-waiting shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-waiting)_28%,transparent)]",
                  )}
                >
                  {disabled ? "Disabled" : availability.ready ? "Ready" : availability.reason}
                </span>
                <Switch
                  checked={!disabled}
                  onCheckedChange={(checked) => toggleProvider(p.id, checked)}
                  aria-label={`Enable ${p.displayName}`}
                  data-testid={`provider-toggle-${p.id}`}
                />
              </div>
            </SettingRow>
          );
        })}
      </SettingsSection>
      <SettingsSection
        title="Defaults per role"
        description="Each role can run on any provider. Changing the provider of the orchestrator or of project managers starts a fresh conversation for them on their next message."
      >
        {roles.map(({ role, label, help }) => {
          const current = settings.providers[role];
          const auto = current.provider === "auto";
          return (
            <SettingRow key={role} label={label} help={help}>
              <div className="rounded-lg border border-border px-1 py-0.5">
                <ModelPicker
                  providers={enabledProviders}
                  align="end"
                  placeholder="Auto"
                  value={
                    auto
                      ? null
                      : { provider: current.provider, model: current.model, effort: current.effort }
                  }
                  onChange={(next) => update({ providers: { [role]: next } })}
                  footer={(close) => (
                    <PickerFooterChoice
                      active={auto}
                      onClick={() => {
                        update({
                          providers: { [role]: { provider: "auto", model: null, effort: null } },
                        });
                        close();
                      }}
                    >
                      Auto: the first ready provider and its default model
                    </PickerFooterChoice>
                  )}
                />
              </div>
            </SettingRow>
          );
        })}
        <SettingRow
          label="Switch provider automatically when a limit is hit"
          help="When the orchestrator's or a project manager's provider reaches its usage limit, AgentFlow moves them to another ready provider, sends your message again and says so in their chat and the inbox. They move back once the limit has reset. Off: the turn fails and waits for you."
        >
          <Switch
            checked={settings.providers.autoSwitchOnLimit}
            onCheckedChange={(v) => update({ providers: { autoSwitchOnLimit: v } })}
          />
        </SettingRow>
      </SettingsSection>
      <ModelVisibilitySettings />
      <CustomModelSettings />
      <ProviderHistorySettings />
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
      <div className="grid gap-2.5 p-4 sm:grid-cols-2">
        {(Object.keys(AUTONOMY) as (keyof typeof AUTONOMY)[]).map((level) => {
          const a = AUTONOMY[level];
          const active = settings.autonomy.default === level;
          return (
            <button
              key={level}
              type="button"
              aria-pressed={active}
              onClick={() => update({ autonomy: { default: level } })}
              className={cn(
                "flex flex-col items-start gap-1.5 rounded-[var(--r-lg,12px)] border p-3.5 text-left transition-colors",
                active
                  ? "border-[color-mix(in_oklch,var(--ember,var(--primary))_52%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_7%,var(--s1,var(--card)))] shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%))]"
                  : "border-border bg-[var(--s1,var(--card))] hover:border-[var(--line-2,var(--border))] hover:bg-[var(--s2,var(--accent))]",
              )}
            >
              <span className="flex w-full items-center gap-2 text-[13.5px] font-semibold">
                <a.icon className={cn("size-4 shrink-0", a.tone)} />
                <span>{a.label}</span>
                {level === "auto" && (
                  <span className="ml-auto rounded-full bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] px-2 py-px text-3xs font-medium text-[var(--ember,var(--primary))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--ember,var(--primary))_28%,transparent)]">
                    recommended
                  </span>
                )}
              </span>
              <span className="text-2xs leading-relaxed text-muted-foreground">
                {a.description}
              </span>
              <code className="mt-1 font-mono text-3xs text-muted-foreground/75">{level}</code>
            </button>
          );
        })}
      </div>
      <SettingRow
        label="Risky actions"
        help="Writes outside the worktree, force pushes, deleting branches, global installs, unlisted network hosts and secrets access always go to your inbox in Auto."
      >
        <span className="text-2xs text-muted-foreground">Always ask</span>
      </SettingRow>
    </SettingsSection>
  );
}

export function UtilitySettings() {
  const { settings, update } = useSettings();
  const providers = useEnabledProviders();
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
    <SettingsSection
      title="Utility model"
      description="One small, cheap model for side jobs. Runs through an installed provider, no extra API key. It also writes read-aloud TL;DRs, chosen in Voice."
    >
      <SettingRow label="Model">
        <div className="rounded-lg border border-border px-1 py-0.5">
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
  );
}
