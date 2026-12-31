import { useNavigate } from "@tanstack/react-router";
import { AlertTriangle, ChevronDown, Copy, Folder, Globe, Monitor, Sparkles } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { NaraNote, NaraRow, NaraSheet } from "@/components/nara";
import { ExecutionComputerPanel } from "@/components/shell/execution-computer-panel";
import { HostLocationRow } from "@/components/shell/host-location-row";
import type {
  HostLocalServer,
  HostResourcesSnapshot,
  HostServerSource,
} from "@/generated/contracts";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  formatHostPressureAlert,
  formatHostServerAddress,
  formatHostServerSubtitle,
  isSafeHttpUrl,
  resolveHostPressureKind,
  sortAndFilterHostServers,
} from "@/lib/host-resources";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import { useConnectionStore } from "@/stores/connection";
import {
  isMutableHostPressure,
  type MutableHostPressure,
  useHostAlertMuteStore,
  useShownHostResources,
} from "@/stores/host-alert-mute";
import { useLayoutStore } from "@/stores/layout";

const INITIAL_SERVER_COUNT = 3;

function ServerSourceIcon({ source }: { source: HostServerSource }) {
  const Icon = source === "project" ? Folder : source === "agent" ? Sparkles : Monitor;
  return <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />;
}

const MUTE_BUTTON_CLASS =
  "nara-focus-inset inline-flex min-h-8 items-center rounded-[var(--r-md)] px-2.5 text-[length:var(--t-2xs)] font-medium max-md:min-h-[var(--sz-control-lg)] pointer-coarse:min-h-[var(--sz-control-lg)]";

function HostAlertMuteActions({ kind }: { kind: MutableHostPressure }) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const muteUntilClear = useHostAlertMuteStore((s) => s.muteUntilClear);
  const muteForHour = useHostAlertMuteStore((s) => s.muteForHour);
  return (
    <div className="mt-[var(--s1u)] flex flex-wrap items-center gap-[var(--s1u)]">
      <button
        type="button"
        data-testid="host-alert-more"
        aria-expanded={open}
        onClick={() => setOpen((prev) => !prev)}
        className={cn(
          MUTE_BUTTON_CLASS,
          "text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
        )}
      >
        {t(open ? "hostResources.less" : "hostResources.more")}
      </button>
      {open && (
        <fieldset className="flex min-w-0 basis-full flex-wrap items-center gap-[var(--s1u)]">
          <legend className="mb-[calc(var(--s1u)/2)] text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {t("hostResources.hideHere")}
          </legend>
          <button
            type="button"
            data-testid="host-alert-mute-clear"
            onClick={() => muteUntilClear(kind)}
            className={cn(
              MUTE_BUTTON_CLASS,
              "bg-[var(--s3)] text-[var(--fg)] hover:bg-[var(--sel)]",
            )}
          >
            {t("hostResources.untilClear")}
          </button>
          <button
            type="button"
            data-testid="host-alert-mute-hour"
            onClick={() => muteForHour(kind)}
            className={cn(
              MUTE_BUTTON_CLASS,
              "bg-[var(--s3)] text-[var(--fg)] hover:bg-[var(--sel)]",
            )}
          >
            {t("hostResources.oneHour")}
          </button>
        </fieldset>
      )}
    </div>
  );
}

