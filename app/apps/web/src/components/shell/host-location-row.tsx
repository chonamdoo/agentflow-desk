import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Check, ChevronRight, Cloud, Laptop, Server } from "lucide-react";
import { useState } from "react";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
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
  const [open, setOpen] = useState(false);
  const hostName = useConnectionStore((s) => s.hostResources?.hostName?.trim());
  const runners = useConnectionStore((s) => s.runners);
  const { data } = useQuery({
    queryKey: ["auth", "status", "owner-settings"],
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    staleTime: 30_000,
    retry: false,
  });
  const backendsQuery = useQuery({
    queryKey: ["execution-backends", "host-switcher"],
    queryFn: () => client.executionBackends(),
    enabled: !onSelect && open,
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
  const extraBackends = (backendsQuery.data?.backends ?? []).filter(
    (backend) => !(local && backend.id === "local"),
  );
  const remoteRunners = runners.filter((runner) => !runner.home);
  const triggerClass = cn(
    "nara-focus-inset flex min-h-8 w-full min-w-0 shrink-0 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] transition-colors hover:bg-[var(--hov)]",
    className,
  );
  const triggerContent = (
    <>
      <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      <span className="shrink-0 text-[var(--fg3)]">{`${kind} · `}</span>
      <span title={name} className="min-w-0 truncate font-medium text-[var(--fg)]">
        {name}
      </span>
    </>
  );

  if (onSelect) {
    return (
      <button
        type="button"
        data-testid="host-location-row"
        data-host-location={local ? "local" : "remote"}
        aria-label={label}
        title={label}
        onClick={onSelect}
        className={triggerClass}
      >
        {triggerContent}
      </button>
    );
  }

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          data-testid="host-location-row"
          data-host-location={local ? "local" : "remote"}
          aria-label={label}
          title={label}
          className={triggerClass}
        >
          {triggerContent}
        </button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        data-testid="host-switcher-popover"
        className="w-64 gap-1 p-[var(--s2u)]"
      >
        <p className="px-[var(--s2u)] pb-[var(--s1u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg4)]">
          {t("hostLocation.switcherTitle")}
        </p>
        <div
          data-testid="host-switcher-current"
          aria-current="true"
          className="flex min-h-8 items-center gap-[var(--s2u)] rounded-[var(--r-md)] bg-[var(--sel)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)] text-[var(--fg)]"
        >
          <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="min-w-0 flex-1 truncate">{label}</span>
          <Check className="size-3.5 shrink-0 text-[var(--fg)]" aria-hidden="true" />
        </div>
        {extraBackends.map((backend) => (
          <div
            key={backend.id}
            data-testid={`host-switcher-backend-${backend.id}`}
            className="flex min-h-8 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)] text-[var(--fg2)]"
          >
            <Server className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate">{backend.label}</span>
            <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {t(backend.available ? "hostLocation.available" : "hostLocation.unavailable")}
            </span>
          </div>
        ))}
        {remoteRunners.map((runner) => (
          <div
            key={runner.id}
            data-testid={`host-switcher-runner-${runner.id}`}
            className="flex min-h-8 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)] text-[var(--fg2)]"
          >
            <Cloud className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate">{runner.runnerId ?? runner.backend}</span>
            <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {runner.state}
            </span>
          </div>
        ))}
        <button
          type="button"
          data-testid="host-switcher-manage"
          onClick={() => {
            setOpen(false);
            void navigate({ to: "/channels" });
          }}
          className="nara-focus-inset mt-[var(--s1u)] flex min-h-8 w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] border-t border-[var(--line)] px-[var(--s2u)] pt-[var(--s2u)] pb-[var(--s1u)] text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
        >
          <span className="min-w-0 flex-1 truncate">{t("hostLocation.manageChannels")}</span>
          <ChevronRight className="size-3.5 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
        </button>
      </PopoverContent>
    </Popover>
  );
}
