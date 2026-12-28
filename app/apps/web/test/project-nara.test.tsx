import type { AfProjectState, Snapshot } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  collectProjectDecisions,
  ProjectWorkSummaryRows,
} from "@/components/project/project-nara-sections";
import { AppShell } from "@/components/shell/app-shell";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { ProjectPage, type ProjectTab } from "@/routes/project";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const PROJ_ID = "proj-nara-3330";
const CLI_OK = { code: 0, stdout: "", stderr: "", timedOut: false };

async function makeProjectSnapshot(
  overrides: {
    afProject?: AfProjectState;
    omitAf?: boolean;
    withDecide?: boolean;
    withSessions?: boolean;
  } = {},
): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  const template = base.projects.find((p) => p.kind === "github") ?? base.projects[0];
  if (!template) throw new Error("Expected mock snapshot to contain a project");
  const project = {
    ...template,
    id: PROJ_ID,
    name: "운동 기록 앱",
    slug: "workout-app",
    path: "/repos/workout-app",
  };
  const afProject: AfProjectState = overrides.afProject ?? {
    id: PROJ_ID,
    path: project.path,
    cards: [],
    runs: [],
  };
  const sessions = overrides.withSessions
    ? [
        makeSession({
          id: "s-nara-pm",
          projectId: PROJ_ID,
          role: "pm",
          status: "idle",
          provider: "unknown-future-provider",
          purpose: "프로젝트 PM",
          workKey: "pm:workout",
        }),
        makeSession({
          id: "s-nara-agent",
          projectId: PROJ_ID,
          role: "agent",
          status: "running",
          provider: "unknown-future-provider",
          purpose: "저장 방식 고치기",
          workKey: "task:save-fix",
        }),
      ]
    : [];
  const inbox = overrides.withDecide
    ? [
        {
          id: "inbox-decide-1",
          kind: "approval" as const,
          status: "open" as const,
          priority: "high" as const,
          notify: "needs_you" as const,
          title: "PR #482를 머지할까요?",
          body: "검사 12개 통과",
          projectId: PROJ_ID,
          sessionId: null,
          threadId: null,
          itemId: null,
          requestId: null,
          issue: null,
          pr: null,
          automationRunId: null,
          createdAt: "2026-12-25T00:00:00.000Z",
          updatedAt: "2026-12-25T00:00:00.000Z",
          resolvedAt: null,
          resolution: null,
        },
      ]
    : [];

  return {
    ...base,
    settings: {
      ...base.settings,
      appearance: { ...base.settings.appearance, language: "ko" },
      setup: { ...base.settings.setup, completed: true },
    },
    projects: [project],
    sessions,
    inbox,
    af: overrides.omitAf
      ? undefined
      : {
          projects: [afProject],
          cards: afProject.cards,
          runs: afProject.runs,
        },
  };
}

