import { Link, useRouter, useRouterState } from "@tanstack/react-router";
import { ArrowLeft, Folder, Menu, MessageSquare, ShieldCheck } from "lucide-react";
import { type CSSProperties, useCallback, useEffect, useRef } from "react";
import { useNaraSheetGuard } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { TooltipDisabledProvider } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { useViewport, useVirtualViewport } from "@/lib/viewport";
import { useUiStore } from "@/stores/ui";
import type { MobileTabId } from "./shell-routes";
import { Sidebar } from "./sidebar/sidebar";
import { useConfirmCount } from "./sidebar/sidebar-bots";

export function MobileBackButton({
  className,
  fallbackTo = "/",
  fallbackParams,
  onBack,
  testId = "mobile-back-button",
}: {
  className?: string;
  fallbackTo?: string;
  fallbackParams?: Record<string, string>;
  onBack?: () => void;
  testId?: string;
}) {
  const { drawerNav } = useViewport();
  const router = useRouter({ warn: false });
  const { t } = useI18n();
  if (!drawerNav) return null;
  const handleClick = () => {
    if (onBack) {
      onBack();
      return;
    }
    if (router?.history.canGoBack()) {
      router.history.back();
      return;
    }
    void router?.navigate({
      to: fallbackTo as never,
      ...(fallbackParams ? { params: fallbackParams as never } : {}),
    });
  };
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      className={cn(
        "-ml-[var(--s2u)] size-[var(--sz-control-lg)] min-h-11 min-w-11 shrink-0 text-[var(--fg2)]",
        className,
      )}
      onClick={handleClick}
      aria-label={t("search.back")}
      title={t("search.back")}
      data-testid={testId}
    >
      <ArrowLeft className="size-5" aria-hidden="true" />
    </Button>
  );
}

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
      <Menu className="size-[var(--sz-icon-lg)]" aria-hidden="true" />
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
  const locationKey = useRouterState({
    select: (s) => `${s.location.pathname}\0${s.location.searchStr}`,
  });
  const virtualViewport = useVirtualViewport();
  const lastLocationRef = useRef(locationKey);
  const { t } = useI18n();
  const navSheetGuard = useNaraSheetGuard(open, "shell-mobile-nav");
  useEffect(() => {
    lastLocationRef.current = locationKey;
    setOpen(false);
  }, [locationKey, setOpen]);

  const bindDrawerRef = useCallback(
    (node: HTMLDivElement | null) => {
      const releaseGuard = navSheetGuard.bindRef(node);
      if (!node) return;
      const onClick = (event: MouseEvent) => {
        if (
          event.defaultPrevented ||
          event.button !== 0 ||
          event.metaKey ||
          event.ctrlKey ||
          event.shiftKey ||
          event.altKey
        ) {
          return;
        }
        const target = event.target;
        if (target instanceof Element && target.closest("a[href]")) {
          setOpen(false);
        }
      };
      node.addEventListener("click", onClick);
      return () => {
        node.removeEventListener("click", onClick);
        releaseGuard?.();
      };
    },
    [navSheetGuard.bindRef, setOpen],
  );

  return (
    <Sheet open={open && !navSheetGuard.blocked} onOpenChange={setOpen}>
      <SheetContent
        ref={bindDrawerRef}
        side="left"
        showCloseButton={false}
        data-e810-shell="true"
        data-keyboard-open={virtualViewport.keyboardOpen ? "true" : undefined}
        style={
          virtualViewport.keyboardOpen
            ? ({
                "--app-vvh": `${virtualViewport.visualViewportHeight}px`,
                "--app-vvt": `${virtualViewport.visualViewportOffsetTop}px`,
              } as CSSProperties)
            : undefined
        }
        className="gap-0 border-0 bg-[var(--bg)] p-0 backdrop-blur-none data-[side=left]:h-dvh data-[side=left]:max-h-dvh data-[side=left]:w-[min(calc(304px+env(safe-area-inset-left)),100vw)] data-[side=left]:border-r-0 data-[side=left]:sm:max-w-none"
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

export function MobileBottomNav({ activeTab }: { activeTab: MobileTabId | null }) {
  const { t } = useI18n();
  const confirmCount = useConfirmCount();

  const isInbox = activeTab === "inbox";
  const isProjects = activeTab === "projects";
  const isConversations = activeTab === "conversations";
  const inboxLabel = confirmCount > 0 ? `${t("nav.inbox")} ${confirmCount}` : t("nav.inbox");

  const tabClass =
    "outline-none transition-colors focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]";

  return (
    <nav
      aria-label={t("nav.navigation")}
      data-testid="mobile-bottom-nav"
      className="mobile-bottom-nav shrink-0"
    >
      <div data-testid="mobile-bottom-nav-pill">
        <Link
          to="/new"
          aria-label={t("project.tab.chat")}
          data-testid="mobile-tab-conversations"
          data-active={isConversations ? "true" : "false"}
          aria-current={isConversations ? "page" : undefined}
          className={tabClass}
        >
          <MessageSquare className="size-[var(--sz-icon-lg)] shrink-0" aria-hidden="true" />
          <span className="sr-only">{t("project.tab.chat")}</span>
        </Link>
        <Link
          to="/inbox"
          aria-label={inboxLabel}
          data-testid="mobile-tab-inbox"
          data-active={isInbox ? "true" : "false"}
          aria-current={isInbox ? "page" : undefined}
          className={tabClass}
        >
          <span className="relative inline-flex items-center justify-center">
            <ShieldCheck className="size-[var(--sz-icon-lg)] shrink-0" aria-hidden="true" />
            {confirmCount > 0 && (
              <span
                aria-hidden="true"
                data-testid="mobile-tab-inbox-count"
                className="mobile-tab-badge inline-flex items-center justify-center rounded-full bg-[var(--nara-select)] px-1 text-[length:var(--t-3xs)] leading-none font-semibold text-[var(--nara-select-ink)] tabular-nums"
              >
                {confirmCount}
              </span>
            )}
          </span>
          <span className="sr-only">{t("nav.inbox")}</span>
        </Link>
        <Link
          to="/projects"
          aria-label={t("nav.projects")}
          data-testid="mobile-tab-projects"
          data-active={isProjects ? "true" : "false"}
          aria-current={isProjects ? "page" : undefined}
          className={tabClass}
        >
          <Folder className="size-[var(--sz-icon-lg)] shrink-0" aria-hidden="true" />
          <span className="sr-only">{t("nav.projects")}</span>
        </Link>
      </div>
    </nav>
  );
}
