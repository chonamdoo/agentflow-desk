import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { createAppRouter } from "@/router";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";
import "./focused-deeplink-setup";

async function open(path: string, edit: { withoutProjects?: boolean } = {}) {
  const base = createMockClient();
  await base.updateSettings({ setup: { completed: true } } as never);
  const snapshot = await base.getSnapshot();
  const client = Object.assign(base, {
    getSnapshot: vi.fn(async () =>
      edit.withoutProjects ? { ...snapshot, projects: [], sessions: [] } : snapshot,
    ),
  });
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

  it("keeps the menu within reach on a phone before the first project", async () => {
    vi.spyOn(window, "matchMedia").mockImplementation(
      (query: string) =>
        ({
          matches: query.includes("max-width"),
          media: query,
          addEventListener: () => {},
          removeEventListener: () => {},
        }) as unknown as MediaQueryList,
    );
    await open("/", { withoutProjects: true });
    await screen.findByTestId("first-project");
    fireEvent.click(screen.getByTestId("mobile-nav-button"));
    expect(useUiStore.getState().navOpen).toBe(true);
  });
});
