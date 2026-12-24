import type { Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ArchivedRoleNotice, useStartFresh } from "@/components/orchestration/start-fresh";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";

const orchestrator: Session = {
  ...(fixtureSessions[0] as Session),
  id: "s-orch-old",
  role: "orchestrator",
  projectId: null,
  status: "idle",
  archivedAt: null,
};
const fresh: Session = { ...orchestrator, id: "s-orch-fresh" };

function renderAt(ui: ReactElement, path: string, client = createMockClient()) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const router = createRouter({
    routeTree: createRootRoute({ component: () => ui }),
    history: createMemoryHistory({ initialEntries: [path] }),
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
  return { client, queryClient, router };
}

function Probe({ onOpen }: { onOpen: (open: () => void) => void }) {
  const startFresh = useStartFresh(orchestrator, false);
  onOpen(startFresh.open);
  return (
    <>
      <span>ready</span>
      {startFresh.dialog}
    </>
  );
}

const startFreshFrom = async (path: string) => {
  let open: (() => void) | undefined;
  const view = renderAt(
    <Probe
      onOpen={(next) => {
        open = next;
      }}
    />,
    path,
  );
  const started = vi
    .spyOn(view.client.orchestration, "startFresh")
    .mockResolvedValue({ session: fresh, archivedSessionId: orchestrator.id });
  await screen.findByText("ready");
  act(() => open?.());
  fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
  await waitFor(() => expect(started).toHaveBeenCalled());
  return view;
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("the orchestrator conversation is reached without a link to /home", () => {
  it("stays on home when Start fresh is used there", async () => {
    const { router, queryClient } = await startFreshFrom("/home");
    await waitFor(() => expect(queryClient.isMutating()).toBe(0));
    expect(router.state.location.pathname).toBe("/home");
  });

  it("opens the new conversation when Start fresh is used elsewhere", async () => {
    const { router } = await startFreshFrom(`/sessions/${orchestrator.id}`);
    await waitFor(() => expect(router.state.location.pathname).toBe(`/sessions/${fresh.id}`));
  });

  it("links an archived orchestrator conversation to the current one", async () => {
    const client = createMockClient();
    const snapshot: Snapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      roleSessions: { orchestrator: fresh.id, pms: {} },
    });
    renderAt(
      <ArchivedRoleNotice session={{ ...orchestrator, archivedAt: "2026-12-23T00:00:00Z" }} />,
      `/sessions/${orchestrator.id}`,
      client,
    );
    const link = await screen.findByRole("link", { name: "Open the current one" });
    expect(link.getAttribute("href")).toBe(`/sessions/${fresh.id}`);
  });
});
