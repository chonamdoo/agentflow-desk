import { Bell } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { NaraItem } from "@/components/nara";
import { useSettings } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/design-system";
import { Switch } from "@/components/ui/switch";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";

export function NotificationsRow() {
  const { t } = useI18n();
  const { settings, updateAsync } = useSettings();
  const [permission, setPermission] = useState(platform.notificationPermission());
  const [requesting, setRequesting] = useState(false);
  const insecure = typeof window !== "undefined" && window.isSecureContext === false;
  const unavailable = permission !== "granted" && insecure;
  const blocked = !unavailable && permission === "denied";
  const applyPermission = async (next: NotificationPermission | "unsupported") => {
    setPermission(next);
    if (next === "granted") {
      await updateAsync({ notifications: { browser: true } }).catch(() => undefined);
    }
  };
  const checkAgain = async () => {
    if (requesting) return;
    setRequesting(true);
    try {
      const next = platform.notificationPermission();
      await applyPermission(next);
      if (next === "denied") {
        toast(t("setup.notifications.stillBlocked"), {
          description: t("setup.notifications.reloadHint"),
        });
      }
    } finally {
      setRequesting(false);
    }
  };
  const toggle = async (on: boolean) => {
    if (requesting) return;
    if (!on) {
      await updateAsync({ notifications: { browser: false } }).catch(() => undefined);
      return;
    }
    setRequesting(true);
    try {
      await applyPermission(await platform.requestNotificationPermission());
    } finally {
      setRequesting(false);
    }
  };
  return (
    <NaraItem
      data-testid="setup-notifications"
      icon={Bell}
      title={t("setup.notifications.title")}
      sub={
        unavailable
          ? t("setup.notifications.insecureHint")
          : blocked
            ? t("setup.notifications.blockedHelp")
            : t("setup.notifications.defaultHint")
      }
      action={
        unavailable ? (
          <span className="shrink-0 text-[length:var(--t-ui)] text-fg3">
            {t("setup.notifications.unavailable")}
          </span>
        ) : blocked ? (
          <>
            <span className="shrink-0 text-[length:var(--t-ui)] text-[var(--failed)]">
              {t("setup.notifications.blocked")}
            </span>
            <Button
              size="line"
              variant="tonal"
              disabled={requesting}
              onClick={() => void checkAgain()}
            >
              {t("setup.notifications.checkAgain")}
            </Button>
          </>
        ) : (
          <Switch
            size="list"
            aria-label={t("setup.notifications.title")}
            checked={permission === "granted" && settings.notifications.browser}
            disabled={permission === "unsupported" || requesting}
            onCheckedChange={(on) => void toggle(on)}
          />
        )
      }
      more={
        blocked ? (
          <p data-testid="setup-notifications-blocked-note">
            {t("setup.notifications.blockedNote")}
          </p>
        ) : null
      }
    />
  );
}
