import { Link, Outlet, useNavigate, useParams, useRouterState } from "@tanstack/react-router";
import { PanelRight } from "lucide-react";
import {
  type CSSProperties,
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { AfHoldBanner, AfUnregisteredScopesBanner } from "@/components/af/af-hold-banner";
import { useNow } from "@/components/factory-view/hooks";
import { LiveSurfaceMirrorHost } from "@/components/live-surface/live-surface-mirror";
import {
  NARA_DOCK_WIDTH,
  NaraSheetGuardProvider,
  NaraUsageOverlayHost,
  useNaraSheetGuard,
} from "@/components/nara";
import { usePmWorkspace, useRoleSession } from "@/components/orchestration/role-chat";
import { WorktreeRemovalDialog } from "@/components/session/worktree-removal-dialog";
import { AddProjectDialog } from "@/components/setup/add-project-dialog";
import { SetupFixDialogHost } from "@/components/setup/fix-dialog";
import { ForkConfirmDialog } from "@/components/thread/fork-confirm-dialog";
import { HandoffDialog } from "@/components/thread/handoff-dialog";
import { ReviewDialog } from "@/components/thread/review-dialog";
import { BrandLogo } from "@/components/ui/brand-logo";
import { Button } from "@/components/ui/button";
import { DecisionMetricsProvider } from "@/components/ui/decision-metrics-summary";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import {
  RightPanel,
  SessionPipStrip,
  SessionRightStack,
  useRightPanelAutoOpen,
} from "@/components/workbench/right-panel";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { visitedConversation } from "@/lib/last-conversation";
import { useClientDisconnected } from "@/lib/offline-guard";
import { resolvePmWorkTasksParentId } from "@/lib/pm-work-tasks";
import { useProject, useSession, useSnapshot, useSnapshotData } from "@/lib/queries";
import { isNarrowSingleScreenDock, resolveResponsiveSnapshot } from "@/lib/responsive-tier";
import { hasOverviewPanel, hasRightPanel, hasSessionPanel } from "@/lib/session-workspace";
import { isSetupCompleted } from "@/lib/setup-compat";
import {
  focusParentAfterSheet,
  keepOpenOnToast,
  rememberSheetOpener,
  useToggleRightPanel,
} from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import {
  useResponsiveSnapshot,
  useViewport,
  useVirtualViewport,
  useWindowWidth,
} from "@/lib/viewport";
import { stopManualReadAloud } from "@/lib/voice/manual-read-aloud";
import { RIGHT, useLayoutStore } from "@/stores/layout";
import {
  canFitThreePaneWithMirrorCollapsed,
  resolveWorkspacePaneLayout,
  useLiveSurfaceStore,
} from "@/stores/live-surface";
import { useUiStore } from "@/stores/ui";
import { AmbientStatusFooter, AmbientTopBar, UnifiedHeaderProvider } from "./ambient-bar";
import { CommandPalette } from "./command-palette";
import { HostDisconnectBanner, HostModeBanner } from "./host-mode-banner";
import { HostResourcesBar } from "./host-resources";
import { LiveEffects } from "./live-effects";
import { MobileBackButton, MobileBottomNav, MobileNavDrawer } from "./mobile-nav";
import { ProjectTitleMenu } from "./project-title-menu";
import { ResizeHandle } from "./resize-handle";
import { isAuditedCleanShellPath, useShellChromeMode } from "./shell-routes";
import { ShortcutsDialog, useGlobalShortcuts } from "./shortcuts";
import { Sidebar } from "./sidebar/sidebar";
import { SidebarRail } from "./sidebar/sidebar-rail";
import { StopAllDialog } from "./stop-all-dialog";
import { UpdateBanner } from "./update-banner";
import "@/routes/pm-start.css";

function useFirstRunRedirect() {
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const pending = useSnapshotData((s) => !isSetupCompleted(s.settings), false);
  useEffect(() => {
    if (pending && pathname === "/") void navigate({ to: "/setup" });
  }, [pending, pathname, navigate]);
}

function InitialConnection() {
  const { t } = useI18n();
  const now = useNow(1000);
  const [started] = useState(now);
  const seconds = Math.max(0, Math.floor((now - started) / 1000));
  return (
    <main
      data-testid="initial-connection"
      className="flex min-h-dvh flex-col items-center justify-center bg-[var(--bg)] px-6 py-8 text-center text-[var(--fg)]"
    >
      <BrandLogo size={66} />
      <p role="status" className="mt-[calc(var(--s5u)_+_var(--s1u)/2)] text-xl font-bold leading-7">
        {t("initialConnection.title")}
      </p>
      <p
        role="timer"
        aria-live="off"
        className="mt-[var(--s3_5u)] text-[length:var(--t-title)] leading-[1.7] text-[var(--fg3)] tabular-nums"
      >
        {t("initialConnection.elapsed", { seconds })}
      </p>
    </main>
  );
}

export function AppShell() {
  const { isLoading, failureCount, errorUpdatedAt } = useSnapshot();
  const offline = useClientDisconnected();
  useFirstRunRedirect();
  const waiting = isLoading && failureCount === 0 && errorUpdatedAt === 0 && !offline;
  const [entered, setEntered] = useState(!waiting);
  if (!waiting && !entered) setEntered(true);
  return (
    <>
      <LiveEffects />
      {waiting && !entered ? (
        <InitialConnection />
      ) : (
        <DecisionMetricsProvider>
          <NaraSheetGuardProvider>
            <Workspace />
          </NaraSheetGuardProvider>
        </DecisionMetricsProvider>
      )}
    </>
  );
}

/**
 * Sidebar · centre · right panel, with resizable dividers and an optional terminal drawer
 * (§13). On phones and portrait tablets the sidebar is a drawer and the right panel a
 * full-screen sheet; touch tablets in landscape keep the icon rail and an overlay panel.
 */
function Workspace() {
  const layout = useLayoutStore();
  const responsive = useResponsiveSnapshot();
  const viewport = useViewport();
  const virtualViewport = useVirtualViewport();
  const viewportWidth = useWindowWidth();
  const prevResponsiveRef = useRef(responsive);
  const prevPreserveInlineRightRef = useRef(false);
  const prevMirrorPreserveKeyRef = useRef<string | null>(null);
  const setNavOpen = useUiStore((s) => s.setNavOpen);
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const { t } = useI18n();
  const params = useParams({ strict: false });
  const pmProjectId = pathname.replace(/\/$/, "").endsWith("/pm") ? params.projectId : undefined;
  const { session: pmSession, starterProject: pmProject } = usePmWorkspace(pmProjectId);
  const sessionId = params.sessionId ?? (pmProjectId ? pmSession?.id : undefined);
  const isSettingsRoute = pathname === "/settings" || pathname.startsWith("/settings/");
  const isSettingsRouteRef = useRef(isSettingsRoute);
  isSettingsRouteRef.current = isSettingsRoute;
  const lastWorkspaceFocusRef = useRef<{
    el: HTMLElement | null;
    id: string | null;
    testId: string | null;
    href: string | null;
  } | null>(null);
  const settingsOpenerRef = useRef<{
    el: HTMLElement | null;
    id: string | null;
    testId: string | null;
    href: string | null;
  } | null>(null);
  const wasSettingsRouteRef = useRef(isSettingsRoute);
  useLayoutEffect(() => {
    const wasSettings = wasSettingsRouteRef.current;
    wasSettingsRouteRef.current = isSettingsRoute;
    if (!wasSettings && isSettingsRoute) {
      settingsOpenerRef.current = lastWorkspaceFocusRef.current;
      return;
    }
    if (!wasSettings || isSettingsRoute) return;
    const opener = settingsOpenerRef.current;
    settingsOpenerRef.current = null;
    if (!opener) return;
    if (opener.el?.isConnected) {
      opener.el.focus({ preventScroll: true });
      return;
    }
    const selector = opener.id
      ? `#${CSS.escape(opener.id)}`
      : opener.testId
        ? `[data-testid="${opener.testId.replaceAll('"', '\\"')}"]`
        : opener.href
          ? `a[href="${opener.href.replaceAll('"', '\\"')}"]`
          : null;
    if (!selector) return;
    let cancelled = false;
    const restore = () => {
      if (cancelled) return true;
      const target = document.querySelector<HTMLElement>(selector);
      if (target) {
        target.focus({ preventScroll: true });
        return true;
      }
      return false;
    };
    if (!restore()) {
      queueMicrotask(() => {
        if (!restore()) {
          requestAnimationFrame(() => {
            restore();
          });
        }
      });
    }
    return () => {
      cancelled = true;
    };
  }, [isSettingsRoute]);
  const isAuditedCleanRoute = isAuditedCleanShellPath(pathname);
  const currentSession = useSession(sessionId);
  const shellChrome = useShellChromeMode(currentSession);
  const hasWorkbench = hasRightPanel(currentSession);
  const togglePanel = useToggleRightPanel();
  const tab = useRouterState({
    select: (s) => {
      const search = s.location.search as { tab?: string; archived?: boolean };
      return search.tab ?? (search.archived ? "work" : undefined);
    },
  });
  const projectChatId =
    (tab ?? "chat") === "chat" && pathname.replace(/\/$/, "") === `/projects/${params.projectId}`
      ? params.projectId
      : undefined;
  const projectChat = useRoleSession("pm", projectChatId ?? null);
  const isOrchestratorNewRoute = pathname === "/" || pathname === "/new" || pathname === "/new/";
  const orchestratorSession = useRoleSession("orchestrator", null);
  const activeOrchestratorSession = isOrchestratorNewRoute ? orchestratorSession : undefined;
  const sideChatParentId =
    sessionId ?? (projectChatId ? projectChat?.id : undefined) ?? activeOrchestratorSession?.id;
  const sideChatParentIdRef = useRef(sideChatParentId);
  sideChatParentIdRef.current = sideChatParentId;
  const liveSurfaceSessionId = sideChatParentId;
  const liveSurfaceSessionIdRef = useRef(liveSurfaceSessionId);
  liveSurfaceSessionIdRef.current = liveSurfaceSessionId;
  const hasSideChat = Boolean(
    sideChatParentId && layout.sideChat?.parentSessionId === sideChatParentId,
  );
  const routeProject = useProject(params.projectId);
  const routeSession = params.sessionId ? currentSession : undefined;
  const normalizedPathname = pathname.replace(/\/+$/, "") || "/";
  const prevPathnameRef = useRef(normalizedPathname);
  useEffect(() => {
    if (prevPathnameRef.current !== normalizedPathname) {
      prevPathnameRef.current = normalizedPathname;
      stopManualReadAloud("conversation_switch");
    }
    layout.setActiveRightSessionId(sideChatParentId ?? null);
    layout.setShellSessionId(sideChatParentId ?? null);
    layout.rememberConversation((last) =>
      visitedConversation({ pathname, tab, project: routeProject, session: routeSession, last }),
    );
  }, [
    normalizedPathname,
    sideChatParentId,
    pathname,
    tab,
    routeProject,
    routeSession,
    layout.setActiveRightSessionId,
    layout.setShellSessionId,
    layout.rememberConversation,
  ]);
  const bindResponsiveFold = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node || typeof window === "undefined") return;
      const readCurrent = () =>
        resolveResponsiveSnapshot({
          width: window.innerWidth,
          height: window.innerHeight,
          coarse:
            typeof window.matchMedia === "function" &&
            window.matchMedia("(pointer: coarse)").matches,
        });
      prevResponsiveRef.current = readCurrent();
      const onChange = () => {
        const next = readCurrent();
        const prev = prevResponsiveRef.current;
        const liveState = useLiveSurfaceStore.getState();
        const liveMirrorActiveNow = Boolean(
          liveState.open &&
            liveSurfaceSessionIdRef.current &&
            liveState.sessionId === liveSurfaceSessionIdRef.current,
        );
        const preserveInlineRight =
          !next.isPhone &&
          (liveMirrorActiveNow
            ? canFitThreePaneWithMirrorCollapsed({
                viewportWidth: window.innerWidth,
                inlineSidebar: !next.drawerNav,
              })
            : liveState.keepRightInlineAfterMirror &&
              window.innerWidth >= 860 &&
              window.innerWidth < 1180);
        const preserveChanged = prevPreserveInlineRightRef.current !== preserveInlineRight;
        if (
          !preserveChanged &&
          prev.widthTierIndex === next.widthTierIndex &&
          prev.isShortHeight === next.isShortHeight
        ) {
          return;
        }
        prevResponsiveRef.current = next;
        prevPreserveInlineRightRef.current = preserveInlineRight;
        if (window.innerWidth >= 1180 || window.innerWidth < 860 || next.isPhone) {
          liveState.setKeepRightInlineAfterMirror(false);
        }
        const layoutState = useLayoutStore.getState();
        const activeParentId = sideChatParentIdRef.current;
        const preserveSideChatSheet = Boolean(
          activeParentId &&
            layoutState.sideChat?.parentSessionId === activeParentId &&
            layoutState.rightTab === "side-chat" &&
            (layoutState.rightOpen || layoutState.rightSheetOpen),
        );
        const shouldCloseNav = layoutState.applyResponsiveFold(prev, next, true, {
          preserveInlineRight,
          preserveChanged,
          preserveSideChatSheet,
        });
        if (shouldCloseNav) {
          setNavOpen(false);
        }
      };
      window.addEventListener("resize", onChange);
      const coarseList =
        typeof window.matchMedia === "function" ? window.matchMedia("(pointer: coarse)") : null;
      coarseList?.addEventListener?.("change", onChange);
      return () => {
        window.removeEventListener("resize", onChange);
        coarseList?.removeEventListener?.("change", onChange);
      };
    },
    [setNavOpen],
  );
  const releaseShell = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      const releaseFold = bindResponsiveFold(node);
      const recordTarget = (raw: EventTarget | null) => {
        if (isSettingsRouteRef.current || !(raw instanceof Element)) return;
        if (raw === document.body || raw === document.documentElement) return;
        if (raw.closest('[data-testid="settings-shell"]')) return;
        const interactive = raw.closest<HTMLElement>(
          'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])',
        );
        const target = interactive ?? (raw instanceof HTMLElement ? raw : null);
        if (!target) return;
        lastWorkspaceFocusRef.current = {
          el: target,
          id: target.id || null,
          testId: target.getAttribute("data-testid"),
          href: target.getAttribute("href"),
        };
      };
      const onFocusIn = (event: FocusEvent) => recordTarget(event.target);
      const onPointerDown = (event: PointerEvent) => recordTarget(event.target);
      document.addEventListener("focusin", onFocusIn, true);
      document.addEventListener("pointerdown", onPointerDown, true);
      return () => {
        document.removeEventListener("focusin", onFocusIn, true);
        document.removeEventListener("pointerdown", onPointerDown, true);
        releaseFold?.();
        layout.setShellSessionId(null);
      };
    },
    [bindResponsiveFold, layout.setShellSessionId],
  );
  useRightPanelAutoOpen(sessionId, hasWorkbench);
  useGlobalShortcuts();
  const liveMirrorOpen = useLiveSurfaceStore((s) => s.open);
  const liveMirrorExpanded = useLiveSurfaceStore((s) => s.expanded);
  const liveMirrorSessionId = useLiveSurfaceStore((s) => s.sessionId);
  const liveMirrorWidth = useLiveSurfaceStore((s) => s.panelWidth);
  const sidebarForceExpanded = useLiveSurfaceStore((s) => s.sidebarForceExpanded);
  const autoCollapsedSidebarStored = useLiveSurfaceStore((s) => s.autoCollapsedSidebar);
  const keepRightInlineAfterMirror = useLiveSurfaceStore((s) => s.keepRightInlineAfterMirror);
  const setLiveMirrorWidth = useLiveSurfaceStore((s) => s.setPanelWidth);
  const toggleLiveMirrorExpanded = useLiveSurfaceStore((s) => s.toggleExpanded);
  const setSidebarForceExpanded = useLiveSurfaceStore((s) => s.setSidebarForceExpanded);
  const setAutoCollapsedSidebar = useLiveSurfaceStore((s) => s.setAutoCollapsedSidebar);
  const liveMirrorActive = Boolean(
    liveSurfaceSessionId && liveMirrorOpen && liveMirrorSessionId === liveSurfaceSessionId,
  );
  const inlineSidebar = !viewport.drawerNav;
  const hasChild = Boolean(sideChatParentId && layout.childThread?.sessionId === sideChatParentId);
  const hasSessionDock =
    hasWorkbench || (Boolean(params.sessionId) && hasSessionPanel(currentSession));
  const hasDockPanel = Boolean(sideChatParentId && (hasSessionDock || hasSideChat || hasChild));
  const panelSession = currentSession ?? projectChat ?? activeOrchestratorSession;
  const panel =
    sideChatParentId && (hasDockPanel || hasOverviewPanel(panelSession))
      ? sideChatParentId
      : null;
  const mirrorPreserveKey = `${liveMirrorActive ? 1 : 0}:${keepRightInlineAfterMirror ? 1 : 0}`;
  if (prevMirrorPreserveKeyRef.current !== mirrorPreserveKey) {
    prevMirrorPreserveKeyRef.current = mirrorPreserveKey;
    prevPreserveInlineRightRef.current =
      !viewport.phone &&
      (liveMirrorActive
        ? canFitThreePaneWithMirrorCollapsed({ viewportWidth, inlineSidebar })
        : keepRightInlineAfterMirror && viewportWidth >= 860 && viewportWidth < 1180);
  }
  const {
    sidebarWidth,
    autoCollapseSidebarForMirror,
    collapsed,
    rightPanelLayout,
    liveMirrorLayout,
  } = resolveWorkspacePaneLayout({
    viewportWidth,
    isPhone: viewport.phone,
    inlineSidebar,
    railNav: viewport.railNav,
    sidebarCollapsed: layout.sidebarCollapsed,
    sidebarForceExpanded,
    savedSidebarWidth: layout.sidebarWidth,
    sheetPanels: viewport.sheetPanels,
    hasRightPanel: Boolean(panel),
    rightOpen: layout.rightOpen,
    requestedRightWidth: layout.rightWidth,
    liveMirrorActive,
    requestedMirrorWidth: liveMirrorWidth,
    keepRightInlineAfterMirror,
  });
  const useSheetPanel = rightPanelLayout.mode === "sheet";
  const sideChatFallback =
    panel && hasSideChat && (!hasSessionDock || layout.rightTab === "side-chat")
      ? panel
      : undefined;

  const [unifiedHeaderCount, setUnifiedHeaderCount] = useState(0);
  const mobileSubpageOpen = useUiStore((s) => s.mobileSubpageOpen);
  const usageOverlayOpen = useUiStore((s) => s.usageOverlayOpen);
  const onUsageRoute = pathname === "/usage" || pathname.startsWith("/usage/");
  const usageOverlayActive = usageOverlayOpen || onUsageRoute;
  const mobileUsageOpen = viewport.phone && usageOverlayActive;
  const handleUnifiedHeaderCount = useCallback((delta: 1 | -1) => {
    setUnifiedHeaderCount((prev) => Math.max(0, prev + delta));
  }, []);
  const effectiveBottomChrome =
    isSettingsRoute && !shellChrome.isPhone ? "route-footer" : shellChrome.bottomChrome;
  const hasUnifiedThreadHeader = unifiedHeaderCount > 0;
  const inlineDockOpen = rightPanelLayout.mode === "inline" && Boolean(panel && layout.rightOpen);
  const canExpandLiveMirror = liveMirrorLayout.mode === "docked";
  const desktopExpandedLiveMirror = liveMirrorActive && canExpandLiveMirror && liveMirrorExpanded;
  const mirrorFrame = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const frame = mirrorFrame.current;
    if (!frame || !liveSurfaceSessionId || !desktopExpandedLiveMirror || !hasUnifiedThreadHeader)
      return;
    const outlet = frame.querySelector('[data-nara-content-slot="true"]');
    const header = outlet?.querySelector('[data-chat-header="true"]');
    if (!outlet || !header) return;
    const align = () => {
      const top = header.getBoundingClientRect().bottom - frame.getBoundingClientRect().top;
      frame.style.setProperty("--mirror-content-top", `${Math.max(0, top)}px`);
    };
    align();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(align);
    observer?.observe(outlet);
    observer?.observe(header);
    return () => {
      observer?.disconnect();
      frame.style.removeProperty("--mirror-content-top");
    };
  }, [desktopExpandedLiveMirror, hasUnifiedThreadHeader, liveSurfaceSessionId]);
  const mobileFullscreenLiveMirror = liveMirrorActive && liveMirrorLayout.mode === "fullscreen";
  const fullscreenLiveMirrorOpen = mobileFullscreenLiveMirror;
  const pmWorkTasksAvailable = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const hasPmWorkTasksContext = Boolean(
    pmWorkTasksAvailable && resolvePmWorkTasksParentId(currentSession ?? projectChat),
  );
  const showRightStack = Boolean(
    panel && !inlineDockOpen && !viewport.phone && (hasDockPanel || hasPmWorkTasksContext),
  );
  const showRightOverview = responsive.showRightOverview && !liveMirrorActive;
  const rightOverviewVisible = Boolean(showRightStack && showRightOverview);
  const syncAutoCollapsedRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      setAutoCollapsedSidebar(autoCollapseSidebarForMirror);
    },
    [autoCollapseSidebarForMirror, setAutoCollapsedSidebar],
  );
  const activeHostProjectId = currentSession?.projectId ?? routeProject?.id;
  const dockWide =
    inlineDockOpen &&
    rightPanelLayout.mode === "inline" &&
    rightPanelLayout.width >= NARA_DOCK_WIDTH.wideMin;
  const handleToggleDockWide =
    rightPanelLayout.mode === "inline" && rightPanelLayout.maxWidth >= NARA_DOCK_WIDTH.wideMin
      ? () => {
          const next = dockWide ? NARA_DOCK_WIDTH.default : NARA_DOCK_WIDTH.wide;
          layout.setRightWidth(Math.min(next, rightPanelLayout.maxWidth));
        }
      : undefined;
  const rightSheetGuard = useNaraSheetGuard(
    Boolean(panel && useSheetPanel && layout.rightSheetOpen),
    "shell-right-sheet",
  );

  return (
    <div
      ref={releaseShell}
      data-e810-shell="true"
      data-shell-chrome={effectiveBottomChrome}
      data-responsive-tier={responsive.tier}
      data-phone-landscape={responsive.isShortHeight ? "true" : undefined}
      data-keyboard-open={virtualViewport.keyboardOpen ? "true" : undefined}
      data-settings-shell={isSettingsRoute ? "true" : undefined}
      style={
        virtualViewport.keyboardOpen
          ? ({
              "--app-vvh": `${virtualViewport.visualViewportHeight}px`,
              "--app-vvt": `${virtualViewport.visualViewportOffsetTop}px`,
            } as CSSProperties)
          : undefined
      }
      className="flex h-dvh overflow-hidden bg-[var(--bg)] text-[var(--fg)]"
    >
      {inlineSidebar ? (
        <div
          key="shell-sidebar"
          ref={
            autoCollapsedSidebarStored !== autoCollapseSidebarForMirror
              ? syncAutoCollapsedRef
              : undefined
          }
          className="flex shrink-0"
          inert={isSettingsRoute || fullscreenLiveMirrorOpen || undefined}
          aria-hidden={isSettingsRoute || undefined}
        >
          {collapsed ? (
            <SidebarRail
              onExpand={
                viewport.railNav
                  ? () => setNavOpen(true)
                  : autoCollapseSidebarForMirror
                    ? () => setSidebarForceExpanded(true)
                    : undefined
              }
            />
          ) : (
            <Sidebar width={sidebarWidth} />
          )}
        </div>
      ) : null}
      {!inlineSidebar ? null : !collapsed ? (
        <ResizeHandle
          key="shell-sidebar-resize"
          label="Resize sidebar"
          value={sidebarWidth}
          direction={1}
          onResize={layout.setSidebarWidth}
          onReset={() => layout.setSidebarWidth(null)}
          className={cn("-ml-[var(--shell-stroke)]", isSettingsRoute && "pointer-events-none")}
        />
      ) : (
        <div key="shell-sidebar-divider" className="w-px shrink-0" />
      )}

      <div ref={mirrorFrame} className="relative flex min-h-0 min-w-0 flex-1">
        <main
          key="shell-main"
          inert={fullscreenLiveMirrorOpen || undefined}
          className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[var(--paper)]"
        >
          <div className="flex min-h-0 flex-1 flex-col">
            {pmProject ? (
              <div className="pm-start-bar">
                {shellChrome.isPhone || viewport.drawerNav ? (
                  <div className="flex min-w-0 flex-1 items-center gap-2">
                    <MobileBackButton className="ml-0" fallbackTo="/projects" />
                    <ProjectTitleMenu project={pmProject} />
                  </div>
                ) : (
                  <AmbientTopBar key="shell-top-bar" />
                )}
                <Button variant="ghost" size="sm" asChild>
                  <Link
                    to="/projects/$projectId"
                    params={{ projectId: pmProject.id }}
                    search={{ tab: "work" }}
                  >
                    <PanelRight aria-hidden="true" />
                    {t("pm.start.panel")}
                  </Link>
                </Button>
              </div>
            ) : shellChrome.isPhone ||
              isSettingsRoute ||
              hasUnifiedThreadHeader ||
              isAuditedCleanRoute ? null : (
              <AmbientTopBar key="shell-top-bar" />
            )}
            {isSettingsRoute || usageOverlayActive ? null : (
              <div className="shrink-0">
                <HostDisconnectBanner />
              </div>
            )}
            <div
              className={isSettingsRoute ? "shrink-0" : "contents"}
              inert={isSettingsRoute || undefined}
              aria-hidden={isSettingsRoute || undefined}
            >
              <HostModeBanner />
              <HostResourcesBar
                rightOverviewVisible={rightOverviewVisible}
                inlineDockOpen={inlineDockOpen}
                liveMirrorActive={liveMirrorActive}
                sessionId={panel}
                currentProjectId={activeHostProjectId}
                hasWorkbench={hasWorkbench}
              />
              <UpdateBanner />
              <AfHoldBanner globalOnly />
              <AfUnregisteredScopesBanner />
            </div>
            <div
              key="shell-outlet"
              data-nara-stack-host={showRightStack ? "true" : undefined}
              inert={desktopExpandedLiveMirror && !hasUnifiedThreadHeader ? true : undefined}
              className="relative flex min-h-0 flex-1 flex-col overflow-hidden"
            >
              <div
                data-nara-content-slot="true"
                className="flex min-h-0 flex-1 flex-col overflow-hidden"
              >
                <UnifiedHeaderProvider onCountChange={handleUnifiedHeaderCount}>
                  <Outlet />
                </UnifiedHeaderProvider>
              </div>
              {showRightStack && panel ? (
                <div
                  className={
                    desktopExpandedLiveMirror ? "pointer-events-none absolute inset-0" : "contents"
                  }
                  inert={desktopExpandedLiveMirror || undefined}
                >
                  <SessionRightStack sessionId={panel} showOverview={showRightOverview} />
                </div>
              ) : null}
            </div>
            {panel && !inlineDockOpen ? (
              <div className="shrink-0" inert={desktopExpandedLiveMirror || undefined}>
                <SessionPipStrip sessionId={panel} />
              </div>
            ) : null}
            {effectiveBottomChrome === "desktop-footer" ? (
              pmProject || isAuditedCleanRoute ? null : (
                <div className="shrink-0" inert={desktopExpandedLiveMirror || undefined}>
                  <AmbientStatusFooter
                    key="shell-desktop-footer"
                    sessionActive={Boolean(sessionId)}
                  />
                </div>
              )
            ) : effectiveBottomChrome === "mobile-tabs" &&
              !mobileSubpageOpen &&
              !mobileUsageOpen ? (
              <div className="shrink-0" inert={desktopExpandedLiveMirror || undefined}>
                <MobileBottomNav
                  key="shell-mobile-bottom-nav"
                  activeTab={shellChrome.route.mobileTab}
                />
              </div>
            ) : null}
          </div>
        </main>

        {panel && useSheetPanel && (
          <Sheet
            open={layout.rightSheetOpen && !rightSheetGuard.blocked && !fullscreenLiveMirrorOpen}
            onOpenChange={(open) => {
              if (!fullscreenLiveMirrorOpen) {
                if (!open && layout.rightTab === "files") {
                  useLayoutStore.setState((s) =>
                    s.selectedFile?.sessionId === panel ? { selectedFile: null } : s,
                  );
                }
                togglePanel(open, panel);
              }
            }}
          >
            <SheetContent
              ref={rightSheetGuard.bindRef}
              side="right"
              showCloseButton={false}
              onOpenAutoFocus={rememberSheetOpener}
              onCloseAutoFocus={(event) => focusParentAfterSheet(event, sideChatFallback)}
              className={cn(
                "gap-0 p-0 data-[side=right]:sm:max-w-none",
                "data-[side=right]:w-[min(400px,85vw)] data-[side=right]:has-[[data-part=dock][data-full-screen=true]]:w-full",
              )}
              data-testid="right-sheet"
              onInteractOutside={keepOpenOnToast}
            >
              <SheetTitle className="sr-only">Session panel</SheetTitle>
              <SheetDescription className="sr-only">Diff, files, browser and more</SheetDescription>
              <div className="flex min-h-0 flex-1 flex-col">
                <RightPanel
                  sessionId={panel}
                  width="100%"
                  fill
                  mobileFullScreen={viewport.phone}
                  fullScreenResults={isNarrowSingleScreenDock(viewportWidth, viewport.phone)}
                  allowCloseButton
                  allowSessionTabs={hasSessionDock}
                />
              </div>
            </SheetContent>
          </Sheet>
        )}
        <LiveSurfaceMirrorHost
          sessionId={liveSurfaceSessionId}
          mode={liveMirrorLayout.mode}
          expanded={desktopExpandedLiveMirror}
          canExpand={canExpandLiveMirror}
          onToggleExpand={canExpandLiveMirror ? toggleLiveMirrorExpanded : undefined}
          width={
            !desktopExpandedLiveMirror && liveMirrorLayout.mode === "docked"
              ? liveMirrorLayout.width
              : undefined
          }
          minWidth={
            !desktopExpandedLiveMirror && liveMirrorLayout.mode === "docked"
              ? liveMirrorLayout.minWidth
              : undefined
          }
          maxWidth={
            !desktopExpandedLiveMirror && liveMirrorLayout.mode === "docked"
              ? liveMirrorLayout.maxWidth
              : undefined
          }
          onResize={
            !desktopExpandedLiveMirror && liveMirrorLayout.mode === "docked"
              ? (next) => setLiveMirrorWidth(Math.min(next, liveMirrorLayout.maxWidth))
              : undefined
          }
          onResetWidth={
            !desktopExpandedLiveMirror && liveMirrorLayout.mode === "docked"
              ? () => setLiveMirrorWidth(null)
              : undefined
          }
        />
        {inlineDockOpen && panel && (
          <>
            {!desktopExpandedLiveMirror && (
              <ResizeHandle
                label="Resize panel"
                value={rightPanelLayout.width}
                direction={-1}
                onResize={(next) => layout.setRightWidth(Math.min(next, rightPanelLayout.maxWidth))}
                onReset={() => layout.setRightWidth(null)}
                className="-mr-[var(--shell-stroke)]"
              />
            )}
            <div
              inert={fullscreenLiveMirrorOpen || desktopExpandedLiveMirror || undefined}
              className={desktopExpandedLiveMirror ? "hidden" : "flex shrink-0 p-2 pl-0"}
              style={
                layout.rightWidth === null && !liveMirrorActive
                  ? {
                      width: `${RIGHT.workspaceShare * 100}%`,
                      minWidth: RIGHT.min,
                      maxWidth: rightPanelLayout.maxWidth,
                    }
                  : { width: rightPanelLayout.width }
              }
            >
              <RightPanel
                sessionId={panel}
                width={rightPanelLayout.width}
                wide={dockWide}
                fill
                canPinPip
                allowSessionTabs={hasSessionDock}
                onToggleWide={handleToggleDockWide}
              />
            </div>
          </>
        )}
      </div>
      {(viewport.drawerNav || viewport.railNav) && <MobileNavDrawer />}
      <CommandPalette />
      <AddProjectDialog />
      <HandoffDialog />
      <ForkConfirmDialog />
      <ReviewDialog />
      <WorktreeRemovalDialog />
      <StopAllDialog />
      <ShortcutsDialog />
      <SetupFixDialogHost />
      <NaraUsageOverlayHost />
    </div>
  );
}
