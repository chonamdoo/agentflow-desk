import type { Project, SetupStatus, Snapshot } from "@codeden/contracts";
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
import { createMockClient } from "@/lib/api/mock";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { SetupPage } from "@/routes/setup";

const PROJECTION_WAIT = { timeout: 5_000 };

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

const createdProject: Project = {
  ...(fixtureProjects[0] as Project),
  id: "p-created",
  name: "repo",
  path: "/work/repo",
};

async function setupClient() {
  const client = createMockClient();
  const baseSnapshot = await client.getSnapshot();
  const projectedSnapshot: Snapshot = {
    ...baseSnapshot,
    projects: [createdProject],
    af: {
      projects: [{ id: createdProject.id, path: createdProject.path, cards: [], runs: [] }],
      cards: [],
      runs: [],
    },
  };
  let projected = false;
  let finishClone = () => {};
  vi.spyOn(client, "getSetupStatus").mockResolvedValue(readyStatus);
  vi.spyOn(client, "getSnapshot").mockImplementation(async () =>
    projected ? projectedSnapshot : baseSnapshot,
  );
  vi.spyOn(client, "cloneProject").mockImplementation(
    () =>
      new Promise((resolve) => {
        finishClone = () => resolve({ path: createdProject.path });
      }),
  );
  const addProject = vi.spyOn(client, "afOp").mockResolvedValue({
    code: 0,
    stdout: "",
    stderr: "",
    timedOut: false,
    registration: {
      project: { id: createdProject.id, path: createdProject.path },
      added: true,
      kit: { action: "installed", version: "0.2.0", capabilities: [] },
    },
  });
  return {
    client,
    addProject,
    finishClone: () => finishClone(),
    showProject: () => {
      projected = true;
    },
  };
}

function renderSetup(client: CodeDenClient) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const rootRoute = createRootRoute({ component: () => <Outlet /> });
  const homeRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => <div />,
  });
  const setupRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/setup",
    component: SetupPage,
  });
  const newSessionRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/projects/$projectId/new",
    component: () => <div />,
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
  return router;
}

function button(name: RegExp | string): HTMLButtonElement {
  return screen.getByRole<HTMLButtonElement>("button", { name });
}

async function enabledButton(name: RegExp | string): Promise<HTMLButtonElement> {
  const found = await screen.findByRole<HTMLButtonElement>("button", { name });
  await waitFor(() => expect(found.disabled).toBe(false));
  return found;
}

async function fillCloneUrl() {
  fireEvent.click(await enabledButton("Continue"));
  await screen.findByTestId("setup-voice-list");
  fireEvent.click(await enabledButton("Continue"));
  fireEvent.click(await enabledButton(/Clone from GitHub/));
  fireEvent.change(screen.getByPlaceholderText("https://github.com/owner/repo"), {
    target: { value: "owner/repo" },
  });
  return enabledButton("Add project & finish");
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("setup while a project is being created", () => {
  it("blocks leaving until the project is listed and keeps it across failed saves", async () => {
    const { client, addProject, finishClone, showProject } = await setupClient();
    const completeSpy = vi
      .spyOn(client, "completeSetup")
      .mockRejectedValueOnce(new Error("settings file is read-only"))
      .mockRejectedValueOnce(new Error("settings file is read-only"))
      .mockResolvedValue();
    const router = renderSetup(client);
    const expectLeavingBlocked = () => {
      for (const name of ["Skip setup", "Add project later", /Check your tools/]) {
        expect(button(name).disabled).toBe(true);
        fireEvent.click(button(name));
      }
      expect(completeSpy).not.toHaveBeenCalled();
    };

    fireEvent.click(await fillCloneUrl());
    await waitFor(() => expect(button("Skip setup").disabled).toBe(true));
    expectLeavingBlocked();

    finishClone();
    await screen.findByText(/Waiting for the project list/);
    expectLeavingBlocked();

    showProject();
    await screen.findByTestId("setup-save-error", {}, PROJECTION_WAIT);
    expect(completeSpy).toHaveBeenCalledTimes(1);
    expect(router.state.location.pathname).toBe("/setup");

    fireEvent.click(await enabledButton("Skip setup"));
    await waitFor(() => expect(completeSpy).toHaveBeenCalledTimes(2));
    fireEvent.click(await enabledButton("Save again"));

    await waitFor(() => expect(router.state.location.pathname).toBe("/projects/p-created/new"));
    expect(completeSpy).toHaveBeenCalledTimes(3);
    expect(addProject).toHaveBeenCalledTimes(1);
  });

  it("prevents a same-turn skip from racing project creation and saves exactly once", async () => {
    const { client, finishClone, showProject } = await setupClient();
    let finishSave = () => {};
    const completeSpy = vi.spyOn(client, "completeSetup").mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finishSave = resolve;
        }),
    );
    const router = renderSetup(client);

    const submit = await fillCloneUrl();
    const skip = button("Skip setup");
    fireEvent.click(submit);
    fireEvent.click(skip);
    expect(completeSpy).not.toHaveBeenCalled();
    await waitFor(() => expect(client.cloneProject).toHaveBeenCalledTimes(1));

    finishClone();
    await screen.findByText(/Waiting for the project list/);
    showProject();
    await waitFor(
      () => expect(screen.queryByText(/Waiting for the project list/)).toBeNull(),
      PROJECTION_WAIT,
    );
    expect(router.state.location.pathname).toBe("/setup");

    await waitFor(() => expect(completeSpy).toHaveBeenCalledTimes(1));
    finishSave();
    await waitFor(() => expect(router.state.location.pathname).toBe("/projects/p-created/new"));
    expect(completeSpy).toHaveBeenCalledTimes(1);
  });

  it("allows leaving or refreshing a stalled registration without creating it twice", async () => {
    const { client, addProject, finishClone, showProject } = await setupClient();
    const completeSpy = vi.spyOn(client, "completeSetup").mockResolvedValue(undefined);
    const router = renderSetup(client);
    fireEvent.click(await fillCloneUrl());
    await waitFor(() => expect(client.cloneProject).toHaveBeenCalledTimes(1));
    finishClone();
    await screen.findByText(/Waiting for the project list/);
    const retry = await screen.findByRole("button", { name: "Refresh list" }, { timeout: 7500 });
    expect(button("Skip setup").disabled).toBe(false);
    expect(button("Add project later").disabled).toBe(false);
    expect(completeSpy).not.toHaveBeenCalled();
    showProject();
    fireEvent.click(retry);
    expect(button("Skip setup").disabled).toBe(true);
    await waitFor(
      () => expect(router.state.location.pathname).toBe("/projects/p-created/new"),
      PROJECTION_WAIT,
    );
    expect(completeSpy).toHaveBeenCalledTimes(1);
    expect(client.cloneProject).toHaveBeenCalledTimes(1);
    expect(addProject).toHaveBeenCalledTimes(1);
  }, 15000);
});
