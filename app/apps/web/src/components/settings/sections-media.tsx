import type { InboxNotify } from "@codeden/contracts";
import { BellRing, Volume2 } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { chime } from "@/lib/attention/chime";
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

export function NotificationSettings() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const [permission, setPermission] = useState(platform.notificationPermission());
  const [requestingPermission, setRequestingPermission] = useState(false);
  const categories = settings.notifications.categories;
  return (
    <SettingsSection
      title={t("settings.notifications.title")}
      description={t("settings.notifications.desc")}
    >
      <SettingRow
        label={t("settings.notifications.toasts")}
        help={t("settings.notifications.toastsHelp")}
      >
        <Switch
          checked={settings.notifications.toasts}
          onCheckedChange={(toasts) => update({ notifications: { toasts } })}
        />
      </SettingRow>
      <SettingRow
        label={t("settings.notifications.notifyAbout")}
        help={t("settings.notifications.notifyAboutHelp")}
        stacked
      >
        <div className="grid gap-2.5 sm:grid-cols-2">
          {CATEGORIES.map((c) => (
            <div
              key={c.id}
              className="flex items-start justify-between gap-3 rounded-[var(--r-lg,12px)] border border-border bg-[var(--s1,var(--card))] px-3.5 py-3 shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
            >
              <div className="min-w-0">
                <div className="text-[13px] font-medium">{t(c.labelKey)}</div>
                <div className="mt-0.5 text-2xs leading-relaxed text-muted-foreground">
                  {t(c.helpKey)}
                </div>
              </div>
              <Switch
                aria-label={t(c.labelKey)}
                checked={categories[c.id]}
                onCheckedChange={(on) =>
                  update({ notifications: { categories: categoryPatch(c.id, on) } })
                }
              />
            </div>
          ))}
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
        label={
          platform.capabilities.osIntegration
            ? t("settings.notifications.system")
            : t("settings.notifications.browser")
        }
        help={
          permission === "denied"
            ? t("settings.notifications.blocked")
            : platform.capabilities.osIntegration
              ? t("settings.notifications.windowUnfocused")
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
                  setPermission(next);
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
            checked={settings.notifications.browser}
            disabled={permission === "unsupported"}
            onCheckedChange={(browser) => update({ notifications: { browser } })}
          />
        </div>
      </SettingRow>
      <SettingRow label={t("settings.notifications.sendTest")}>
        <Button
          size="sm"
          variant="outline"
          onClick={() => {
            toast(t("settings.notifications.testTitle"), {
              description: "Force push to agentflow/fix-checkout-flake",
            });
            platform.notify(t("settings.notifications.testTitle"), {
              body: "Force push to agentflow/fix-checkout-flake",
            });
          }}
        >
          {t("settings.notifications.test")}
        </Button>
      </SettingRow>
    </SettingsSection>
  );
}
