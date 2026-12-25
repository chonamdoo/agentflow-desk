import {
  type AfCard,
  type AfPr,
  type AfProjectState,
  type AfRun,
  Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useAfTaskNavStore } from "@/components/af/af-task-navigation";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { resetProjectNavigationState } from "@/lib/project-navigation-state";
import { ProjectPage, type ProjectTab } from "@/routes/project";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

const PROJ_A = "proj-atlas-a";
const PROJ_B = "proj-atlas-b";

function padRun(n: number): string {
  return String(n).padStart(3, "0");
}

function makeTaskFixture(projectId: string, count = 120): AfProjectState {
  const states = ["WORKING", "NEEDS_YOU", "BLOCKED", "READY_TO_MERGE"] as const;
  const cards: AfCard[] = [];
  const runs: AfRun[] = [];
  const prs: AfPr[] = [];
  for (let i = 1; i <= count; i += 1) {
    const run = padRun(i);
    const dup = i === 47 || i === 107;
    const cardState = dup ? "NEEDS_YOU" : (states[(i - 1) % states.length] ?? "WORKING");
    const title = dup
      ? "로그인 화면 검토"
      : i === 12
        ? "아주 긴 작업 제목이 모바일 390px 화면에서도 가로 넘침 없이 줄바꿈되고 닫기와 실행 번호 버튼과 겹치지 않아야 합니다"
        : `작업 항목 ${run} 점검`;
    cards.push({
      key: `card:${run}`,
      origin: `card:${run}`,
      title,
      provider: "codex",
      host: "local",
      run,
      card_state: cardState,
      project: projectId,
    });
    runs.push({
      run,
      project: projectId,
      card_state: cardState,
      desired: cardState === "READY_TO_MERGE" ? "done" : "live",
      worktree: `/repos/${projectId}/.worktrees/${run}`,
    });
    prs.push({
      run,
      sha: `sha${run}0000`,
      url: `https://github.com/org/${projectId}/pull/${800 + i}`,
      merged: false,
    });
  }
  return {
    id: projectId,
    path: `/repos/${projectId}`,
    cards,
    runs,
    prs,
  };
}

async function buildSnapshot(afProjects: AfProjectState[]): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  const templateProject = base.projects.find((p) => p.kind === "local") ?? base.projects[0];
  if (!templateProject) {
    throw new Error("Mock snapshot must include at least one project");
  }
  const { github: _github, ...localBase } =
    templateProject.kind === "github" ? templateProject : { ...templateProject, github: undefined };
  const projects = afProjects.map((afProj, idx) => ({
    ...localBase,
    id: afProj.id,
    name: idx === 0 ? "Atlas API" : "Atlas Web",
    path: afProj.path ?? `/repos/${afProj.id}`,
    kind: "local" as const,
    autonomyMode: "assisted" as const,
  }));
  return Snapshot.parse({
    ...base,
    projects,
    sessions: [],
    af: {
      projects: afProjects,
      cards: afProjects.flatMap((p) => p.cards),
      runs: afProjects.flatMap((p) => p.runs),
    },
  });
}

interface HarnessController {
  setState?: (next: { projectId: string; tab: ProjectTab }) => void;
}

function ProjectHarnessView({
  initialProjectId,
  initialTab,
  controller,
}: {
  initialProjectId: string;
  initialTab: ProjectTab;
  controller: HarnessController;
}) {
  const [state, setState] = useState<{ projectId: string; tab: ProjectTab }>({
    projectId: initialProjectId,
    tab: initialTab,
  });
  controller.setState = setState;
  return <ProjectPage projectId={state.projectId} tab={state.tab} />;
}

