import type { Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { useSessionReadStore } from "@/stores/session-read";

function renderAtPath(ui: ReactElement, client: CodeDenClient, initialPath = "/") {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const router = createRouter({
    routeTree: createRootRoute({ component: () => ui }),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  return render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
}

async function createProjectlessClient(
  buildSessions: (template: Session) => Session[],
): Promise<CodeDenClient> {
  const baseClient = createMockClient();
  const baseSnap = await baseClient.getSnapshot();
  const template = (baseSnap.sessions.find((s) => s.role === "agent") ??
    baseSnap.sessions[0]) as Session;
  const snapshot: Snapshot = {
    ...baseSnap,
    projects: [],
    inbox: [],
    sessions: buildSessions(template),
    roleSessions: { orchestrator: null, pms: {} },
    af: { projects: [], cards: [], runs: [] },
  };
  return {
    ...baseClient,
    getSnapshot: async () => snapshot,
    listConflicts: async () => [],
  };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useLocaleStore.getState().setLanguage("en");
  useSessionReadStore.getState().resetForTests();
});

describe("Sidebar projectless sessions", () => {
  it("lists null and empty projectId sessions under 일반 대화 and respects status and text filters", async () => {
    useLocaleStore.getState().setLanguage("ko");
    useSessionReadStore.setState({
      baselineMs: Date.parse("2026-12-28T07:30:00.000Z"),
      seenUpdatedAt: {},
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ approvals: [], bots: [], rooms: [], cards: [] })),
    );
    const client = await createProjectlessClient((template) => [
      {
        ...template,
        id: "sess-null-run",
        projectId: null,
        role: "agent",
        title: "Nara QA Null Running",
        purpose: "QA null",
        status: "running",
        archivedAt: null,
        forkedFrom: null,
        af_run: null,
        updatedAt: "2026-12-28T08:00:00.000Z",
      },
      {
        ...template,
        id: "sess-empty-wait",
        projectId: "",
        role: "agent",
        title: "Empty ProjectId Waiting",
        purpose: "QA empty",
        status: "waiting",
        archivedAt: null,
        forkedFrom: null,
        af_run: null,
        updatedAt: "2026-12-28T07:00:00.000Z",
      },
    ]);

    renderAtPath(<Sidebar width={280} enableLiveBots={false} />, client);

    const section = await screen.findByTestId("sidebar-general-chats-section");
    expect(within(section).getByText("대화 · 2")).toBeTruthy();
    expect(within(section).getByTestId("sidebar-project-task-sess-null-run")).toBeTruthy();
    expect(within(section).getByTestId("sidebar-project-task-sess-empty-wait")).toBeTruthy();
    expect(screen.getByTestId("sidebar-filter-all").textContent).toContain("2");

    fireEvent.click(screen.getByTestId("sidebar-filter-running"));
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-filter-empty")).toBeNull();
      expect(screen.getByTestId("sidebar-project-task-sess-null-run")).toBeTruthy();
      expect(screen.queryByTestId("sidebar-project-task-sess-empty-wait")).toBeNull();
    });

    fireEvent.click(screen.getByTestId("sidebar-filter-waiting"));
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-filter-empty")).toBeNull();
      expect(screen.queryByTestId("sidebar-project-task-sess-null-run")).toBeNull();
      expect(screen.getByTestId("sidebar-project-task-sess-empty-wait")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("sidebar-filter-unread"));
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-filter-empty")).toBeNull();
      expect(screen.getByTestId("sidebar-project-task-sess-null-run")).toBeTruthy();
      expect(screen.queryByTestId("sidebar-project-task-sess-empty-wait")).toBeNull();
    });

    fireEvent.click(screen.getByTestId("sidebar-filter-all"));
    act(() => {
      window.dispatchEvent(new CustomEvent("nara:open-sidebar-filter"));
    });
    fireEvent.change(await screen.findByTestId("sidebar-filter-input"), {
      target: { value: "Null" },
    });
    await waitFor(() => {
      expect(screen.getByTestId("sidebar-project-task-sess-null-run")).toBeTruthy();
      expect(screen.queryByTestId("sidebar-project-task-sess-empty-wait")).toBeNull();
    });
  });

  it("hides the filter shortcut hint inside the mobile drawer", async () => {
    useLocaleStore.getState().setLanguage("ko");
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ approvals: [], bots: [], rooms: [], cards: [] })),
    );
    const client = await createProjectlessClient(() => []);

    const desktop = renderAtPath(<Sidebar width={280} enableLiveBots={false} />, client);
    await screen.findByTestId("app-sidebar");
    act(() => {
      window.dispatchEvent(new CustomEvent("nara:open-sidebar-filter"));
    });
    await screen.findByTestId("sidebar-filter-input");
    expect(desktop.container.querySelector("kbd")).not.toBeNull();
    cleanup();

    const drawer = renderAtPath(
      <Sidebar width="100%" onClose={() => {}} enableLiveBots={false} />,
      client,
    );
    await screen.findByTestId("app-sidebar");
    act(() => {
      window.dispatchEvent(new CustomEvent("nara:open-sidebar-filter"));
    });
    await screen.findByTestId("sidebar-filter-input");
    expect(drawer.container.querySelector("kbd")).toBeNull();
  });
});
