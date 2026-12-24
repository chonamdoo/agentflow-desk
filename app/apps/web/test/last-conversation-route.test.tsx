import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { createAppRouter } from "@/router";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import "./focused-deeplink-setup";

async function open(
  path: string,
  edit: { withoutProjects?: boolean; withoutSessions?: boolean } = {},
) {
  const base = createMockClient();
  await base.updateSettings({ setup: { completed: true } } as never);
  const snapshot = await base.getSnapshot();
  const shown = edit.withoutProjects
    ? { ...snapshot, projects: [], sessions: [] }
    : edit.withoutSessions
      ? { ...snapshot, sessions: [] }
      : snapshot;
  const client = Object.assign(base, { getSnapshot: vi.fn(async () => shown) });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const router = createAppRouter(createMemoryHistory({ initialEntries: [path] }));
  render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  return { router, snapshot };
}

function usePhone() {
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        matches: query.includes("max-width"),
        media: query,
        addEventListener: () => {},
        removeEventListener: () => {},
      }) as unknown as MediaQueryList,
  );
}

const HOME_NAME = /^(Home|홈)$/;

function expectNoHomeEntry() {
  expect(document.querySelectorAll('a[href="/home"]')).toHaveLength(0);
  expect(screen.queryByRole("link", { name: HOME_NAME })).toBeNull();
  expect(screen.queryByRole("button", { name: HOME_NAME })).toBeNull();
}

describe("opening the app", () => {
  beforeEach(() => useLayoutStore.setState({ lastConversation: null }));
  afterEach(() => {
    cleanup();
    useLayoutStore.setState({ lastConversation: null });
    useUiStore.setState({ addProjectOpen: false, navOpen: false });
  });

  it("goes back to the conversation that was open last", async () => {
    useLayoutStore.setState({
      lastConversation: { projectId: "p-billing", sessionId: "s-webhooks" },
    });
    const { router, snapshot } = await open("/");
    const session = snapshot.sessions.find(
      (item) => item.projectId === "p-billing" && item.role === "agent" && !item.archivedAt,
    );
    if (!session) throw new Error("missing fixture session");
    await waitFor(() =>
      expect(router.state.location.pathname).toBe(`/sessions/${encodeURIComponent(session.id)}`),
    );
    await waitFor(() =>
      expect(useLayoutStore.getState().lastConversation).toEqual({
        projectId: "p-billing",
        sessionId: session.id,
      }),
    );
  });

  it("keeps the open conversation while the archive list is browsed", async () => {
    const last = { projectId: "p-billing", sessionId: "s-webhooks" };
    useLayoutStore.setState({ lastConversation: last });
    await open("/projects/p-billing?archived=true");
    expect(await screen.findByTestId("project-work-view")).toBeTruthy();
    expect(useLayoutStore.getState().lastConversation).toEqual(last);
  });

  it("asks for the first project when there is none", async () => {
    const { router } = await open("/", { withoutProjects: true });
    expect(await screen.findByTestId("first-project")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/");
    const [add] = screen.getByTestId("first-project").getElementsByTagName("button");
    if (!add) throw new Error("missing add project button");
    fireEvent.click(add);
    expect(useUiStore.getState().addProjectOpen).toBe(true);
  });

  it("opens the first project's chat when there is no conversation yet", async () => {
    const { router, snapshot } = await open("/", { withoutSessions: true });
    const first = snapshot.projects.find((project) => !project.archivedAt);
    if (!first) throw new Error("missing fixture project");
    await waitFor(() => expect(router.state.location.pathname).toBe(`/projects/${first.id}`));
  });

  it.each([
    [
      "with its conversation",
      false,
      () => screen.findByText("Morning! What's going on across my projects?"),
    ],
    ["before the first conversation", true, () => screen.findByTestId("home-d-guide")],
  ])("shows home %s when /home is typed", async (_, withoutSessions, homeContent) => {
    const { router } = await open("/home", { withoutSessions });
    expect(await homeContent()).toBeTruthy();
    expect(router.state.location.pathname).toBe("/home");
  });

  it("keeps the menu within reach on a phone before the first project", async () => {
    usePhone();
    await open("/", { withoutProjects: true });
    await screen.findByTestId("first-project");
    fireEvent.click(screen.getByTestId("mobile-nav-button"));
    expect(useUiStore.getState().navOpen).toBe(true);
  });
});

describe("no way to home on screen", () => {
  afterEach(() => {
    cleanup();
    useLayoutStore.setState({ lastConversation: null, sidebarCollapsed: false });
    useUiStore.setState({ navOpen: false, paletteOpen: false });
  });

  it.each([
    ["the sidebar", false, "app-sidebar"],
    ["the collapsed rail", true, "app-sidebar-rail"],
  ])("has none in %s", async (_, sidebarCollapsed, testId) => {
    useLayoutStore.setState({ sidebarCollapsed });
    await open("/projects/p-billing");
    expect(await screen.findByTestId(testId)).toBeTruthy();
    expectNoHomeEntry();
  });

  it("has none in the phone's tabs and menu", async () => {
    usePhone();
    await open("/inbox");
    expect(await screen.findByTestId("mobile-bottom-nav")).toBeTruthy();
    expectNoHomeEntry();
    act(() => useUiStore.getState().setNavOpen(true));
    expect(await screen.findByTestId("mobile-nav")).toBeTruthy();
    expectNoHomeEntry();
  });

  it("has none in the command palette", async () => {
    await open("/inbox");
    await screen.findByTestId("app-sidebar");
    act(() => useUiStore.getState().setPaletteOpen(true));
    const options = await screen.findAllByRole("option");
    for (const option of options) {
      expect(option.textContent).not.toMatch(/^(Home|Orchestrator|홈|조율)/);
    }
    expectNoHomeEntry();
  });
});
