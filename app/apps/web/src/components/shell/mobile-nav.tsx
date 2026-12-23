import { Link, useParams, useRouterState } from "@tanstack/react-router";
import { Folder, Home, Menu, MessagesSquare, ShieldCheck } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { TooltipDisabledProvider } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useUiStore } from "@/stores/ui";
import type { MobileTabId } from "./shell-routes";
import { Sidebar } from "./sidebar/sidebar";
import { useConfirmCount } from "./sidebar/sidebar-bots";

/** Opens the sidebar drawer; shown in page headers on phones and portrait tablets only. */
export function MobileNavButton({ className }: { className?: string }) {
  const { drawerNav } = useViewport();
  const setNavOpen = useUiStore((s) => s.setNavOpen);
  const { t } = useI18n();
  if (!drawerNav) return null;
  return (
    <Button
      variant="ghost"
      size="icon"
      className={cn(
        "-ml-[var(--s2u)] size-[var(--sz-control-lg)] shrink-0 text-muted-foreground",
        className,
      )}
      onClick={() => setNavOpen(true)}
      aria-label={t("nav.openMenu")}
      data-testid="mobile-nav-button"
    >
      <Menu />
    </Button>
  );
}

/**
 * The full sidebar in a slide-out drawer (phones, tablets). Closes itself when a link is
 * followed, so the page underneath is what you see next.
 */
export function MobileNavDrawer() {
  const open = useUiStore((s) => s.navOpen);
  const setOpen = useUiStore((s) => s.setNavOpen);
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const lastPathRef = useRef(pathname);
  const { t } = useI18n();
  useEffect(() => {
    lastPathRef.current = pathname;
    setOpen(false);
  }, [pathname, setOpen]);

  return (
    <Sheet open={open} onOpenChange={setOpen}>
      <SheetContent
        side="left"
        showCloseButton={false}
        data-e810-shell="true"
        className="gap-0 border-sidebar-border bg-[var(--sunk,var(--sidebar))] p-0 data-[side=left]:w-[min(20rem,88vw)] data-[side=left]:sm:max-w-none"
        data-testid="mobile-nav"
      >
        <SheetTitle className="sr-only">{t("nav.navigation")}</SheetTitle>
        <SheetDescription className="sr-only">{t("nav.mobileDescription")}</SheetDescription>
        <TooltipDisabledProvider>
          <Sidebar width="100%" onClose={() => setOpen(false)} />
        </TooltipDisabledProvider>
      </SheetContent>
    </Sheet>
  );
}

export function MobileBottomNav({
  activeTab,
  showBots,
}: {
  activeTab: MobileTabId | null;
  showBots: boolean;
}) {
  const { data: snapshot } = useSnapshot();
  const params = useParams({ strict: false }) as { projectId?: string };
  const setNavOpen = useUiStore((s) => s.setNavOpen);
  const { t } = useI18n();
  const confirmCount = useConfirmCount();

  const projects = snapshot?.projects ?? [];
  const activeProject =
    (params.projectId
      ? projects.find((project) => project.id === params.projectId && !project.archivedAt)
      : undefined) ?? projects.find((project) => !project.archivedAt);

  const isHome = activeTab === "home";
  const isInbox = activeTab === "inbox";
  const isProjects = activeTab === "projects";
  const isBots = activeTab === "bots";

  const tabClass =
    "outline-none transition-colors focus-visible:outline-2 focus-visible:outline-[var(--ring)] focus-visible:outline-offset-[-2px]";

  return (
    <nav
      aria-label={t("nav.navigation")}
      data-testid="mobile-bottom-nav"
      className="mobile-bottom-nav shrink-0"
    >
      <div data-testid="mobile-bottom-nav-pill">
        <Link
          to="/"
          data-testid="mobile-tab-home"
          data-active={isHome ? "true" : "false"}
          aria-current={isHome ? "page" : undefined}
          className={tabClass}
        >
          <Home className="size-5 shrink-0" />
          <span>{t("nav.home")}</span>
        </Link>
        <Link
          to="/inbox"
          data-testid="mobile-tab-inbox"
          data-active={isInbox ? "true" : "false"}
          aria-current={isInbox ? "page" : undefined}
          className={tabClass}
        >
          <span className="relative">
            <ShieldCheck className="size-5 shrink-0" />
            {confirmCount > 0 && (
              <span
                data-testid="mobile-tab-inbox-count"
                className="absolute -top-1 left-3 flex h-[var(--lh-3xs)] min-w-[var(--lh-3xs)] items-center justify-center rounded-full bg-[var(--needs)] px-[var(--s1u)] font-mono text-[length:var(--t-3xs)] font-semibold text-[var(--action-ink)] tabular-nums"
              >
                {confirmCount}
              </span>
            )}
          </span>
          <span>{t("nav.inbox")}</span>
        </Link>
        {activeProject ? (
          <Link
            to="/projects/$projectId"
            params={{ projectId: activeProject.id }}
            data-testid="mobile-tab-projects"
            data-active={isProjects ? "true" : "false"}
            aria-current={isProjects ? "page" : undefined}
            className={tabClass}
          >
            <Folder className="size-5 shrink-0" />
            <span>{t("nav.projects")}</span>
          </Link>
        ) : (
          <button
            type="button"
            onClick={() => setNavOpen(true)}
            data-testid="mobile-tab-projects"
            data-active={isProjects ? "true" : "false"}
            aria-current={isProjects ? "page" : undefined}
            className={tabClass}
          >
            <Folder className="size-5 shrink-0" />
            <span>{t("nav.projects")}</span>
          </button>
        )}
        {showBots && (
          <Link
            to="/bots"
            data-testid="mobile-tab-bots"
            data-active={isBots ? "true" : "false"}
            aria-current={isBots ? "page" : undefined}
            className={tabClass}
          >
            <MessagesSquare className="size-5 shrink-0" />
            <span>{t("nav.bots")}</span>
          </Link>
        )}
      </div>
    </nav>
  );
}
