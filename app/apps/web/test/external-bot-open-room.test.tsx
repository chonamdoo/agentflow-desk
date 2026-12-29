import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ConnectionsHub } from "@/components/connections/connections-hub";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { createAppRouter } from "@/router";
import { ChannelsPage } from "@/routes/channels";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const CAPABILITIES = {
  channels: [],
  mcp: {
    scopeModes: ["all_allowed_bots", "selected_bots_only"],
    desktopOnlyInstall: true,
  },
  externalBots: {
    optInDefaultOff: false,
    pairingSupported: true,
    oneClickRevoke: true,
    fixedSecurityLocks: ["read_only", "no_tools", "no_host_access"],
    catalog: [{ id: "muse_ai", status: "available" }],
  },
};

function makeBot(botId: string, displayName: string, allowedRoomIds: string[]) {
  return {
    botId,
    displayName,
    role: "보조",
    avatar: "muse",
    color: "#3B82F6",
    providerId: "muse_ai",
    endpointUrl: null,
    allowedRoomIds,
    pairingEpoch: 1,
    status: "active",
    removed: false,
    statusCode: "ready",
    statusLabelKo: "연결됨",
    availability: { status: "ready" },
    retryAfterMs: null,
    resetsAtMs: null,
    createdAtMs: 1_700_000_000_000,
    updatedAtMs: 1_700_000_001_000,
    revokedAtMs: null,
    writeMode: "read_only",
    toolPolicy: "no_tools",
    hostAccess: "no_host_access",
    securityLocks: {
      readOnly: true,
      noTools: true,
      noHostAccess: true,
      writeMode: "read_only",
      toolPolicy: "no_tools",
      hostAccess: "no_host_access",
    },
  };
}

function makeClient() {
  const base = createMockClient();
  return {
    ...base,
    mcpMarketplace: {
      ...base.mcpMarketplace,
      catalog: vi.fn(async () => ({
        entries: [],
        source: "builtin" as const,
        currentHostKind: "local_mac" as const,
        remoteUpdatedAt: null,
      })),
      installs: vi.fn(async () => ({ installs: [] })),
    },
  };
}

function renderWithAppRouter(initialEntry: string, client = makeClient()) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const history = createMemoryHistory({ initialEntries: [initialEntry] });
  const router = createAppRouter(history);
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

function mockViewport() {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: 1280,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    () =>
      ({
        matches: false,
        media: "",
        onchange: null,
        addListener: () => {},
        removeListener: () => {},
        addEventListener: () => {},
        removeEventListener: () => {},
        dispatchEvent: () => false,
      }) as unknown as MediaQueryList,
  );
}

