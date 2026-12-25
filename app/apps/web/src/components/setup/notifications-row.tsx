import { BellRing, Check, Info, RotateCw } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { useSettings } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { platform } from "@/lib/platform";

function blockedHelp(osIntegration: boolean): string {
  return osIntegration
    ? "Turned off for AgentFlow in your system's notification settings. Turn them on there, then check again."
    : "Blocked for this site. To allow them, open the site settings (the icon left of the address bar), allow notifications, then check again.";
}

export function NotificationsRow() {
  const { updateAsync } = useSettings();
  const [permission, setPermission] = useState(platform.notificationPermission());
  const [requesting, setRequesting] = useState(false);
  const insecure = typeof window !== "undefined" && window.isSecureContext === false;
  const unavailable = permission !== "granted" && insecure && !platform.capabilities.osIntegration;
  const blocked = !unavailable && permission === "denied";
  const checkAgain = () => {
    const next = platform.notificationPermission();
    setPermission(next);
    if (next === "denied") {
      toast("Notifications are still blocked", {
        description: "If you just allowed them, reload the page.",
      });
    }
  };
  return (
    <div data-testid="setup-notifications">
      <div className="wrow !shadow-none">
        <BellRing className="ic size-5 shrink-0" aria-hidden="true" />
        <div className="min-w-0">
          <div className="t-ui font-medium text-foreground">Browser notifications</div>
          <div className="t-2xs ink3 mt-0.5">
            {unavailable
              ? "Browsers only allow notifications on secure pages, and this one is plain http. Open AgentFlow on the computer that runs it to get them."
              : blocked
                ? blockedHelp(platform.capabilities.osIntegration)
                : "Know when an agent needs you, even in another tab."}
          </div>
        </div>
        {permission === "granted" ? (
          <span className="t-2xs inline-flex items-center gap-1.5 font-medium text-[var(--done)]">
            <Check className="size-3.5" aria-hidden="true" /> Allowed
          </span>
        ) : unavailable ? (
          <span className="t-2xs ink4 font-medium">Unavailable</span>
        ) : blocked ? (
          <div className="flex items-center gap-2.5">
            <span className="t-2xs font-medium text-[var(--failed)]">Blocked</span>
            <Button size="sm" variant="outline" onClick={checkAgain}>
              <RotateCw /> Check again
            </Button>
          </div>
        ) : (
          <Button
            size="sm"
            variant="outline"
            disabled={permission === "unsupported" || requesting}
            onClick={async () => {
              if (requesting) return;
              setRequesting(true);
              try {
                const next = await platform.requestNotificationPermission();
                setPermission(next);
                if (next === "granted") {
                  await updateAsync({ notifications: { browser: true } }).catch(() => undefined);
                }
              } finally {
                setRequesting(false);
              }
            }}
          >
            Allow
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
          <p className="t-2xs ink2 leading-relaxed">
            AgentFlow cannot lift a browser or OS block automatically. While notifications stay off,
            the inbox counter and tray indicator still alert you.
          </p>
        </div>
      )}
    </div>
  );
}
