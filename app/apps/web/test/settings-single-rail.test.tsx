import type { Settings, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
  useRouter,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Toaster, toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GeneralSettings } from "@/components/settings/sections-core";
import { NotificationSettings } from "@/components/settings/sections-media";
import { useSettings } from "@/components/settings/settings-ui";
import { NotificationsRow } from "@/components/setup/notifications-row";
import { AppShell } from "@/components/shell/app-shell";
import { LiveEffects } from "@/components/shell/live-effects";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { t } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import { SettingsPage } from "@/routes/settings";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

function mockDesktopViewport(width = 1280) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        matches:
          (query.includes("720px") && width <= 720) ||
          (query.includes("767.98px") && width < 768) ||
          (query.includes("1023.98px") && width < 1024) ||
          (query.includes("1279.98px") && width < 1280),
        media: query,
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as unknown as MediaQueryList,
  );
}

async function renderSettingsInShell(initialEntries: string[]) {
  const client = createMockClient();
  await client.updateSettings({ appearance: { language: "ko" } });
  const root = createRootRoute({ component: AppShell });
  const inboxRoute = createRoute({
    getParentRoute: () => root,
    path: "/inbox",
    component: () => <div data-testid="workspace-surface">Inbox</div>,
  });
  const homeRoute = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => <div data-testid="workspace-surface">Home</div>,
  });
  const settingsRoute = createRoute({
    getParentRoute: () => root,
    path: "/settings/$section",
    component: function SettingsRoute() {
      const { section } = settingsRoute.useParams();
      return <SettingsPage section={section} />;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([homeRoute, inboxRoute, settingsRoute]),
    history: createMemoryHistory({
      initialEntries,
      initialIndex: initialEntries.length - 1,
    }),
  });
  const view = render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { ...view, router };
}