function renderProjectHarness(
  client: CodeDenClient,
  initial: { projectId?: string; tab?: ProjectTab } = {},
) {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const controller: HarnessController = {};
  const initialProjectId = initial.projectId ?? PROJ_A;
  const initialTab = initial.tab ?? "work";

  const router = createRouter({
    routeTree: createRootRoute({
      component: () => (
        <ProjectHarnessView
          initialProjectId={initialProjectId}
          initialTab={initialTab}
          controller={controller}
        />
      ),
    }),
    history: createMemoryHistory({ initialEntries: ["/"] }),
  });

  const view = render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );

  return {
    ...view,
    queryClient,
    setHarness(next: { projectId: string; tab: ProjectTab }) {
      act(() => {
        controller.setState?.(next);
      });
    },
  };
}

beforeEach(() => {
  useAfTaskNavStore.getState().resetAll();
  resetProjectNavigationState();
  useConnectionStore.getState().resetHostConnection();
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Per-project/tab state persistence & safe read-only detail recovery (G3 · R1)", () => {
  it("recovers missing detail, refetch failure, offline, and read-only using read-only GET only (zero POSTs) and ignores stale responses", async () => {
    const fixtureA = makeTaskFixture(PROJ_A, 50);
    const fixtureB = makeTaskFixture(PROJ_B, 5);
    const missing047: AfProjectState = {
      ...fixtureA,
      runs: fixtureA.runs.filter((r) => r.run !== "047"),
    };
    const missingSnapshot = await buildSnapshot([missing047, fixtureB]);
    const fullSnapshot = await buildSnapshot([fixtureA, fixtureB]);

    let snapshotAttempt = 0;
    let delayedReject: ((reason?: unknown) => void) | null = null;
    const requests: Array<{ method: string; url: string }> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        const method = init?.method ?? "GET";
        requests.push({ method, url });
        if (url.endsWith("/api/snapshot")) {
          snapshotAttempt += 1;
          if (snapshotAttempt === 1) return Response.json(missingSnapshot);
          if (snapshotAttempt === 2) {
            return new Response("upstream error", { status: 503 });
          }
          if (snapshotAttempt === 3) return Response.json(fullSnapshot);
          return new Promise<Response>((_resolve, reject) => {
            delayedReject = reject;
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const harness = renderProjectHarness(createHttpClient("http://desk"));

    fireEvent.click(await screen.findByTestId("af-card-title-card:047"));
    const missingPanel = await screen.findByTestId("af-run-detail-missing");
    expect(within(missingPanel).getByText("상세를 불러오지 못했습니다")).toBeTruthy();
    expect(
      within(missingPanel).getByText("상세 정보만 다시 조회합니다. 작업은 다시 실행하지 않습니다."),
    ).toBeTruthy();

    act(() => {
      useConnectionStore.getState().markDisconnected(Date.now());
    });
    expect(screen.getByTestId("af-run-detail-offline")).toBeTruthy();

    act(() => {
      useConnectionStore.getState().markHealthy(Date.now());
      useConnectionStore.getState().setHostMode("quarantine");
    });
    expect(screen.getByTestId("af-run-detail-readonly")).toBeTruthy();

    fireEvent.click(screen.getByTestId("af-run-detail-retry"));
    expect(await screen.findByTestId("af-run-detail-error")).toBeTruthy();

    fireEvent.click(screen.getByTestId("af-run-detail-retry"));
    await waitFor(() => {
      expect(screen.getByTestId("af-run-panel")).toBeTruthy();
    });
    expect(within(screen.getByTestId("af-run-panel")).getByText("Run 047")).toBeTruthy();
    expect(screen.getByTestId("af-run-detail-readonly")).toBeTruthy();

    fireEvent.click(screen.getByTestId("af-run-detail-refresh"));
    await waitFor(() => {
      expect(delayedReject).not.toBeNull();
    });

    harness.setHarness({ projectId: PROJ_B, tab: "work" });
    await screen.findByTestId("af-card-title-card:001");
    act(() => {
      delayedReject?.(new Error("stale project A failure"));
    });
    expect(screen.queryByTestId("af-run-detail-error")).toBeNull();
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();

    const postRequests = requests.filter((r) => r.method.toUpperCase() !== "GET");
    expect(postRequests).toEqual([]);
  });
});
