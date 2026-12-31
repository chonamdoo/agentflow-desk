import type { InboxNotify } from "@codeden/contracts";
import { BellRing, Volume2 } from "lucide-react";
import { useState, useSyncExternalStore } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { chime } from "@/lib/attention/chime";
import { deliverNotificationChannel } from "@/lib/attention/delivery";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

/** The inbox categories (`InboxItem.notify`) and what each covers. */
const CATEGORIES: { id: InboxNotify; labelKey: MessageKey; helpKey: MessageKey }[] = [
  {
    id: "needs_you",
    labelKey: "settings.notifications.catNeedsYou",
    helpKey: "settings.notifications.catNeedsYouHelp",
  },
  {
    id: "failure",
    labelKey: "settings.notifications.catFailure",
    helpKey: "settings.notifications.catFailureHelp",
  },
  {
    id: "factory",
    labelKey: "settings.notifications.catFactory",
    helpKey: "settings.notifications.catFactoryHelp",
  },
  {
    id: "automation",
    labelKey: "settings.notifications.catAutomation",
    helpKey: "settings.notifications.catAutomationHelp",
  },
];

function categoryPatch(id: InboxNotify, on: boolean): Partial<Record<InboxNotify, boolean>> {
  switch (id) {
    case "needs_you":
      return { needs_you: on };
    case "failure":
      return { failure: on };
    case "factory":
      return { factory: on };
    case "automation":
      return { automation: on };
  }
}

function subscribePermission(refresh: () => void) {
  window.addEventListener("focus", refresh);
  document.addEventListener("visibilitychange", refresh);
  return () => {
    window.removeEventListener("focus", refresh);
    document.removeEventListener("visibilitychange", refresh);
  };
}

export function NotificationSettings() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const permission = useSyncExternalStore(subscribePermission, platform.notificationPermission);
  const [requestingPermission, setRequestingPermission] = useState(false);
  const categories = settings.notifications.categories;
  return (
    <>
      <SettingsSection
        title={t("settings.notifications.title")}
        description={t("settings.notifications.desc")}
      >
        <SettingRow
          label={t("settings.notifications.toasts")}
          help={t("settings.notifications.toastsHelp")}
        >
          <Switch
            aria-label={t("settings.notifications.toasts")}
            checked={settings.notifications.toasts}
            onCheckedChange={(toasts) => update({ notifications: { toasts } })}
          />
        </SettingRow>
        <SettingRow
          label={t("settings.notifications.browser")}
          help={
            permission === "denied"
              ? t("settings.notifications.blocked")
              : t("settings.notifications.tabUnfocused")
          }
        >
          <div className="flex items-center gap-2">
            {permission !== "granted" && permission !== "unsupported" && (
              <Button
                size="sm"
                variant="outline"
                disabled={requestingPermission}
                onClick={async () => {
                  if (requestingPermission) return;
                  setRequestingPermission(true);
                  try {
                    const next = await platform.requestNotificationPermission();
                    if (next === "granted") {
                      update({ notifications: { browser: true } });
                    }
                  } finally {
                    setRequestingPermission(false);
                  }
                }}
              >
                <BellRing /> {t("settings.notifications.allow")}
              </Button>
            )}
            <Switch
              aria-label={t("settings.notifications.browser")}
              checked={settings.notifications.browser}
              disabled={permission === "unsupported"}
              onCheckedChange={(browser) => update({ notifications: { browser } })}
            />
          </div>
        </SettingRow>
        <SettingRow
          label={t("settings.notifications.sound")}
          help={t("settings.notifications.soundHelp")}
        >
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="outline"
              onClick={() => {
                chime.unlock();
                chime.play();
              }}
            >
              <Volume2 /> {t("settings.notifications.test")}
            </Button>
            <Switch
              aria-label={t("settings.notifications.sound")}
              checked={settings.notifications.sound}
              onCheckedChange={(sound) => update({ notifications: { sound } })}
            />
          </div>
        </SettingRow>
        <SettingRow
          label={t("settings.notifications.sendTest")}
          help={t("settings.notifications.sendTestHelp")}
        >
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              const title = t("settings.notifications.testTitle");
              const body = "Force push to agentflow/fix-checkout-flake";
              deliverNotificationChannel({
                focused: platform.isFocused(),
                toasts: settings.notifications.toasts,
                browser: settings.notifications.browser,
                allowSystemWhenFocused: true,
                sendSystem: () => platform.notify(title, { body }),
                sendInApp: () => {
                  toast(title, { description: body });
                },
              });
            }}
          >
            {t("settings.notifications.test")}
          </Button>
        </SettingRow>
      </SettingsSection>
      <SettingsSection
        title={t("settings.notifications.notifyAbout")}
        description={t("settings.notifications.notifyAboutHelp")}
      >
        {CATEGORIES.map((c) => (
          <SettingRow key={c.id} label={t(c.labelKey)} help={t(c.helpKey)}>
            <Switch
              aria-label={t(c.labelKey)}
              checked={categories[c.id]}
              onCheckedChange={(on) =>
                update({ notifications: { categories: categoryPatch(c.id, on) } })
              }
            />
          </SettingRow>
        ))}
      </SettingsSection>
    </>
  );
}