export function HostResourceNote({
  resources,
  variant,
  onAction,
  className,
}: {
  resources: HostResourcesSnapshot | null;
  variant: "stack" | "bar" | "sheet";
  onAction?: () => void;
  className?: string;
}) {
  const { t, lang } = useI18n();
  const offline = useClientDisconnected();
  const locale = lang === "ko" ? "ko" : "en";
  if (offline) return null;

  const isBar = variant === "bar";
  const alert = formatHostPressureAlert(resources, locale, { compact: isBar });
  if (!alert) return null;

  const reasonNode = isBar ? (
    alert.metrics ? (
      <span className="tabular-nums">{alert.metrics}</span>
    ) : undefined
  ) : alert.reason || alert.metrics || isMutableHostPressure(alert.kind) ? (
    <>
      {alert.reason && <p className="mt-[calc(var(--s1u)/2)]">{alert.reason}</p>}
      {alert.metrics && <p className="mt-[calc(var(--s1u)/2)] tabular-nums">{alert.metrics}</p>}
      {isMutableHostPressure(alert.kind) && <HostAlertMuteActions kind={alert.kind} />}
    </>
  ) : undefined;

  return (
    <div
      data-pressure-kind={alert.kind}
      data-variant={variant}
      className={cn(isBar && "mx-auto w-full max-w-2xl", className)}
    >
      <NaraNote
        testId="host-resource-alert"
        tone="info"
        icon={<AlertTriangle className="size-4 text-[var(--fg3)]" aria-hidden="true" />}
        title={alert.title}
        reason={reasonNode}
        action={
          isBar && onAction ? (
            <button
              type="button"
              data-testid="host-resource-bar-view"
              onClick={onAction}
              className="nara-focus-inset inline-flex min-h-9 shrink-0 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg)] hover:bg-[var(--sel)] max-md:min-h-[var(--sz-control-lg)]"
            >
              {t("hostResources.view")}
            </button>
          ) : undefined
        }
        className={
          isBar
            ? "min-h-[var(--sz-control-lg)] rounded-[var(--r-lg)] bg-[var(--card)] py-[var(--s1u)] pr-[var(--s1u)] pl-[var(--s3u)] shadow-[var(--lift-1)]"
            : "rounded-[var(--r-md)] bg-[var(--hov)] p-[var(--s2u)] shadow-none max-md:p-[var(--s3u)]"
        }
      />
    </div>
  );
}

