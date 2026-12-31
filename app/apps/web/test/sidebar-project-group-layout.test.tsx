import type { Project, Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Profiler, type ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ChildTaskRow, ProjectGroup } from "@/components/shell/sidebar/project-group";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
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
      "변경 사항이 없는 앱 생성 작업 폴더는 기간 설정을 꺼도 바로 정리될 수 있어요.",
    );
    expect(dialog.textContent).toContain("정산 API 점검");
    expect(dialog.textContent).toContain("대화를 복구해도 이미 삭제한 폴더는 돌아오지 않아요.");
    expect(within(dialog).queryByRole("button", { name: /삭제/ })).toBeNull();
    expect(dialog.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);
    expect(archiveSession).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "취소" }));
    await waitFor(() => {
      expect(screen.queryByTestId("delete-task-dialog-sess-del-active")).toBeNull();
    });
    expect(archiveSession).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("sidebar-project-task-delete-sess-del-active"));
    const confirmDialog = await screen.findByTestId("delete-task-dialog-sess-del-active");
    const confirmBtn = within(confirmDialog).getByTestId(
      "confirm-task-delete-btn",
    ) as HTMLButtonElement;
    expect(confirmBtn.textContent).toBe("보관하기");
    await waitFor(() => {
      expect(confirmBtn.disabled).toBe(false);
    });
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
      "이 작업은 Core Engine을(를) Nara에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.",
    );
    expect(dialog.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);

    const confirmBtn = within(dialog).getByTestId(
      `archive-project-confirm-${project.id}`,
    ) as HTMLButtonElement;
    expect(confirmBtn.textContent).toBe("제거");
    await waitFor(() => {
      expect(confirmBtn.disabled).toBe(false);
    });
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
      "이 작업은 Legacy Portal을(를) Nara에서 제거만 합니다. 파일은 디스크에 그대로 남아 있습니다.",
    );
    expect(dialog.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);

    const confirmBtn = within(dialog).getByTestId(
      `archive-project-confirm-${project.id}`,
    ) as HTMLButtonElement;
    expect(confirmBtn.textContent).toBe("제거");
    await waitFor(() => {
      expect(confirmBtn.disabled).toBe(false);
    });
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
    const projectStatus = screen
      .queryByTestId("sidebar-project-status")
      ?.getAttribute("data-status");

    if (linked) {
      expect(row.querySelector('[data-slot="status-dot"]')).toBeNull();
      Object.assign(task.meta, { tone: desired, projectStatus });
      if (desired === "done") {
        expect(projectStatus).toBe("ready");
        return;
      }
      expect(projectStatus).not.toBe("ready");
      return;
    }

    const tone = row.querySelector('[data-slot="status-dot"]')?.getAttribute("data-tone");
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

  it("isolates missing-session subscription in ChildTaskRow from unrelated session updates", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const template = baseSnap.sessions[0] as Session;
    const ownSession = makeAgentSession(template, {
      id: "sess-target",
      projectId: "proj-iso",
      title: "Target task",
      status: "running",
    });
    const unrelatedSession = makeAgentSession(template, {
      id: "sess-other",
      projectId: "proj-other",
      title: "Other task",
      status: "idle",
    });
    const snapshot: Snapshot = {
      ...baseSnap,
      sessions: [ownSession, unrelatedSession],
    };

    const onRender = vi.fn();
    const { container, queryClient } = renderAtPath(
      <Profiler id="child-task-row" onRender={onRender}>
        <ChildTaskRow
          task={{
            kind: "session",
            id: "sess-target",
            sessionId: "sess-target",
            projectId: "proj-iso",
            title: "Target task",
            tooltip: "Target task",
            tone: "running",
            priority: 1,
            updatedAtMs: 0,
            href: "/sessions/sess-target",
          }}
        />
      </Profiler>,
      { ...baseClient, getSnapshot: async () => snapshot },
      "/",
    );

    await waitFor(() => {
      expect(container.querySelector('[data-session-id="sess-target"]')).toBeTruthy();
    });
    const rendersBeforeUpdate = onRender.mock.calls.length;

    act(() => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
        prev
          ? {
              ...prev,
              sessions: prev.sessions.map((s) =>
                s.id === "sess-other" ? { ...s, title: "Updated other" } : s,
              ),
            }
          : prev,
      );
    });
    await Promise.resolve();
    expect(await screen.findByRole("link", { name: "Target task" })).toBeTruthy();
    expect(onRender.mock.calls.length).toBe(rendersBeforeUpdate);
  });
});
