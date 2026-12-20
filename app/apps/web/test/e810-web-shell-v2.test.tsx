import type { Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "@/components/shell/app-shell";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import {
  resolveShellBottomChrome,
  resolveShellRoute,
  resolveShellRouteTitle,
} from "@/components/shell/shell-routes";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { type MessageKey, translate } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

const koT = (key: MessageKey) => translate("ko", key);

function createMatchMediaController(initialWidth: number) {
  let width = initialWidth;
  const listeners = new Map<string, Set<() => void>>();

  const evaluate = (query: string) =>
    (query.includes("767.98px") && width < 768) ||
    (query.includes("1023.98px") && width < 1024) ||
    (query.includes("1279.98px") && width < 1280);

  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });

  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => {
    const bucket = listeners.get(query) ?? new Set<() => void>();
    listeners.set(query, bucket);
    return {
      get matches() {
        return evaluate(query);
      },
      media: query,
      onchange: null,
      addListener: (cb: () => void) => bucket.add(cb),
      removeListener: (cb: () => void) => bucket.delete(cb),
      addEventListener: (_event: string, cb: () => void) => bucket.add(cb),
      removeEventListener: (_event: string, cb: () => void) => bucket.delete(cb),
      dispatchEvent: () => false,
    } as unknown as MediaQueryList;
  });

  return {
    setWidth(nextWidth: number) {
      width = nextWidth;
      Object.defineProperty(window, "innerWidth", {
        configurable: true,
        writable: true,
        value: nextWidth,
      });
      for (const bucket of listeners.values()) {
        for (const cb of bucket) cb();
      }
      window.dispatchEvent(new Event("resize"));
    },
  };
}

function makeClientWithOptions({
  sessions = [],
  emptyProjects = false,
  setupCompleted,
}: {
  sessions?: Session[];
  emptyProjects?: boolean;
  setupCompleted?: boolean;
} = {}): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snapshot = await base.getSnapshot();
      return {
        ...snapshot,
        settings: {
          ...snapshot.settings,
          setup: {
            ...snapshot.settings.setup,
            completed: setupCompleted ?? snapshot.settings.setup.completed,
          },
        },
        projects: emptyProjects ? [] : snapshot.projects,
        sessions: [...snapshot.sessions, ...sessions],
      };
    },
  };
}

describe("shell route titles and bottom navigation", () => {
  it("resolves all 6 previously-missing route titles without falling back to home", () => {
    expect(resolveShellRouteTitle(resolveShellRoute("/channels"), koT)).toBe(koT("nav.channels"));
    expect(resolveShellRouteTitle(resolveShellRoute("/reports"), koT)).toBe(koT("nav.usage"));
    expect(resolveShellRouteTitle(resolveShellRoute("/incidents"), koT)).toBe(koT("nav.incidents"));
    expect(resolveShellRouteTitle(resolveShellRoute("/think"), koT)).toBe(koT("nav.think"));
    expect(resolveShellRouteTitle(resolveShellRoute("/agents"), koT)).toBe(
      koT("palette.agentConfig"),
    );

    expect(
      resolveShellRouteTitle(
        resolveShellRoute("/sessions/s-1", "", { title: "로그인 세션 분석", purpose: "auth" }),
        koT,
      ),
    ).toBe("로그인 세션 분석");
    expect(
      resolveShellRouteTitle(
        resolveShellRoute("/sessions/s-2", "", { title: null, purpose: "장애 원인 확인" }),
        koT,
      ),
    ).toBe("장애 원인 확인");
    expect(resolveShellRouteTitle(resolveShellRoute("/sessions/s-3", "", null), koT)).toBe(
      koT("palette.groupSessions"),
    );
  });

  it("maps top-level tab routes to showMobileBottomNav=true with exact mobileTab", () => {
    expect(resolveShellRoute("/")).toMatchObject({
      showMobileBottomNav: true,
      mobileTab: "home",
    });
    expect(resolveShellRoute("/inbox")).toMatchObject({
      showMobileBottomNav: true,
      mobileTab: "inbox",
    });
    for (const projectPath of [
      "/projects/p-1",
      "/projects/p-1/new",
      "/projects/p-1/pm",
      "/projects/p-1/automations",
      "/projects/p-1/automations/new",
      "/projects/p-1/automations/a-1",
      "/projects/p-1/vision",
      "/projects/p-1/factory/f-1",
    ]) {
      expect(resolveShellRoute(projectPath)).toMatchObject({
        showMobileBottomNav: true,
        mobileTab: "projects",
      });
    }
    expect(resolveShellRoute("/bots", "")).toMatchObject({
      showMobileBottomNav: true,
      mobileTab: "bots",
    });
    expect(resolveShellRoute("/bots", { create: true })).toMatchObject({
      showMobileBottomNav: true,
      mobileTab: "bots",
    });
  });

  it("labels conversations without changing the bots navigation tab", () => {
    expect(resolveShellRoute("/bots")).toMatchObject({
      titleKey: "project.tab.chat",
      mobileTab: "bots",
    });
    expect(resolveShellRoute("/bots/assistant").titleKey).toBe("project.tab.chat");
    expect(resolveShellRoute("/bots", { room: "room-1" }).titleKey).toBe("nav.groupRooms");
    expect(resolveShellRoute("/bots", "?room=room-1").titleKey).toBe("nav.groupRooms");
  });

  it("maps auxiliary routes to showMobileBottomNav=true with mobileTab=null", () => {
    for (const auxPath of [
      "/search",
      "/think",
      "/health-studio",
      "/reports",
      "/incidents",
      "/channels",
      "/agents",
      "/settings/general",
      "/settings/appearance",
    ]) {
      expect(resolveShellRoute(auxPath)).toMatchObject({
        showMobileBottomNav: true,
        mobileTab: null,
      });
    }
  });

  it("suppresses mobile bottom nav (0 tabs) on conversation, session, bot detail, room, and update routes", () => {
    for (const [path, search] of [
      ["/sessions/s-1", ""],
      ["/bots/bot-1", ""],
      ["/bots", "?room=room-1"],
      ["/bots", { room: "room-2" }],
      ["/settings/updates", ""],
    ] as const) {
      const route = resolveShellRoute(path, search);
      expect(route.showMobileBottomNav).toBe(false);
      expect(route.mobileTab).toBeNull();
      expect(resolveShellBottomChrome(true, route)).toBe("route-footer");
      expect(resolveShellBottomChrome(false, route)).toBe("desktop-footer");
    }
  });
});

