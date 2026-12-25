import type { Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "@/components/shell/app-shell";
import { ThreadHeader } from "@/components/thread/thread-header";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useSession } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";

const TEST_SESSION = makeSession({
  id: "s-nara-header",
  projectId: "p-storefront",
  role: "agent",
  status: "idle",
  provider: "claude",
  model: "opus",
  purpose: "저장할 때 앱이 죽는 원인을 찾아 줘",
  workKey: "task:nara-header",
});

function mockViewportWidth(width: number) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation((query: string) => ({
    matches:
      (query.includes("767.98px") && width < 768) ||
      (query.includes("1023.98px") && width < 1024) ||
      (query.includes("1279.98px") && width < 1280),
    media: query,
    onchange: null,
    addListener: () => undefined,
    removeListener: () => undefined,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    dispatchEvent: () => false,
  }));
}

function makeClient(
  sessions: Session[] = [TEST_SESSION],
  overrides: Partial<ReturnType<typeof createMockClient>> = {},
) {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snapshot = await base.getSnapshot();
      return {
        ...snapshot,
        settings: {
          ...snapshot.settings,
          appearance: { ...snapshot.settings.appearance, language: "ko" as const },
          setup: { ...snapshot.settings.setup, completed: true },
        },
        sessions: [...snapshot.sessions, ...sessions],
      };
    },
    ...overrides,
  };
}

function renderShellAt(initialPath: string, client = makeClient()) {
  const root = createRootRoute({ component: AppShell });
  const sessionRoute = createRoute({
    getParentRoute: () => root,
    path: "/sessions/$sessionId",
    component: function SessionFixture() {
      const { sessionId } = sessionRoute.useParams();
      const found = useSession(sessionId);
      return found ? (
        <div className="flex min-h-0 flex-1 flex-col">
          <ThreadHeader session={found} running={false} />
          <div data-testid="test-transcript">읽던 대화 내용</div>
        </div>
      ) : null;
    },
  });
  const inboxRoute = createRoute({
    getParentRoute: () => root,
    path: "/inbox",
    component: () => <div data-testid="inbox-fixture">확인 목록</div>,
  });
  const router = createRouter({
    routeTree: root.addChildren([sessionRoute, inboxRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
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

describe("unified single-row Nara chat header and disconnect strip", () => {
  beforeEach(() => {
    mockViewportWidth(1280);
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useUiStore.setState({ paletteOpen: false, stopAllOpen: false, navOpen: false });
      useConnectionStore.setState({
        socket: "open",
        disconnected: false,
        disconnectedAt: null,
        lastHealthyAt: Date.now(),
      });
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("renders one header bar with one title on session routes and keeps moved actions inside the More menu", async () => {
    const { container } = renderShellAt(`/sessions/${TEST_SESSION.id}`);

    const headers = await waitFor(() => {
      const found = container.querySelectorAll('[data-testid="ambient-bar"]');
      expect(found).toHaveLength(1);
      return found;
    });
    const header = headers[0] as HTMLElement;
    expect(header.getAttribute("data-chat-header")).toBe("true");
    expect(screen.queryByTestId("ambient-route-title")).toBeNull();
    expect(within(header).getAllByText(TEST_SESSION.purpose)).toHaveLength(1);
    expect(within(header).getByTestId("project-title-menu")).toBeTruthy();

    const moreButton = within(header).getByTestId("ambient-actions");
    expect(moreButton.getAttribute("aria-label")).toBe("더보기");
    fireEvent.keyDown(moreButton, { key: "Enter" });

    expect(await screen.findByTestId("ambient-connection-menu")).toBeTruthy();
    expect(screen.getByTestId("thread-copy-json")).toBeTruthy();
    expect(screen.getByTestId("thread-download-json")).toBeTruthy();

    fireEvent.click(screen.getByTestId("ambient-palette-trigger"));
    expect(useUiStore.getState().paletteOpen).toBe(true);

    act(() => useUiStore.setState({ paletteOpen: false }));
    fireEvent.keyDown(moreButton, { key: "Enter" });
    fireEvent.click(await screen.findByTestId("ambient-estop-btn"));
    expect(await screen.findByTestId("ambient-estop-dialog")).toBeTruthy();
  });

  it("keeps AmbientTopBar intact on non-chat routes", async () => {
    renderShellAt("/inbox");

    await screen.findByTestId("inbox-fixture");
    const topBar = screen.getByTestId("ambient-bar");
    expect(topBar.getAttribute("data-chat-header")).toBeNull();
    expect(within(topBar).getByTestId("ambient-connection-menu")).toBeTruthy();
    expect(within(topBar).getByTestId("ambient-palette-trigger")).toBeTruthy();
    expect(within(topBar).getByTestId("ambient-actions")).toBeTruthy();
  });

  it("shows the disconnect strip immediately on socket close while preserving transcript, deduplicating retry, and reporting failure", async () => {
    let rejectProbe: (() => void) | null = null;
    const getHealth = vi.fn(
      () =>
        new Promise<never>((_, reject) => {
          rejectProbe = () => reject(new Error("offline"));
        }),
    );
    const client = makeClient([TEST_SESSION], { getHealth });
    renderShellAt(`/sessions/${TEST_SESSION.id}`, client);

    await screen.findByTestId("test-transcript");
    expect(screen.queryByTestId("host-disconnect-banner")).toBeNull();

    act(() => {
      useConnectionStore.getState().setSocket("closed");
    });

    const banner = await screen.findByTestId("host-disconnect-banner");
    expect(banner.textContent).toMatch(/연결 끊김 — \d{2}:\d{2}:\d{2} 기준/);
    expect(screen.getByTestId("test-transcript").textContent).toBe("읽던 대화 내용");

    const retry = screen.getByTestId("host-disconnect-retry") as HTMLButtonElement;
    fireEvent.click(retry);
    fireEvent.click(retry);
    expect(getHealth).toHaveBeenCalledTimes(1);
    expect(retry.disabled).toBe(true);

    await act(async () => {
      rejectProbe?.();
    });

    expect(await screen.findByTestId("host-disconnect-error")).toBeTruthy();
    expect(screen.getByTestId("test-transcript").textContent).toBe("읽던 대화 내용");
  });
});
