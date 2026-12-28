import { useRouter } from "@tanstack/react-router";
import { useCallback, useSyncExternalStore } from "react";
import type { MessageKey } from "@/lib/i18n";
import { useViewport } from "@/lib/viewport";

export type MobileTabId = "conversations" | "inbox" | "projects";

export type ShellBottomChrome = "desktop-footer" | "mobile-tabs" | "route-footer";

export interface ShellRouteSession {
  readonly title?: string | null;
  readonly purpose?: string | null;
}

export interface ShellRouteInfo {
  readonly titleKey: MessageKey;
  readonly customTitle: string | null;
  readonly showMobileBottomNav: boolean;
  readonly mobileTab: MobileTabId | null;
}

export interface ShellChromeState {
  readonly isPhone: boolean;
  readonly route: ShellRouteInfo;
  readonly bottomChrome: ShellBottomChrome;
}

function normalizePathname(pathname: string): string {
  if (!pathname) return "/";
  return pathname.length > 1 && pathname.endsWith("/") ? pathname.slice(0, -1) : pathname;
}

function hasRoomSearchParam(search: unknown): boolean {
  if (typeof search === "string") {
    const params = new URLSearchParams(search);
    return Boolean(params.get("room")?.trim());
  }
  if (search && typeof search === "object") {
    const room = (search as { room?: unknown }).room;
    return typeof room === "string" && room.trim().length > 0;
  }
  return false;
}

export function isAuditedCleanShellPath(pathname: string): boolean {
  const path = normalizePathname(pathname);
  return (
    path === "/" ||
    path === "/new" ||
    path === "/sessions" ||
    path.startsWith("/sessions/") ||
    path === "/inbox" ||
    path.startsWith("/inbox/") ||
    path === "/projects" ||
    path === "/search" ||
    path.startsWith("/search/") ||
    path === "/settings" ||
    path.startsWith("/settings/")
  );
}

export function resolveShellRoute(
  pathname: string,
  search?: unknown,
  session?: ShellRouteSession | null,
): ShellRouteInfo {
  const path = normalizePathname(pathname);

  if (path === "/inbox" || path.startsWith("/inbox/")) {
    return {
      titleKey: "nav.inbox",
      customTitle: null,
      showMobileBottomNav: true,
      mobileTab: "inbox",
    };
  }

  if (path === "/" || path === "/new" || path === "/sessions" || path.startsWith("/sessions/")) {
    const title = session?.title?.trim() || null;
    if (path === "/sessions" || path.startsWith("/sessions/")) {
      return {
        titleKey: "palette.groupSessions",
        customTitle: title,
        showMobileBottomNav: true,
        mobileTab: "conversations",
      };
    }
    return {
      titleKey: path === "/new" ? "nav.newChat" : "project.tab.chat",
      customTitle: null,
      showMobileBottomNav: true,
      mobileTab: "conversations",
    };
  }

  if (path === "/projects") {
    return {
      titleKey: "nav.projects",
      customTitle: null,
      showMobileBottomNav: true,
      mobileTab: "projects",
    };
  }

  if (path.startsWith("/projects/")) {
    return {
      titleKey: "nav.projects",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: "projects",
    };
  }

  if (path === "/bots") {
    const inGroupRoom = hasRoomSearchParam(search);
    return {
      titleKey: inGroupRoom ? "nav.groupRooms" : "project.tab.chat",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path.startsWith("/bots/")) {
    return {
      titleKey: "project.tab.chat",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/settings/updates" || path.startsWith("/settings/updates/")) {
    return {
      titleKey: "footer.settings",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/settings" || path.startsWith("/settings/")) {
    return {
      titleKey: "footer.settings",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/channels" || path.startsWith("/channels/")) {
    return {
      titleKey: "nav.channels",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (
    path === "/reports" ||
    path.startsWith("/reports/") ||
    path === "/usage" ||
    path.startsWith("/usage/")
  ) {
    return {
      titleKey: "nav.usage",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/incidents" || path.startsWith("/incidents/")) {
    return {
      titleKey: "nav.incidents",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/think" || path.startsWith("/think/")) {
    return {
      titleKey: "nav.think",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/agents" || path.startsWith("/agents/")) {
    return {
      titleKey: "palette.agentConfig",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/search" || path.startsWith("/search/")) {
    return {
      titleKey: "nav.search",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/studios" || path.startsWith("/studios/")) {
    return {
      titleKey: "nav.studios",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/health-studio" || path.startsWith("/health-studio/")) {
    return {
      titleKey: "nav.healthStudio",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  if (path === "/schedules" || path.startsWith("/schedules/")) {
    return {
      titleKey: "nav.schedules",
      customTitle: null,
      showMobileBottomNav: false,
      mobileTab: null,
    };
  }

  return {
    titleKey: "nav.projects",
    customTitle: null,
    showMobileBottomNav: false,
    mobileTab: null,
  };
}

export function resolveShellRouteTitle(
  route: Pick<ShellRouteInfo, "titleKey" | "customTitle">,
  t: (key: MessageKey) => string,
): string {
  return route.customTitle ?? t(route.titleKey);
}

export function resolveShellBottomChrome(
  mobileNavigation: boolean,
  route: Pick<ShellRouteInfo, "showMobileBottomNav">,
): ShellBottomChrome {
  if (!mobileNavigation) return "desktop-footer";
  return route.showMobileBottomNav ? "mobile-tabs" : "route-footer";
}

export function useShellRoute(session?: ShellRouteSession | null): ShellRouteInfo {
  const router = useRouter({ warn: false });
  const subscribe = useCallback(
    (onChange: () => void) => (router ? router.subscribe("onResolved", onChange) : () => {}),
    [router],
  );
  const locationKey = useSyncExternalStore(
    subscribe,
    () =>
      router
        ? `${router.state.location.pathname}\0${router.state.location.searchStr}`
        : typeof window !== "undefined"
          ? `${window.location.pathname}\0${window.location.search}`
          : "/\0",
    () => "/\0",
  );
  const sep = locationKey.indexOf("\0");
  const pathname = sep >= 0 ? locationKey.slice(0, sep) : "/";
  const searchStr = sep >= 0 ? locationKey.slice(sep + 1) : "";
  return resolveShellRoute(pathname, searchStr || router?.state.location.search, session);
}

export function useShellChromeMode(session?: ShellRouteSession | null): ShellChromeState {
  const viewport = useViewport();
  const route = useShellRoute(session);
  const bottomChrome = resolveShellBottomChrome(viewport.phone, route);
  return {
    isPhone: viewport.phone,
    route,
    bottomChrome,
  };
}
