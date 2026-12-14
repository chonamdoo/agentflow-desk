import type { Project, Role, SettingsPatch, TokenSaverLevel } from "@codeden/contracts";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { Segmented, SettingRow, SettingsSection, useSettings } from "./settings-ui";

const INHERIT = "inherit";
const LEVELS: { value: TokenSaverLevel; labelKey: MessageKey }[] = [
  { value: "off", labelKey: "settings.tokenSaver.off" },
  { value: "lite", labelKey: "settings.tokenSaver.lite" },
  { value: "full", labelKey: "settings.tokenSaver.full" },
  { value: "ultra", labelKey: "settings.tokenSaver.ultra" },
];
const ROLES: { role: Exclude<Role, "worker">; labelKey: MessageKey }[] = [
  { role: "orchestrator", labelKey: "settings.tokenSaver.roleOrchestrator" },
  { role: "pm", labelKey: "settings.tokenSaver.rolePm" },
  { role: "agent", labelKey: "settings.tokenSaver.roleAgent" },
];

/** Providers whose system prompt holds for the whole conversation (`capabilities.systemPrompt`). */
function useCoveredProviders(): string {
  const { t } = useI18n();
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const names = providers.filter((p) => p.capabilities.systemPrompt).map((p) => p.displayName);
  return names.length > 0 ? names.join(", ") : t("settings.tokenSaver.noneLoaded");
}

/** Settings > General: the token saver's global level and per-role defaults (#602). */
export function TokenSaverSettingsSection() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const covered = useCoveredProviders();
  const ts = settings.tokenSaver;
  const levelOptions = LEVELS.map((l) => ({ value: l.value, label: t(l.labelKey) }));
  return (
    <SettingsSection
      title={t("settings.tokenSaver.title")}
      description={t("settings.tokenSaver.desc", { covered })}
    >
      <SettingRow label={t("settings.tokenSaver.defaultLevel")} stacked>
        <Segmented<TokenSaverLevel>
          value={ts.default}
          onChange={(level) => update({ tokenSaver: { default: level } })}
          options={levelOptions}
        />
      </SettingRow>
      {ROLES.map(({ role, labelKey }) => (
        <SettingRow key={role} label={t(labelKey)} stacked>
          <Segmented<TokenSaverLevel | typeof INHERIT>
            value={ts.roles[role] ?? INHERIT}
            onChange={(v) =>
              update({ tokenSaver: { roles: { [role]: v === INHERIT ? null : v } } })
            }
            options={[{ value: INHERIT, label: t("settings.tokenSaver.default") }, ...levelOptions]}
          />
        </SettingRow>
      ))}
    </SettingsSection>
  );
}

/** Project page > Settings: this project's token saver level, or the global one (#602). */
export function ProjectTokenSaverRow({ project }: { project: Project }) {
  const client = useClient();
  const { t } = useI18n();
  const level = useSnapshotData(
    (s) => s.settings.tokenSaver.projects[project.id]?.level,
    undefined,
  );
  const set = (v: TokenSaverLevel | typeof INHERIT) =>
    void client.updateSettings({
      tokenSaver: { projects: { [project.id]: v === INHERIT ? null : { level: v } } },
    } as SettingsPatch);
  const levelOptions = LEVELS.map((l) => ({ value: l.value, label: t(l.labelKey) }));
  return (
    <SettingRow
      label={t("settings.tokenSaver.title")}
      help={t("settings.tokenSaver.projectHelp")}
      stacked
    >
      <Segmented<TokenSaverLevel | typeof INHERIT>
        value={level ?? INHERIT}
        onChange={set}
        options={[{ value: INHERIT, label: t("settings.tokenSaver.default") }, ...levelOptions]}
      />
    </SettingRow>
  );
}