let fixtureMountCount = 0;

function StatefulHomeFixture() {
  const [draft, setDraft] = useState("");
  const [composing, setComposing] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    fixtureMountCount += 1;
  }, []);

  return (
    <div>
      <MobileNavButton />
      <textarea
        ref={inputRef}
        data-testid="fixture-composer"
        data-composing={composing ? "true" : "false"}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        onCompositionStart={() => setComposing(true)}
        onCompositionEnd={() => setComposing(false)}
      />
    </div>
  );
}

describe("AppShell single chrome owner & zero-remount viewport transitions", () => {
  beforeEach(() => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setNavOpen(false);
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("preserves Outlet DOM instance, focus, draft, and Korean IME composition across 639/640/767/768px with zero simultaneous footer+bottom-nav", async () => {
    const media = createMatchMediaController(768);
    fixtureMountCount = 0;

    const root = createRootRoute({ component: AppShell });
    const homeRoute = createRoute({
      getParentRoute: () => root,
      path: "/",
      component: StatefulHomeFixture,
    });
    const router = createRouter({
      routeTree: root.addChildren([homeRoute]),
      history: createMemoryHistory({ initialEntries: ["/"] }),
    });

    const queries = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <ClientProvider client={makeClientWithOptions({ setupCompleted: true })}>
        <QueryClientProvider client={queries}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const textarea = (await screen.findByTestId("fixture-composer")) as HTMLTextAreaElement;
    expect(fixtureMountCount).toBe(1);
    expect(screen.getByTestId("ambient-bar")).toBeTruthy();
    expect(screen.getByTestId("ambient-footer")).toBeTruthy();
    expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();

    textarea.focus();
    fireEvent.compositionStart(textarea, { data: "ㅎ" });
    fireEvent.change(textarea, { target: { value: "한글 초안 작성중" } });
    expect(document.activeElement).toBe(textarea);
    expect(textarea.getAttribute("data-composing")).toBe("true");

    let refresh: Promise<void> | undefined;
    act(() => {
      refresh = queries.refetchQueries({ queryKey: snapshotKey });
    });
    expect(queries.isFetching({ queryKey: snapshotKey })).toBe(1);
    expect(screen.queryByTestId("initial-connection")).toBeNull();
    expect(screen.getByTestId("fixture-composer")).toBe(textarea);
    expect(document.activeElement).toBe(textarea);
    await act(async () => {
      await refresh;
    });
    expect(router.state.location.pathname).toBe("/");
    expect(screen.queryByTestId("initial-connection")).toBeNull();

    for (const width of [767, 640, 639, 640, 767, 768, 360]) {
      act(() => {
        media.setWidth(width);
      });

      const currentTextarea = screen.getByTestId("fixture-composer");
      expect(currentTextarea).toBe(textarea);
      expect(fixtureMountCount).toBe(1);
      expect(document.activeElement).toBe(textarea);
      expect((currentTextarea as HTMLTextAreaElement).value).toBe("한글 초안 작성중");
      expect(currentTextarea.getAttribute("data-composing")).toBe("true");

      const hasFooter = screen.queryByTestId("ambient-footer") !== null;
      const hasBottomNav = screen.queryByTestId("mobile-bottom-nav") !== null;
      expect(hasFooter && hasBottomNav).toBe(false);

      if (width < 768) {
        expect(hasFooter).toBe(false);
        expect(hasBottomNav).toBe(true);
        expect(screen.queryByTestId("ambient-bar")).toBeNull();
        expect(screen.getByTestId("mobile-tab-home").getAttribute("aria-current")).toBe("page");
        expect(screen.queryByTestId("mobile-tab-settings")).toBeNull();
      } else {
        expect(hasFooter).toBe(true);
        expect(hasBottomNav).toBe(false);
        expect(screen.getByTestId("ambient-bar")).toBeTruthy();
      }
    }

    fireEvent.compositionEnd(textarea, { data: "한글 초안 작성중" });
    expect(textarea.getAttribute("data-composing")).toBe("false");
  });

  it("renders 0 bottom tabs on phone conversation/session/update routes and 3 unselected tabs on search", async () => {
    createMatchMediaController(360);
    const session = makeSession({
      id: "s-route-title",
      projectId: "p-storefront",
      role: "agent",
      status: "idle",
      provider: "claude",
      model: "opus",
      title: "결제 회귀 확인",
      purpose: "Check billing regression",
      workKey: "billing-check",
      cwd: "/tmp/storefront",
      rootThreadId: "t-billing",
    });

    const root = createRootRoute({ component: AppShell });
    const routes = [
      createRoute({
        getParentRoute: () => root,
        path: "/sessions/$sessionId",
        component: () => <div>session</div>,
      }),
      createRoute({ getParentRoute: () => root, path: "/bots", component: () => <div>bots</div> }),
      createRoute({
        getParentRoute: () => root,
        path: "/bots/$botId",
        component: () => <div>bot</div>,
      }),
      createRoute({
        getParentRoute: () => root,
        path: "/settings/$section",
        component: () => <div>settings</div>,
      }),
      createRoute({
        getParentRoute: () => root,
        path: "/search",
        component: () => <div>search</div>,
      }),
    ];
    const history = createMemoryHistory({ initialEntries: ["/sessions/s-route-title"] });
    const router = createRouter({ routeTree: root.addChildren(routes), history });

    render(
      <ClientProvider client={makeClientWithOptions({ sessions: [session] })}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByText("session");
    expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();
    expect(screen.queryByTestId("ambient-footer")).toBeNull();

    await act(async () => {
      await router.navigate({ to: "/bots/$botId", params: { botId: "b-1" } });
    });
    expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();

    await act(async () => {
      await router.navigate({ to: "/bots", search: { room: "r-1" } as never });
    });
    expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();

    await act(async () => {
      await router.navigate({ to: "/settings/$section", params: { section: "updates" } });
    });
    expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();

    await act(async () => {
      await router.navigate({ to: "/search" });
    });
    const pill = await screen.findByTestId("mobile-bottom-nav-pill");
    expect(pill.children.length).toBe(3);
    expect(screen.queryByTestId("mobile-tab-bots")).toBeNull();
    for (const id of ["mobile-tab-home", "mobile-tab-inbox", "mobile-tab-projects"]) {
      expect(screen.getByTestId(id).getAttribute("aria-current")).toBeNull();
      expect(screen.getByTestId(id).getAttribute("data-active")).toBe("false");
    }
  });

  it("opens MobileNavDrawer with data-e810-shell=true and settings link when 0 projects exist", async () => {
    createMatchMediaController(360);
    const root = createRootRoute({ component: AppShell });
    const homeRoute = createRoute({
      getParentRoute: () => root,
      path: "/",
      component: () => <MobileNavButton />,
    });
    const router = createRouter({
      routeTree: root.addChildren([homeRoute]),
      history: createMemoryHistory({ initialEntries: ["/"] }),
    });

    render(
      <ClientProvider client={makeClientWithOptions({ emptyProjects: true })}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const projectsTab = await screen.findByTestId("mobile-tab-projects");
    expect(projectsTab.tagName).toBe("BUTTON");
    fireEvent.click(projectsTab);

    const drawer = await screen.findByTestId("mobile-nav");
    expect(drawer.getAttribute("data-e810-shell")).toBe("true");
    await waitFor(() => {
      expect(screen.getByTestId("sidebar-settings-link")).toBeTruthy();
    });
  });
});
