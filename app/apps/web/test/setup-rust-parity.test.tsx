import { Settings, type SetupStatus, type Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { providerAvailability } from "@/components/composer/model-picker/logic";
import { SetupChecklist } from "@/components/setup/checklist";
import { AppShell } from "@/components/shell/app-shell";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { setupKey, snapshotKey } from "@/lib/queries";
import {
  isNeutralSetupCheck,
  isSetupCompleted,
  parseClaudeSdkStatus,
  parseLoginCommandResponse,
  parseSetupCompleteResponse,
  parseSetupStatus,
} from "@/lib/setup-compat";
import { SetupPage } from "@/routes/setup";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeRustSetupStatus(overrides?: Partial<SetupStatus>): SetupStatus {
  return {
    checkedAt: "2026-12-01T11:15:00.000Z",
    setupCompleted: false,
    ready: true,
    warnings: [],
    checks: [
      {
        id: "claude",
        label: "Claude Code",
        state: "ok",
        installed: true,
        version: "2.1.4",
        executablePath: "/usr/local/bin/claude",
        loggedIn: true,
        authMethod: "cli",
        account: null,
        loginExpiresAt: null,
        message: "로그인됨",
        fix: null,
        durationMs: 42,
      },
      {
        id: "codex",
        label: "Codex",
        state: "ok",
        installed: true,
        version: "0.58.0",
        executablePath: "/usr/local/bin/codex",
        loggedIn: true,
        authMethod: "cli",
        account: null,
        loginExpiresAt: null,
        message: "로그인됨",
        fix: null,
        durationMs: 31,
      },
      {
        id: "agy",
        label: "Antigravity (agy)",
        state: "unknown",
        installed: true,
        version: null,
        executablePath: "/usr/local/bin/agy",
        loggedIn: null,
        authMethod: null,
        account: null,
        loginExpiresAt: null,
        message: "세션 시작 시 확인",
        fix: { kind: "login", command: "agy acp --login" },
        durationMs: 5,
      },
      {
        id: "gh",
        label: "GitHub CLI",
        state: "ok",
        installed: true,
        version: "2.70.0",
        executablePath: "/usr/local/bin/gh",
        loggedIn: true,
        authMethod: "cli",
        account: null,
        loginExpiresAt: null,
        message: "로그인됨",
        fix: null,
        durationMs: 18,
      },
      {
        id: "git",
        label: "git identity",
        state: "ok",
        installed: true,
        version: "2.48.0",
        executablePath: "/usr/bin/git",
        loggedIn: null,
        authMethod: null,
        account: null,
        loginExpiresAt: null,
        message: "구성됨",
        fix: null,
        durationMs: 8,
      },
      {
        id: "node",
        label: "Node.js",
        state: "ok",
        installed: true,
        version: "22.12.0",
        executablePath: "/usr/local/bin/node",
        loggedIn: null,
        authMethod: null,
        account: null,
        loginExpiresAt: null,
        message: "설치됨",
        fix: null,
        durationMs: 6,
      },
    ],
    ...overrides,
  };
}

function renderRoutedApp(client: CodeDenClient, initialPath: "/" | "/setup") {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const rootRoute = createRootRoute({ component: () => <Outlet /> });
  const shellRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: "shell",
    component: AppShell,
  });
  const homeRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/",
    component: () => <div data-testid="home-sentinel">Home</div>,
  });
  const setupRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/setup",
    component: SetupPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([shellRoute.addChildren([homeRoute]), setupRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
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

afterEach(() => {
  vi.restoreAllMocks();
  act(() => useLocaleStore.getState().setLanguage("en"));
});

describe("Rust setup API payload compatibility", () => {
  it("parses Rust /api/setup/status with RFC3339 offset timestamps and agy unknown state", async () => {
    const fetchMock = vi.fn().mockResolvedValue(
      new Response(
        JSON.stringify({
          checkedAt: "2026-12-01T20:15:00+09:00",
          setupCompleted: false,
          ready: true,
          warnings: [],
          checks: [
            {
              id: "agy",
              label: "Antigravity (agy)",
              state: "unknown",
              installed: true,
              version: null,
              executablePath: "/usr/local/bin/agy",
              loggedIn: null,
              authMethod: null,
              account: null,
              loginExpiresAt: null,
              message: "세션 시작 시 확인",
              fix: { kind: "login", command: "agy acp --login" },
              durationMs: 4,
            },
          ],
        }),
        { status: 200, headers: { "content-type": "application/json" } },
      ),
    );
    vi.stubGlobal("fetch", fetchMock);

    const client = createHttpClient("http://localhost:4747");
    const status = await client.getSetupStatus({ refresh: true });

    expect(fetchMock).toHaveBeenCalledWith(
      "http://localhost:4747/api/setup/status?refresh=1",
      expect.objectContaining({ method: "GET" }),
    );
    expect(status.ready).toBe(true);
    expect(status.setupCompleted).toBe(false);
    expect(status.checkedAt).toBe("2026-12-01T11:15:00.000Z");
    expect(status.checks[0]?.state).toBe("unknown");
    expect(isNeutralSetupCheck(status.checks[0])).toBe(true);
  });

  it("parses Rust /api/setup/login/:tool with and without args, /claude-sdk, and /complete", async () => {
    const withArgs = parseLoginCommandResponse({
      tool: "agy",
      command: "agy acp --login",
      args: ["acp", "--login"],
    });
    expect(withArgs).toEqual({
      tool: "agy",
      command: "agy acp --login",
      args: ["acp", "--login"],
    });

    const withoutArgs = parseLoginCommandResponse({
      tool: "codex",
      command: "codex login",
    });
    expect(withoutArgs).toEqual({
      tool: "codex",
      command: "codex login",
      args: ["login"],
    });

    const sdkReady = parseClaudeSdkStatus({ installed: true });
    expect(sdkReady.state).toBe("ready");
    expect(sdkReady.version).toBe("built-in");

    const completed = parseSetupCompleteResponse({
      setupCompleted: true,
      setup: { completed: true, completedAt: "2026-12-01T20:15:00+09:00" },
    });
    expect(completed.setupCompleted).toBe(true);
    expect(completed.setup.completed).toBe(true);
    expect(completed.setup.completedAt).toBe("2026-12-01T11:15:00.000Z");
  });

  it("normalizes flat setupCompleted and nested settings.setup.completed consistently", () => {
    const fromFlat = Settings.parse({ setupCompleted: true });
    expect(fromFlat.setup.completed).toBe(true);

    const fromNested = Settings.parse({
      setup: { completed: true, completedAt: "2026-12-01T20:15:00+09:00" },
    });
    expect(fromNested.setup.completed).toBe(true);
    expect(fromNested.setup.completedAt).toBe("2026-12-01T11:15:00.000Z");

    expect(isSetupCompleted({ setupCompleted: true })).toBe(true);
    expect(isSetupCompleted({ setup: { completed: true } })).toBe(true);
    expect(isSetupCompleted({ setup: { completed: false }, setupCompleted: true })).toBe(true);
    expect(isSetupCompleted({ setup: { completed: false }, setupCompleted: false })).toBe(false);
    expect(isSetupCompleted(undefined)).toBe(false);

    const parsedFallback = parseSetupStatus({
      setupCompleted: true,
      checks: [],
    });
    expect(parsedFallback.setupCompleted).toBe(true);
    expect(parsedFallback.ready).toBe(false);
  });
});

describe("agy neutral display and subscription CLI ordering", () => {
  it("renders agy unknown state with neutral badge without error or warning banners", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const client = createMockClient();
    const rustStatus = makeRustSetupStatus({
      checks: [...makeRustSetupStatus().checks].reverse(),
    });
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(rustStatus);
    vi.spyOn(client, "getClaudeSdkStatus").mockResolvedValue({
      state: "ready",
      version: "built-in",
      source: "workspace",
      location: null,
      progress: null,
      error: null,
    });

    renderWithClient(<SetupChecklist />, client);

    const mainList = await screen.findByTestId("setup-checklist");
    const agyRow = await waitFor(() => {
      const el = mainList.querySelector('[data-check="agy"]');
      if (!el) throw new Error("agy row not rendered");
      return el as HTMLElement;
    });

    expect(agyRow.getAttribute("data-state")).toBe("unknown");
    expect(agyRow.querySelector(".mk")?.getAttribute("data-r")).toBe("idle");
    const badge = within(agyRow).getByTestId("setup-neutral-badge");
    expect(badge.getAttribute("data-tone")).toBe("idle");
    expect(badge.textContent).toBe("세션 시작 시 확인");
    expect(agyRow.innerHTML).not.toContain("text-status-failed");

    expect(screen.queryByTestId("setup-no-providers-notice")).toBeNull();
    expect(screen.queryByTestId("setup-terminal-hint")).toBeNull();

    const orderedIds = Array.from(mainList.querySelectorAll(":scope > [data-check]"))
      .map((node) => node.getAttribute("data-check"))
      .filter((id) => id !== "claude-sdk");
    expect(orderedIds.slice(0, 3)).toEqual(["claude", "codex", "agy"]);

    expect(providerAvailability("agy", rustStatus.checks)).toEqual({
      ready: true,
      reason: null,
      detail: null,
      command: null,
    });
  });
});

describe("first-run redirect and setup completion transition", () => {
  it("redirects / to /setup when setup is incomplete and stays on / when flat setupCompleted is true", async () => {
    const incompleteClient = createMockClient();
    vi.spyOn(incompleteClient, "getSnapshot").mockImplementation(async () => {
      const snap = await createMockClient().getSnapshot();
      return {
        ...snap,
        settings: { ...snap.settings, setup: { completed: false, completedAt: null } },
      };
    });
    vi.spyOn(incompleteClient, "getSetupStatus").mockResolvedValue(makeRustSetupStatus());

    const redirected = renderRoutedApp(incompleteClient, "/");
    await waitFor(() => expect(redirected.router.state.location.pathname).toBe("/setup"));
    redirected.unmount();

    const flatCompletedClient = createMockClient();
    vi.spyOn(flatCompletedClient, "getSnapshot").mockImplementation(async () => {
      const snap = await createMockClient().getSnapshot();
      return {
        ...snap,
        settings: {
          ...snap.settings,
          setup: { completed: false, completedAt: null },
          setupCompleted: true,
        } as unknown as Snapshot["settings"],
      };
    });

    const stayed = renderRoutedApp(flatCompletedClient, "/");
    expect(await screen.findByTestId("home-sentinel")).toBeTruthy();
    expect(stayed.router.state.location.pathname).toBe("/");
    stayed.unmount();
  });

  it("allows continuing with agy installed (unknown state) and transitions cleanly on completion", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const client = createMockClient();
    const agyOnlyStatus = makeRustSetupStatus({
      ready: true,
      checks: [
        {
          id: "claude",
          label: "Claude Code",
          state: "missing",
          installed: false,
          version: null,
          executablePath: null,
          loggedIn: false,
          authMethod: null,
          account: null,
          loginExpiresAt: null,
          message: "설치되지 않음",
          fix: { kind: "install", command: "npm i -g @anthropic-ai/claude-code" },
          durationMs: 10,
        },
        {
          id: "codex",
          label: "Codex",
          state: "missing",
          installed: false,
          version: null,
          executablePath: null,
          loggedIn: false,
          authMethod: null,
          account: null,
          loginExpiresAt: null,
          message: "설치되지 않음",
          fix: { kind: "install", command: "npm i -g @openai/codex" },
          durationMs: 10,
        },
        {
          id: "agy",
          label: "Antigravity (agy)",
          state: "unknown",
          installed: true,
          version: null,
          executablePath: "/usr/local/bin/agy",
          loggedIn: null,
          authMethod: null,
          account: null,
          loginExpiresAt: null,
          message: "세션 시작 시 확인",
          fix: { kind: "login", command: "agy acp --login" },
          durationMs: 5,
        },
      ],
    });

    vi.spyOn(client, "getSetupStatus").mockResolvedValue(agyOnlyStatus);
    const completeSpy = vi.spyOn(client, "completeSetup").mockResolvedValue();
    const updateSettingsSpy = vi.spyOn(client, "updateSettings").mockImplementation(async (patch) =>
      Settings.parse({
        setup: {
          completed: patch.setup?.completed ?? true,
          completedAt: patch.setup?.completedAt ?? new Date().toISOString(),
        },
      }),
    );

    const { router, queryClient } = renderRoutedApp(client, "/setup");
    const continueBtn = await screen.findByRole("button", { name: /^계속/ });
    await waitFor(() => expect((continueBtn as HTMLButtonElement).disabled).toBe(false));

    const skipBtn = screen.getByRole("button", { name: "설정 건너뛰기" });
    fireEvent.click(skipBtn);

    await waitFor(() => expect(completeSpy).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(updateSettingsSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          setup: expect.objectContaining({ completed: true }),
        }),
      ),
    );
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
    expect(queryClient.getQueryData<SetupStatus>(setupKey)?.setupCompleted).toBe(true);
    const cachedSnap = queryClient.getQueryData<Snapshot>(snapshotKey);
    if (cachedSnap) {
      expect(cachedSnap.settings.setup.completed).toBe(true);
    }
  });
});
