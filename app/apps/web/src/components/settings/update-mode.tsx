import type { InstallSource, UpdateMode } from "@codeden/contracts";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { type MessageKey, t, useI18n } from "@/lib/i18n";
import { useUpdates } from "@/lib/updates";
import { SettingRow, useSettings } from "./settings-ui";

const NPM_HELP_KEY: Record<UpdateMode, MessageKey> = {
  off: "settings.updates.npmOff",
  notify: "settings.updates.npmNotify",
  auto: "settings.updates.npmAuto",
};

const DESKTOP_HELP_KEY: Record<UpdateMode, MessageKey> = {
  off: "settings.updates.desktopOff",
  notify: "settings.updates.desktopNotify",
  auto: "settings.updates.desktopAuto",
};

/** Help text for where this install gets its updates from. */
export function updateModeHelp(mode: UpdateMode, source: InstallSource | undefined): string {
  return t((source === "desktop" ? DESKTOP_HELP_KEY : NPM_HELP_KEY)[mode]);
}

/** Settings > General > Updates (§16, §17): off, notify, or install automatically. */
export function UpdateModeSetting() {
  const { settings, update } = useSettings();
  const { data } = useUpdates();
  const { t: translate } = useI18n();
  const mode = settings.updates.mode;
  return (
    <SettingRow
      label={translate("settings.updates.label")}
      help={updateModeHelp(mode, data?.source)}
    >
      <Select value={mode} onValueChange={(v) => update({ updates: { mode: v as UpdateMode } })}>
        <SelectTrigger size="sm" className="w-44" data-testid="update-mode">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="off">{translate("settings.updates.off")}</SelectItem>
          <SelectItem value="notify">{translate("settings.updates.notify")}</SelectItem>
          <SelectItem value="auto">{translate("settings.updates.auto")}</SelectItem>
        </SelectContent>
      </Select>
    </SettingRow>
  );
}
