import type { Session } from "@codeden/contracts";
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
import { AppShell } from "@/components/shell/app-shell";
import { ThreadHeader } from "@/components/thread/thread-header";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useSession } from "@/lib/queries";
import { ProjectPage } from "@/routes/project";
import { SIDEBAR, useLayoutStore } from "@/stores/layout";

const ACTIVE_SESSION = makeSession({
  id: "s-clamp",
  projectId: "p-storefront",
  role: "agent",
  status: "running",
  provider: "claude",
  model: "opus",
  purpose: "Verify right panel width clamping",
  workKey: "clamp-check",
  cwd: "/tmp/storefront",
  rootThreadId: "t-clamp",
});

function makeClient(session: Session): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snapshot = await base.getSnapshot();
      return { ...snapshot, sessions: [...snapshot.sessions, session] };
    },
  };
}

function SessionHeader({ sessionId }: { sessionId: string }) {
  const session = useSession(sessionId);
  return session ? <ThreadHeader session={session} running={false} /> : null;
}

function setViewportWidth(width: number) {
  Object.defineProperty(window, "innerWidth", {
    configurable: true,
    writable: true,
    value: width,
  });
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query: string) =>
      ({
        matches:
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
      }) as MediaQueryList,
  );
}

async function renderShell(width: number) {
  setViewportWidth(width);
  const root = createRootRoute({ component: AppShell });
  const sessionRoute = createRoute({
    getParentRoute: () => root,
    path: "/sessions/$sessionId",
    component: function SessionView() {
      const { sessionId } = sessionRoute.useParams();
      return <SessionHeader sessionId={sessionId} />;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([sessionRoute]),
    history: createMemoryHistory({ initialEntries: [`/sessions/${ACTIVE_SESSION.id}`] }),
  });
  const view = render(
    <ClientProvider client={makeClient(ACTIVE_SESSION)}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByRole("button", { name: "More" });
  return view;
}

beforeEach(() => {
  localStorage.clear();
  useLayoutStore.setState({
    sidebarWidth: null,
    sidebarCollapsed: false,
    rightOpen: true,
    rightSheetOpen: false,
    rightWidth: 460,
    rightTab: "diff",
    childThread: null,
    sideChat: null,
    activeRightSessionId: null,
    dismissedRightForSession: {},
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("PM start shell", () => {
  it.each([375, 1440])(
    "switches between a new and active PM conversation at %ipx",
    async (width) => {
      setViewportWidth(width);
      const base = createMockClient();
      const snap = await base.getSnapshot();
      const [empty, existing] = snap.projects.filter((p) => !p.archivedAt && !p.killSwitch);
      if (!empty || !existing) throw new Error("expected two available projects");
      const pm = { ...ACTIVE_SESSION, role: "pm" as const, projectId: existing.id };
      const client = {
        ...base,
        getSnapshot: async () => ({
          ...snap,
          sessions: [pm],
          roleSessions: { orchestrator: null, pms: { [existing.id]: pm.id } },
        }),
      };
      const root = createRootRoute({ component: AppShell });
      const route = createRoute({
        getParentRoute: () => root,
        path: "/projects/$projectId/pm",
        component: function Pm() {
          const { projectId } = route.useParams();
          return <ProjectPage key={projectId} projectId={projectId} tab="chat" focusPm />;
        },
      });
      const router = createRouter({
        routeTree: root.addChildren([route]),
        history: createMemoryHistory({ initialEntries: [`/projects/${empty.id}/pm`] }),
        trailingSlash: "preserve",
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
      expect(await screen.findByTestId("pm-starter-structure")).toBeTruthy();
      const field = screen.getByRole("textbox", { name: "Message" });
      expect(document.activeElement === field).toBe(width >= 768);
      expect(screen.getByRole("link", { name: "Work panel" }).getAttribute("href")).toContain(
        empty.id,
      );
      expect(Boolean(screen.queryByTestId("ambient-bar"))).toBe(width >= 768);
      expect(screen.queryByTestId("ambient-footer")).toBeNull();
      await act(async () => {
        router.history.push(`/projects/${existing.id}/pm`);
      });
      await waitFor(() => expect(screen.queryByTestId("pm-starter-structure")).toBeNull());
      expect(screen.queryByRole("link", { name: "Work panel" })).toBeNull();
      expect(Boolean(screen.queryByTestId("ambient-footer"))).toBe(width >= 768);
      await act(async () => {
        router.history.push(`/projects/${empty.id}/pm/`);
      });
      expect(await screen.findByTestId("pm-starter-structure")).toBeTruthy();
      expect(screen.getByRole("link", { name: "Work panel" }).getAttribute("href")).toContain(
        empty.id,
      );
      expect(screen.queryByTestId("ambient-footer")).toBeNull();
    },
  );
});

describe("AppShell panel owner", () => {
  it("records which chat its panel is for, and nothing once left", async () => {
    const view = await renderShell(1440);
    expect(useLayoutStore.getState().shellSessionId).toBe(ACTIVE_SESSION.id);
    view.unmount();
    expect(useLayoutStore.getState().shellSessionId).toBeNull();
  });
});

describe("AppShell right panel width clamping", () => {
  it("switches to sheet mode on an 800px desktop window instead of crushing chat to 72px", async () => {
    await renderShell(800);

    expect(screen.queryByRole("separator", { name: "Resize panel" })).toBeNull();
    expect(screen.queryByTestId("right-sheet")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Toggle right panel" }));
    await waitFor(() => expect(screen.getByTestId("right-sheet")).toBeTruthy());
  });

  it("restores the responsive panel ratio after resetting a custom width", async () => {
    useLayoutStore.setState({ rightWidth: 500, sidebarWidth: null, sidebarCollapsed: false });
    await renderShell(1280);
    const separator = await screen.findByRole("separator", { name: "Resize panel" });
    expect(separator.getAttribute("aria-valuenow")).toBe("500");
    fireEvent.doubleClick(separator);
    expect(useLayoutStore.getState().rightWidth).toBeNull();
    await waitFor(() => expect(separator.getAttribute("aria-valuenow")).toBe("394"));
  });

  it("clamps inline right panel width so chat retains at least 320px", async () => {
    useLayoutStore.setState({ rightWidth: 700, sidebarWidth: 268, sidebarCollapsed: false });
    await renderShell(1000);

    const separator = await screen.findByRole("separator", { name: "Resize panel" });
    const renderedWidth = Number(separator.getAttribute("aria-valuenow"));
    expect(renderedWidth).toBeLessThanOrEqual(1000 - 268 - 320);
    expect(renderedWidth).toBe(412);

    act(() => {
      setViewportWidth(820);
      window.dispatchEvent(new Event("resize"));
    });
    await waitFor(() => {
      expect(screen.queryByRole("separator", { name: "Resize panel" })).toBeNull();
    });
  });

  it("allows clamped inline right panel at 800px when sidebar is collapsed to rail", async () => {
    useLayoutStore.setState({ rightWidth: 460, sidebarCollapsed: true });
    await renderShell(800);

    const separator = await screen.findByRole("separator", { name: "Resize panel" });
    const renderedWidth = Number(separator.getAttribute("aria-valuenow"));
    expect(renderedWidth).toBe(800 - SIDEBAR.rail - 320);
  });
});
