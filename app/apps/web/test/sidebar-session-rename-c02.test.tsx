import type { Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChildTaskRow } from "@/components/shell/sidebar/project-group";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";

afterEach(() => {
  cleanup();
});

function renderAtPath(ui: ReactElement, client: CodeDenClient) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const router = createRouter({
    routeTree: createRootRoute({ component: () => ui }),
    history: createMemoryHistory({ initialEntries: ["/"] }),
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

describe("C02 (#861) mounted sidebar session rename menu", () => {
  it("opens Rename from ChildTaskRow menu and calls PATCH /api/sessions/:id { title } without fabricating sessions.pinned", async () => {
    const session: Session = makeSession({
      id: "sess-c02-1",
      projectId: "proj-c02",
      role: "agent",
      provider: "claude",
      title: "초기 제목",
      purpose: "초기 제목",
      workKey: "task:c02-1",
      status: "idle",
    });
    const updateSession = vi.fn<CodeDenClient["updateSession"]>(async (_id, patch) => ({
      ...session,
      title: patch.title ?? session.title,
    }));
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      updateSession,
    };

    renderAtPath(
      <ChildTaskRow
        task={{
          kind: "session",
          id: session.id,
          sessionId: session.id,
          projectId: "proj-c02",
          role: "agent",
          title: "초기 제목",
          tooltip: "초기 제목",
          tone: "idle",
          priority: 4,
          updatedAtMs: Date.now(),
          href: `/sessions/${session.id}`,
          session,
        }}
      />,
      client,
    );

    const menuBtn = await screen.findByRole("button", { name: "초기 제목 actions" });
    fireEvent.pointerDown(menuBtn, { button: 0, ctrlKey: false });
    fireEvent.click(menuBtn);

    const renameItem = await screen.findByRole("menuitem", { name: "Rename" });
    fireEvent.click(renameItem);

    const input = await screen.findByTestId("sidebar-project-task-rename-input-sess-c02-1");
    fireEvent.change(input, { target: { value: "변경된 세션 제목" } });
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => {
      expect(updateSession).toHaveBeenCalledWith("sess-c02-1", { title: "변경된 세션 제목" });
    });
  });
});
