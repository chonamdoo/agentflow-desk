import type { Project, Session, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectGroup } from "@/components/shell/sidebar/project-group";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

const FORBIDDEN_ADR0005_RE = /\b(?:CodeDen|E-Stop|L0|L1|L2|L3)\b|비상정지/i;

function renderAtPath(ui: ReactElement, client: CodeDenClient, initialPath: string) {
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
    expect(taskList.className).toContain("ml-3");
    expect(taskList.className).toContain("border-l");
    expect(taskList.className).toContain("border-line");
    expect(taskList.className).toContain("pl-2");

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

  it("caps child tasks at 5 by default and toggles overflow via 더 보기 (+N) / 접기", async () => {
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
    expect(within(taskList).getAllByRole("link")).toHaveLength(5);

    const moreBtn = screen.getByTestId(`sidebar-project-tasks-more-${project.id}`);
    expect(moreBtn.textContent).toBe("더 보기 (+2)");

    fireEvent.click(moreBtn);
    expect(within(taskList).getAllByRole("link")).toHaveLength(7);
    expect(moreBtn.textContent).toBe("접기");

    fireEvent.click(moreBtn);
    expect(within(taskList).getAllByRole("link")).toHaveLength(5);
    expect(moreBtn.textContent).toBe("더 보기 (+2)");
    expect(container.textContent ?? "").not.toMatch(FORBIDDEN_ADR0005_RE);
  });
});
