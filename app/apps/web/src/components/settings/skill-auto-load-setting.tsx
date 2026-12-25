import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/lib/i18n";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

export function SkillAutoLoadSetting() {
  const { settings, update, isPending } = useSettings();
  const { t } = useI18n();

  return (
    <SettingsSection
      testId="settings-skills"
      title={t("settings.skills.title")}
      description={t("settings.skills.desc")}
    >
      <SettingRow
        label={t("settings.skills.autoLoad")}
        help={
          <div className="space-y-1">
            <p>{t("settings.skills.autoLoadHelp")}</p>
            <p>{t("settings.skills.pinnedNote")}</p>
          </div>
        }
      >
        <Switch
          aria-label={t("settings.skills.autoLoad")}
          data-testid="settings-skills-auto-load"
          checked={settings.skills?.autoLoad !== false}
          disabled={isPending}
          onCheckedChange={(v) => update({ skills: { autoLoad: v } })}
        />
      </SettingRow>
    </SettingsSection>
  );
}