function renderProjectInShell(client: CodeDenClient, initialPath: string) {
  const root = createRootRoute({ component: AppShell });
  const projectRoute = createRoute({
    getParentRoute: () => root,
    path: "/projects/$projectId",
    validateSearch: (s: Record<string, unknown>): { tab?: ProjectTab; archived?: boolean } => ({
      ...(s.tab === "chat" || s.tab === "work" || s.tab === "settings" || s.tab === "overview"
        ? { tab: s.tab }
        : {}),
      ...(s.archived ? { archived: true } : {}),
    }),
    component: function ProjectRouteFixture() {
      const { projectId } = projectRoute.useParams();
      const { tab, archived } = projectRoute.useSearch();
      return (
        <ProjectPage
          projectId={projectId}
          tab={tab ?? (archived ? "work" : "chat")}
          sessionView={archived ? "archived" : "active"}
        />
      );
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([projectRoute]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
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

describe("Project page Nara layout (#3330)", () => {
  beforeEach(() => {
    Object.defineProperty(window, "innerWidth", {
      configurable: true,
      writable: true,
      value: 1280,
    });
    vi.spyOn(window, "matchMedia").mockImplementation((query: string) => ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => undefined,
      removeListener: () => undefined,
      addEventListener: () => undefined,
      removeEventListener: () => undefined,
      dispatchEvent: () => false,
    }));
    act(() => {
      useLocaleStore.getState().setLanguage("ko");
      useConnectionStore.getState().resetHostConnection();
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("renders single title, hides unchecked scope pills, orders Nara sections, and opens hold confirm from More", async () => {
    const snapshot = await makeProjectSnapshot({
      withDecide: true,
      withSessions: true,
      afProject: {
        id: PROJ_ID,
        path: "/repos/workout-app",
        cards: [
          {
            key: "card:1",
            origin: "card:1",
            title: "저장 방식 고치기",
            run: "run-1",
            card_state: "WORKING",
            project: PROJ_ID,
          },
          {
            key: "card:2",
            origin: "card:2",
            title: "글자 크기 맞추기",
            run: "run-2",
            card_state: "QUEUED",
            project: PROJ_ID,
          },
        ],
        runs: [
          { run: "run-1", project: PROJ_ID, card_state: "WORKING" },
          { run: "run-2", project: PROJ_ID, card_state: "QUEUED" },
        ],
      },
    });
    const holdBodies: unknown[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.endsWith("/api/af/hold")) {
          holdBodies.push(JSON.parse(String(init?.body)));
          return Response.json(CLI_OK);
        }
        return Response.json(CLI_OK);
      }),
    );

    const { container } = renderProjectInShell(
      createHttpClient("http://desk"),
      `/projects/${PROJ_ID}?tab=work`,
    );

    const headers = await waitFor(() => {
      const found = container.querySelectorAll('[data-project-header="true"]');
      expect(found).toHaveLength(1);
      return found;
    });
    const header = headers[0] as HTMLElement;
    expect(container.querySelectorAll('[data-testid="ambient-bar"]')).toHaveLength(1);
    expect(within(header).getAllByText("운동 기록 앱")).toHaveLength(1);
    expect(screen.queryByTestId("project-scope-strip")).toBeNull();
    expect(within(header).queryByTestId("af-hold-button-cancel-trigger")).toBeNull();

    const orderedSections = [
      screen.getByTestId("project-section-decide"),
      screen.getByTestId("project-section-pm"),
      screen.getByTestId("project-section-conversations"),
      screen.getByTestId("project-section-work"),
      screen.getByTestId("project-section-assets"),
      screen.getByTestId("project-section-more"),
    ];
    for (let i = 1; i < orderedSections.length; i += 1) {
      const prev = orderedSections[i - 1];
      const next = orderedSections[i];
      expect(
        prev &&
          next &&
          Boolean(prev.compareDocumentPosition(next) & Node.DOCUMENT_POSITION_FOLLOWING),
      ).toBe(true);
    }

    expect(screen.getByTestId("project-section-pm").textContent).toContain(
      "unknown-future-provider",
    );
    expect(screen.getByTestId("project-scope-details").getAttribute("data-scope-status")).toBe(
      "unchecked",
    );
    expect(screen.getByTestId("project-scope-details").textContent).toContain("아직 확인하지 않음");

    fireEvent.click(screen.getByTestId("project-more-btn"));
    const sheet = await screen.findByTestId("project-more-sheet");
    fireEvent.click(within(sheet).getByTestId("project-more-hold-cancel"));

    const confirmDialog = await screen.findByTestId("af-cancel-hold-dialog");
    expect(confirmDialog.textContent).toContain("저장소 작업 끝내기 · 잠금 확인");
    fireEvent.click(within(confirmDialog).getByTestId("af-cancel-hold-confirm"));

    await waitFor(() => expect(holdBodies).toEqual([{ project: PROJ_ID, mode: "cancel" }]));
  });

  it("distinguishes unreadable scope from healthy, surfaces scope problems on first screen, and renders loading/empty/error states", async () => {
    const firstSnapshot = Promise.withResolvers<Response>();
    let attempt = 0;
    const problemSnapshot = await makeProjectSnapshot({
      afProject: {
        id: PROJ_ID,
        path: "/repos/workout-app",
        scope: { grade: "C", containment: "none" },
        recovery: { timer: false },
        cards: [],
        runs: [],
      },
    });
    const unreadableSnapshot = await makeProjectSnapshot({ omitAf: true });

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (!url.endsWith("/api/snapshot")) return Response.json(CLI_OK);
        attempt += 1;
        if (attempt === 1) {
          return firstSnapshot.promise;
        }
        if (attempt === 2) {
          return new Response("snapshot failed", { status: 503 });
        }
        if (attempt === 3) {
          return Response.json(unreadableSnapshot);
        }
        return Response.json(problemSnapshot);
      }),
    );

    const client = createHttpClient("http://desk");
    renderWithClient(<ProjectPage projectId={PROJ_ID} tab="work" />, client, { withRouter: true });

    expect(await screen.findByTestId("project-loading")).toBeTruthy();

    firstSnapshot.resolve(new Response("snapshot failed", { status: 503 }));
    const errAlert = await screen.findByTestId("project-load-error");
    expect(errAlert.textContent).toContain("프로젝트를 불러오지 못했어요");

    fireEvent.click(screen.getByTestId("project-load-error-retry"));
    await waitFor(() => expect(attempt).toBeGreaterThanOrEqual(2));

    cleanup();
    attempt = 2;
    renderWithClient(<ProjectPage projectId={PROJ_ID} tab="work" />, client, { withRouter: true });
    const unreadableStrip = await screen.findByTestId("project-scope-strip");
    expect(unreadableStrip.getAttribute("data-scope-status")).toBe("unreadable");
    expect(unreadableStrip.textContent).toContain("확인하지 못함");
    expect(screen.getByTestId("af-cards-empty")).toBeTruthy();
    expect(screen.queryByTestId("project-section-decide")).toBeNull();

    cleanup();
    attempt = 3;
    renderWithClient(<ProjectPage projectId={PROJ_ID} tab="work" />, client, { withRouter: true });
    const problemStrip = await screen.findByTestId("project-scope-strip");
    expect(problemStrip.getAttribute("data-scope-status")).toBe("problem");
    expect(screen.getByTestId("af-header-grade").textContent).toContain("C");
    expect(screen.getByTestId("af-header-recovery-timer").textContent).toContain("꺼짐");
  });

  it("filters non-actionable inbox items, deduplicates NEEDS_YOU cards, and shows rowSchedulesNone when zero automations are enabled", async () => {
    const snapshot = await makeProjectSnapshot();
    const project = snapshot.projects[0];
    if (!project) throw new Error("missing project");
    const items = collectProjectDecisions({
      projectId: PROJ_ID,
      inbox: [
        {
          id: "i-msg",
          kind: "message",
          status: "open",
          priority: "normal",
          notify: "automation",
          title: "단순 메시지",
          body: "",
          projectId: PROJ_ID,
          sessionId: null,
          threadId: null,
          itemId: null,
          requestId: null,
          issue: null,
          pr: null,
          automationRunId: null,
          createdAt: "2026-12-25T00:00:00.000Z",
          updatedAt: "2026-12-25T00:00:00.000Z",
          resolvedAt: null,
          resolution: null,
        },
        {
          id: "i-auto",
          kind: "automation_result",
          status: "open",
          priority: "normal",
          notify: "automation",
          title: "자동화 결과",
          body: "",
          projectId: PROJ_ID,
          sessionId: null,
          threadId: null,
          itemId: null,
          requestId: null,
          issue: null,
          pr: null,
          automationRunId: null,
          createdAt: "2026-12-25T00:00:00.000Z",
          updatedAt: "2026-12-25T00:00:00.000Z",
          resolvedAt: null,
          resolution: null,
        },
        {
          id: "i-card",
          kind: "approval",
          status: "open",
          priority: "high",
          notify: "needs_you",
          title: "카드 승인",
          body: "",
          projectId: PROJ_ID,
          sessionId: null,
          threadId: null,
          itemId: null,
          requestId: null,
          issue: null,
          pr: null,
          automationRunId: null,
          createdAt: "2026-12-25T00:00:00.000Z",
          updatedAt: "2026-12-25T00:00:00.000Z",
          resolvedAt: null,
          resolution: {
            by: "user",
            at: "2026-12-25T00:00:00.000Z",
            af: { cardKey: "card:dup", run: "run-dup" },
          } as unknown as Record<string, never>,
        },
      ],
      activeSessions: [],
      cards: [
        {
          key: "card:dup",
          origin: "card:dup",
          title: "중복 카드",
          run: "run-dup",
          card_state: "NEEDS_YOU",
          project: PROJ_ID,
        },
        {
          key: "card:unique",
          origin: "card:unique",
          title: "별도 카드",
          run: "run-uniq",
          card_state: "NEEDS_YOU",
          project: PROJ_ID,
        },
      ],
    });
    expect(items.map((item) => item.id)).toEqual(["inbox:i-card", "card:card:unique"]);

    renderWithClient(
      <ProjectWorkSummaryRows
        project={project}
        factory={false}
        issuesCount={0}
        prsCount={0}
        githubLoading={false}
        githubError={false}
        automations={[]}
        onOpenGithub={() => undefined}
      />,
      createMockClient(),
      { withRouter: true },
    );
    expect((await screen.findByTestId("project-work-summary")).textContent).toContain("예약 없음");
  });

  it("hides work tab, skips work queries, preserves non-tab params, allows archived view, and redirects ?tab=github once on general projects", async () => {
    const base = await makeProjectSnapshot({ withSessions: true });
    const project = {
      ...(base.projects[0] as (typeof base.projects)[number]),
      isGitRepo: false,
      projectMode: "general" as const,
      codeScopeGlobs: null,
    };
    const snapshot: Snapshot = {
      ...base,
      capabilities: {
        schema: 1,
        items: { "projects.modes": { state: "available" } },
      },
      projects: [project],
    };
    const baseClient = createMockClient();
    const issuesSpy = vi.spyOn(baseClient.github, "issues");
    const prsSpy = vi.spyOn(baseClient.github, "prs");
    const statusSpy = vi.spyOn(baseClient.orchestration, "projectStatus");
    const toastSpy = vi.spyOn(toast, "info");
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => snapshot,
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const history = createMemoryHistory({
      initialEntries: [`/projects/${PROJ_ID}?tab=github&keep=1`],
    });
    const rootRoute = createRootRoute();
    const projectRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/projects/$projectId",
      validateSearch: (search: Record<string, unknown>) => ({
        ...(typeof search.tab === "string" ? { tab: search.tab as ProjectTab } : {}),
        ...(search.archived ? { archived: true } : {}),
        ...(typeof search.keep === "string" ? { keep: search.keep } : {}),
      }),
      component: () => {
        const { projectId } = projectRoute.useParams();
        const { tab, archived } = projectRoute.useSearch();
        return (
          <ProjectPage
            projectId={projectId}
            tab={tab ?? (archived ? "work" : "chat")}
            sessionView={archived ? "archived" : "active"}
          />
        );
      },
    });
    const router = createRouter({
      routeTree: rootRoute.addChildren([projectRoute]),
      history,
    });
    const navigateSpy = vi.spyOn(router, "navigate");
    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByTestId("project-chat-view");
    expect(screen.queryByRole("tab", { name: /작업/ })).toBeNull();
    await waitFor(() => expect(router.state.location.searchStr).not.toContain("tab=github"));
    expect(router.state.location.searchStr).toContain("keep=1");
    expect(navigateSpy).toHaveBeenCalledTimes(1);
    expect(navigateSpy).toHaveBeenCalledWith(expect.objectContaining({ replace: true }));
    expect(toastSpy).toHaveBeenCalledTimes(1);
    expect(toastSpy).toHaveBeenCalledWith(
      "일반 프로젝트에서는 대화에서 결과를 볼 수 있어요.",
      expect.objectContaining({ id: `general-github-${PROJ_ID}` }),
    );
    expect(issuesSpy).not.toHaveBeenCalled();
    expect(prsSpy).not.toHaveBeenCalled();
    expect(statusSpy).not.toHaveBeenCalled();

    cleanup();
    const archivedHistory = createMemoryHistory({
      initialEntries: [`/projects/${PROJ_ID}?tab=work&archived=true`],
    });
    const archivedRouter = createRouter({
      routeTree: rootRoute.addChildren([projectRoute]),
      history: archivedHistory,
    });
    render(
      <ClientProvider client={client}>
        <QueryClientProvider
          client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
        >
          <TooltipProvider>
            <RouterProvider router={archivedRouter} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    expect(await screen.findByTestId("project-work-view")).toBeTruthy();
    expect(screen.getByTestId("project-section-conversations")).toBeTruthy();
    expect(issuesSpy).not.toHaveBeenCalled();
    expect(prsSpy).not.toHaveBeenCalled();
    expect(statusSpy).not.toHaveBeenCalled();
  });

  it("redirects ?tab=github on starter general projects with no PM session yet", async () => {
    const base = await makeProjectSnapshot({ withSessions: false });
    const project = {
      ...(base.projects[0] as (typeof base.projects)[number]),
      isGitRepo: false,
      projectMode: "general" as const,
      codeScopeGlobs: null,
    };
    const snapshot: Snapshot = {
      ...base,
      capabilities: {
        schema: 1,
        items: { "projects.modes": { state: "available" } },
      },
      projects: [project],
      sessions: [],
    };
    const baseClient = createMockClient();
    const toastSpy = vi.spyOn(toast, "info");
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => snapshot,
    };
    const rootRoute = createRootRoute();
    const projectRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/projects/$projectId",
      validateSearch: (search: Record<string, unknown>) => ({
        ...(typeof search.tab === "string" ? { tab: search.tab as ProjectTab } : {}),
      }),
      component: () => {
        const { projectId } = projectRoute.useParams();
        const { tab } = projectRoute.useSearch();
        return <ProjectPage projectId={projectId} tab={tab ?? "chat"} focusPm />;
      },
    });
    const router = createRouter({
      routeTree: rootRoute.addChildren([projectRoute]),
      history: createMemoryHistory({ initialEntries: [`/projects/${PROJ_ID}?tab=github`] }),
    });
    const navigateSpy = vi.spyOn(router, "navigate");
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

    await screen.findByTestId("project-chat-view");
    await waitFor(() => expect(router.state.location.searchStr).not.toContain("tab=github"));
    expect(navigateSpy).toHaveBeenCalledTimes(1);
    expect(toastSpy).toHaveBeenCalledTimes(1);
  });
});
