import { Link, Outlet, useNavigate, useParams, useRouterState } from "@tanstack/react-router";
import { PanelRight } from "lucide-react";
import { useEffect } from "react";
import { AfHoldBanner, AfUnregisteredScopesBanner } from "@/components/af/af-hold-banner";
import { useRoleSession } from "@/components/orchestration/role-chat";
import { AddProjectDialog } from "@/components/setup/add-project-dialog";
import { SetupFixDialogHost } from "@/components/setup/fix-dialog";
import { HandoffDialog } from "@/components/thread/handoff-dialog";
import { ReviewDialog } from "@/components/thread/review-dialog";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { RightPanel, useRightPanelAutoOpen } from "@/components/workbench/right-panel";
import { useI18n } from "@/lib/i18n";
import { useProject, useSession, useSnapshot } from "@/lib/queries";
import { hasRightPanel } from "@/lib/session-workspace";
import { isSetupCompleted } from "@/lib/setup-compat";
import { cn } from "@/lib/utils";
import { useViewport, useWindowWidth } from "@/lib/viewport";
import {
  RIGHT,
  resolveRightPanelLayout,
  resolveSidebarWidth,
  useLayoutStore,
} from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import { AmbientStatusFooter, AmbientTopBar } from "./ambient-bar";
import { CommandPalette } from "./command-palette";
import { FirstRunAfBanner } from "./first-run-af-banner";
import { HostDisconnectBanner, HostModeBanner } from "./host-mode-banner";
import { LiveEffects } from "./live-effects";
import { MobileBottomNav, MobileNavButton, MobileNavDrawer } from "./mobile-nav";
import { RemoteDisconnectBanner, useRemoteDisconnect } from "./remote-disconnect-banner";
import { ResizeHandle } from "./resize-handle";
import { useShellChromeMode } from "./shell-routes";
import { ShortcutsDialog, useGlobalShortcuts } from "./shortcuts";
import { Sidebar } from "./sidebar/sidebar";
import { SidebarRail } from "./sidebar/sidebar-rail";
import { UpdateBanner } from "./update-banner";

/** The session shown in the centre, if the current route is a thread. */
export function useCurrentSessionId(): string | undefined {
  const params = useParams({ strict: false }) as { sessionId?: string; projectId?: string };
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const orchestrator = useRoleSession("orchestrator", null);
  const pm = useRoleSession("pm", params.projectId ?? null);
  if (params.sessionId) return params.sessionId;
  if (pathname === "/") return orchestrator?.id;
  if (params.projectId && pathname.endsWith("/pm")) return pm?.id;
  return undefined;
}

function useFirstRunRedirect() {
  const { data } = useSnapshot();
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const pending = data ? !isSetupCompleted(data.settings) : false;
  useEffect(() => {
    if (pending && pathname === "/") void navigate({ to: "/setup" });
  }, [pending, pathname, navigate]);
}

/**
 * Sidebar · centre · right panel, with resizable dividers and an optional terminal drawer
 * (§13). On phones and portrait tablets the sidebar is a drawer and the right panel a
 * full-screen sheet; touch tablets in landscape keep the icon rail and an overlay panel.
 */
export function AppShell() {
  const layout = useLayoutStore();
  const viewport = useViewport();
  const viewportWidth = useWindowWidth();
  const setNavOpen = useUiStore((s) => s.setNavOpen);
  const sessionId = useCurrentSessionId();
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const { t } = useI18n();
  const { projectId } = useParams({ strict: false });
  const pmProject = useProject(pathname.endsWith("/pm") ? projectId : undefined);
  const pmStart = pmProject && !pmProject.archivedAt && !pmProject.killSwitch && !sessionId;
  const isSettingsRoute = pathname === "/settings" || pathname.startsWith("/settings/");
  const currentSession = useSession(sessionId);
  const shellChrome = useShellChromeMode(currentSession);
  const hasWorkbench = hasRightPanel(currentSession);
  const hasSideChat = Boolean(sessionId && layout.sideChat?.parentSessionId === sessionId);
  useEffect(() => {
    layout.setActiveRightSessionId(sessionId ?? null);
  }, [sessionId, layout.setActiveRightSessionId]);
  useRightPanelAutoOpen(sessionId, hasWorkbench);
  useGlobalShortcuts();
  useFirstRunRedirect();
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
  });
  const useSheetPanel = rightPanelLayout.mode === "sheet";
  const panel = sessionId && (hasWorkbench || hasSideChat) ? sessionId : null;
  const remoteDisconnect = useRemoteDisconnect();
  const isDisconnected = Boolean(remoteDisconnect);

  const effectiveBottomChrome =
    isSettingsRoute && !shellChrome.isPhone ? "route-footer" : shellChrome.bottomChrome;

  return (
    <div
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
            {pmStart ? (
              <div className="pm-start-bar">
                <div className="flex min-w-0 flex-1 items-center gap-2 md:hidden">
                  <MobileNavButton />
                  <span className="truncate font-semibold">{pmProject.name}</span>
                </div>
                <AmbientTopBar key="shell-top-bar" />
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
              pmStart ? null : (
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
            open={layout.rightSheetOpen}
            onOpenChange={(open) => layout.toggleRight(open, panel)}
          >
            <SheetContent
              side="right"
              showCloseButton={false}
              className="gap-0 p-0 data-[side=right]:w-full data-[side=right]:sm:max-w-none md:data-[side=right]:w-[min(42rem,85vw)]"
              data-testid="right-sheet"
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
        {panel && rightPanelLayout.mode === "inline" && layout.rightOpen && (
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
      <ShortcutsDialog />
      <SetupFixDialogHost />
      <LiveEffects />
    </div>
  );
}
