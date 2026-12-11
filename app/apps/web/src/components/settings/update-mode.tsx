import type { UpdateMode } from "@codeden/contracts";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useI18n } from "@/lib/i18n";
import { SettingRow, useSettings } from "./settings-ui";

export function UpdateModeSetting() {
  const { settings, update } = useSettings();
  const { t: translate } = useI18n();
  const mode = settings.updates.mode;
  return (
    <SettingRow
      label={translate("settings.updates.label")}
      help={translate(mode === "off" ? "settings.updates.offHelp" : "settings.updates.checkHelp")}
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