export function HostServersSection({
  servers,
  sessionId,
  currentProjectId,
  hasWorkbench = false,
  onBeforeOpen,
  className,
}: {
  servers: readonly HostLocalServer[];
  sessionId?: string | null;
  currentProjectId?: string;
  hasWorkbench?: boolean;
  onBeforeOpen?: () => void;
  className?: string;
}) {
  const { t, lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const client = useClient();
  const viewport = useViewport();
  const openRightTab = useLayoutStore((s) => s.openRightTab);
  const [userExpanded, setUserExpanded] = useState<boolean | null>(null);
  const [showAll, setShowAll] = useState(false);

  const visibleServers = sortAndFilterHostServers(servers, {
    currentProjectId,
    mobileOnly: viewport.phone,
  });
  const hasCurrentProjectServer = Boolean(
    currentProjectId &&
      visibleServers.some(
        (server) => server.source === "project" && server.projectId === currentProjectId,
      ),
  );
  const expanded = userExpanded ?? hasCurrentProjectServer;
  const hiddenCount = Math.max(0, visibleServers.length - INITIAL_SERVER_COUNT);
  const initialSlice = visibleServers.slice(0, INITIAL_SERVER_COUNT);
  const overflowSlice = showAll ? visibleServers.slice(INITIAL_SERVER_COUNT) : [];

  const isCurrentProjectInApp = (server: HostLocalServer): boolean =>
    Boolean(
      server.source === "project" &&
        currentProjectId &&
        server.projectId === currentProjectId &&
        sessionId &&
        hasWorkbench,
    );

  const handleOpenServer = (server: HostLocalServer) => {
    if (!isSafeHttpUrl(server.url)) return;
    if (isCurrentProjectInApp(server) && sessionId) {
      onBeforeOpen?.();
      openRightTab("browser");
      void client.browser.open(sessionId, server.url).catch((error: unknown) => {
        toast.error(t("hostServers.openFailed"), {
          description: error instanceof Error ? error.message : String(error),
        });
      });
      return;
    }
    if (viewport.phone) return;
    window.open(server.url, "_blank", "noopener,noreferrer");
  };

  const handleCopyUrl = (server: HostLocalServer) => {
    if (!navigator.clipboard?.writeText) {
      toast.error(t("hostServers.copyFailed"));
      return;
    }
    void navigator.clipboard
      .writeText(server.url)
      .then(() => {
        toast.success(t("hostServers.copied", { url: server.url }));
      })
      .catch(() => {
        toast.error(t("hostServers.copyFailed"));
      });
  };

  const renderRow = (server: HostLocalServer) => {
    const address = formatHostServerAddress(server);
    const subtitle = formatHostServerSubtitle(server, locale);
    const canOpen = !viewport.phone || isCurrentProjectInApp(server);
    return (
      <div
        key={`${server.source}:${server.port}`}
        data-port={server.port}
        data-source={server.source}
        data-project-id={server.projectId}
        className="flex items-center gap-[calc(var(--s1u)/2)]"
      >
        <NaraRow
          testId="host-server-row"
          leading={<ServerSourceIcon source={server.source} />}
          title={address}
          subtitle={subtitle}
          onSelect={canOpen ? () => handleOpenServer(server) : undefined}
          className="nara-host-row min-w-0 flex-1 gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)]"
        />
        {!viewport.phone && (
          <button
            type="button"
            data-testid="host-server-copy"
            data-port={server.port}
            aria-label={t("hostServers.copyUrlAria", { address })}
            title={t("hostServers.copyUrl")}
            onClick={() => handleCopyUrl(server)}
            className="nara-focus-inset grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            <Copy className="size-4" aria-hidden="true" />
          </button>
        )}
      </div>
    );
  };

  if (visibleServers.length === 0) {
    return (
      <div data-testid="host-servers-section" className={className}>
        <NaraRow
          leading={<Globe className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />}
          title={t("hostServers.title")}
          trailing={t("hostServers.none")}
          className="nara-host-head gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)]"
        />
      </div>
    );
  }

  return (
    <div data-testid="host-servers-section" className={className}>
      <NaraRow
        testId="host-servers-toggle"
        ariaExpanded={expanded}
        leading={<Globe className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />}
        title={t("hostServers.title")}
        trailing={
          <span className="inline-flex items-center gap-[var(--s1u)] tabular-nums">
            <span>{visibleServers.length}</span>
            <ChevronDown
              aria-hidden="true"
              className={cn(
                "size-4 shrink-0 text-[var(--fg4)] transition-transform duration-[var(--dur-1)]",
                expanded && "rotate-180",
              )}
            />
          </span>
        }
        onSelect={() => setUserExpanded(!expanded)}
        className="nara-host-head gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)]"
      />
      {expanded && (
        <div className="flex flex-col gap-[calc(var(--s1u)/2)]">
          {initialSlice.map(renderRow)}
          {hiddenCount > 0 && (
            <NaraRow
              testId="host-servers-more"
              ariaExpanded={showAll}
              leading={
                <ChevronDown
                  aria-hidden="true"
                  className={cn(
                    "size-4 shrink-0 text-[var(--fg3)] transition-transform duration-[var(--dur-1)]",
                    showAll && "rotate-180",
                  )}
                />
              }
              title={
                showAll
                  ? t("hostServers.collapse")
                  : t("hostServers.showMore", { count: hiddenCount })
              }
              onSelect={() => setShowAll((prev) => !prev)}
              className="nara-host-head gap-[var(--s2u)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)] text-[var(--fg3)]"
            />
          )}
          {overflowSlice.map(renderRow)}
        </div>
      )}
    </div>
  );
}

export function HostResourcesBar({
  rightOverviewVisible,
  inlineDockOpen,
  liveMirrorActive = false,
  sessionId,
  currentProjectId,
  hasWorkbench,
}: {
  rightOverviewVisible: boolean;
  inlineDockOpen: boolean;
  liveMirrorActive?: boolean;
  sessionId: string | null;
  currentProjectId?: string;
  hasWorkbench: boolean;
}) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const viewport = useViewport();
  const remoteEncryptedAvailable = isCapabilityAvailable(useCapabilities(), "remote.encrypted");
  const viewportWidth = useWindowWidth();
  const offline = useClientDisconnected();
  const hostResources = useShownHostResources();
  const hostServers = useConnectionStore((s) => s.hostServers);
  const hostServersLoaded = useConnectionStore((s) => s.hostServersLoaded);
  const toggleRight = useLayoutStore((s) => s.toggleRight);
  const [sheetOpen, setSheetOpen] = useState(false);
  const [executionComputerOpen, setExecutionComputerOpen] = useState(false);

  const pressureKind = offline ? null : resolveHostPressureKind(hostResources);
  const mobileProjectServers = viewport.phone
    ? sortAndFilterHostServers(hostServers, { currentProjectId, mobileOnly: true })
    : [];
  const showMobileServerTrigger =
    !offline &&
    !rightOverviewVisible &&
    viewport.phone &&
    !pressureKind &&
    hostServersLoaded &&
    mobileProjectServers.length > 0;
  const showBar =
    !offline &&
    !rightOverviewVisible &&
    !sheetOpen &&
    (Boolean(pressureKind) || showMobileServerTrigger);

  const handleOpenDetails = () => {
    if (
      inlineDockOpen &&
      !liveMirrorActive &&
      hasWorkbench &&
      sessionId &&
      viewportWidth >= 1180
    ) {
      toggleRight(false, sessionId);
      return;
    }
    setSheetOpen(true);
  };

  return (
    <>
      {showBar && (
        <div
          data-part="host-resources-bar"
          className="shrink-0 px-[var(--s4u)] pt-[var(--s2u)] pb-[var(--s2u)] max-md:px-[var(--s3u)]"
        >
          {pressureKind ? (
            <HostResourceNote
              resources={hostResources}
              variant="bar"
              onAction={handleOpenDetails}
            />
          ) : (
            <div className="mx-auto w-full max-w-2xl rounded-[var(--r-lg)] bg-[var(--card)] shadow-[var(--lift-1)]">
              <NaraRow
                testId="host-resources-sheet-trigger"
                leading={<Globe className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />}
                title={t("hostServers.title")}
                trailing={mobileProjectServers.length}
                onSelect={() => setSheetOpen(true)}
                className="nara-host-head gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s1u)] text-[length:var(--t-ui)]"
              />
            </div>
          )}
        </div>
      )}
      <NaraSheet
        open={sheetOpen}
        title={t("hostResources.sheetTitle")}
        closeLabel={t("common.close")}
        onClose={() => setSheetOpen(false)}
      >
        <div
          data-testid="host-resources-sheet"
          className="flex flex-col gap-[var(--s2u)] px-[var(--s2u)] pb-[var(--s2u)]"
        >
          <HostLocationRow
            projectId={currentProjectId}
            sessionId={sessionId ?? undefined}
            onSelect={() => {
              setSheetOpen(false);
              if (remoteEncryptedAvailable) {
                setExecutionComputerOpen(true);
                return;
              }
              void navigate({ to: "/channels" });
            }}
          />
          {pressureKind && <HostResourceNote resources={hostResources} variant="sheet" />}
          <HostServersSection
            servers={hostServers}
            sessionId={sessionId}
            currentProjectId={currentProjectId}
            hasWorkbench={hasWorkbench}
            onBeforeOpen={() => setSheetOpen(false)}
          />
        </div>
      </NaraSheet>
      {(remoteEncryptedAvailable || executionComputerOpen) && (
        <ExecutionComputerPanel
          open={executionComputerOpen}
          onClose={() => setExecutionComputerOpen(false)}
          projectId={currentProjectId}
          sessionId={sessionId ?? undefined}
        />
      )}
    </>
  );
}
