import { useQuery } from "@tanstack/react-query";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

/**
 * Settings > App (§17): OS integration offered by the desktop app. Shown only when the
 * platform has it (`capabilities.osIntegration`); the desktop app applies changes live.
 */
export function DesktopSettings() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const { data: loginSupported = false } = useQuery({
    queryKey: ["platform", "launch-at-login"],
    queryFn: () => platform.launchAtLoginSupported(),
    staleTime: Number.POSITIVE_INFINITY,
  });
  const desktop = settings.desktop;
  return (
    <SettingsSection title={t("settings.desktop.title")} description={t("settings.desktop.desc")}>
      <SettingRow
        label={t("settings.desktop.openAtLogin")}
        help={
          loginSupported
            ? t("settings.desktop.openAtLoginHelp")
            : t("settings.desktop.openAtLoginUnsupported")
        }
      >
        <Switch
          data-testid="launch-at-login"
          checked={desktop.launchAtLogin}
          disabled={!loginSupported}
          onCheckedChange={(launchAtLogin) => update({ desktop: { launchAtLogin } })}
        />
      </SettingRow>
      <SettingRow
        label={t("settings.desktop.keepInTray")}
        help={t("settings.desktop.keepInTrayHelp")}
      >
        <Switch
          checked={desktop.closeToTray}
          onCheckedChange={(closeToTray) => update({ desktop: { closeToTray } })}
        />
      </SettingRow>
      <SettingRow
        label={t("settings.desktop.keepAwake")}
        help={t("settings.desktop.keepAwakeHelp")}
      >
        <Switch
          checked={desktop.keepAwake}
          onCheckedChange={(keepAwake) => update({ desktop: { keepAwake } })}
        />
      </SettingRow>
      {platform.capabilities.nativeBrowser && (
        <SettingRow
          label={t("settings.desktop.nativeBrowser")}
          help={t("settings.desktop.nativeBrowserHelp")}
        >
          <Switch
            data-testid="native-browser"
            checked={desktop.nativeBrowser}
            onCheckedChange={(nativeBrowser) => update({ desktop: { nativeBrowser } })}
          />
        </SettingRow>
      )}
    </SettingsSection>
  );
}
