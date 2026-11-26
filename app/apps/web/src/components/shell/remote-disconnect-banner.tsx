import type { DesktopRemoteDisconnect } from "@codeden/contracts";
import { WifiOff } from "lucide-react";
import { useEffect, useState } from "react";
import { useI18n } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { cn } from "@/lib/utils";

/** Subscribe to remote SSH attach disconnection updates from the desktop main process. */
export function useRemoteDisconnect(): DesktopRemoteDisconnect | null {
  const [disconnect, setDisconnect] = useState<DesktopRemoteDisconnect | null>(null);

  useEffect(() => {
    let active = true;
    const unsubscribe = platform.onRemoteDisconnect((info) => {
      if (active) setDisconnect(info);
    });
    void platform.remoteDisconnect().then((info) => {
      if (active) setDisconnect(info);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, []);

  return disconnect;
}

/** Prominent warning banner shown when the remote SSH tunnel disconnects. */
export function RemoteDisconnectBanner({
  disconnect,
  className,
}: {
  disconnect: DesktopRemoteDisconnect | null;
  className?: string;
}) {
  const { t } = useI18n();
  if (!disconnect) return null;

  return (
    <div className={cn("@container shrink-0 px-3 pt-2", className)}>
      <div
        role="alert"
        data-testid="remote-disconnect-banner"
        data-reason={disconnect.reason}
        className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg,12px)] border border-status-failed/50 bg-[color-mix(in_oklch,var(--status-failed)_12%,var(--s1,var(--card)))] px-3.5 py-2.5 text-sm text-status-failed shadow-[var(--lift-1,0_1px_2px_oklch(0_0_0/22%)),inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
      >
        <div className="flex min-w-0 items-center gap-2 font-medium">
          <WifiOff className="size-4 shrink-0" aria-hidden="true" />
          <span className="truncate">{disconnect.bannerText}</span>
        </div>
        <span className="text-xs text-muted-foreground">
          {t("remoteDisconnect.actionsDisabled")}
        </span>
      </div>
    </div>
  );
}