describe("Canonical single-sidebar Settings shell (#1042)", () => {
  beforeEach(() => {
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.getState().setNavOpen(false);
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("renders a centered desktop overlay dialog with single <nav>, canonical H1, search filter, and closes via button, scrim, or Escape with focus restored", async () => {
    mockDesktopViewport(1280);
    const { container } = await renderSettingsInShell(["/inbox", "/settings/about"]);

    const shell = await screen.findByTestId("settings-shell");
    expect(shell.getAttribute("role")).toBe("dialog");
    expect(shell.getAttribute("aria-modal")).toBe("true");
    expect(shell.getAttribute("data-mode")).toBe("overlay");
    expect(screen.getByTestId("settings-scrim")).toBeTruthy();

    const rail = await screen.findByTestId("settings-rail");
    expect(rail.tagName).toBe("NAV");
    expect(container.querySelectorAll("aside")).toHaveLength(1);
    expect(rail.contains(container.querySelector("aside"))).toBe(false);
    expect(container.querySelector("aside")?.closest("[inert]")).not.toBeNull();
    expect(rail.querySelectorAll('input[type="search"]')).toHaveLength(1);
    expect(rail.querySelector(".set-footer, [data-testid=sidebar-search-btn]")).toBeNull();
    expect(
      container.querySelector('[data-e810-shell="true"]')?.getAttribute("data-shell-chrome"),
    ).toBe("route-footer");
    expect(screen.queryByTestId("ambient-bar")).toBeNull();
    expect(screen.queryByTestId("ambient-footer")).toBeNull();
    expect(screen.getAllByTestId("settings-section-heading")).toHaveLength(1);
    expect(screen.getByTestId("settings-section-heading").textContent).toBe("정보");
    expect(screen.getByTestId("settings-exit-btn").getAttribute("aria-label")).toBe("설정 닫기");

    const usage = within(rail).getByTestId("settings-nav-usage");
    expect(usage.getAttribute("href")).toBe("/settings/usage");
    expect(usage.getAttribute("data-section")).toBe("usage");
    const connections = within(rail).getByTestId("settings-nav-connections");
    expect(connections.getAttribute("href")).toBe("/settings/connections");
    expect(connections.getAttribute("data-section")).toBe("connections");
    expect(rail.querySelectorAll("a[data-section][data-testid]")).toHaveLength(2);
    const search = screen.getByTestId("settings-search-input") as HTMLInputElement;
    fireEvent.change(search, { target: { value: "단축키" } });
    expect(within(rail).getByText("단축키")).toBeTruthy();
    expect(within(rail).queryByText("네트워크 접근")).toBeNull();

    fireEvent.change(search, { target: { value: "존재하지않는검색어xyz" } });
    expect(screen.getByTestId("settings-search-empty").textContent).toContain(
      "맞는 설정을 찾지 못했습니다.",
    );

    fireEvent.change(search, { target: { value: "" } });
    fireEvent.click(within(rail).getByText("화면과 언어"));
    await waitFor(() =>
      expect(screen.getByTestId("settings-section-heading").textContent).toBe("화면과 언어"),
    );
    fireEvent.click(within(rail).getByText("모델 · 계정"));
    await waitFor(() =>
      expect(screen.getByTestId("settings-section-heading").textContent).toBe("모델 · 계정"),
    );
    fireEvent.click(within(rail).getByText("권한 · 프로젝트"));
    await waitFor(() =>
      expect(screen.getByTestId("settings-section-heading").textContent).toBe("권한 · 프로젝트"),
    );
    fireEvent.click(within(rail).getByTestId("settings-nav-usage"));
    await waitFor(() => expect(screen.getByTestId("settings-usage")).toBeTruthy());
    expect(screen.queryByText("예산 및 알림")).toBeNull();
    expect(screen.queryByText("구독 사용량")).toBeNull();

    fireEvent.click(screen.getByTestId("settings-exit-btn"));
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
    expect(screen.queryByTestId("ambient-bar")).toBeNull();
    expect(screen.queryByTestId("ambient-footer")).toBeNull();
  });

  it("closes desktop overlay on scrim click and Escape, and steps back from compact detail to list on Escape", async () => {
    mockDesktopViewport(1280);
    const first = await renderSettingsInShell(["/inbox", "/settings/general"]);
    fireEvent.click(await screen.findByTestId("settings-scrim"));
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
    first.unmount();

    const second = await renderSettingsInShell(["/inbox", "/settings/general"]);
    await screen.findByTestId("settings-shell");
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
    second.unmount();

    mockDesktopViewport(360);
    await renderSettingsInShell(["/inbox", "/settings/general"]);
    const compactShell = await screen.findByTestId("settings-shell");
    expect(compactShell.getAttribute("data-mode")).toBe("fullscreen");
    expect(screen.queryByTestId("settings-scrim")).toBeNull();
    expect(compactShell.hasAttribute("data-index-open")).toBe(false);

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(compactShell.getAttribute("data-index-open")).toBe("true"));
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
  });

  it("restores focus to the element that opened settings after closing", async () => {
    mockDesktopViewport(1280);
    const client = createMockClient();
    await client.updateSettings({ appearance: { language: "ko" } });
    const root = createRootRoute({ component: AppShell });
    const inboxRoute = createRoute({
      getParentRoute: () => root,
      path: "/inbox",
      component: function InboxWithSettingsLink() {
        const router = useRouter();
        return (
          <button
            type="button"
            data-testid="opener-btn"
            onClick={() => void router.navigate({ to: "/settings/general" })}
          >
            Open settings
          </button>
        );
      },
    });
    const settingsIndexRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings",
      component: () => <SettingsPage section="" isIndexRoute />,
    });
    const settingsRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings/$section",
      component: function SettingsRoute() {
        const { section } = settingsRoute.useParams();
        return <SettingsPage section={section} />;
      },
    });
    const router = createRouter({
      routeTree: root.addChildren([inboxRoute, settingsIndexRoute, settingsRoute]),
      history: createMemoryHistory({ initialEntries: ["/inbox"], initialIndex: 0 }),
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const opener = await screen.findByTestId("opener-btn");
    opener.focus();
    fireEvent.click(opener);
    await screen.findByTestId("settings-shell");

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      const nextOpener = screen.getByTestId("opener-btn");
      expect(document.activeElement).toBe(nextOpener);
    });
  });

  it("restores focus when opening settings by clicking an SVG icon child", async () => {
    mockDesktopViewport(1280);
    const client = createMockClient();
    await client.updateSettings({ appearance: { language: "ko" } });
    const root = createRootRoute({ component: AppShell });
    const inboxRoute = createRoute({
      getParentRoute: () => root,
      path: "/inbox",
      component: function InboxWithSvgOpener() {
        const router = useRouter();
        return (
          <button
            type="button"
            data-testid="svg-opener-btn"
            onClick={() => void router.navigate({ to: "/settings/general" })}
          >
            <svg aria-hidden="true" data-testid="svg-opener-icon" viewBox="0 0 16 16">
              <path d="M2 2h12v12H2z" />
            </svg>
          </button>
        );
      },
    });
    const settingsIndexRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings",
      component: () => <SettingsPage section="" isIndexRoute />,
    });
    const settingsRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings/$section",
      component: function SettingsRoute() {
        const { section } = settingsRoute.useParams();
        return <SettingsPage section={section} />;
      },
    });
    const router = createRouter({
      routeTree: root.addChildren([inboxRoute, settingsIndexRoute, settingsRoute]),
      history: createMemoryHistory({ initialEntries: ["/inbox"], initialIndex: 0 }),
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const icon = await screen.findByTestId("svg-opener-icon");
    fireEvent.pointerDown(icon);
    fireEvent.click(icon);
    await screen.findByTestId("settings-shell");

    fireEvent.click(screen.getByTestId("settings-exit-btn"));
    await waitFor(() => {
      const nextOpener = screen.getByTestId("svg-opener-btn");
      expect(document.activeElement).toBe(nextOpener);
    });
  });

  it("renders app and CLI update sections separately inside updates settings and closes in one step", async () => {
    mockDesktopViewport(1280);
    await renderSettingsInShell(["/inbox", "/settings/updates"]);

    expect(await screen.findByTestId("web-update-section")).toBeTruthy();
    expect(screen.getByTestId("provider-cli-updates-panel")).toBeTruthy();

    fireEvent.click(screen.getByTestId("settings-exit-btn"));
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
  });

  it("keeps settings-overlay sheet guard ownership after mobile drawer unmounts", async () => {
    mockDesktopViewport(360);
    const client = createMockClient();
    await client.updateSettings({ appearance: { language: "ko" } });
    act(() => {
      useUiStore.getState().setNavOpen(true);
    });
    const root = createRootRoute({ component: AppShell });
    const inboxRoute = createRoute({
      getParentRoute: () => root,
      path: "/inbox",
      component: () => <div data-testid="workspace-surface">Inbox</div>,
    });
    const settingsIndexRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings",
      component: () => <SettingsPage section="" isIndexRoute />,
    });
    const settingsRoute = createRoute({
      getParentRoute: () => root,
      path: "/settings/$section",
      component: function SettingsRoute() {
        const { section } = settingsRoute.useParams();
        return <SettingsPage section={section} />;
      },
    });
    const router = createRouter({
      routeTree: root.addChildren([inboxRoute, settingsIndexRoute, settingsRoute]),
      history: createMemoryHistory({ initialEntries: ["/inbox"], initialIndex: 0 }),
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByTestId("workspace-surface");
    act(() => {
      useUiStore.getState().setNavOpen(true);
    });
    const drawer = await screen.findByTestId("mobile-nav");
    const settingsLink = within(drawer).getByRole("link", { name: "설정" });
    fireEvent.click(settingsLink);
    await screen.findByTestId("settings-shell");

    await waitFor(() => {
      expect(screen.queryByTestId("mobile-nav")).toBeNull();
    });
    expect(screen.getByTestId("settings-shell").getAttribute("data-mode")).toBe("fullscreen");
    act(() => {
      useUiStore.getState().setUsageOverlayOpen(true);
    });
    await waitFor(() => {
      expect(screen.queryByTestId("usage-overlay")).toBeNull();
    });
  });

  it("keeps backup in the system group", async () => {
    mockDesktopViewport(1280);
    await renderSettingsInShell(["/inbox", "/settings/backup"]);

    expect(await screen.findByTestId("settings-bot-backups")).toBeTruthy();
    expect(screen.getByTestId("settings-section-heading").textContent).toBe("백업");
  });

  it("exits /settings/* directly after multiple mobile section switches", async () => {
    mockDesktopViewport(360);
    await renderSettingsInShell(["/inbox", "/settings/general"]);

    const picker = await screen.findByTestId("settings-section-picker");
    expect(picker.querySelector('[aria-current="page"]')?.getAttribute("data-section")).toBe(
      "general",
    );
    expect(screen.getByTestId("settings-mobile-back-btn")).toBeTruthy();
    expect(screen.getByTestId("settings-section-heading").textContent).toBe("화면과 언어");

    fireEvent.click(screen.getByTestId("settings-mobile-back-btn"));
    fireEvent.click(within(picker).getByRole("link", { name: /모델 · 계정/ }));
    await waitFor(() =>
      expect(screen.getByTestId("settings-section-heading").textContent).toBe("모델 · 계정"),
    );
    fireEvent.click(screen.getByTestId("settings-mobile-back-btn"));
    fireEvent.click(within(picker).getByRole("link", { name: /기기 · 업데이트/ }));
    await waitFor(() =>
      expect(screen.getByTestId("settings-section-heading").textContent).toBe("기기 · 업데이트"),
    );

    fireEvent.click(screen.getByTestId("settings-mobile-back-btn"));
    fireEvent.click(screen.getByTestId("settings-exit-btn"));
    await waitFor(() => expect(screen.getByTestId("workspace-surface")).toBeTruthy());
  });

  it("unifies updates and network under Device & updates while preserving /settings/network deep links without scrolling outer containers", async () => {
    mockDesktopViewport(1280);
    const scrollIntoViewSpy = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      writable: true,
      value: scrollIntoViewSpy,
    });

    const first = await renderSettingsInShell(["/", "/settings/updates"]);
    const rail = await screen.findByTestId("settings-rail");
    expect(screen.getByTestId("settings-section-heading").textContent).toBe("기기 · 업데이트");
    expect(screen.queryByTestId("settings-section-subtitle")).toBeNull();
    expect(screen.getByTestId("web-update-section")).toBeTruthy();
    expect(await screen.findByTestId("network-settings")).toBeTruthy();
    const updatesNav = rail.querySelector('[data-section="updates"]');
    expect(updatesNav?.getAttribute("aria-current")).toBe("page");
    expect(scrollIntoViewSpy).not.toHaveBeenCalled();
    first.unmount();

    await renderSettingsInShell(["/", "/settings/network"]);
    const deepRail = await screen.findByTestId("settings-rail");
    expect(screen.getByTestId("settings-section-heading").textContent).toBe("기기 · 업데이트");
    expect(screen.getByTestId("web-update-section")).toBeTruthy();
    expect(await screen.findByTestId("network-settings")).toBeTruthy();
    expect(deepRail.querySelector('[data-section="updates"]')?.getAttribute("aria-current")).toBe(
      "page",
    );
  });
});

