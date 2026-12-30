import type { Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "@/components/shell/app-shell";
import { MobileNavButton, MobileNavDrawer } from "@/components/shell/mobile-nav";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { mockUsageApi } from "@/components/usage/mock-data";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

function setViewportSize(width: number, height: number, coarse = true) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", {
    configurable: true,
    writable: true,
    value: height,
  });
  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => {
    const matches = query.includes("pointer: coarse") ? coarse : false;
    return {
      matches,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    } as unknown as MediaQueryList;
  });
}

function renderRouterApp(initialEntries: string[], client: CodeDenClient, content?: ReactElement) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const rootRoute = createRootRoute({
    component: () => content ?? <AppShell />,
  });
  const newRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/new",
    component: () => (
      <div data-testid="new-page">
        <MobileNavButton />
      </div>
    ),
  });
  const inboxRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/inbox",
    component: () => (
      <div data-testid="inbox-page">
        <MobileNavButton />
      </div>
    ),
  });
  const botsRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/bots",
    component: () => (
      <div data-testid="bots-page">
        <MobileNavButton />
      </div>
    ),
  });
  const searchRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/search",
    component: () => <div data-testid="search-page" />,
  });
  const settingsRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/settings",
    component: () => <div data-testid="settings-page" />,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([newRoute, inboxRoute, botsRoute, searchRoute, settingsRoute]),
    history: createMemoryHistory({ initialEntries }),
  });
  const view = render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { ...view, router, queryClient };
}

async function createDrawerClient(): Promise<CodeDenClient> {
  const baseClient = createMockClient();
  const baseSnap = await baseClient.getSnapshot();
  const snapshot: Snapshot = {
    ...baseSnap,
    settings: {
      ...baseSnap.settings,
      appearance: { ...baseSnap.settings.appearance, language: "ko" },
      setup: { ...baseSnap.settings.setup, completedAt: "2026-12-01T00:00:00.000Z" },
    },
  };
  return {
    ...baseClient,
    getSnapshot: async () => snapshot,
    listConflicts: async () => [],
  };
}

beforeEach(() => {
  setViewportSize(390, 844, true);
  useLocaleStore.getState().setLanguage("ko");
  useUiStore.setState({
    navOpen: false,
    usageOverlayOpen: false,
    mobileSubpageOpen: false,
    shortcutsOpen: false,
  });
  useConnectionStore.setState({ disconnected: false, socket: "open" });
  vi.stubGlobal(
    "fetch",
    vi.fn(async () =>
      Response.json({
        approvals: [],
        bots: [
          {
            botId: "bot-alpha",
            displayName: "아주 긴 한글 이름을 가진 테스트 봇 하나",
            state: "active",
            avatarSeed: "bot-alpha",
          },
        ],
        rooms: [{ roomId: "room-1", name: "긴 한글 이름의 공동 작업 방", members: ["bot-alpha"] }],
        cards: [],
      }),
    ),
  );
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
  useUiStore.setState({
    navOpen: false,
    usageOverlayOpen: false,
    mobileSubpageOpen: false,
    shortcutsOpen: false,
  });
  useConnectionStore.setState({ disconnected: false, socket: "open" });
});

