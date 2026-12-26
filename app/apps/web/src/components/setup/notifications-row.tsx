import { BellRing, Check, Info, RotateCw } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { useSettings } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";

export function NotificationsRow() {
  const { t } = useI18n();
  const { updateAsync } = useSettings();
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
  const requestPermission = async () => {
    if (requesting) return;
    setRequesting(true);
    try {
      await applyPermission(await platform.requestNotificationPermission());
    } finally {
      setRequesting(false);
    }
  };
  return (
    <div data-testid="setup-notifications">
      <div className="wrow !shadow-none max-[420px]:!flex max-[420px]:!flex-wrap max-[420px]:!items-start">
        <BellRing className="ic size-5 shrink-0" aria-hidden="true" />
        <div className="min-w-0 max-[420px]:flex-1">
          <div className="t-ui font-medium text-foreground">{t("setup.notifications.title")}</div>
          <div className="t-2xs ink3 mt-0.5">
            {unavailable
              ? t("setup.notifications.insecureHint")
              : blocked
                ? t("setup.notifications.blockedHelp")
                : t("setup.notifications.defaultHint")}
          </div>
        </div>
        {permission === "granted" ? (
          <span className="t-2xs inline-flex shrink-0 items-center gap-1.5 font-medium text-[var(--done)] max-[420px]:w-full max-[420px]:justify-end">
            <Check className="size-3.5" aria-hidden="true" /> {t("setup.notifications.allowed")}
          </span>
        ) : unavailable ? (
          <span className="t-2xs ink4 shrink-0 font-medium max-[420px]:w-full max-[420px]:text-right">
            {t("setup.notifications.unavailable")}
          </span>
        ) : blocked ? (
          <div className="flex shrink-0 items-center gap-2.5 max-[420px]:w-full max-[420px]:justify-end">
            <span className="t-2xs font-medium text-[var(--failed)]">
              {t("setup.notifications.blocked")}
            </span>
            <Button
              size="sm"
              variant="outline"
              disabled={requesting}
              onClick={() => void checkAgain()}
            >
              <RotateCw /> {t("setup.notifications.checkAgain")}
            </Button>
          </div>
        ) : (
          <Button
            size="sm"
            variant="outline"
            className="shrink-0 max-[420px]:ml-auto"
            disabled={permission === "unsupported" || requesting}
            onClick={() => void requestPermission()}
          >
            {t("setup.notifications.allow")}
          </Button>
        )}
      </div>
      {blocked && (
        <div
          className="mx-4 mb-4 flex items-start gap-2.5 rounded-[var(--r-md)] bg-[var(--sunk)] px-3.5 py-2.5"
          style={{
            boxShadow: "inset 0 0 0 1px color-mix(in oklch, var(--needs) 32%, transparent)",
          }}
          data-testid="setup-notifications-blocked-note"
        >
          <Info className="mt-0.5 size-4 shrink-0 text-[var(--needs)]" aria-hidden="true" />
          <p className="t-2xs ink2 leading-relaxed">{t("setup.notifications.blockedNote")}</p>
        </div>
      )}
    </div>
  );
}
