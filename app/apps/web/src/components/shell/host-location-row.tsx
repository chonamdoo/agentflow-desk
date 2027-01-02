import type { RunnerRecordState } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Check, ChevronRight, Cloud, Laptop, Server } from "lucide-react";
import { useState } from "react";
import { ExecutionComputerPanel } from "@/components/shell/execution-computer-panel";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useProjectActions } from "@/lib/project-actions";
import { useProject } from "@/lib/queries";
import { isMacPlatform } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

const LOOPBACK_HOST = /^(?:localhost|.+\.localhost|127(?:\.\d+){3}|\[::1\])$/;

const RUNNER_STATE_KEYS: Record<string, MessageKey> = {
  connected: "hostLocation.runnerState.connected",
  provisioning: "hostLocation.runnerState.provisioning",
  starting: "hostLocation.runnerState.starting",
  disconnected: "hostLocation.runnerState.disconnected",
  paused: "hostLocation.runnerState.paused",
  stopped: "hostLocation.runnerState.stopped",
  failed: "hostLocation.runnerState.failed",
  deleted: "hostLocation.runnerState.deleted",
  online: "hostLocation.runnerState.online",
  ready: "hostLocation.runnerState.ready",
  offline: "hostLocation.runnerState.offline",
  busy: "hostLocation.runnerState.busy",
};

function formatRunnerState(
  state: RunnerRecordState | string,
  t: (key: MessageKey) => string,
): string {
  const key = RUNNER_STATE_KEYS[state.trim().toLowerCase()];
  return key ? t(key) : state;
}

