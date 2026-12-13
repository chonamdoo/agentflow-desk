import { Link, useRouterState } from "@tanstack/react-router";
import { FolderKanban, Home, Menu, MessageSquare, Settings, ShieldCheck } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useUiStore } from "@/stores/ui";
import { Sidebar } from "./sidebar/sidebar";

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
        "-ml-2 min-h-11 min-w-11 shrink-0 rounded-[11px] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]",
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
        className="gap-0 border-[var(--line)] bg-[var(--rail)] p-0 data-[side=left]:w-[min(20rem,88vw)] data-[side=left]:sm:max-w-none"
        data-e810-shell="true"
        data-testid="mobile-nav"
      >
        <SheetTitle className="sr-only">{t("nav.navigation")}</SheetTitle>
        <SheetDescription className="sr-only">{t("nav.mobileDescription")}</SheetDescription>
        <Sidebar width="100%" onClose={() => setOpen(false)} />
      </SheetContent>
    </Sheet>
  );
}

export function MobileBottomNav() {
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const { data: snapshot } = useSnapshot();
  const { t, lang } = useI18n();
  const firstProject = snapshot?.projects.find((p) => !p.archivedAt);
  const workLabel = lang === "ko" ? "작업" : "Work";

  const isHome = pathname === "/";
  const isInbox = pathname.startsWith("/inbox");
  const isWork =
    pathname.startsWith("/projects/") ||
    pathname.startsWith("/sessions/") ||
    pathname.startsWith("/search") ||
    pathname.startsWith("/health-studio");
  const isBots = pathname.startsWith("/bots");
  const isSettings =
    pathname.startsWith("/settings") ||
    pathname.startsWith("/agents") ||
    pathname.startsWith("/channels") ||
    pathname.startsWith("/reports") ||
    pathname.startsWith("/incidents");

  const tabClass =
    "flex flex-col items-center justify-center gap-[3px] whitespace-nowrap transition-colors focus-visible:outline-2 focus-visible:outline-[var(--ring)] focus-visible:outline-offset-[-2px]";

  return (
    <nav
      aria-label={t("nav.navigation")}
      data-testid="mobile-bottom-nav"
      className="shrink-0 md:hidden"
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
          <ShieldCheck className="size-5 shrink-0" />
          <span>{t("nav.inbox")}</span>
        </Link>
        {firstProject ? (
          <Link
            to="/projects/$projectId"
            params={{ projectId: firstProject.id }}
            data-testid="mobile-tab-work"
            data-active={isWork ? "true" : "false"}
            aria-current={isWork ? "page" : undefined}
            className={tabClass}
          >
            <FolderKanban className="size-5 shrink-0" />
            <span>{workLabel}</span>
          </Link>
        ) : (
          <Link
            to="/search"
            data-testid="mobile-tab-work"
            data-active={isWork ? "true" : "false"}
            aria-current={isWork ? "page" : undefined}
            className={tabClass}
          >
            <FolderKanban className="size-5 shrink-0" />
            <span>{workLabel}</span>
          </Link>
        )}
        <Link
          to="/bots"
          data-testid="mobile-tab-bots"
          data-active={isBots ? "true" : "false"}
          aria-current={isBots ? "page" : undefined}
          className={tabClass}
        >
          <MessageSquare className="size-5 shrink-0" />
          <span>{t("nav.bots")}</span>
        </Link>
        <Link
          to="/settings/$section"
          params={{ section: "general" }}
          data-testid="mobile-tab-settings"
          data-active={isSettings ? "true" : "false"}
          aria-current={isSettings ? "page" : undefined}
          className={tabClass}
        >
          <Settings className="size-5 shrink-0" />
          <span>{t("footer.settings")}</span>
        </Link>
      </div>
    </nav>
  );
}
