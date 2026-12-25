import type { DesktopRemoteDisconnect, Snapshot } from "@codeden/contracts";
import { Link, Outlet, useNavigate, useParams, useRouterState } from "@tanstack/react-router";
import { PanelRight } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { AfHoldBanner, AfUnregisteredScopesBanner } from "@/components/af/af-hold-banner";
import { useNow } from "@/components/factory-view/hooks";
import { usePmWorkspace, useRoleSession } from "@/components/orchestration/role-chat";
import { WorktreeRemovalDialog } from "@/components/session/worktree-removal-dialog";
import { AddProjectDialog } from "@/components/setup/add-project-dialog";
import { SetupFixDialogHost } from "@/components/setup/fix-dialog";
import { HandoffDialog } from "@/components/thread/handoff-dialog";
import { ReviewDialog } from "@/components/thread/review-dialog";
import { BrandLogo } from "@/components/ui/brand-logo";
import { Button } from "@/components/ui/button";
import { DecisionMetricsProvider } from "@/components/ui/decision-metrics-summary";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { RightPanel, useRightPanelAutoOpen } from "@/components/workbench/right-panel";
import { useI18n } from "@/lib/i18n";
import { visitedConversation } from "@/lib/last-conversation";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useProject, useSession, useSnapshot } from "@/lib/queries";
import { hasRightPanel } from "@/lib/session-workspace";
import { isSetupCompleted } from "@/lib/setup-compat";
import { keepOpenOnToast, useToggleRightPanel } from "@/lib/side-chat";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import { hasStartedTasks, useWorkBoard } from "@/lib/work-tasks";
import {
  isInlinePanelOpen,
  RIGHT,
  resolveRightPanelLayout,
  resolveSidebarWidth,
  useLayoutStore,
} from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { useWorkSeenStore } from "@/stores/work-seen";
import { AmbientStatusFooter, AmbientTopBar } from "./ambient-bar";
import { CommandPalette } from "./command-palette";
import { FirstRunAfBanner } from "./first-run-af-banner";
import { HostDisconnectBanner, HostModeBanner } from "./host-mode-banner";
import { LiveEffects } from "./live-effects";
import { MobileBottomNav, MobileNavButton, MobileNavDrawer } from "./mobile-nav";
import { ProjectTitleMenu } from "./project-title-menu";
import { RemoteDisconnectBanner, useRemoteDisconnect } from "./remote-disconnect-banner";
import { ResizeHandle } from "./resize-handle";
import { useShellChromeMode } from "./shell-routes";
import { ShortcutsDialog, useGlobalShortcuts } from "./shortcuts";
import { Sidebar } from "./sidebar/sidebar";
import { SidebarRail } from "./sidebar/sidebar-rail";
import { StopAllDialog } from "./stop-all-dialog";
import { UpdateBanner } from "./update-banner";
import "@/routes/pm-start.css";