describe("notification settings patch and permission persistence", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("sends only the toggled category key and persists browser:true only when permission is granted", async () => {
    const client = createMockClient();
    const updateSpy = vi.spyOn(client, "updateSettings");
    vi.spyOn(platform, "notificationPermission").mockReturnValue("default");
    const requestSpy = vi
      .spyOn(platform, "requestNotificationPermission")
      .mockResolvedValue("granted");

    const view = renderWithClient(<NotificationSettings />, client);
    const failureSwitch = await screen.findByRole("switch", {
      name: t("settings.notifications.catFailure"),
    });
    fireEvent.click(failureSwitch);
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith({ notifications: { categories: { failure: false } } }),
    );

    updateSpy.mockClear();
    fireEvent.click(screen.getByRole("button", { name: t("settings.notifications.allow") }));
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith({ notifications: { browser: true } }),
    );
    view.unmount();

    updateSpy.mockClear();
    requestSpy.mockResolvedValueOnce("denied");
    const setupDenied = renderWithClient(<NotificationsRow />, client);
    fireEvent.click(screen.getByRole("switch", { name: "Browser notifications" }));
    await waitFor(() => expect(screen.getByText("Blocked")).toBeTruthy());
    expect(updateSpy).not.toHaveBeenCalled();
    setupDenied.unmount();

    updateSpy.mockClear();
    requestSpy.mockResolvedValueOnce("granted");
    renderWithClient(<NotificationsRow />, client);
    fireEvent.click(screen.getByRole("switch", { name: "Browser notifications" }));
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith({ notifications: { browser: true } }),
    );
  });

  it("saves browser:true when Check again sees a previously blocked permission become granted", async () => {
    const client = createMockClient();
    const updateSpy = vi.spyOn(client, "updateSettings");
    const permSpy = vi.spyOn(platform, "notificationPermission").mockReturnValue("denied");

    renderWithClient(<NotificationsRow />, client);
    const checkBtn = await screen.findByRole("button", { name: "Check again" });
    permSpy.mockReturnValue("granted");
    fireEvent.click(checkBtn);
    await waitFor(() =>
      expect(updateSpy).toHaveBeenCalledWith({ notifications: { browser: true } }),
    );
    const toggle = await screen.findByRole("switch", { name: "Browser notifications" });
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(toggle);
    await waitFor(() =>
      expect(updateSpy).toHaveBeenLastCalledWith({ notifications: { browser: false } }),
    );
  });

  it("routes the test notification button through channel priority without overlap or server writes", async () => {
    const client = createMockClient();
    const updateSpy = vi.spyOn(client, "updateSettings");
    const notifySpy = vi.spyOn(platform, "notify").mockReturnValue(true);
    const focusSpy = vi.spyOn(platform, "isFocused").mockReturnValue(true);
    vi.spyOn(platform, "notificationPermission").mockReturnValue("granted");

    await client.updateSettings({ notifications: { toasts: true, browser: true } });
    updateSpy.mockClear();

    const view = renderWithClient(
      <>
        <Toaster />
        <NotificationSettings />
      </>,
      client,
    );
    await waitFor(() =>
      expect(
        view.queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.notifications.browser,
      ).toBe(true),
    );
    const testButtons = await screen.findAllByRole("button", {
      name: t("settings.notifications.test"),
    });
    const sendTestButton = testButtons[testButtons.length - 1];
    if (!sendTestButton) throw new Error("missing send test button");

    fireEvent.click(sendTestButton);
    await waitFor(() =>
      expect(document.querySelectorAll("[data-sonner-toast]").length).toBeGreaterThanOrEqual(1),
    );
    expect(notifySpy).not.toHaveBeenCalled();
    expect(updateSpy).not.toHaveBeenCalled();

    act(() => toast.dismiss());
    focusSpy.mockReturnValue(false);
    fireEvent.click(sendTestButton);
    expect(notifySpy).toHaveBeenCalledTimes(1);
    expect(updateSpy).not.toHaveBeenCalled();

    notifySpy.mockClear();
    await client.updateSettings({ notifications: { toasts: false, browser: false } });
    updateSpy.mockClear();
    view.unmount();

    const offView = renderWithClient(
      <>
        <Toaster />
        <NotificationSettings />
      </>,
      client,
    );
    await waitFor(() =>
      expect(
        offView.queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.notifications.toasts,
      ).toBe(false),
    );
    const offButtons = await screen.findAllByRole("button", {
      name: t("settings.notifications.test"),
    });
    const offSendButton = offButtons[offButtons.length - 1];
    if (!offSendButton) throw new Error("missing send test button");
    fireEvent.click(offSendButton);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(document.querySelectorAll("[data-sonner-toast]").length).toBe(0);
    expect(notifySpy).not.toHaveBeenCalled();
    expect(updateSpy).not.toHaveBeenCalled();
    offView.unmount();
    act(() => toast.dismiss());
  });
});