describe("mobile web drawer layout invariants (#4313)", () => {
  it("pins only header and settings, puts all other items in one scroll area, omits home and stop buttons, and preserves bot character assets", async () => {
    const client = await createDrawerClient();
    const onClose = vi.fn();
    renderRouterApp(
      ["/new"],
      client,
      <Sidebar width="100%" onClose={onClose} enableLiveBots={true} />,
    );

    const aside = await screen.findByTestId("app-sidebar");
    expect(aside.getAttribute("data-drawer")).toBe("true");

    const pinnedHeader = within(aside).getByTestId("sidebar-pinned-header");
    const pinnedFooter = within(aside).getByTestId("sidebar-pinned-footer");
    const scrollContainer = within(aside).getByTestId("sidebar-projects");

    expect(aside.children).toHaveLength(3);
    expect(aside.children[0]).toBe(pinnedHeader);
    expect(aside.children[1]?.contains(scrollContainer)).toBe(true);
    expect(aside.children[2]).toBe(pinnedFooter);

    expect(within(pinnedHeader).queryByTestId("sidebar-notifications-btn")).toBeNull();
    expect(within(pinnedHeader).getByTestId("mobile-nav-close")).toBeTruthy();
    expect(within(pinnedHeader).queryByTestId("sidebar-filter-toggle")).toBeNull();
    expect(within(pinnedHeader).queryByTestId("sidebar-tree-root")).toBeNull();
    expect(within(pinnedHeader).queryByTestId("sidebar-status-filter")).toBeNull();

    const footerLinks = within(pinnedFooter).getAllByRole("link");
    expect(footerLinks).toHaveLength(1);
    expect(footerLinks[0]?.getAttribute("href")).toBe("/settings");
    expect(within(pinnedFooter).getByTestId("sidebar-settings-link")).toBeTruthy();
    expect(within(pinnedFooter).queryByTestId("sidebar-search-btn")).toBeNull();
    expect(within(pinnedFooter).queryByTestId("sidebar-usage-btn")).toBeNull();
    expect(within(pinnedFooter).queryByTestId("sidebar-tools-btn")).toBeNull();
    expect(within(pinnedFooter).queryByTestId("statusbar-stop-trigger")).toBeNull();

    expect(within(scrollContainer).getByTestId("sidebar-tree-root")).toBeTruthy();
    expect(within(scrollContainer).getByTestId("sidebar-search-btn")).toBeTruthy();
    expect(within(scrollContainer).getByTestId("sidebar-usage-btn")).toBeTruthy();
    expect(within(scrollContainer).getByTestId("sidebar-tools-btn")).toBeTruthy();
    expect(within(scrollContainer).queryByTestId("sidebar-status-filter")).toBeNull();
    expect(within(scrollContainer).getByTestId("sidebar-bots-section")).toBeTruthy();
    expect(within(scrollContainer).getByTestId("sidebar-rooms-section")).toBeTruthy();

    const nestedTaskLists = scrollContainer.querySelectorAll(
      '[data-testid^="sidebar-project-tasks-"]',
    );
    for (const list of nestedTaskLists) {
      expect(list.className).not.toContain("max-h-45");
      expect(list.className).not.toContain("overflow-y-auto");
    }

    expect(within(aside).queryByTestId("statusbar-stop-trigger")).toBeNull();
    expect(aside.querySelector("[data-opens-stop-all]")).toBeNull();
    expect(within(aside).queryByRole("link", { name: /^(Home|홈)$/ })).toBeNull();
    expect(within(aside).getAllByRole("link", { name: /^(설정|Settings)$/ })).toHaveLength(1);
    expect(within(aside).getAllByTestId("sidebar-search-btn")).toHaveLength(1);

    await waitFor(() => {
      expect(
        within(scrollContainer)
          .getByTestId("sidebar-bots-section")
          .querySelector("[data-slot='bot-character'], svg"),
      ).not.toBeNull();
    });

    fireEvent.click(within(scrollContainer).getByTestId("sidebar-tools-btn"));
    const toolsPanel = await within(scrollContainer).findByTestId("sidebar-tools-panel");
    expect(
      within(toolsPanel).getByRole("link", { name: "내 봇과 그룹" }).getAttribute("href"),
    ).toBe("/bots");
    expect(within(toolsPanel).getByTestId("sidebar-tools-history")).toBeTruthy();
    expect(within(toolsPanel).getByTestId("sidebar-tools-status")).toBeTruthy();
    expect(within(toolsPanel).queryByRole("link", { name: /^(설정|Settings)$/ })).toBeNull();
    expect(within(toolsPanel).queryByRole("button", { name: /^(검색|Search)$/ })).toBeNull();
    expect(within(toolsPanel).queryByRole("button", { name: /^(사용량|Usage)$/ })).toBeNull();

    fireEvent.click(within(toolsPanel).getByRole("button", { name: /단축키|Shortcuts/ }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("keeps desktop sidebar brand height, bot truncation, status filter height, and nested project scroll unchanged", async () => {
    const client = await createDrawerClient();
    renderRouterApp(["/new"], client, <Sidebar width={260} enableLiveBots={true} />);

    const aside = await screen.findByTestId("app-sidebar");
    expect(aside.hasAttribute("data-drawer")).toBe(false);

    const headerBrand = within(aside).getByTestId("sidebar-pinned-header").firstElementChild;
    expect(headerBrand?.className).toContain("h-10");
    expect(headerBrand?.className).not.toContain("min-h-11");

    expect(within(aside).queryByTestId("sidebar-status-filter")).toBeNull();
    expect(within(aside).queryByTestId("statusbar-stop-trigger")).toBeNull();

    await waitFor(() => {
      const botLabel = within(aside).getByText("아주 긴 한글 이름을 가진 테스트 봇 하나");
      expect(botLabel.className).toContain("truncate");
      expect(botLabel.className).not.toContain("line-clamp-2");
    });

    const nestedTaskLists = aside.querySelectorAll('[data-testid^="sidebar-project-tasks-"]');
    expect(nestedTaskLists.length).toBeGreaterThan(0);
    for (const list of nestedTaskLists) {
      expect(list.className).toContain("max-h-45");
      expect(list.className).toContain("overflow-y-auto");
    }

    const filterBtn = within(aside).getByTestId("sidebar-project-filter-btn");
    fireEvent.click(filterBtn);
    const filterInput = await within(aside).findByTestId("sidebar-filter-input");
    expect(document.activeElement).toBe(filterInput);

    const emptyMouseDown = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    filterBtn.dispatchEvent(emptyMouseDown);
    expect(emptyMouseDown.defaultPrevented).toBe(true);
    fireEvent.click(filterBtn);
    expect(within(aside).queryByTestId("sidebar-filter-input")).toBeNull();

    fireEvent.click(filterBtn);
    const spaceInput = await within(aside).findByTestId("sidebar-filter-input");
    fireEvent.change(spaceInput, { target: { value: "   " } });
    const spaceMouseDown = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    filterBtn.dispatchEvent(spaceMouseDown);
    expect(spaceMouseDown.defaultPrevented).toBe(true);
    fireEvent.click(filterBtn);
    expect(within(aside).queryByTestId("sidebar-filter-input")).toBeNull();

    window.dispatchEvent(new CustomEvent("nara:open-sidebar-filter"));
    const reopenedInput = await within(aside).findByTestId("sidebar-filter-input");
    expect(document.activeElement).toBe(reopenedInput);
    fireEvent.keyDown(reopenedInput, { key: "Escape" });
    expect(within(aside).queryByTestId("sidebar-filter-input")).toBeNull();
  });

  it("hides drawer runner status when connection is lost and renders icon-only bottom tabs with accessible names", async () => {
    const client = await createDrawerClient();
    useConnectionStore.setState({ disconnected: true, socket: "closed" });
    renderRouterApp(
      ["/new"],
      client,
      <Sidebar width="100%" onClose={() => {}} enableLiveBots={false} />,
    );

    const aside = await screen.findByTestId("app-sidebar");
    fireEvent.click(within(aside).getByTestId("sidebar-tools-btn"));
    const toolsPanel = await within(aside).findByTestId("sidebar-tools-panel");
    expect(within(toolsPanel).queryByTestId("sidebar-tools-status")).toBeNull();
    cleanup();

    useConnectionStore.setState({ disconnected: false, socket: "open" });
    renderRouterApp(["/new"], client);
    const nav = await screen.findByTestId("mobile-bottom-nav");
    for (const label of ["대화", "확인", "프로젝트"]) {
      const link = within(nav).getByRole("link", {
        name: label === "확인" ? /^확인(\s+\d+)?$/ : label,
      });
      expect(link.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
      expect(link.querySelector("span.sr-only")?.textContent).toBe(label);
    }
  });

  it("shows usage connection notice for socket-closed reconnecting state when disconnect banner is hidden on phone", async () => {
    const client = await createDrawerClient();
    useConnectionStore.setState({ disconnected: false, socket: "closed" });
    renderRouterApp(["/new"], client);

    await screen.findByTestId("host-disconnect-banner");

    act(() => {
      useUiStore.getState().setUsageOverlayOpen(true);
    });

    await waitFor(() => {
      expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
      expect(screen.getByTestId("usage-connection-notice")).toBeTruthy();
      expect(screen.queryByTestId("usage-stale-banner")).toBeNull();
      expect((screen.getByTestId("usage-refresh-btn") as HTMLButtonElement).disabled).toBe(true);
    });
  });

  it("hides shell disconnect banner and shows single notice inside desktop usage overlay when offline or socket closes", async () => {
    setViewportSize(1440, 900, false);
    const client = await createDrawerClient();
    useConnectionStore.setState({ disconnected: true, socket: "closed" });
    renderRouterApp(["/new"], client);

    await screen.findByTestId("host-disconnect-banner");

    act(() => {
      useUiStore.getState().setUsageOverlayOpen(true);
    });

    await waitFor(() => {
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
      expect(screen.getByTestId("usage-overlay")).toBeTruthy();
      expect(screen.getByTestId("usage-connection-notice")).toBeTruthy();
      expect(screen.getByTestId("usage-connection-retry")).toBeTruthy();
      expect(screen.queryByTestId("usage-stale-banner")).toBeNull();
      expect((screen.getByTestId("usage-refresh-btn") as HTMLButtonElement).disabled).toBe(true);
    });
  });

  it("refetches failed usage report once on reconnect without firing while disconnected", async () => {
    setViewportSize(1440, 900, false);
    const realReport = mockUsageApi.report;
    let calls = 0;
    const reportSpy = vi.spyOn(mockUsageApi, "report").mockImplementation(async (q) => {
      calls += 1;
      if (calls === 1) throw new Error("transient_server_down");
      return realReport(q);
    });
    try {
      const client = await createDrawerClient();
      useConnectionStore.setState({ disconnected: false, socket: "open" });
      renderRouterApp(["/new"], client);
      await screen.findByTestId("new-page");

      act(() => {
        useUiStore.getState().setUsageOverlayOpen(true);
      });
      const overlay = await screen.findByTestId("usage-overlay");
      fireEvent.click(within(overlay).getByRole("tab", { name: "비용" }));

      expect(await within(overlay).findByText("사용 기록을 불러오지 못했어요.")).toBeTruthy();
      expect(calls).toBe(1);

      act(() => {
        useConnectionStore.setState({ disconnected: true, socket: "closed" });
      });
      await waitFor(() => {
        expect(screen.getByTestId("usage-connection-notice")).toBeTruthy();
        expect(within(overlay).queryByText("사용 기록을 불러오지 못했어요.")).toBeNull();
      });
      expect(calls).toBe(1);

      act(() => {
        useConnectionStore.setState({ disconnected: false, socket: "open" });
      });
      await waitFor(() => {
        expect(screen.queryByTestId("usage-connection-notice")).toBeNull();
        expect(within(overlay).queryByText("사용 기록을 불러오지 못했어요.")).toBeNull();
        expect(calls).toBe(2);
      });
    } finally {
      reportSpy.mockRestore();
    }
  });

  it("hides mobile bottom tabs and underlying disconnect banner when usage overlay is open on phone", async () => {
    const client = await createDrawerClient();
    useConnectionStore.setState({ disconnected: true, socket: "closed" });
    renderRouterApp(["/new"], client);

    await screen.findByTestId("new-page");
    expect(screen.getByTestId("mobile-bottom-nav")).toBeTruthy();
    expect(screen.getByTestId("host-disconnect-banner")).toBeTruthy();

    act(() => {
      useUiStore.getState().setUsageOverlayOpen(true);
    });

    await waitFor(() => {
      expect(screen.queryByTestId("mobile-bottom-nav")).toBeNull();
      expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();
      expect(screen.getByTestId("usage-overlay")).toBeTruthy();
    });
  });

  it("closes drawer on search-param navigation and reacts to visualViewport keyboard height", async () => {
    const listeners = new Map<string, Set<EventListener>>();
    const vv = {
      height: 844,
      offsetTop: 0,
      scale: 1,
      addEventListener: (name: string, fn: EventListener) => {
        const set = listeners.get(name) ?? new Set<EventListener>();
        set.add(fn);
        listeners.set(name, set);
      },
      removeEventListener: (name: string, fn: EventListener) => {
        listeners.get(name)?.delete(fn);
      },
    };
    Object.defineProperty(window, "visualViewport", {
      configurable: true,
      writable: true,
      value: vv,
    });

    const client = await createDrawerClient();
    const { router } = renderRouterApp(["/bots?room=room-a"], client, <MobileNavDrawer />);

    await waitFor(() => {
      expect(useUiStore.getState().navOpen).toBe(false);
    });
    act(() => {
      useUiStore.getState().setNavOpen(true);
    });

    const drawer = await screen.findByTestId("mobile-nav");
    expect(drawer.hasAttribute("data-keyboard-open")).toBe(false);

    act(() => {
      vv.height = 500;
      vv.offsetTop = 12;
      for (const fn of listeners.get("resize") ?? []) fn(new Event("resize"));
    });

    await waitFor(() => {
      expect(drawer.getAttribute("data-keyboard-open")).toBe("true");
      expect(drawer.style.getPropertyValue("--app-vvh")).toBe("500px");
      expect(drawer.style.getPropertyValue("--app-vvt")).toBe("12px");
    });

    await act(async () => {
      await router.navigate({ to: "/bots", search: { room: "room-b" } });
    });

    await waitFor(() => {
      expect(useUiStore.getState().navOpen).toBe(false);
    });
  });
});
