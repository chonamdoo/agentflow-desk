import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Cloud, Laptop } from "lucide-react";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { isMacPlatform } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

const LOOPBACK_HOST = /^(?:localhost|.+\.localhost|127(?:\.\d+){3}|\[::1\])$/;

export function HostLocationRow({
  className,
  onSelect,
}: {
  className?: string;
  onSelect?: () => void;
}) {
  const { t } = useI18n();
  const client = useClient();
  const navigate = useNavigate();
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
  const kind = t(local ? "hostLocation.local" : "hostLocation.remote");
  const name = local
    ? t(isMacPlatform() ? "hostLocation.thisMac" : "hostLocation.thisComputer")
    : hostName || t("hostLocation.remoteHost");
  const label = `${kind} · ${name}`;
  const handleClick = () => {
    if (onSelect) {
      onSelect();
      return;
    }
    void navigate({ to: "/channels" });
  };
  return (
    <button
      type="button"
      data-testid="host-location-row"
      data-host-location={local ? "local" : "remote"}
      aria-label={label}
      title={label}
      onClick={handleClick}
      className={cn(
        "nara-focus-inset flex min-h-8 w-full min-w-0 shrink-0 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] transition-colors hover:bg-[var(--hov)]",
        className,
      )}
    >
      <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      <span className="shrink-0 text-[var(--fg3)]">{`${kind} · `}</span>
      <span title={name} className="min-w-0 truncate font-medium text-[var(--fg)]">
        {name}
      </span>
    </button>
  );
}
