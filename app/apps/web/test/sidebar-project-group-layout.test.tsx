import type { ArchiveSessionResponse, Project, Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectGroup } from "@/components/shell/sidebar/project-group";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const FORBIDDEN_ADR0005_RE = /\b(?:CodeDen|E-Stop|L0|L1|L2|L3)\b|비상정지/i;

function renderAtPath(ui: ReactElement, client: CodeDenClient, initialPath: string) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const router = createRouter({
    routeTree: createRootRoute({ component: () => ui }),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  return {
    ...render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    ),
    router,
    queryClient,
  };
}

function makeAgentSession(
  template: Session,
  overrides: Partial<Session> & Pick<Session, "id" | "projectId" | "title" | "status">,
): Session {
  return {
    ...template,
    role: "agent",
    archivedAt: null,
    forkedFrom: null,
    af_run: null,
    ...overrides,
  };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useLayoutStore.setState({ expandedProjects: {} });
  useLocaleStore.getState().setLanguage("en");
});

describe("ProjectGroup sidebar narrow layout", () => {
  it("separates project title row from wrapping afKit sub-row", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const template = baseSnap.projects[0] as Project;
    const project: Project = {
      ...template,
      id: "proj-narrow-kit",
      name: "Very Long AgentFlow Project Name",
      slug: "proj-narrow-kit",
      path: "/repos/proj-narrow-kit",
      archivedAt: null,
      pinned: false,
    };
    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [],
      inbox: [],
      af: {
        hold: null,
        projects: [
          {
            id: project.id,
            path: project.path,
            kit: {
              version: "2.0.0-alpha.2",
              digest: "abc123",
              capabilities: [],
              differs_from_machine: true,
            },
            cards: [],
            runs: [],
          },
        ],
        cards: [],
        runs: [],
      },
    };

    const client = {
      ...baseClient,
      getSnapshot: async () => snapshot,
    };

    const { container } = renderWithClient(
      <ProjectGroup project={project} sessions={[]} position={{ index: 0, count: 1 }} />,
      client,
      { withRouter: true },
    );

    await screen.findByText(project.name);
    const projectWrapper = container.querySelector(`[data-project-id="${project.id}"]`);
    expect(projectWrapper).not.toBeNull();

    const link = within(projectWrapper as HTMLElement).getByRole("link");
    expect(link.getAttribute("href")).toBe(`/projects/${project.id}`);
    const titleSpan = within(link).getByText(project.name);
    expect(titleSpan.className).toContain("truncate");
    expect(titleSpan.className).toContain("min-w-0");
    expect(titleSpan.className).toContain("flex-1");
    expect(screen.queryByTestId(`sidebar-project-toggle-${project.id}`)).toBeNull();
    expect(screen.queryByTestId(`sidebar-project-tasks-${project.id}`)).toBeNull();
    expect(screen.queryByTestId("sidebar-af-kit-version")).toBeNull();
    expect(screen.queryByTestId("sidebar-af-card")).toBeNull();
  });

  it("renders expanded child task list sorted active-first with status dots, links, and zero forbidden ADR-0005 tokens", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const projectTemplate = baseSnap.projects[0] as Project;
    const sessionTemplate = (baseSnap.sessions.find((s) => s.role === "agent") ??
      baseSnap.sessions[0]) as Session;

    const project: Project = {
      ...projectTemplate,
      id: "proj-tasks",
      name: "Storefront",
      slug: "storefront",
      archivedAt: null,
      pinned: false,
    };

    const sessions: Session[] = [
      makeAgentSession(sessionTemplate, {
        id: "sess-done",
        projectId: project.id,
        title: "완료된 접근성 개선",
        status: "completed",
        updatedAt: "2026-11-27T04:00:00Z",
      }),
      makeAgentSession(sessionTemplate, {
        id: "sess-running",
        projectId: project.id,
        title: "결제 웹훅 재시도 구현",
        status: "running",
        updatedAt: "2026-11-27T06:00:00Z",
      }),
      makeAgentSession(sessionTemplate, {
        id: "sess-waiting",
        projectId: project.id,
        title: "배포 승인 확인 필요",
        status: "waiting",
        updatedAt: "2026-11-27T05:00:00Z",
      }),
      makeAgentSession(sessionTemplate, {
        id: "sess-failed",
        projectId: project.id,
        title: "의존성 업데이트 실패",
        status: "failed",
        updatedAt: "2026-11-27T03:00:00Z",
      }),
      makeAgentSession(sessionTemplate, {
        id: "sess-idle",
        projectId: project.id,
        title: "대기 중인 리팩터링",
        status: "idle",
        updatedAt: "2026-11-27T02:00:00Z",
      }),
      makeAgentSession(sessionTemplate, {
        id: "sess-archived",
        projectId: project.id,
        title: "보관된 세션",
        status: "completed",
        archivedAt: "2026-11-26T00:00:00Z",
        updatedAt: "2026-11-27T07:00:00Z",
      }),
      {
        ...sessionTemplate,
        id: "sess-pm-hidden",
        projectId: project.id,
        role: "pm",
        title: "Hidden PM Session",
        status: "idle",
        archivedAt: null,
      },
    ];

    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions,
      inbox: [],
      af: undefined,
    };
    const client = { ...baseClient, getSnapshot: async () => snapshot };

    const { container } = renderAtPath(
      <ProjectGroup project={project} sessions={sessions} position={{ index: 0, count: 1 }} />,
      client,
      "/sessions/sess-running",
    );

    const toggle = await screen.findByTestId(`sidebar-project-toggle-${project.id}`);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");

    const taskList = screen.getByTestId(`sidebar-project-tasks-${project.id}`);

    const taskLinks = within(taskList).getAllByRole("link");
    expect(taskLinks.map((el) => el.getAttribute("href"))).toEqual([
      "/sessions/sess-waiting",
      "/sessions/sess-running",
      "/sessions/sess-failed",
      "/sessions/sess-done",
      "/sessions/sess-idle",
    ]);

    expect(
      taskLinks.map((el) =>
        el.querySelector('[data-slot="status-dot"]')?.getAttribute("data-tone"),
      ),
    ).toEqual(["needs", "running", "failed", "done", "idle"]);

    const runningRow = screen.getByTestId("sidebar-project-task-sess-running");
    expect(runningRow.getAttribute("data-active")).toBe("true");
    expect(within(runningRow).getByText("결제 웹훅 재시도 구현").className).toContain("truncate");

    expect(screen.queryByText("보관된 세션")).toBeNull();
    expect(screen.queryByText("Hidden PM Session")).toBeNull();
    expect(container.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);
  });

  it("collapses and re-expands child tasks via toggle and expands when clicking new task +", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const projectTemplate = baseSnap.projects[0] as Project;
    const sessionTemplate = (baseSnap.sessions.find((s) => s.role === "agent") ??
      baseSnap.sessions[0]) as Session;

    const project: Project = {
      ...projectTemplate,
      id: "proj-toggle",
      name: "Billing",
      slug: "billing",
      archivedAt: null,
      pinned: false,
    };

    const sessions: Session[] = [
      makeAgentSession(sessionTemplate, {
        id: "sess-t1",
        projectId: project.id,
        title: "인보이스 PDF 생성",
        status: "running",
        updatedAt: "2026-11-27T06:00:00Z",
      }),
      makeAgentSession(sessionTemplate, {
        id: "sess-t2",
        projectId: project.id,
        title: "환불 재시도 큐 정리",
        status: "completed",
        updatedAt: "2026-11-27T05:00:00Z",
      }),
    ];

    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions,
      inbox: [],
      af: undefined,
    };
    const client = { ...baseClient, getSnapshot: async () => snapshot };

    renderWithClient(
      <ProjectGroup project={project} sessions={sessions} position={{ index: 0, count: 1 }} />,
      client,
      { withRouter: true },
    );

    const toggle = await screen.findByTestId(`sidebar-project-toggle-${project.id}`);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId(`sidebar-project-tasks-${project.id}`)).toBeTruthy();

    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByTestId(`sidebar-project-tasks-${project.id}`)).toBeNull();

    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId(`sidebar-project-tasks-${project.id}`)).toBeTruthy();

    fireEvent.click(toggle);
    expect(screen.queryByTestId(`sidebar-project-tasks-${project.id}`)).toBeNull();

    fireEvent.click(screen.getByTestId(`sidebar-project-new-task-${project.id}`));
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId(`sidebar-project-tasks-${project.id}`)).toBeTruthy();
  });

  it("keeps every conversation accessible and restores the folder's scroll position", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const projectTemplate = baseSnap.projects[0] as Project;
    const sessionTemplate = (baseSnap.sessions.find((s) => s.role === "agent") ??
      baseSnap.sessions[0]) as Session;

    const project: Project = {
      ...projectTemplate,
      id: "proj-overflow",
      name: "Core",
      slug: "core",
      archivedAt: null,
      pinned: false,
    };

    const sessions: Session[] = Array.from({ length: 7 }, (_, i) =>
      makeAgentSession(sessionTemplate, {
        id: `sess-ov-${i + 1}`,
        projectId: project.id,
        title: `작업 항목 ${i + 1}`,
        status: i === 0 ? "running" : "completed",
        updatedAt: `2026-11-27T0${7 - i}:00:00Z`,
      }),
    );

    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions,
      inbox: [],
      af: undefined,
    };
    const client = { ...baseClient, getSnapshot: async () => snapshot };

    const { container } = renderWithClient(
      <ProjectGroup project={project} sessions={sessions} position={{ index: 0, count: 1 }} />,
      client,
      { withRouter: true },
    );

    const taskList = await screen.findByTestId(`sidebar-project-tasks-${project.id}`);
    expect(within(taskList).getAllByRole("link")).toHaveLength(7);
    const toggle = screen.getByTestId(`sidebar-project-toggle-${project.id}`);
    fireEvent.scroll(taskList, { target: { scrollTop: 64 } });
    fireEvent.click(toggle);
    fireEvent.click(toggle);
    const restored = screen.getByTestId(`sidebar-project-tasks-${project.id}`);
    expect(restored.scrollTop).toBe(64);
    expect(
      within(restored)
        .getByRole("link", { name: /작업 항목 7/ })
        .getAttribute("href"),
    ).toBe("/sessions/sess-ov-7");
    expect(container.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);
  });

  it("archives a chat after a confirm that says so, and leaves it when it was open", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const projectTemplate = baseSnap.projects[0] as Project;
    const sessionTemplate = (baseSnap.sessions.find((s) => s.role === "agent") ??
      baseSnap.sessions[0]) as Session;

    const project: Project = {
      ...projectTemplate,
      id: "proj-del-task",
      name: "Payments",
      slug: "payments",
      archivedAt: null,
      pinned: false,
    };

    const activeSession = makeAgentSession(sessionTemplate, {
      id: "sess-del-active",
      projectId: project.id,
      title: "정산 API 점검",
      status: "running",
      updatedAt: "2026-11-27T06:00:00Z",
    });
    const otherSession = makeAgentSession(sessionTemplate, {
      id: "sess-del-other",
      projectId: project.id,
      title: "영수증 템플릿 정리",
      status: "completed",
      updatedAt: "2026-11-27T05:00:00Z",
    });

    let currentSessions: Session[] = [activeSession, otherSession];
    const archiveSession = vi.fn(async (sessionId: string) => {
      const archivedAt = "2026-11-27T07:00:00Z";
      currentSessions = currentSessions.map((s) => (s.id === sessionId ? { ...s, archivedAt } : s));
      const updated = currentSessions.find((s) => s.id === sessionId) ?? activeSession;
      return {
        session: updated,
        worktree: { status: "none" as const, message: null },
      };
    });

    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [project],
        sessions: currentSessions,
        inbox: [],
        af: undefined,
      }),
      archiveSession,
    };

    const { container, router } = renderAtPath(
      <ProjectGroup
        project={project}
        sessions={currentSessions}
        position={{ index: 0, count: 1 }}
      />,
      client,
      "/sessions/sess-del-active",
    );

    const deleteBtn = await screen.findByTestId("sidebar-project-task-delete-sess-del-active");
    fireEvent.click(deleteBtn);

    const dialog = await screen.findByTestId("delete-task-dialog-sess-del-active");
    expect(within(dialog).getByText("대화 보관")).toBeTruthy();
    expect(dialog.textContent).toContain(
      "정산 API 점검이 대화를 보관함으로 옮겨요. 하던 답변은 멈추고, 이 대화만 쓰던 작업 폴더는 정리될 수 있어요.",
    );
    expect(dialog.textContent).not.toContain("삭제");
    expect(dialog.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);
    expect(archiveSession).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "취소" }));
    await waitFor(() => {
      expect(screen.queryByTestId("delete-task-dialog-sess-del-active")).toBeNull();
    });
    expect(archiveSession).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("sidebar-project-task-delete-sess-del-active"));
    const confirmDialog = await screen.findByTestId("delete-task-dialog-sess-del-active");
    const confirmBtn = within(confirmDialog).getByTestId("confirm-task-delete-btn");
    expect(confirmBtn.textContent).toBe("보관하기");
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(archiveSession).toHaveBeenCalledWith("sess-del-active", { force: false });
    });
    await waitFor(() => {
      expect(router.state.location.pathname).toBe(`/projects/${project.id}`);
    });
    await waitFor(() => {
      expect(screen.queryByTestId("delete-task-dialog-sess-del-active")).toBeNull();
    });
    expect(container.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);
  });

  it.each([
    [
      "adds the server's sentence when its own cannot name the cause",
      { message: "The worktree contains submodules, so it was kept" },
      "안전상 워크트리 폴더를 보존했습니다. The worktree contains submodules, so it was kept",
    ],
    [
      "does the same when unpushed work is listed",
      {
        message: "The worktree has commits that were not pushed, so it was kept",
        unpushed: { current: "feat/x", uncommitted: 0, branches: [], stashes: 0 },
      },
      "안전상 워크트리 폴더를 보존했습니다. The worktree has commits that were not pushed, so it was kept",
    ],
    [
      "adds the server's sentence for a repository that is not approved",
      {
        status: "skipped_external",
        reason: "unapproved_repository",
        message: "af-bound session worktrees are managed by af gc and were kept.",
      },
      "안전상 워크트리 폴더를 보존했습니다. af-bound session worktrees are managed by af gc and were kept.",
    ],
    [
      "keeps the translated sentence for a cause it can name",
      {
        reason: "dirty_files",
        message: "The worktree has uncommitted or untracked changes, so it was kept",
      },
      "커밋되지 않은 변경이나 추적되지 않은 파일이 있어 삭제할 수 없습니다.",
    ],
    [
      "keeps the translated sentence for a folder registered elsewhere",
      {
        status: "skipped_external",
        reason: "external_origin",
        message: "This worktree was registered externally and was kept.",
      },
      "외부에서 등록한 폴더를 보존했습니다.",
    ],
    [
      "shows the server's sentence when there is no cause code",
      { reason: null, message: "The worktree was moved back to its original path" },
      "The worktree was moved back to its original path",
    ],
    [
      "keeps its own sentence when the server gives a blank one",
      { message: "  " },
      "안전상 워크트리 폴더를 보존했습니다.",
    ],
    [
      "keeps its own sentence when the server gives none",
      { message: null },
      "안전상 워크트리 폴더를 보존했습니다.",
    ],
  ])("after archiving %s", async (_name, answer, shown) => {
    useLocaleStore.getState().setLanguage("ko");
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const project: Project = {
      ...(baseSnap.projects[0] as Project),
      id: "proj-kept",
      name: "Payments",
      slug: "payments",
      archivedAt: null,
      pinned: false,
    };
    const session = makeAgentSession(baseSnap.sessions[0] as Session, {
      id: "sess-kept",
      projectId: project.id,
      title: "정산 API 점검",
      status: "idle",
    });
    const archiveSession = vi.fn(async () => ({
      session: { ...session, archivedAt: "2026-11-27T07:00:00Z" },
      worktree: {
        status: "kept_changes",
        reason: "unsafe_worktree",
        ...answer,
      } as ArchiveSessionResponse["worktree"],
    }));
    const success = vi.spyOn(toast, "success");
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: [project],
        sessions: [session],
        inbox: [],
        af: undefined,
      }),
      archiveSession,
    };

    renderAtPath(
      <ProjectGroup project={project} sessions={[session]} position={{ index: 0, count: 1 }} />,
      client,
      `/projects/${project.id}`,
    );
    fireEvent.click(await screen.findByTestId("sidebar-project-task-delete-sess-kept"));
    fireEvent.click(await screen.findByTestId("confirm-task-delete-btn"));

    await waitFor(() => expect(success).toHaveBeenCalled());
    expect(success.mock.calls[0]?.[1]).toMatchObject({ description: shown });
  });

  it("deletes an af-registered project via project-remove confirmation dialog and navigates to /", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const template = baseSnap.projects[0] as Project;
    const project: Project = {
      ...template,
      id: "proj-af-remove",
      name: "Core Engine",
      slug: "core-engine",
      path: "/repos/core-engine",
      archivedAt: null,
      pinned: false,
    };

    let removed = false;
    const afOp = vi.fn(async (op: string, body?: unknown) => {
      if (op === "project-remove" && (body as { id?: string })?.id === project.id) {
        removed = true;
      }
      return { code: 0, stdout: "", stderr: "", timedOut: false };
    });
    const archiveProject = vi.fn(async () => undefined);

    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: removed ? [] : [project],
        sessions: [],
        inbox: [],
        af: {
          hold: null,
          projects: removed
            ? []
            : [
                {
                  id: project.id,
                  path: project.path,
                  cards: [],
                  runs: [],
                },
              ],
          cards: [],
          runs: [],
        },
      }),
      afOp,
      archiveProject,
    };

    const { router } = renderAtPath(
      <ProjectGroup project={project} sessions={[]} position={{ index: 0, count: 1 }} />,
      client,
      `/projects/${project.id}`,
    );

    const deleteTrigger = await screen.findByTestId(`sidebar-project-delete-${project.id}`);
    fireEvent.click(deleteTrigger);

    const dialog = await screen.findByTestId(`archive-project-dialog-${project.id}`);
    expect(within(dialog).getByText("프로젝트 제거")).toBeTruthy();
    expect(dialog.textContent).toContain(
      "이 작업은 Core Engine을(를) AgentFlow에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.",
    );
    expect(dialog.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);

    const confirmBtn = within(dialog).getByTestId(`archive-project-confirm-${project.id}`);
    expect(confirmBtn.textContent).toBe("제거");
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(afOp).toHaveBeenCalledWith("project-remove", { id: project.id });
    });
    expect(archiveProject).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/");
    });
    await waitFor(() => {
      expect(screen.queryByTestId(`archive-project-dialog-${project.id}`)).toBeNull();
    });
  });

  it("deletes a legacy (non-af) project via archiveProject endpoint and navigates to /", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const template = baseSnap.projects[0] as Project;
    const project: Project = {
      ...template,
      id: "proj-legacy-remove",
      name: "Legacy Portal",
      slug: "legacy-portal",
      path: "/repos/legacy-portal",
      archivedAt: null,
      pinned: false,
    };

    let removed = false;
    const afOp = vi.fn(async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }));
    const archiveProject = vi.fn(async (id: string) => {
      if (id === project.id) removed = true;
    });

    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnap,
        projects: removed ? [] : [project],
        sessions: [],
        inbox: [],
        af: undefined,
      }),
      afOp,
      archiveProject,
    };

    const { router } = renderAtPath(
      <ProjectGroup project={project} sessions={[]} position={{ index: 0, count: 1 }} />,
      client,
      `/projects/${project.id}`,
    );

    fireEvent.click(await screen.findByTestId(`sidebar-project-delete-${project.id}`));
    const dialog = await screen.findByTestId(`archive-project-dialog-${project.id}`);
    expect(within(dialog).getByText("프로젝트 제거")).toBeTruthy();
    expect(dialog.textContent).toContain(
      "이 작업은 Legacy Portal을(를) AgentFlow에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.",
    );
    expect(dialog.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);

    const confirmBtn = within(dialog).getByTestId(`archive-project-confirm-${project.id}`);
    expect(confirmBtn.textContent).toBe("제거");
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(archiveProject).toHaveBeenCalledWith(project.id);
    });
    expect(afOp).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/");
    });
  });

  it.for([
    { name: "unverified READY_TO_MERGE", state: "READY_TO_MERGE", desired: "live", hasRun: true },
    { name: "unverified MERGED", state: "MERGED", desired: "live", hasRun: true },
    { name: "unverified DONE", state: "DONE", desired: "live", hasRun: true },
    { name: "omitted desired", state: "READY_TO_MERGE", desired: undefined, hasRun: true },
    { name: "missing run record", state: "READY_TO_MERGE", desired: undefined, hasRun: false },
    { name: "aborted run", state: "READY_TO_MERGE", desired: "aborted", hasRun: true },
    { name: "failed run", state: "FAILED", desired: "live", hasRun: true },
    { name: "confirmed run.done", state: "READY_TO_MERGE", desired: "done", hasRun: true },
    {
      name: "completed session without proof",
      state: "DONE",
      desired: "live",
      hasRun: true,
      linked: true,
    },
    {
      name: "completed session with proof",
      state: "READY_TO_MERGE",
      desired: "done",
      hasRun: true,
      linked: true,
    },
    {
      name: "another run is done",
      state: "READY_TO_MERGE",
      desired: "live",
      hasRun: true,
      stale: true,
    },
  ])("shows sidebar completion only with run.done: $name", async (input, { task }) => {
    const { state, desired, hasRun } = input;
    const linked = "linked" in input && input.linked;
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const project: Project = {
      ...(baseSnap.projects[0] as Project),
      id: "proj-run-truth",
      name: "Run Truth",
      slug: "run-truth",
      archivedAt: null,
      pinned: false,
    };
    const cards = [
      { key: "card:truth", run: "run-truth", title: "완료 근거 확인", card_state: state },
    ];
    const runs = hasRun
      ? [{ run: "run-truth", project: project.id, desired, card_state: state }]
      : [];
    if ("stale" in input && input.stale)
      runs.push({ run: "previous", project: project.id, desired: "done", card_state: "DONE" });
    const sessions = linked
      ? [
          makeAgentSession(baseSnap.sessions[0] as Session, {
            id: "session:truth",
            projectId: project.id,
            title: "완료 확인",
            status: "completed",
            af_run: "run-truth",
          }),
        ]
      : [];
    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions,
      inbox: [],
      af: {
        hold: null,
        projects: [{ id: project.id, path: project.path, cards, runs }],
        cards,
        runs,
      },
    };

    renderWithClient(
      <ProjectGroup project={project} sessions={sessions} position={{ index: 0, count: 1 }} />,
      { ...baseClient, getSnapshot: async () => snapshot },
      { withRouter: true },
    );

    if (linked) await screen.findByTestId("sidebar-project-status");
    const row = await screen.findByTestId(
      linked ? "sidebar-project-task-session:truth" : "sidebar-project-task-card:truth",
    );
    const tone = row.querySelector('[data-slot="status-dot"]')?.getAttribute("data-tone");
    const projectStatus = screen
      .queryByTestId("sidebar-project-status")
      ?.getAttribute("data-status");

    Object.assign(task.meta, { tone, projectStatus });
    if (desired === "done") {
      expect(tone).toBe("done");
      expect(projectStatus).toBe("ready");
      return;
    }
    expect(tone).toBeTruthy();
    expect(tone).not.toBe("done");
    expect(projectStatus).not.toBe("ready");
  });

  it("auto-ensures missing PMs once per active project when runner is connected in Sidebar", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const projectTemplate = baseSnap.projects[0] as Project;
    const sessionTemplate = baseSnap.sessions[0] as Session;

    const projectMissingPm: Project = {
      ...projectTemplate,
      id: "proj-missing-pm",
      name: "Missing PM Project",
      slug: "missing-pm",
      archivedAt: null,
      pinned: false,
    };
    const projectWithPm: Project = {
      ...projectTemplate,
      id: "proj-has-pm",
      name: "Has PM Project",
      slug: "has-pm",
      archivedAt: null,
      pinned: false,
    };
    const archivedProject: Project = {
      ...projectTemplate,
      id: "proj-archived-pm",
      name: "Archived Project",
      slug: "archived-pm",
      archivedAt: "2026-11-26T00:00:00Z",
      pinned: false,
    };
    const existingPm: Session = {
      ...sessionTemplate,
      id: "sess-existing-pm",
      projectId: projectWithPm.id,
      role: "pm",
      title: "Existing PM",
      status: "idle",
      archivedAt: null,
    };

    const ensure = vi.fn(async (_role: "orchestrator" | "pm", projectId: string | null) => ({
      ...existingPm,
      id: `sess-ensured-${projectId}`,
      projectId,
    }));

    const snapshot: Snapshot = {
      ...baseSnap,
      projects: [projectMissingPm, projectWithPm, archivedProject],
      sessions: [existingPm],
      roleSessions: {
        orchestrator: null,
        pms: { [projectWithPm.id]: existingPm.id },
      },
      runner: {
        ...baseSnap.runner,
        state: "connected",
      },
      inbox: [],
      af: undefined,
    };

    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => snapshot,
      orchestration: {
        ...baseClient.orchestration,
        ensure,
      },
    };

    const view = renderWithClient(<Sidebar width={260} />, client, { withRouter: true });
    await screen.findByText("Missing PM Project");

    await waitFor(() => {
      expect(ensure).toHaveBeenCalledTimes(1);
    });
    expect(ensure).toHaveBeenCalledWith("pm", projectMissingPm.id);
    view.unmount();

    const disconnectedEnsure = vi.fn(
      async (_role: "orchestrator" | "pm", projectId: string | null) => ({
        ...existingPm,
        id: `sess-disconnected-${projectId}`,
        projectId,
      }),
    );
    renderWithClient(
      <Sidebar width={260} />,
      {
        ...client,
        getSnapshot: async () => ({
          ...snapshot,
          runner: { ...snapshot.runner, state: "disconnected" },
        }),
        orchestration: {
          ...baseClient.orchestration,
          ensure: disconnectedEnsure,
        },
      },
      { withRouter: true },
    );
    await screen.findByText("Missing PM Project");
    expect(disconnectedEnsure).not.toHaveBeenCalled();
  });
});
