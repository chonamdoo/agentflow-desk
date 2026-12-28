import { useQuery } from "@tanstack/react-query";
import { Cloud, Laptop } from "lucide-react";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { isMacPlatform } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

const LOOPBACK_HOST = /^(?:localhost|.+\.localhost|127(?:\.\d+){3}|\[::1\])$/;

export function HostLocationRow({ className }: { className?: string }) {
  const { t } = useI18n();
  const client = useClient();
  const hostName = useConnectionStore((s) => s.hostResources?.hostName?.trim());
  const { data } = useQuery({
    queryKey: ["auth", "status", "owner-settings"],
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    staleTime: 30_000,
    retry: false,
  });
  const local = data?.mode
    ? data.mode === "loopback"
    : LOOPBACK_HOST.test(window.location.hostname);
  const Icon = local ? Laptop : Cloud;
  const name = local
    ? t(isMacPlatform() ? "hostLocation.thisMac" : "hostLocation.thisComputer")
    : hostName || t("hostLocation.remoteHost");
  return (
    <div
      data-testid="host-location-row"
      data-host-location={local ? "local" : "remote"}
      className={cn(
        "flex min-h-8 min-w-0 shrink-0 items-center gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)]",
        className,
      )}
    >
      <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      <span title={name} className="min-w-0 truncate font-medium text-[var(--fg)]">
        {name}
      </span>
      <span className="shrink-0 text-[var(--fg3)]">
        {`· ${t(local ? "hostLocation.local" : "hostLocation.remote")}`}
      </span>
    </div>
  );
}