function useFirstRunRedirect(data: Snapshot | undefined) {
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const pending = data ? !isSetupCompleted(data.settings) : false;
  useEffect(() => {
    if (pending && (pathname === "/" || pathname === "/home")) void navigate({ to: "/setup" });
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
  const { data, isLoading, failureCount, errorUpdatedAt } = useSnapshot();
  const offline = useClientDisconnected();
  const remoteDisconnect = useRemoteDisconnect();
  useFirstRunRedirect(data);
  const waiting =
    isLoading && failureCount === 0 && errorUpdatedAt === 0 && !offline && !remoteDisconnect;
  const [entered, setEntered] = useState(!waiting);
  if (!waiting && !entered) setEntered(true);
  return (
    <>
      <LiveEffects />
      {waiting && !entered ? (
        <InitialConnection />
      ) : (
        <DecisionMetricsProvider>
          <Workspace remoteDisconnect={remoteDisconnect} />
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
function Workspace({ remoteDisconnect }: { remoteDisconnect: DesktopRemoteDisconnect | null }) {
  const layout = useLayoutStore();
  const viewport = useViewport();
  const viewportWidth = useWindowWidth();
  const setNavOpen = useUiStore((s) => s.setNavOpen);
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const { t } = useI18n();
  const params = useParams({ strict: false });
  const orchestrator = useRoleSession("orchestrator", null);
  const pmProjectId = pathname.replace(/\/$/, "").endsWith("/pm") ? params.projectId : undefined;
  const { session: pmSession, starterProject: pmProject } = usePmWorkspace(pmProjectId);
  const sessionId =
    params.sessionId ??
    (pathname === "/home" ? orchestrator?.id : pmProjectId ? pmSession?.id : undefined);
  const isSettingsRoute = pathname === "/settings" || pathname.startsWith("/settings/");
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
  const sideChatParentId = sessionId ?? (projectChatId ? projectChat?.id : undefined);
  const hasSideChat = Boolean(
    sideChatParentId && layout.sideChat?.parentSessionId === sideChatParentId,
  );
  const routeProject = useProject(params.projectId);
  const routeSession = params.sessionId ? currentSession : undefined;
  const panelSession = useSession(sideChatParentId);
  const work = useWorkBoard(panelSession);
  const releaseShell = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      return () => layout.setShellSessionId(null);
    },
    [layout.setShellSessionId],
  );
  useRightPanelAutoOpen(sessionId, hasWorkbench);
  useGlobalShortcuts();
  const inlineSidebar = !viewport.drawerNav && !isSettingsRoute;
  const collapsed = viewport.railNav || layout.sidebarCollapsed;
  const sidebarWidth = resolveSidebarWidth(layout.sidebarWidth, viewportWidth);
  const rightPanelLayout = resolveRightPanelLayout({
    viewportWidth,
    inlineSidebar,
    sidebarCollapsed: collapsed,
    sidebarWidth,
    requestedRightWidth: layout.rightWidth,
    sheetPanels: viewport.sheetPanels,
    workList: work.ownerId !== null,
  });
  const panelMode = rightPanelLayout.mode;
  const useSheetPanel = panelMode === "sheet";
  const hasChild = Boolean(sideChatParentId && layout.childThread?.sessionId === sideChatParentId);
  const workOwnerId = work.ownerId;
  const workStarted = hasStartedTasks(work.board);
  const answerCount = work.board?.pm.answerCount;
  const { setActiveRightSessionId, setShellSessionId, setRightPanelContext, rememberConversation } =
    layout;
  useEffect(() => {
    setActiveRightSessionId(sideChatParentId ?? null);
    setShellSessionId(sideChatParentId ?? null);
    rememberConversation((last) =>
      visitedConversation({ pathname, tab, project: routeProject, session: routeSession, last }),
    );
    if (workOwnerId && answerCount !== undefined) {
      const { seen, markSeen } = useWorkSeenStore.getState();
      if (sideChatParentId === workOwnerId || seen[workOwnerId] === undefined) {
        markSeen(workOwnerId, answerCount);
      }
    }
  }, [
    sideChatParentId,
    pathname,
    tab,
    routeProject,
    routeSession,
    workOwnerId,
    answerCount,
    setActiveRightSessionId,
    setShellSessionId,
    rememberConversation,
  ]);
  const holdPanelContext = useCallback(
    (node: HTMLElement | null) => {
      if (!node) return;
      setRightPanelContext({
        mode: panelMode,
        work: workOwnerId ? { ownerId: workOwnerId, autoOpen: workStarted } : null,
      });
    },
    [setRightPanelContext, panelMode, workOwnerId, workStarted],
  );
  const panel =
    sideChatParentId && (hasWorkbench || hasSideChat || hasChild || workOwnerId)
      ? sideChatParentId
      : null;
  const isDisconnected = Boolean(remoteDisconnect);

  const effectiveBottomChrome =
    isSettingsRoute && !shellChrome.isPhone ? "route-footer" : shellChrome.bottomChrome;

  return (
    <div
      ref={releaseShell}
      data-e810-shell="true"
      data-shell-chrome={effectiveBottomChrome}
      data-settings-shell={isSettingsRoute ? "true" : undefined}
      className="flex h-dvh overflow-hidden bg-[var(--bg)] text-[var(--fg)]"
    >
      {inlineSidebar ? (
        <div
          key="shell-sidebar"
          inert={isDisconnected || undefined}
          aria-disabled={isDisconnected || undefined}
          className={cn("flex shrink-0", isDisconnected && "pointer-events-none opacity-60")}
        >
          {collapsed ? (
            <SidebarRail onExpand={viewport.railNav ? () => setNavOpen(true) : undefined} />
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
          className="-ml-[var(--shell-stroke)] bg-sidebar-border"
        />
      ) : (
        <div key="shell-sidebar-divider" className="w-px shrink-0 bg-sidebar-border" />
      )}

      <div className="flex min-h-0 min-w-0 flex-1">
        <main
          ref={holdPanelContext}
          key="shell-main"
          className="relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden"
        >
          <RemoteDisconnectBanner disconnect={remoteDisconnect} />
          <div
            inert={isDisconnected || undefined}
            aria-disabled={isDisconnected || undefined}
            data-testid={isDisconnected ? "remote-disconnected-surface" : undefined}
            className={cn(
              "flex min-h-0 flex-1 flex-col",
              isDisconnected && "pointer-events-none opacity-60",
            )}
          >
            {pmProject ? (
              <div className="pm-start-bar">
                {shellChrome.isPhone ? (
                  <div className="flex min-w-0 flex-1 items-center gap-2">
                    <MobileNavButton />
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
            ) : shellChrome.isPhone || isSettingsRoute ? null : (
              <AmbientTopBar key="shell-top-bar" />
            )}
            <HostDisconnectBanner />
            <HostModeBanner />
            <FirstRunAfBanner />
            <UpdateBanner />
            <AfHoldBanner globalOnly />
            <AfUnregisteredScopesBanner />
            <div key="shell-outlet" className="flex min-h-0 flex-1 flex-col overflow-hidden">
              <Outlet />
            </div>
            {effectiveBottomChrome === "desktop-footer" ? (
              pmProject ? null : (
                <AmbientStatusFooter
                  key="shell-desktop-footer"
                  sessionActive={Boolean(sessionId)}
                />
              )
            ) : effectiveBottomChrome === "mobile-tabs" ? (
              <MobileBottomNav
                key="shell-mobile-bottom-nav"
                activeTab={shellChrome.route.mobileTab}
                showBots={!shellChrome.isPhone}
              />
            ) : null}
          </div>
        </main>

        {panel && useSheetPanel && (
          <Sheet
            open={layout.rightSheetOpen && layout.rightMode !== "inline"}
            onOpenChange={(open) => togglePanel(open, panel)}
          >
            <SheetContent
              side="right"
              showCloseButton={false}
              className="gap-0 p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-none md:data-[side=right]:w-[min(42rem,85vw)]"
              data-testid="right-sheet"
              onInteractOutside={keepOpenOnToast}
            >
              <SheetTitle className="sr-only">Session panel</SheetTitle>
              <SheetDescription className="sr-only">Diff, files, browser and more</SheetDescription>
              <div
                inert={isDisconnected || undefined}
                aria-disabled={isDisconnected || undefined}
                className={cn(
                  "flex min-h-0 flex-1 flex-col",
                  isDisconnected && "pointer-events-none opacity-60",
                )}
              >
                <RightPanel sessionId={panel} width="100%" />
              </div>
            </SheetContent>
          </Sheet>
        )}
        {panel && rightPanelLayout.mode === "inline" && isInlinePanelOpen(layout) && (
          <>
            <ResizeHandle
              label="Resize panel"
              value={rightPanelLayout.width}
              direction={-1}
              onResize={(next) => layout.setRightWidth(Math.min(next, rightPanelLayout.maxWidth))}
              onReset={() => layout.setRightWidth(null)}
              className="-mr-[var(--shell-stroke)]"
            />
            <div
              inert={isDisconnected || undefined}
              aria-disabled={isDisconnected || undefined}
              className={cn("flex shrink-0", isDisconnected && "pointer-events-none opacity-60")}
              style={
                layout.rightWidth === null
                  ? {
                      width: `${RIGHT.workspaceShare * 100}%`,
                      minWidth: RIGHT.min,
                      maxWidth: rightPanelLayout.maxWidth,
                    }
                  : { width: rightPanelLayout.width }
              }
            >
              <RightPanel sessionId={panel} width={rightPanelLayout.width} />
            </div>
          </>
        )}
      </div>
      {!isDisconnected && (viewport.drawerNav || viewport.railNav) && <MobileNavDrawer />}
      {!isDisconnected && <CommandPalette />}
      {!isDisconnected && <AddProjectDialog />}
      {!isDisconnected && <HandoffDialog />}
      {!isDisconnected && <ReviewDialog />}
      {!isDisconnected && <WorktreeRemovalDialog />}
      {!isDisconnected && <StopAllDialog />}
      <ShortcutsDialog />
      <SetupFixDialogHost />
    </div>
  );
}
