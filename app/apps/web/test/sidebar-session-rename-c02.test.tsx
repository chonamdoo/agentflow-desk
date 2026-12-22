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
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChildTaskRow } from "@/components/shell/sidebar/project-group";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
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

function makeTask(session: Session) {
  const title = session.title ?? session.purpose;
  return {
    kind: "session" as const,
    id: session.id,
    sessionId: session.id,
    projectId: session.projectId ?? "proj-c02",
    role: session.role,
    title,
    tooltip: title,
    tone: "idle" as const,
    priority: 4,
    updatedAtMs: Date.now(),
    href: `/sessions/${session.id}`,
    session,
  };
}

async function openRenameInput(title: string, sessionId: string) {
  const menuBtn = await screen.findByRole("button", { name: `${title} actions` });
  fireEvent.pointerDown(menuBtn, { button: 0, ctrlKey: false });
  fireEvent.click(menuBtn);
  const renameItem = await screen.findByRole("menuitem", { name: /^(Rename|이름 바꾸기)$/ });
  fireEvent.click(renameItem);
  return screen.findByTestId(`sidebar-project-task-rename-input-${sessionId}`);
}

describe("C02 (#861) mounted sidebar session rename menu", () => {
  it("opens Rename from ChildTaskRow menu, ignores IME isComposing Enter, and sends single PATCH on Enter+blur", async () => {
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
    const client: CodeDenClient = { ...createMockClient(), updateSession };

    renderAtPath(<ChildTaskRow task={makeTask(session)} />, client);

    const input = await openRenameInput("초기 제목", session.id);
    fireEvent.change(input, { target: { value: "변경된 세션 제목" } });

    const composingEnter = new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
      isComposing: true,
    });
    input.dispatchEvent(composingEnter);
    expect(updateSession).not.toHaveBeenCalled();
    expect(screen.getByTestId("sidebar-project-task-rename-input-sess-c02-1")).toBeTruthy();

    fireEvent.keyDown(input, { key: "Enter" });
    fireEvent.blur(input);

    await waitFor(() => {
      expect(updateSession).toHaveBeenCalledTimes(1);
      expect(updateSession).toHaveBeenCalledWith("sess-c02-1", { title: "변경된 세션 제목" });
    });
  });

  it("cancels on Escape and no-ops on blank or unchanged title without calling PATCH", async () => {
    const session: Session = makeSession({
      id: "sess-c02-2",
      projectId: "proj-c02",
      role: "agent",
      provider: "codex",
      title: "유지 제목",
      purpose: "유지 제목",
      workKey: "task:c02-2",
      status: "idle",
    });
    const updateSession = vi.fn<CodeDenClient["updateSession"]>(async () => session);
    const client: CodeDenClient = { ...createMockClient(), updateSession };

    renderAtPath(<ChildTaskRow task={makeTask(session)} />, client);

    let input = await openRenameInput("유지 제목", session.id);
    fireEvent.change(input, { target: { value: "취소될 제목" } });
    fireEvent.keyDown(input, { key: "Escape" });
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-project-task-rename-input-sess-c02-2")).toBeNull();
    });
    expect(updateSession).not.toHaveBeenCalled();

    input = await openRenameInput("유지 제목", session.id);
    fireEvent.change(input, { target: { value: "   " } });
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-project-task-rename-input-sess-c02-2")).toBeNull();
    });
    expect(updateSession).not.toHaveBeenCalled();

    input = await openRenameInput("유지 제목", session.id);
    fireEvent.keyDown(input, { key: "Enter" });
    await waitFor(() => {
      expect(screen.queryByTestId("sidebar-project-task-rename-input-sess-c02-2")).toBeNull();
    });
    expect(updateSession).not.toHaveBeenCalled();
  });

  it("shows error toast when PATCH /api/sessions/:id fails", async () => {
    const session: Session = makeSession({
      id: "sess-c02-3",
      projectId: "proj-c02",
      role: "agent",
      provider: "agy",
      title: "실패 테스트",
      purpose: "실패 테스트",
      workKey: "task:c02-3",
      status: "idle",
    });
    const toastErrorSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
    const updateSession = vi.fn<CodeDenClient["updateSession"]>(async () => {
      throw new Error("rename rejected 500");
    });
    const client: CodeDenClient = { ...createMockClient(), updateSession };

    renderAtPath(<ChildTaskRow task={makeTask(session)} />, client);

    const input = await openRenameInput("실패 테스트", session.id);
    fireEvent.change(input, { target: { value: "저장 실패 제목" } });
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => {
      expect(updateSession).toHaveBeenCalledWith("sess-c02-3", { title: "저장 실패 제목" });
      expect(toastErrorSpy).toHaveBeenCalled();
    });
  });
});