export function HostLocationRow({
  className,
  projectId,
  sessionId,
  onSelect,
  hideKind = false,
}: {
  className?: string;
  projectId?: string;
  sessionId?: string;
  onSelect?: () => void;
  hideKind?: boolean;
}) {
  const { t } = useI18n();
  const client = useClient();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const remoteEncryptedAvailable = isCapabilityAvailable(useCapabilities(), "remote.encrypted");
  const currentProject = useProject(projectId);
  const { setExecutionBackend } = useProjectActions();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const offline = useClientDisconnected();
  const hostName = useConnectionStore((s) => s.hostResources?.hostName?.trim());
  const runners = useConnectionStore((s) => s.runners);
  const { data } = useQuery({
    queryKey: ["auth", "status", "owner-settings"],
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    staleTime: 30_000,
    retry: false,
  });
  const backendsQuery = useQuery({
    queryKey: ["execution-backends", "host-switcher", projectId ?? "global"],
    queryFn: () => client.executionBackends(projectId ? { projectId } : undefined),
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
  const label = hideKind ? name : `${kind} · ${name}`;
  const currentBackend = currentProject?.execution?.backend ?? "local";
  const canSwitchBackend = !viewOnly && !offline;
  const extraBackends = (backendsQuery.data?.backends ?? []).filter(
    (backend) => (backend.id ?? backend.backend) !== "local",
  );
  const remoteRunners = runners.filter((runner) => !runner.home);
  const triggerClass = cn(
    "nara-focus-inset flex min-h-8 w-full min-w-0 shrink-0 items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] transition-colors hover:bg-[var(--hov)]",
    className,
  );
  const triggerContent = (
    <>
      <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
      {!hideKind && <span className="shrink-0 text-[var(--fg3)]">{`${kind} · `}</span>}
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
    <>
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
          <button
            type="button"
            data-testid="host-switcher-current"
            aria-current={currentBackend === "local" ? "true" : undefined}
            disabled={currentBackend !== "local" && !canSwitchBackend}
            onClick={() => {
              if (currentProject && currentBackend !== "local" && canSwitchBackend) {
                void setExecutionBackend(currentProject, "local");
              }
              setOpen(false);
            }}
            className={cn(
              "nara-focus-inset flex min-h-8 w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:cursor-default disabled:opacity-50",
              currentBackend === "local" && "bg-[var(--sel)]",
            )}
          >
            <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate">{label}</span>
            {currentBackend === "local" && (
              <Check className="size-3.5 shrink-0 text-[var(--fg)]" aria-hidden="true" />
            )}
          </button>
          {extraBackends.map((backend) => {
            const backendId = backend.id ?? backend.backend;
            const isSelected = Boolean(currentProject) && currentBackend === backend.backend;
            const unavailableReason = [backend.reason, backend.fix].filter(Boolean).join(". ");
            const disabled = !backend.available || (Boolean(currentProject) && !canSwitchBackend);
            return (
              <button
                key={backendId}
                type="button"
                data-testid={`host-switcher-backend-${backendId}`}
                aria-current={isSelected ? "true" : undefined}
                disabled={disabled}
                title={unavailableReason || undefined}
                onClick={() => {
                  if (currentProject) {
                    if (!isSelected) {
                      void setExecutionBackend(currentProject, backend.backend);
                    }
                    setOpen(false);
                    return;
                  }
                  setOpen(false);
                  void navigate({ to: "/channels" });
                }}
                className={cn(
                  "nara-focus-inset flex min-h-8 w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:cursor-default disabled:opacity-50",
                  isSelected && "bg-[var(--sel)] text-[var(--fg)]",
                )}
              >
                <Server className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate">{backend.label ?? backend.backend}</span>
                {isSelected ? (
                  <Check className="size-3.5 shrink-0 text-[var(--fg)]" aria-hidden="true" />
                ) : (
                  <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    {t(backend.available ? "hostLocation.available" : "hostLocation.unavailable")}
                  </span>
                )}
              </button>
            );
          })}
          {remoteRunners.map((runner) => (
            <button
              key={runner.id}
              type="button"
              data-testid={`host-switcher-runner-${runner.id}`}
              onClick={() => {
                setOpen(false);
                if (runner.sessionId) {
                  void navigate({
                    to: "/sessions/$sessionId",
                    params: { sessionId: runner.sessionId },
                  });
                  return;
                }
                void navigate({ to: "/channels" });
              }}
              className="nara-focus-inset flex min-h-8 w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              <Cloud className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              <span className="min-w-0 flex-1 truncate">{runner.runnerId ?? runner.backend}</span>
              <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {formatRunnerState(runner.state, t)}
              </span>
            </button>
          ))}
          {remoteEncryptedAvailable && (
            <div className="mt-[var(--s1u)] border-t border-[var(--line)] pt-[var(--s1u)]">
              <button
                type="button"
                data-testid="host-switcher-remote-work-open"
                onClick={() => {
                  setOpen(false);
                  setDetailsOpen(true);
                }}
                className="nara-focus-inset flex min-h-8 w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
              >
                <span className="min-w-0 flex-1 truncate">
                  {t("executionComputer.openDetails")}
                </span>
                <ChevronRight className="size-3.5 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
              </button>
            </div>
          )}
          <div
            className={cn(
              !remoteEncryptedAvailable &&
                "mt-[var(--s1u)] border-t border-[var(--line)] pt-[var(--s1u)]",
            )}
          >
            <button
              type="button"
              data-testid="host-switcher-manage"
              onClick={() => {
                setOpen(false);
                void navigate({ to: "/channels" });
              }}
              className="nara-focus-inset flex min-h-8 w-full items-center gap-[var(--s2u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s1u)] text-left text-[length:var(--t-ui)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
            >
              <span className="min-w-0 flex-1 truncate">{t("hostLocation.manageChannels")}</span>
              <ChevronRight className="size-3.5 shrink-0 text-[var(--fg4)]" aria-hidden="true" />
            </button>
          </div>
        </PopoverContent>
      </Popover>
      {(remoteEncryptedAvailable || detailsOpen) && (
        <ExecutionComputerPanel
          open={detailsOpen}
          onClose={() => setDetailsOpen(false)}
          projectId={projectId}
          sessionId={sessionId}
        />
      )}
    </>
  );
}