describe("external bot open room flow (#4301)", () => {
  beforeEach(() => {
    mockViewport();
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useConnectionStore.setState({
        socket: "open",
        auth: "ok",
        disconnected: false,
      });
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    act(() => {
      useConnectionStore.setState({
        socket: "connecting",
        auth: "unknown",
        disconnected: false,
      });
    });
  });

  it("redirects /channels to settings connections, lets user choose among multiple rooms, blocks forbidden room, opens accessible room and closes settings without sending any message", async () => {
    const requests: Array<{ method: string; url: string }> = [];
    const bot = makeBot("muse-multi", "뮤즈봇", ["room-secret", "room-design"]);

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = typeof input === "string" ? input : input.toString();
        const method = (init?.method ?? "GET").toUpperCase();
        requests.push({ method, url });
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(CAPABILITIES);
        }
        if (url.endsWith("/api/external-bots")) {
          return jsonResponse({ bots: [bot] });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        if (url.endsWith("/api/bots/rooms/room-secret")) {
          return jsonResponse({ error: { code: "forbidden", message: "Forbidden" } }, 403);
        }
        if (url.endsWith("/api/bots/rooms/room-design")) {
          return jsonResponse({
            roomId: "room-design",
            name: "디자인방",
            state: "IDLE",
            members: ["muse-multi"],
            messages: [],
          });
        }
        if (url.endsWith("/api/bots/rooms")) {
          return jsonResponse({
            rooms: [
              {
                roomId: "room-design",
                name: "디자인방",
                state: "IDLE",
                members: ["muse-multi"],
                activeChainStatus: "idle",
              },
            ],
          });
        }
        if (url.endsWith("/api/bots")) {
          return jsonResponse({ bots: [] });
        }
        if (url.endsWith("/api/bots/status")) {
          return jsonResponse({ estop: false, runDriverRunning: true, classBEnabled: false });
        }
        if (url.endsWith("/api/bots/approvals")) {
          return jsonResponse({ cards: [] });
        }
        if (url.endsWith("/api/bots/packs")) {
          return jsonResponse({ packs: [] });
        }
        if (url.endsWith("/api/bots/library")) {
          return jsonResponse({ entries: [] });
        }
        if (url.endsWith("/api/studios")) {
          return jsonResponse({ studios: [] });
        }
        if (url.endsWith("/api/af/state")) {
          return jsonResponse({ projects: [] });
        }
        return jsonResponse({});
      }),
    );

    const { router } = renderWithAppRouter("/channels");

    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/settings/connections");
      expect(router.state.location.search).toEqual({ tab: "channels" });
    });
    expect(await screen.findByTestId("settings-shell")).toBeTruthy();

    fireEvent.click(await screen.findByTestId("connections-tab-external-bots"));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/settings/connections");
      expect(router.state.location.search).toEqual({ tab: "external-bots" });
    });

    const secretOption = await screen.findByTestId("external-bot-room-option-room-secret");
    const designOption = screen.getByTestId("external-bot-room-option-room-design");
    expect(secretOption.getAttribute("aria-pressed")).toBe("true");
    expect(designOption.getAttribute("aria-pressed")).toBe("false");

    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    const errorEl = await screen.findByTestId("external-bot-open-room-error");
    expect(errorEl.textContent).toContain("권한");
    expect(router.state.location.pathname).toBe("/settings/connections");
    expect(screen.getByTestId("settings-shell")).toBeTruthy();

    fireEvent.click(designOption);
    expect(designOption.getAttribute("aria-pressed")).toBe("true");
    expect(screen.queryByTestId("external-bot-open-room-error")).toBeNull();

    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/bots");
      expect(router.state.location.search).toEqual({ room: "room-design" });
    });
    await waitFor(() => {
      expect(screen.queryByTestId("settings-shell")).toBeNull();
    });

    expect(requests.filter((r) => r.method !== "GET")).toEqual([]);
  });

  it("explains empty, missing, disconnected, and unauthorized states without navigating", async () => {
    const botEmpty = makeBot("muse-empty", "방 없는 봇", []);
    const botGone = makeBot("muse-gone", "삭제된 방 봇", ["room-gone"]);
    const onOpenExternalBotRoom = vi.fn();
    let failRoomWithNetwork = false;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(CAPABILITIES);
        }
        if (url.endsWith("/api/external-bots")) {
          return jsonResponse({ bots: [botEmpty, botGone] });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        if (url.endsWith("/api/bots/rooms/room-gone")) {
          if (failRoomWithNetwork) {
            throw new TypeError("Failed to fetch");
          }
          return jsonResponse({ error: { code: "room_not_found", message: "Not found" } }, 404);
        }
        return jsonResponse({});
      }),
    );

    renderWithClient(
      <ConnectionsHub initialTab="external-bots" onOpenExternalBotRoom={onOpenExternalBotRoom} />,
      makeClient(),
    );

    const openBtn = (await screen.findByTestId("external-bot-open-room-btn")) as HTMLButtonElement;
    expect(openBtn.disabled).toBe(true);
    expect(screen.getByTestId("external-bot-open-room-reason").textContent).toContain(
      "연결된 대화가 없어",
    );

    fireEvent.click(screen.getByTestId("external-bot-row-muse-gone"));
    expect((screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement).disabled).toBe(
      false,
    );
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    expect((await screen.findByTestId("external-bot-open-room-error")).textContent).toContain(
      "찾을 수 없어요",
    );
    expect(onOpenExternalBotRoom).not.toHaveBeenCalled();

    failRoomWithNetwork = true;
    fireEvent.click(screen.getByTestId("external-bot-open-room-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("external-bot-open-room-error").textContent).toContain(
        "서버 연결이 끊겨",
      );
    });
    expect(onOpenExternalBotRoom).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.setState({ disconnected: true });
    });
    expect((screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(screen.getByTestId("external-bot-open-room-reason").textContent).toContain(
      "서버 연결이 끊겨",
    );

    act(() => {
      useConnectionStore.setState({ disconnected: false, auth: "unauthorized" });
    });
    expect((screen.getByTestId("external-bot-open-room-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(screen.getByTestId("external-bot-open-room-reason").textContent).toContain(
      "다시 로그인",
    );
    expect(onOpenExternalBotRoom).not.toHaveBeenCalled();
  });

  it("wires open room navigation from ChannelsPage as well", async () => {
    const bot = makeBot("muse-one", "단일방 봇", ["room-solo"]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = typeof input === "string" ? input : input.toString();
        if (url.includes("/api/connections/capabilities")) {
          return jsonResponse(CAPABILITIES);
        }
        if (url.endsWith("/api/external-bots")) {
          return jsonResponse({ bots: [bot] });
        }
        if (url.includes("/api/connectors")) {
          return jsonResponse({
            connectors: [],
            mcpConnectors: [],
            oauthConfiguredProviders: [],
            gate: { blocked: false, code: null, hostMode: "normal", estop: false },
          });
        }
        if (url.includes("/api/channels/connectors")) {
          return jsonResponse({ connectors: [], recentEvents: [] });
        }
        if (url.endsWith("/api/bots/rooms/room-solo")) {
          return jsonResponse({ roomId: "room-solo", name: "솔로방" });
        }
        return jsonResponse({});
      }),
    );

    const root = createRootRoute();
    const channelsRoute = createRoute({
      getParentRoute: () => root,
      path: "/channels",
      component: () => <ChannelsPage />,
    });
    const botsRoute = createRoute({
      getParentRoute: () => root,
      path: "/bots",
      validateSearch: (s: Record<string, unknown>): { room?: string } =>
        typeof s.room === "string" ? { room: s.room } : {},
      component: () => <div data-testid="channels-opened-bots" />,
    });
    const router = createRouter({
      routeTree: root.addChildren([channelsRoute, botsRoute]),
      history: createMemoryHistory({ initialEntries: ["/channels"] }),
    });
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <ClientProvider client={makeClient()}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    fireEvent.click(await screen.findByTestId("connections-tab-external-bots"));
    fireEvent.click(await screen.findByTestId("external-bot-open-room-btn"));
    expect(await screen.findByTestId("channels-opened-bots")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/bots");
    expect(router.state.location.search).toEqual({ room: "room-solo" });
  });
});