function SettingsProbe({
  onReady,
}: {
  onReady: (update: ReturnType<typeof useSettings>["update"]) => void;
}) {
  const { update } = useSettings();
  onReady(update);
  return null;
}

describe("useSettings mutation sequence", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("ignores a late settings response from an unmounted caller on the same QueryClient", async () => {
    const client = createMockClient();
    const baseSnap = await client.getSnapshot();
    const koSettings: Settings = {
      ...baseSnap.settings,
      appearance: { ...baseSnap.settings.appearance, language: "ko" },
    };
    const enSettings: Settings = {
      ...baseSnap.settings,
      appearance: { ...baseSnap.settings.appearance, language: "en" },
    };
    let currentSettings: Settings = baseSnap.settings;
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => ({
      ...baseSnap,
      settings: currentSettings,
    }));
    let releaseFirst: (value: Settings) => void = () => {};
    let callCount = 0;
    vi.spyOn(client, "updateSettings").mockImplementation((patch) => {
      callCount += 1;
      if (callCount === 1 && patch.appearance?.language === "ko") {
        return new Promise<Settings>((resolve) => {
          releaseFirst = resolve;
        });
      }
      currentSettings = enSettings;
      return Promise.resolve(enSettings);
    });

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    const setQueryDataSpy = vi.spyOn(queryClient, "setQueryData");
    queryClient.setQueryData<Snapshot>(snapshotKey, baseSnap);

    let firstUpdate: ReturnType<typeof useSettings>["update"] = () => {};
    const first = render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <SettingsProbe
            onReady={(fn) => {
              firstUpdate = fn;
            }}
          />
        </QueryClientProvider>
      </ClientProvider>,
    );
    act(() => {
      firstUpdate({ appearance: { language: "ko" } });
    });
    await waitFor(() => expect(callCount).toBe(1));
    first.unmount();

    let secondUpdate: ReturnType<typeof useSettings>["update"] = () => {};
    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <SettingsProbe
            onReady={(fn) => {
              secondUpdate = fn;
            }}
          />
        </QueryClientProvider>
      </ClientProvider>,
    );
    act(() => {
      secondUpdate({ appearance: { language: "en" } });
    });
    await waitFor(() => {
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.appearance.language).toBe(
        "en",
      );
    });

    setQueryDataSpy.mockClear();
    await act(async () => {
      releaseFirst(koSettings);
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.appearance.language).toBe(
      "en",
    );
    expect(
      setQueryDataSpy.mock.calls.some((args) => {
        if (JSON.stringify(args[0]) !== JSON.stringify(snapshotKey)) return false;
        const updater = args[1];
        if (typeof updater !== "function") return false;
        const next = (updater as (prev: unknown) => unknown)({
          ...baseSnap,
          settings: enSettings,
        }) as Snapshot | undefined;
        return next?.settings.appearance.language === "ko";
      }),
    ).toBe(false);
  });

  it("renders a single disconnect banner inside mobile settings rail when index is open", async () => {
    mockDesktopViewport(360);
    useUiStore.getState().setUsageOverlayOpen(false);
    useConnectionStore.setState({ disconnected: true, socket: "closed" });
    try {
      const client = createMockClient();
      const root = createRootRoute({ component: AppShell });
      const settingsIndexRoute = createRoute({
        getParentRoute: () => root,
        path: "/settings",
        component: () => <SettingsPage section="" isIndexRoute />,
      });
      const router = createRouter({
        routeTree: root.addChildren([settingsIndexRoute]),
        history: createMemoryHistory({ initialEntries: ["/settings"], initialIndex: 0 }),
      });
      render(
        <ClientProvider client={client}>
          <QueryClientProvider
            client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
          >
            <TooltipProvider>
              <RouterProvider router={router} />
            </TooltipProvider>
          </QueryClientProvider>
        </ClientProvider>,
      );
      const rail = await screen.findByTestId("settings-rail");
      expect(screen.getAllByTestId("host-disconnect-banner")).toHaveLength(1);
      expect(within(rail).getByTestId("host-disconnect-banner")).toBeTruthy();
    } finally {
      useConnectionStore.setState({ disconnected: false, socket: "open" });
    }
  });

  async function languageSettings(offline = false) {
    const client = createMockClient();
    const base = await client.getSnapshot();
    const settings = (language: "ko" | "en"): Settings => ({
      ...base.settings,
      appearance: { ...base.settings.appearance, language },
    });
    const ko = settings("ko");
    const en = settings("en");
    const snapshot = vi.spyOn(client, "getSnapshot").mockResolvedValue({ ...base, settings: ko });
    if (offline) snapshot.mockRejectedValue(new Error("offline"));
    const update = vi.spyOn(client, "updateSettings");
    const error = vi.spyOn(toast, "error").mockImplementation(() => "");
    useLocaleStore.getState().setLanguage("ko");
    const { queryClient } = renderWithClient(
      <>
        <LiveEffects />
        <GeneralSettings />
      </>,
      client,
      { withRouter: true },
    );
    const selector = await screen.findByTestId("language-selector");
    const english = within(selector).getByRole("button", { name: "English" });
    const korean = within(selector).getByRole("button", { name: "한국어" });
    await waitFor(() => expect(queryClient.isFetching({ queryKey: snapshotKey })).toBe(0));
    expect(korean.getAttribute("aria-pressed")).toBe("true");
    const settled = (count = 0) => waitFor(() => expect(queryClient.isMutating()).toBe(count));
    return { queryClient, base, ko, en, snapshot, update, error, english, korean, settled };
  }

  it("keeps a pending preview and a later successful save when older writes fail", async () => {
    const { queryClient, update, error, english, korean, en, ko, snapshot, base, settled } =
      await languageSettings();
    const first = Promise.withResolvers<Settings>();
    const second = Promise.withResolvers<Settings>();
    const last = Promise.withResolvers<Settings>();
    update
      .mockReturnValueOnce(first.promise)
      .mockReturnValueOnce(second.promise)
      .mockReturnValueOnce(last.promise);
    fireEvent.click(english);
    expect(document.documentElement.lang).toBe("en");
    fireEvent.click(korean);
    fireEvent.click(english);
    await waitFor(() => expect(update).toHaveBeenCalledTimes(3));
    await act(async () => first.reject(new ApiRequestError(409, "conflict", "late save")));
    await settled(2);
    expect(document.documentElement.lang).toBe("en");
    snapshot.mockResolvedValue({ ...base, settings: en });
    await act(async () => last.resolve(en));
    await settled(1);
    await act(async () => second.reject(new Error("older save")));
    await settled();
    expect(error).not.toHaveBeenCalled();
    expect(document.documentElement.lang).toBe("en");
    await act(async () => {
      queryClient.setQueryData<Snapshot>(snapshotKey, { ...base, settings: ko });
    });
    await waitFor(() => expect(document.documentElement.lang).toBe("ko"));
    snapshot.mockRejectedValue(new Error("offline"));
    update.mockRejectedValueOnce(new Error("offline"));
    fireEvent.click(english);
    await waitFor(() => expect(update).toHaveBeenCalledTimes(4));
    await settled();
    expect(document.documentElement.lang).toBe("ko");
  });

  it("uses the other window's language and keeps the last success if refresh fails", async () => {
    const { queryClient, base, en, ko, update, snapshot, error, english, korean, settled } =
      await languageSettings();
    const saving = Promise.withResolvers<Settings>();
    update.mockReturnValueOnce(saving.promise);
    fireEvent.click(english);
    await waitFor(() => expect(update).toHaveBeenCalledOnce());
    await act(async () => {
      snapshot.mockResolvedValue({ ...base, settings: en });
      queryClient.setQueryData<Snapshot>(snapshotKey, { ...base, settings: en });
      saving.reject(new ApiRequestError(409, "conflict", "saved in another window"));
    });
    await settled();
    expect(document.documentElement.lang).toBe("en");

    snapshot.mockRejectedValue(new Error("network down"));
    const retry = Promise.withResolvers<Settings>();
    update.mockResolvedValueOnce(ko).mockReturnValueOnce(retry.promise);
    fireEvent.click(korean);
    fireEvent.click(english);
    await waitFor(() => expect(update).toHaveBeenCalledTimes(3));
    await settled(1);
    await act(async () => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) => s && { ...s, projects: [] });
    });
    expect(document.documentElement.lang).toBe("en");
    await act(async () => retry.reject(new Error("network down")));
    await settled();
    expect(document.documentElement.lang).toBe("ko");
    expect(korean.getAttribute("aria-pressed")).toBe("true");
    expect(error).toHaveBeenLastCalledWith(t("settings.saveError"), expect.anything());
    expect(JSON.parse(localStorage.getItem("agentflow.locale") ?? "{}").state.language).toBe("ko");
  });

  it.each(["before", "after"])(
    "keeps a successful language when a failed save refreshes %s it",
    async (when) => {
      const { queryClient, base, ko, en, snapshot, update, english, korean, settled } =
        await languageSettings();
      const saving = Promise.withResolvers<Settings>();
      const stale = Promise.withResolvers<Snapshot>();
      snapshot
        .mockClear()
        .mockReturnValueOnce(stale.promise)
        .mockResolvedValue({ ...base, settings: en });
      update.mockReturnValueOnce(saving.promise).mockRejectedValueOnce(new Error("rejected"));
      fireEvent.click(english);
      fireEvent.click(korean);
      await waitFor(() => expect(update).toHaveBeenCalledTimes(2));
      await waitFor(() => expect(snapshot).toHaveBeenCalledOnce());
      if (when === "before") {
        await act(async () => stale.resolve({ ...base, settings: ko }));
        await settled(1);
      }
      expect(document.documentElement.lang).toBe("ko");
      await act(async () => saving.resolve(en));
      if (when === "after") {
        await waitFor(() => expect(document.documentElement.lang).toBe("en"));
        await act(async () => stale.resolve({ ...base, settings: ko }));
      }
      await settled();
      expect(document.documentElement.lang).toBe("en");
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.appearance.language).toBe(
        "en",
      );
    },
  );

  it("restores the local language if no server snapshot has arrived", async () => {
    const { update, english, settled } = await languageSettings(true);
    update.mockRejectedValueOnce(new Error("offline"));
    fireEvent.click(english);
    expect(document.documentElement.lang).toBe("en");
    await waitFor(() => expect(update).toHaveBeenCalledOnce());
    await settled();
    expect(document.documentElement.lang).toBe("ko");
  });
});

it("shows the continue-after-restart switch only when the server answers it, and saves a change", async () => {
  const row = "settings-continue-after-restart-row";
  const first = renderWithClient(<GeneralSettings />, createMockClient(), { withRouter: true });
  await screen.findAllByRole("switch");
  expect(screen.queryByTestId(row)).toBeNull();
  first.unmount();

  const client = createMockClient();
  await client.updateSettings({ sessions: { continueAfterRestart: true } });
  renderWithClient(<GeneralSettings />, client, { withRouter: true });
  const toggle = within(await screen.findByTestId(row)).getByRole("switch");
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  fireEvent.click(toggle);
  await waitFor(async () =>
    expect((await client.getSnapshot()).settings.sessions.continueAfterRestart).toBe(false),
  );
});
