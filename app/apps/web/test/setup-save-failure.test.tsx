import type { SetupStatus, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { setupKey, snapshotKey } from "@/lib/queries";
import { SetupPage } from "@/routes/setup";

vi.mock("@/components/setup/add-project-dialog", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/components/setup/add-project-dialog")>()),
  ProjectSourcePicker: ({ onCreated }: { onCreated: (id: string) => void }) => (
    <button type="button" onClick={() => onCreated("proj-new")}>
      Create test project
    </button>
  ),
}));

const readyStatus: SetupStatus = {
  checkedAt: "2026-12-01T11:15:00.000Z",
  setupCompleted: false,
  ready: true,
  warnings: [],
  checks: [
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
      message: "Signed in",
      fix: null,
      durationMs: 31,
    },
  ],
};

function renderSetup(client: CodeDenClient) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const rootRoute = createRootRoute({ component: () => <Outlet /> });
  const homeRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => <div data-testid="home-sentinel" />,
  });
  const setupRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/setup",
    component: SetupPage,
  });
  const newSessionRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/projects/$projectId/new",
    component: () => <div data-testid="new-session-sentinel" />,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([homeRoute, setupRoute, newSessionRoute]),
    history: createMemoryHistory({ initialEntries: ["/setup"] }),
  });
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { router, queryClient };
}

async function enabledButton(name: RegExp | string): Promise<HTMLButtonElement> {
  const button = await screen.findByRole<HTMLButtonElement>("button", { name });
  await waitFor(() => expect(button.disabled).toBe(false));
  return button;
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("setup status failure", () => {
  it("says the tools were not checked and recovers with Re-check", async () => {
    const client = createMockClient();
    const statusSpy = vi
      .spyOn(client, "getSetupStatus")
      .mockRejectedValueOnce(new Error("status read failed"))
      .mockResolvedValue(readyStatus);
    renderSetup(client);

    const alert = await screen.findByTestId("setup-status-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("Couldn't check your tools");
    expect(document.body.textContent).not.toContain("status read failed");
    expect(screen.queryByText("Checking…")).toBeNull();
    expect(screen.getAllByText("Not checked").length).toBeGreaterThan(0);
    const next = screen.getByRole<HTMLButtonElement>("button", { name: "Continue" });
    expect(next.disabled).toBe(true);

    fireEvent.click(await enabledButton("Re-check"));

    await waitFor(() => expect(screen.queryByTestId("setup-status-error")).toBeNull());
    expect(statusSpy).toHaveBeenLastCalledWith({ refresh: true });
    await enabledButton("Continue");
    expect(screen.queryByText("Not checked")).toBeNull();
  });
});

describe("setup save failure", () => {
  it("retries with one POST and no settings PATCH after the server rejects the save", async () => {
    const requests: string[] = [];
    let rejectSave = true;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        requests.push(`${init?.method} ${new URL(url).pathname}`);
        return rejectSave
          ? Response.json(
              { error: { code: "internal_error", message: "EROFS /Users/someone/settings.json" } },
              { status: 500 },
            )
          : Response.json({
              setupCompleted: true,
              setup: { completed: true, completedAt: "2026-12-01T20:15:00+09:00" },
            });
      }),
    );
    const http = createHttpClient("http://localhost:4747");
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(readyStatus);
    vi.spyOn(client, "completeSetup").mockImplementation(http.completeSetup);
    vi.spyOn(client, "updateSettings").mockImplementation(http.updateSettings);
    const { router, queryClient } = renderSetup(client);
    await enabledButton("Continue");
    await waitFor(() => expect(queryClient.getQueryData<Snapshot>(snapshotKey)).toBeDefined());
    const before = queryClient.getQueryData<Snapshot>(snapshotKey)?.settings;
    expect(before?.setup.completed).toBe(false);

    fireEvent.click(await enabledButton("Skip setup"));

    const alert = await screen.findByTestId("setup-save-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("Setup wasn't saved");
    expect(document.body.textContent).not.toContain("EROFS");
    expect(router.state.location.pathname).toBe("/setup");
    expect(requests).toEqual(["POST /api/setup/complete"]);
    expect(queryClient.getQueryData<SetupStatus>(setupKey)?.setupCompleted).toBe(false);
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings).toEqual(before);

    requests.length = 0;
    rejectSave = false;
    fireEvent.click(await enabledButton("Save again"));

    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
    expect(requests).toEqual(["POST /api/setup/complete"]);
    expect(screen.queryByTestId("setup-save-error")).toBeNull();
    expect(queryClient.getQueryData<SetupStatus>(setupKey)?.setupCompleted).toBe(true);
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings).toEqual({
      ...before,
      setup: { ...before?.setup, completed: true },
    });
  });

  it("opens the project that was already created when the save is retried", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(readyStatus);
    vi.spyOn(client, "completeSetup")
      .mockRejectedValueOnce(new Error("settings file is read-only"))
      .mockResolvedValue();
    const { router } = renderSetup(client);

    fireEvent.click(await enabledButton("Continue"));
    await screen.findByTestId("setup-voice-list");
    fireEvent.click(await enabledButton("Continue"));
    fireEvent.click(await enabledButton("Create test project"));

    await screen.findByTestId("setup-save-error");
    expect(router.state.location.pathname).toBe("/setup");

    fireEvent.click(await enabledButton("Save again"));

    await waitFor(() => expect(router.state.location.pathname).toBe("/projects/proj-new/new"));
  });

  it("sends one save while the first one is still running", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSetupStatus").mockResolvedValue(readyStatus);
    let release = () => {};
    const completeSpy = vi.spyOn(client, "completeSetup").mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          release = resolve;
        }),
    );
    const { router } = renderSetup(client);

    const skip = await enabledButton("Skip setup");
    fireEvent.click(skip);
    await waitFor(() => expect(skip.disabled).toBe(true));
    fireEvent.click(skip);
    expect(completeSpy).toHaveBeenCalledTimes(1);

    release();
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
    expect(completeSpy).toHaveBeenCalledTimes(1);
  });
});
