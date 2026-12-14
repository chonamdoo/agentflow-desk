import {
  type AfCard,
  type AfPr,
  type AfProjectState,
  type AfRun,
  type GithubIssue,
  type GithubPr,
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
import {
  extractPrNumber,
  extractRunNumber,
  matchesAfCardFilter,
  useAfTaskNavStore,
} from "@/components/af/af-task-navigation";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { resetProjectNavigationState } from "@/lib/project-navigation-state";
import { snapshotKey } from "@/lib/queries";
import { createAppRouter } from "@/router";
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

describe("Task navigation pure helpers (G2 run vs PR disambiguation)", () => {
  it("distinguishes run numbers from linked PR numbers", () => {
    const card047: AfCard = {
      key: "card:047",
      title: "로그인 화면 검토",
      run: "047",
      card_state: "NEEDS_YOU",
      project: PROJ_A,
    };
    const pr847: AfPr = {
      run: "047",
      sha: "abcdef1",
      url: "https://github.com/org/repo/pull/847",
      merged: false,
    };
    const card847: AfCard = {
      key: "card:847",
      title: "다른 작업",
      run: "847",
      card_state: "WORKING",
      project: PROJ_A,
    };
    const pr047: AfPr = {
      run: "847",
      sha: "fedcba1",
      url: "https://github.com/org/repo/pull/47",
      merged: false,
    };

    expect(extractRunNumber("047")).toBe("047");
    expect(extractRunNumber("run-047")).toBe("047");
    expect(extractPrNumber(pr847)).toBe("847");

    expect(matchesAfCardFilter(card047, pr847, "047", "")).toBe(true);
    expect(matchesAfCardFilter(card847, pr047, "047", "")).toBe(false);
    expect(matchesAfCardFilter(card047, pr847, "run: 047", "")).toBe(true);
    expect(matchesAfCardFilter(card847, pr047, "run: 047", "")).toBe(false);

    expect(matchesAfCardFilter(card047, pr847, "PR #847", "")).toBe(true);
    expect(matchesAfCardFilter(card847, pr047, "PR #847", "")).toBe(false);
    expect(matchesAfCardFilter(card047, pr847, "#847", "")).toBe(true);
    expect(matchesAfCardFilter(card847, pr047, "#847", "")).toBe(false);
  });
});

describe("Task detail open, unified close, reopen, and focus restoration (W1 · W2 · U1)", () => {
  it("opens detail from both title and run number, ignores independent row buttons, and does not substitute missing runs", async () => {
    const fixture = makeTaskFixture(PROJ_A, 5);
    fixture.cards.push({
      key: "card:no-run",
      title: "실행 미연결 작업",
      run: null,
      card_state: "IDLE",
      project: PROJ_A,
    });
    const snapshot = await buildSnapshot([fixture]);
    const afOps: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.includes("/api/af/")) {
          afOps.push(`${init?.method ?? "GET"} ${url}`);
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderProjectHarness(createHttpClient("http://desk"));

    const title001 = await screen.findByTestId("af-card-title-card:001");
    expect(title001.tagName).toBe("BUTTON");
    const noRunTitle = screen.getByTestId("af-card-title-card:no-run");
    expect(noRunTitle.tagName).toBe("SPAN");
    expect(screen.queryByTestId("af-card-select-run-null")).toBeNull();

    const row001 = screen.getByTestId("af-card-card:001");
    const pauseBtn = within(row001).getByTestId("af-action-pause");
    expect(pauseBtn.closest("[data-af-nav-control]")).toBeNull();
    fireEvent.click(pauseBtn);
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();

    fireEvent.click(title001);
    const drawer = await screen.findByTestId("project-work-drawer");
    expect(within(drawer).getByText("Run 001")).toBeTruthy();
    expect(within(drawer).getByTestId("af-run-panel-title").textContent).toBe("작업 항목 001 점검");

    fireEvent.click(screen.getByTestId("af-run-panel-close"));
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).toBe(title001);

    const runBtn002 = screen.getByTestId("af-card-select-run-002");
    expect(runBtn002.className).toContain("pr-[var(--s3u)]");
    expect(runBtn002.className).toContain("min-h-11");
    fireEvent.click(runBtn002);
    const drawer2 = await screen.findByTestId("project-work-drawer");
    expect(within(drawer2).getByText("Run 002")).toBeTruthy();

    fireEvent.click(noRunTitle);
    expect(within(drawer2).getByText("Run 002")).toBeTruthy();
    expect(afOps.length).toBe(1);
  });

  it("reopens 047 on the very first click after topbar close, panel X, and Esc while restoring exact focus and scroll", async () => {
    const fixture = makeTaskFixture(PROJ_A, 120);
    const snapshot = await buildSnapshot([fixture]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderProjectHarness(createHttpClient("http://desk"));

    const title047 = await screen.findByTestId("af-card-title-card:047");
    const runBtn047 = screen.getByTestId("af-card-select-run-047");
    const scrollBox = screen.getByTestId("project-work-scroll");
    scrollBox.scrollTop = 360;
    fireEvent.scroll(scrollBox);

    fireEvent.click(title047);
    const drawer = await screen.findByTestId("project-work-drawer");
    expect(drawer.className).toContain("max-md:fixed");
    expect(drawer.className).toContain("max-md:inset-0");
    expect(drawer.className).toContain("max-md:bg-[var(--bg)]");
    expect(within(drawer).getByText("Run 047")).toBeTruthy();

    const topToggle = screen.getByTestId("project-work-drawer-toggle");
    expect(topToggle.className).not.toContain("max-md:hidden");
    expect(topToggle.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(topToggle);

    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).toBe(title047);
    expect(Math.abs(scrollBox.scrollTop - 360)).toBeLessThan(1);

    fireEvent.click(title047);
    expect(
      within(await screen.findByTestId("project-work-drawer")).getByText("Run 047"),
    ).toBeTruthy();

    fireEvent.click(screen.getByTestId("af-run-panel-close"));
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).toBe(title047);

    fireEvent.click(runBtn047);
    expect(
      within(await screen.findByTestId("project-work-drawer")).getByText("Run 047"),
    ).toBeTruthy();

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).toBe(runBtn047);
    expect(Math.abs(scrollBox.scrollTop - 360)).toBeLessThan(1);

    fireEvent.click(runBtn047);
    expect(
      within(await screen.findByTestId("project-work-drawer")).getByText("Run 047"),
    ).toBeTruthy();
  });

  it("falls back to a safe focusable element when the trigger item disappears on refresh, and matches by stable ID on reorder", async () => {
    const fixture = makeTaskFixture(PROJ_A, 3);
    const initialSnapshot = await buildSnapshot([fixture]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(initialSnapshot);
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const { queryClient } = renderProjectHarness(createHttpClient("http://desk"));

    const title002 = await screen.findByTestId("af-card-title-card:002");
    fireEvent.click(title002);
    expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();

    const reorderedSnapshot = await buildSnapshot([
      {
        ...fixture,
        cards: [...fixture.cards].reverse(),
      },
    ]);
    act(() => {
      queryClient.setQueryData(snapshotKey, reorderedSnapshot);
    });
    await waitFor(() => {
      const rows = screen.getByTestId("af-card-rows").querySelectorAll("[data-af-card-row]");
      expect(rows[0]?.getAttribute("data-af-card-key")).toBe("card:003");
    });

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).toBe(screen.getByTestId("af-card-title-card:002"));

    fireEvent.click(screen.getByTestId("af-card-title-card:002"));
    expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();

    const removedSnapshot = await buildSnapshot([
      {
        ...fixture,
        cards: fixture.cards.filter((c) => c.key !== "card:002"),
        runs: fixture.runs.filter((r) => r.run !== "002"),
      },
    ]);
    act(() => {
      queryClient.setQueryData(snapshotKey, removedSnapshot);
    });
    await waitFor(() => {
      expect(screen.queryByTestId("af-card-card:002")).toBeNull();
    });

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).not.toBe(document.body);
    expect(document.activeElement?.getAttribute("data-af-nav-control")).toBeTruthy();
  });
});

describe("Task search, anti-mis-selection, IME safety, and empty reset (G2)", () => {
  it("disambiguates same-title 047 and 107 without auto-opening multiple hits, respects IME, and resets empty search", async () => {
    const fixture = makeTaskFixture(PROJ_A, 120);
    const snapshot = await buildSnapshot([fixture]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderProjectHarness(createHttpClient("http://desk"));

    const searchInput = await screen.findByTestId<HTMLInputElement>("af-task-search-input");
    const stateSelect = screen.getByTestId<HTMLSelectElement>("af-task-state-filter");
    expect(screen.getByTestId("af-task-count").textContent).toBe("120");

    fireEvent.change(searchInput, { target: { value: "로그인 화면 검토" } });
    fireEvent.change(stateSelect, { target: { value: "NEEDS_YOU" } });
    expect(screen.getByTestId("af-task-count").textContent).toBe("2 / 120");

    const title047 = screen.getByTestId("af-card-title-card:047");
    const title107 = screen.getByTestId("af-card-title-card:107");

    searchInput.focus();
    fireEvent.keyDown(searchInput, { key: "Enter" });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(document.activeElement).toBe(title047);

    fireEvent.keyDown(title047, { key: "ArrowDown" });
    expect(document.activeElement).toBe(title107);

    fireEvent.click(title107);
    expect(
      within(await screen.findByTestId("project-work-drawer")).getByText("Run 107"),
    ).toBeTruthy();

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    expect(searchInput.value).toBe("로그인 화면 검토");
    expect(stateSelect.value).toBe("NEEDS_YOU");
    expect(document.activeElement).toBe(title107);

    fireEvent.change(searchInput, { target: { value: "107" } });
    fireEvent.keyDown(searchInput, { key: "Enter", keyCode: 229 });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();

    fireEvent.compositionStart(searchInput);
    fireEvent.keyDown(searchInput, { key: "Enter" });
    expect(screen.queryByTestId("project-work-drawer")).toBeNull();
    fireEvent.compositionEnd(searchInput);

    fireEvent.keyDown(searchInput, { key: "Enter" });
    expect(
      within(await screen.findByTestId("project-work-drawer")).getByText("Run 107"),
    ).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });

    fireEvent.change(stateSelect, { target: { value: "" } });
    fireEvent.change(searchInput, { target: { value: "PR #847" } });
    expect(screen.getByTestId("af-task-count").textContent).toBe("1 / 120");
    expect(screen.getByTestId("af-card-card:047")).toBeTruthy();

    fireEvent.change(searchInput, { target: { value: "존재하지 않는 작업" } });
    expect(screen.getByTestId("af-cards-search-empty")).toBeTruthy();
    fireEvent.click(screen.getByTestId("af-task-search-reset"));
    expect(searchInput.value).toBe("");
    expect(stateSelect.value).toBe("");
    expect(screen.getByTestId("af-task-count").textContent).toBe("120");
    expect(document.activeElement).toBe(searchInput);
  });
});

describe("Per-project/tab state persistence & safe read-only detail recovery (G3 · R1)", () => {
  it("isolates search, filter, and scroll per project and restores them across project and tab switches", async () => {
    const fixtureA = makeTaskFixture(PROJ_A, 20);
    const fixtureB = makeTaskFixture(PROJ_B, 10);
    const snapshot = await buildSnapshot([fixtureA, fixtureB]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const harness = renderProjectHarness(createHttpClient("http://desk"));
    const searchA = await screen.findByTestId<HTMLInputElement>("af-task-search-input");
    const filterA = screen.getByTestId<HTMLSelectElement>("af-task-state-filter");
    const scrollA = screen.getByTestId("project-work-scroll");

    fireEvent.change(searchA, { target: { value: "012" } });
    fireEvent.change(filterA, { target: { value: "READY_TO_MERGE" } });
    scrollA.scrollTop = 240;
    fireEvent.scroll(scrollA);

    harness.setHarness({ projectId: PROJ_B, tab: "work" });
    const searchB = await screen.findByTestId<HTMLInputElement>("af-task-search-input");
    const filterB = screen.getByTestId<HTMLSelectElement>("af-task-state-filter");
    const scrollB = screen.getByTestId("project-work-scroll");
    expect(searchB.value).toBe("");
    expect(filterB.value).toBe("");
    expect(scrollB.scrollTop).toBe(0);

    harness.setHarness({ projectId: PROJ_A, tab: "chat" });
    expect(await screen.findByTestId("project-chat-view")).toBeTruthy();

    harness.setHarness({ projectId: PROJ_A, tab: "work" });
    const restoredSearch = await screen.findByTestId<HTMLInputElement>("af-task-search-input");
    const restoredFilter = screen.getByTestId<HTMLSelectElement>("af-task-state-filter");
    const restoredScroll = screen.getByTestId("project-work-scroll");
    expect(restoredSearch.value).toBe("012");
    expect(restoredFilter.value).toBe("READY_TO_MERGE");
    expect(screen.getByTestId("af-card-card:012").getAttribute("data-run-done")).toBe("true");
    expect(Math.abs(restoredScroll.scrollTop - 240)).toBeLessThan(1);
  });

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

describe("Direct ?tab=github route entry and read-only issue/PR navigation (G1)", () => {
  it("parses ?tab=github via real router, lands on GitHub list without scrolling tasks, opens exact issue/PR details by ID, and sends zero writes", async () => {
    const fixture = makeTaskFixture(PROJ_A, 120);
    const baseSnapshot = await buildSnapshot([fixture]);
    const githubProjectBase = baseSnapshot.projects.find((p) => p.id === PROJ_A);
    if (!githubProjectBase) throw new Error("Expected project A in snapshot");
    const githubSnapshot = Snapshot.parse({
      ...baseSnapshot,
      roleSessions: {
        orchestrator: baseSnapshot.roleSessions?.orchestrator ?? "s-orchestrator",
        pms: {
          ...baseSnapshot.roleSessions?.pms,
          [PROJ_A]: "s-pm-atlas-a",
        },
      },
      projects: baseSnapshot.projects.map((p) =>
        p.id === PROJ_A
          ? {
              ...p,
              kind: "github" as const,
              github: {
                owner: "acme",
                repo: "atlas-api",
                remoteUrl: "https://github.com/acme/atlas-api.git",
                defaultBranch: "main",
              },
            }
          : p,
      ),
    });

    const fixtureIssues: GithubIssue[] = [
      {
        projectId: PROJ_A,
        number: 2003,
        title: "Direct route issue telemetry check",
        state: "open",
        url: "https://github.com/acme/atlas-api/issues/2003",
        labels: ["bug", "ui"],
        author: "haneul",
        body: "Body for issue #2003",
        comments: 0,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        closedAt: null,
        sessionIds: [],
      },
      {
        projectId: PROJ_A,
        number: 2002,
        title: "Direct route filter restoration",
        state: "open",
        url: "https://github.com/acme/atlas-api/issues/2002",
        labels: ["enhancement"],
        author: "min",
        body: "Body for issue #2002",
        comments: 0,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        closedAt: null,
        sessionIds: [],
      },
      {
        projectId: PROJ_A,
        number: 2001,
        title: "Direct route target issue alpha",
        state: "open",
        url: "https://github.com/acme/atlas-api/issues/2001",
        labels: ["bug"],
        author: "haneul",
        body: "Body for issue #2001",
        comments: 1,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        closedAt: null,
        sessionIds: [],
      },
    ];

    const fixturePrs: GithubPr[] = [
      {
        id: `${PROJ_A}:4002`,
        projectId: PROJ_A,
        number: 4002,
        title: "Refactor search debounce handling",
        state: "open",
        url: "https://github.com/acme/atlas-api/pull/4002",
        author: "jun",
        headBranch: "feat/pr-4002",
        baseBranch: "main",
        headSha: "sha-4002",
        checks: { state: "success", total: 1, passed: 1, failed: 0, pending: 0, checks: [] },
        reviewDecision: "approved",
        reviews: [],
        mergeable: "mergeable",
        linkedIssues: [],
        commits: [],
        sessionId: null,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        mergedAt: null,
        closedAt: null,
      },
      {
        id: `${PROJ_A}:4001`,
        projectId: PROJ_A,
        number: 4001,
        title: "Direct route target PR beta",
        state: "open",
        url: "https://github.com/acme/atlas-api/pull/4001",
        author: "yoon",
        headBranch: "feat/pr-4001",
        baseBranch: "main",
        headSha: "sha-4001",
        checks: { state: "success", total: 1, passed: 1, failed: 0, pending: 0, checks: [] },
        reviewDecision: "review_required",
        reviews: [],
        mergeable: "mergeable",
        linkedIssues: [],
        commits: [],
        sessionId: null,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        mergedAt: null,
        closedAt: null,
      },
    ];

    const ghConnection = { connected: true, source: "gh" as const, login: "tester", message: null };
    const ghSync = {
      projectId: PROJ_A,
      lastSyncAt: "2026-12-14T00:00:00.000Z",
      lastError: null,
      intervalMs: 60_000,
      nextSyncAt: "2026-12-14T00:01:00.000Z",
    };

    const requests: Array<{ method: string; url: string }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
        const url =
          typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
        const method = (
          init?.method ?? (input instanceof Request ? input.method : "GET")
        ).toUpperCase();
        requests.push({ method, url });
        const parsedUrl = new URL(url, "http://desk");
        const path = parsedUrl.pathname;

        if (path === "/api/snapshot") return Response.json(githubSnapshot);
        if (path === `/api/projects/${PROJ_A}/github/issues`) {
          return Response.json({ connection: ghConnection, sync: ghSync, issues: fixtureIssues });
        }
        if (path === `/api/projects/${PROJ_A}/github/prs`) {
          return Response.json({ connection: ghConnection, sync: ghSync, prs: fixturePrs });
        }
        const issueMatch = path.match(new RegExp(`^/api/projects/${PROJ_A}/github/issues/(\\d+)$`));
        if (issueMatch) {
          const num = Number(issueMatch[1]);
          const found = fixtureIssues.find((i) => i.number === num);
          if (!found) return new Response("not found", { status: 404 });
          return Response.json({ ...found, recentComments: [] });
        }
        if (path.startsWith("/api/prs/")) {
          const prId = decodeURIComponent(path.slice("/api/prs/".length));
          const found = fixturePrs.find((p) => p.id === prId);
          if (!found) return new Response("not found", { status: 404 });
          return Response.json({
            ...found,
            body: `Details for #${found.number}`,
            additions: 12,
            deletions: 4,
            changedFiles: 1,
            files: [],
          });
        }
        if (path === `/api/orchestration/projects/${PROJ_A}/status`) {
          return Response.json({
            project: {
              id: PROJ_A,
              name: githubProjectBase.name,
              kind: "github",
              mode: "assisted",
            },
            running: [],
            queued: [],
            scheduled: [],
            inbox: { open: 0, items: [] },
            recent: [],
            factory: null,
          });
        }
        if (path === "/api/orchestration/notices") return Response.json([]);
        if (path === "/api/host/status") {
          return Response.json({
            hostId: "local-host",
            mode: "normal",
            healthy: true,
            updatedAt: "2026-12-14T00:00:00.000Z",
          });
        }
        if (path === "/api/updates") {
          return Response.json({
            currentVersion: "0.2.0",
            latestVersion: null,
            updateAvailable: false,
            checkedAt: "2026-12-14T00:00:00.000Z",
          });
        }
        return Response.json({});
      }),
    );

    const httpClient = createHttpClient("http://desk");
    const client: CodeDenClient = {
      ...httpClient,
      subscribe: () => () => {},
      onConnectionChange: () => () => {},
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createAppRouter(
      createMemoryHistory({ initialEntries: [`/projects/${PROJ_A}?tab=github`] }),
    );

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    expect(await screen.findByTestId("project-github")).toBeTruthy();
    expect(router.state.location.pathname).toBe(`/projects/${PROJ_A}`);
    expect(router.state.location.search).toEqual({ tab: "github" });

    expect(screen.getByTestId("github-tab-issues").getAttribute("aria-selected")).toBe("true");
    expect(screen.getByTestId("work-section-tab-tasks").getAttribute("aria-selected")).toBe(
      "false",
    );
    expect(screen.queryByTestId("af-card-list")).toBeNull();
    expect(screen.getByTestId("project-work-scroll").scrollTop).toBe(0);

    const initialIssueRows = await screen.findAllByTestId("github-issue-row");
    expect(initialIssueRows.map((row) => row.getAttribute("data-item-id"))).toEqual(
      fixtureIssues.map((item) => String(item.number)),
    );

    const targetIssue = fixtureIssues.find((item) => item.number === 2001);
    if (!targetIssue) throw new Error("Expected fixture issue #2001");
    fireEvent.click(screen.getByTestId(`issue-detail-open-${targetIssue.number}`));
    const issueDialog = await screen.findByTestId("issue-detail-dialog");
    const issueDetails = await within(issueDialog).findByTestId("issue-details");
    expect(issueDetails.getAttribute("data-issue-number")).toBe(String(targetIssue.number));
    expect(issueDetails.textContent).toContain(targetIssue.title);

    fireEvent.keyDown(issueDialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("issue-detail-dialog")).toBeNull());

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    const prRows = await screen.findAllByTestId("github-pr-row");
    expect(prRows.map((row) => row.getAttribute("data-item-id"))).toEqual(
      fixturePrs.map((item) => item.id),
    );

    const targetPr = fixturePrs.find((item) => item.number === 4001);
    if (!targetPr) throw new Error("Expected fixture PR #4001");
    const targetPrRow = prRows.find((row) => row.getAttribute("data-item-id") === targetPr.id);
    if (!targetPrRow) throw new Error("Expected rendered row for fixture PR #4001");
    fireEvent.click(targetPrRow);

    const prDialog = await screen.findByTestId("pr-detail-dialog");
    const prDetails = await within(prDialog).findByTestId("pr-details");
    expect(prDetails.textContent).toContain(`#${targetPr.number}`);
    expect(prDetails.textContent).toContain(targetPr.title);

    fireEvent.keyDown(prDialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByTestId("pr-detail-dialog")).toBeNull());

    expect(
      requests.some(
        (r) => r.method === "GET" && r.url.includes(`/api/projects/${PROJ_A}/github/issues/2001`),
      ),
    ).toBe(true);
    expect(
      requests.some(
        (r) => r.method === "GET" && r.url.includes(`/api/prs/${encodeURIComponent(targetPr.id)}`),
      ),
    ).toBe(true);

    const mutatingRequests = requests.filter((r) =>
      ["POST", "PUT", "PATCH", "DELETE"].includes(r.method),
    );
    expect(mutatingRequests).toEqual([]);
  });

  it("clears archived search state when switching from ?tab=work&archived=true to Issues or PRs while preserving Tasks normal/archived toggle, reload, direct links, scroll, and zero writes", async () => {
    const fixtureA = makeTaskFixture(PROJ_A, 12);
    const baseSnapshot = await buildSnapshot([fixtureA]);
    const githubProjectBase = baseSnapshot.projects.find((p) => p.id === PROJ_A);
    if (!githubProjectBase) throw new Error("Expected PROJ_A in base snapshot");
    const githubSnapshot = Snapshot.parse({
      ...baseSnapshot,
      settings: {
        ...baseSnapshot.settings,
        appearance: {
          ...baseSnapshot.settings.appearance,
          language: "ko",
        },
      },
      archivedSessionCounts: { [PROJ_A]: 1 },
      roleSessions: {
        orchestrator: baseSnapshot.roleSessions?.orchestrator ?? "s-orchestrator",
        pms: {
          ...baseSnapshot.roleSessions?.pms,
          [PROJ_A]: "s-pm-atlas-a",
        },
      },
      projects: baseSnapshot.projects.map((p) =>
        p.id === PROJ_A
          ? {
              ...p,
              kind: "github" as const,
              github: {
                owner: "acme",
                repo: "atlas-api",
                remoteUrl: "https://github.com/acme/atlas-api.git",
                defaultBranch: "main",
              },
            }
          : p,
      ),
    });

    const fixtureIssues: GithubIssue[] = [
      {
        projectId: PROJ_A,
        number: 2002,
        title: "Archived switch issue beta",
        state: "open",
        url: "https://github.com/acme/atlas-api/issues/2002",
        labels: ["bug"],
        author: "haneul",
        body: "Body #2002",
        comments: 0,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        closedAt: null,
        sessionIds: [],
      },
      {
        projectId: PROJ_A,
        number: 2001,
        title: "Archived switch issue alpha",
        state: "open",
        url: "https://github.com/acme/atlas-api/issues/2001",
        labels: ["enhancement"],
        author: "min",
        body: "Body #2001",
        comments: 0,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        closedAt: null,
        sessionIds: [],
      },
    ];

    const fixturePrs: GithubPr[] = [
      {
        id: `${PROJ_A}:4001`,
        projectId: PROJ_A,
        number: 4001,
        title: "Archived switch PR alpha",
        state: "open",
        url: "https://github.com/acme/atlas-api/pull/4001",
        author: "jun",
        headBranch: "feat/pr-4001",
        baseBranch: "main",
        headSha: "sha-4001",
        checks: { state: "success", total: 1, passed: 1, failed: 0, pending: 0, checks: [] },
        reviewDecision: "approved",
        reviews: [],
        mergeable: "mergeable",
        linkedIssues: [],
        commits: [],
        sessionId: null,
        createdAt: "2026-12-10T00:00:00.000Z",
        updatedAt: "2026-12-12T00:00:00.000Z",
        mergedAt: null,
        closedAt: null,
      },
    ];

    const ghConnection = { connected: true, source: "gh" as const, login: "tester", message: null };
    const ghSync = {
      projectId: PROJ_A,
      lastSyncAt: "2026-12-14T00:00:00.000Z",
      lastError: null,
      intervalMs: 60_000,
      nextSyncAt: "2026-12-14T00:01:00.000Z",
    };

    const requests: Array<{ method: string; url: string }> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
        const url =
          typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
        const method = (
          init?.method ?? (input instanceof Request ? input.method : "GET")
        ).toUpperCase();
        requests.push({ method, url });
        const parsedUrl = new URL(url, "http://desk");
        const path = parsedUrl.pathname;

        if (path === "/api/snapshot") return Response.json(githubSnapshot);
        if (path === `/api/projects/${PROJ_A}/sessions/archived`) {
          return Response.json({ sessions: [], nextCursor: null });
        }
        if (path === `/api/projects/${PROJ_A}/github/issues`) {
          return Response.json({ connection: ghConnection, sync: ghSync, issues: fixtureIssues });
        }
        if (path === `/api/projects/${PROJ_A}/github/prs`) {
          return Response.json({ connection: ghConnection, sync: ghSync, prs: fixturePrs });
        }
        if (path === `/api/orchestration/projects/${PROJ_A}/status`) {
          return Response.json({
            project: {
              id: PROJ_A,
              name: githubProjectBase.name,
              kind: "github",
              mode: "assisted",
            },
            running: [],
            queued: [],
            scheduled: [],
            inbox: { open: 0, items: [] },
            recent: [],
            factory: null,
          });
        }
        if (path === "/api/orchestration/notices") return Response.json([]);
        if (path === "/api/host/status") {
          return Response.json({
            hostId: "local-host",
            mode: "normal",
            healthy: true,
            updatedAt: "2026-12-14T00:00:00.000Z",
          });
        }
        if (path === "/api/updates") {
          return Response.json({
            currentVersion: "0.2.0",
            latestVersion: null,
            updateAvailable: false,
            checkedAt: "2026-12-14T00:00:00.000Z",
          });
        }
        return Response.json({});
      }),
    );

    const makeClient = (): CodeDenClient => {
      const httpClient = createHttpClient("http://desk");
      return {
        ...httpClient,
        subscribe: () => () => {},
        onConnectionChange: () => () => {},
      };
    };

    const mountAt = (entry: string) => {
      const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      const router = createAppRouter(createMemoryHistory({ initialEntries: [entry] }));
      const view = render(
        <ClientProvider client={makeClient()}>
          <QueryClientProvider client={queryClient}>
            <TooltipProvider>
              <RouterProvider router={router} />
            </TooltipProvider>
          </QueryClientProvider>
        </ClientProvider>,
      );
      return { view, router };
    };

    const archivedTabName = /^보관됨 · /;
    const activeTabName = /^활성 · /;

    const first = mountAt(`/projects/${PROJ_A}?tab=work&archived=true`);
    expect(await screen.findByTestId("af-card-list")).toBeTruthy();
    expect(first.router.state.location.search).toEqual({ tab: "work", archived: true });
    expect(screen.getByTestId("work-section-tab-tasks").getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("tab", { name: archivedTabName }).getAttribute("aria-selected")).toBe(
      "true",
    );

    fireEvent.click(screen.getByTestId("github-tab-issues"));
    expect(await screen.findByTestId("project-github")).toBeTruthy();
    await waitFor(() => {
      expect(first.router.state.location.search).toEqual({ tab: "work" });
      expect(screen.getByTestId("github-tab-issues").getAttribute("aria-selected")).toBe("true");
      expect(screen.getByTestId("work-section-tab-tasks").getAttribute("aria-selected")).toBe(
        "false",
      );
      expect(screen.queryByTestId("af-card-list")).toBeNull();
    });
    expect(await screen.findAllByTestId("github-issue-row")).toHaveLength(2);

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    expect(await screen.findAllByTestId("github-pr-row")).toHaveLength(1);
    expect(first.router.state.location.search).toEqual({ tab: "work" });
    expect(screen.getByTestId("github-tab-prs").getAttribute("aria-selected")).toBe("true");

    fireEvent.click(screen.getByTestId("work-section-tab-tasks"));
    expect(await screen.findByTestId("af-card-list")).toBeTruthy();
    expect(first.router.state.location.search).toEqual({ tab: "work" });
    expect(screen.getByRole("tab", { name: activeTabName }).getAttribute("aria-selected")).toBe(
      "true",
    );
    expect(screen.getByRole("tab", { name: archivedTabName }).getAttribute("aria-selected")).toBe(
      "false",
    );

    const scrollBox = screen.getByTestId("project-work-scroll");
    scrollBox.scrollTop = 280;
    fireEvent.scroll(scrollBox);
    fireEvent.click(screen.getByTestId("github-tab-issues"));
    expect(await screen.findByTestId("project-github")).toBeTruthy();
    fireEvent.click(screen.getByTestId("work-section-tab-tasks"));
    expect(await screen.findByTestId("af-card-list")).toBeTruthy();
    await waitFor(() => expect(screen.getByTestId("project-work-scroll").scrollTop).toBe(280));

    fireEvent.click(screen.getByRole("tab", { name: archivedTabName }));
    await waitFor(() => {
      expect(first.router.state.location.search).toEqual({ tab: "work", archived: true });
      expect(screen.getByRole("tab", { name: archivedTabName }).getAttribute("aria-selected")).toBe(
        "true",
      );
    });

    fireEvent.click(screen.getByTestId("github-tab-prs"));
    expect(await screen.findByTestId("project-github")).toBeTruthy();
    await waitFor(() => {
      expect(first.router.state.location.search).toEqual({ tab: "work" });
      expect(screen.getByTestId("github-tab-prs").getAttribute("aria-selected")).toBe("true");
      expect(screen.queryByTestId("af-card-list")).toBeNull();
    });
    expect(await screen.findAllByTestId("github-pr-row")).toHaveLength(1);

    const urlAfterSwitch = first.router.state.location.href;
    first.view.unmount();

    const directArchivedWithStaleGithubMemory = mountAt(
      `/projects/${PROJ_A}?tab=work&archived=true`,
    );
    expect(await screen.findByTestId("af-card-list")).toBeTruthy();
    expect(directArchivedWithStaleGithubMemory.router.state.location.search).toEqual({
      tab: "work",
      archived: true,
    });
    expect(screen.getByRole("tab", { name: archivedTabName }).getAttribute("aria-selected")).toBe(
      "true",
    );
    fireEvent.click(screen.getByRole("tab", { name: activeTabName }));
    await waitFor(() => {
      expect(directArchivedWithStaleGithubMemory.router.state.location.search).toEqual({
        tab: "work",
      });
      expect(screen.getByRole("tab", { name: activeTabName }).getAttribute("aria-selected")).toBe(
        "true",
      );
    });
    expect(screen.getByTestId("af-card-list")).toBeTruthy();
    expect(screen.queryByTestId("project-github")).toBeNull();
    directArchivedWithStaleGithubMemory.view.unmount();

    resetProjectNavigationState();
    const reloaded = mountAt(urlAfterSwitch);
    expect(await screen.findByTestId("af-card-list")).toBeTruthy();
    expect(reloaded.router.state.location.search).toEqual({ tab: "work" });
    expect(screen.getByRole("tab", { name: activeTabName }).getAttribute("aria-selected")).toBe(
      "true",
    );
    reloaded.view.unmount();

    resetProjectNavigationState();
    const directGithub = mountAt(`/projects/${PROJ_A}?tab=github`);
    expect(await screen.findByTestId("project-github")).toBeTruthy();
    expect(directGithub.router.state.location.search).toEqual({ tab: "github" });
    expect(screen.getByTestId("github-tab-issues").getAttribute("aria-selected")).toBe("true");
    expect(screen.queryByTestId("af-card-list")).toBeNull();
    directGithub.view.unmount();

    const mutatingRequests = requests.filter((r) =>
      ["POST", "PUT", "PATCH", "DELETE"].includes(r.method),
    );
    expect(mutatingRequests).toEqual([]);
  });

  it("restores exact pre-drawer scroll across repeated desktop reflows, disables overflowAnchor during close, and cancels stale rAFs on rapid reopen", async () => {
    const fixture = makeTaskFixture(PROJ_A, 120);
    const snapshot = await buildSnapshot([fixture]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const rafQueue: Array<{ id: number; cb: FrameRequestCallback; cancelled: boolean }> = [];
    let nextRafId = 1;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      const id = nextRafId;
      nextRafId += 1;
      rafQueue.push({ id, cb, cancelled: false });
      return id;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
      const entry = rafQueue.find((item) => item.id === id);
      if (entry) entry.cancelled = true;
    });
    const flushOneFrame = () => {
      const batch = rafQueue.splice(0, rafQueue.length);
      for (const item of batch) {
        if (!item.cancelled) {
          item.cb(16);
        }
      }
    };

    renderProjectHarness(createHttpClient("http://desk"));

    const runBtn047 = await screen.findByTestId("af-card-select-run-047");
    const scrollBox = screen.getByTestId("project-work-scroll");
    const topToggle = screen.getByTestId("project-work-drawer-toggle");

    scrollBox.scrollTop = 5280;
    fireEvent.scroll(scrollBox);

    const methods = ["topbar", "panel-x", "Escape"] as const;
    for (let rep = 1; rep <= 3; rep += 1) {
      for (const method of methods) {
        expect(scrollBox.scrollTop).toBe(5280);
        fireEvent.click(runBtn047);
        expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();

        scrollBox.scrollTop = 5280 + 909;
        fireEvent.scroll(scrollBox);
        expect(useAfTaskNavStore.getState().byProject[PROJ_A]?.scrollTop).toBe(5280);

        if (method === "topbar") {
          fireEvent.click(topToggle);
        } else if (method === "panel-x") {
          fireEvent.click(screen.getByTestId("af-run-panel-close"));
        } else {
          fireEvent.keyDown(document, { key: "Escape" });
        }

        expect(screen.queryByTestId("project-work-drawer")).toBeNull();
        expect(scrollBox.style.overflowAnchor).toBe("none");
        expect(scrollBox.scrollTop).toBe(5280);
        expect(document.activeElement).toBe(runBtn047);

        flushOneFrame();
        scrollBox.scrollTop = 5280 + 442;
        flushOneFrame();

        expect(scrollBox.scrollTop).toBe(5280);
        expect(scrollBox.style.overflowAnchor).toBe("");
        expect(document.activeElement).toBe(runBtn047);

        fireEvent.click(runBtn047);
        expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();
        scrollBox.scrollTop = 5280 + 909;
        fireEvent.scroll(scrollBox);

        fireEvent.click(screen.getByTestId("af-run-panel-close"));
        flushOneFrame();
        flushOneFrame();
        expect(scrollBox.scrollTop).toBe(5280);
      }
    }

    fireEvent.click(runBtn047);
    expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();
    fireEvent.click(topToggle);
    expect(scrollBox.style.overflowAnchor).toBe("none");

    fireEvent.wheel(scrollBox);
    expect(scrollBox.style.overflowAnchor).toBe("");
    scrollBox.scrollTop = 6100;
    fireEvent.scroll(scrollBox);
    flushOneFrame();
    flushOneFrame();
    expect(scrollBox.scrollTop).toBe(6100);

    fireEvent.click(topToggle);
    expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();
    scrollBox.scrollTop = 6100 + 909;
    fireEvent.scroll(scrollBox);
    fireEvent.click(topToggle);
    flushOneFrame();
    flushOneFrame();
    expect(scrollBox.scrollTop).toBe(6100);
  });

  it("keeps run-button geometry transform-free and preserves exact 5871 scrollTop across Escape -> rep2 topbar -> rep3 topbar and in-drawer run switch", async () => {
    const fixture = makeTaskFixture(PROJ_A, 120);
    const snapshot = await buildSnapshot([fixture]);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const rafQueue: Array<{ id: number; cb: FrameRequestCallback; cancelled: boolean }> = [];
    let nextRafId = 1;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
      const id = nextRafId;
      nextRafId += 1;
      rafQueue.push({ id, cb, cancelled: false });
      return id;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
      const entry = rafQueue.find((item) => item.id === id);
      if (entry) entry.cancelled = true;
    });
    const flushOneFrame = () => {
      const batch = rafQueue.splice(0, rafQueue.length);
      for (const item of batch) {
        if (!item.cancelled) {
          item.cb(16);
        }
      }
    };

    renderProjectHarness(createHttpClient("http://desk"));

    const runBtn047 = await screen.findByTestId("af-card-select-run-047");
    const runBtn048 = screen.getByTestId("af-card-select-run-048");
    const scrollBox = screen.getByTestId("project-work-scroll");
    const topToggle = screen.getByTestId("project-work-drawer-toggle");

    const runBtnClasses = runBtn047.className.split(/\s+/);
    expect(runBtnClasses).toContain("chip");
    expect(runBtnClasses).not.toContain("ds-press");
    expect(runBtnClasses).toContain("transform-none");
    expect(runBtnClasses).toContain("hover:transform-none");
    expect(runBtnClasses).toContain("active:transform-none");
    expect(runBtnClasses).toContain("transition-[background-color,color,box-shadow]");
    expect(runBtnClasses).toContain("pr-[var(--s3u)]");
    expect(runBtnClasses).toContain("min-h-11");
    expect(runBtnClasses).toContain("md:min-h-8");

    const focusSpy = vi.spyOn(runBtn047, "focus");

    scrollBox.scrollTop = 5871;
    fireEvent.scroll(scrollBox);

    const runCycle = async (closeVia: "Escape" | "topbar") => {
      fireEvent.click(runBtn047);
      expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();
      scrollBox.scrollTop = 6797;
      fireEvent.scroll(scrollBox);
      expect(useAfTaskNavStore.getState().byProject[PROJ_A]?.scrollTop).toBe(5871);

      if (closeVia === "Escape") {
        fireEvent.keyDown(document, { key: "Escape" });
      } else {
        fireEvent.click(topToggle);
      }

      expect(screen.queryByTestId("project-work-drawer")).toBeNull();
      expect(scrollBox.style.overflowAnchor).toBe("none");
      expect(Math.abs(scrollBox.scrollTop - 5871)).toBeLessThan(1);
      expect(document.activeElement).toBe(runBtn047);

      flushOneFrame();
      scrollBox.scrollTop = 5429;
      flushOneFrame();

      expect(Math.abs(scrollBox.scrollTop - 5871)).toBeLessThan(1);
      expect(scrollBox.style.overflowAnchor).toBe("");
      expect(document.activeElement).toBe(runBtn047);

      fireEvent.click(runBtn047);
      expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();
      scrollBox.scrollTop = 6797;
      fireEvent.scroll(scrollBox);
      fireEvent.click(screen.getByTestId("af-run-panel-close"));
      flushOneFrame();
      flushOneFrame();
      expect(Math.abs(scrollBox.scrollTop - 5871)).toBeLessThan(1);
    };

    await runCycle("Escape");
    await runCycle("topbar");
    await runCycle("topbar");

    expect(focusSpy).toHaveBeenCalled();
    for (const call of focusSpy.mock.calls) {
      expect(call[0]).toEqual({ preventScroll: true });
    }

    fireEvent.click(runBtn047);
    expect(await screen.findByTestId("project-work-drawer")).toBeTruthy();
    scrollBox.scrollTop = 6797;
    fireEvent.scroll(scrollBox);
    fireEvent.click(runBtn048);
    expect(within(screen.getByTestId("project-work-drawer")).getByText("Run 048")).toBeTruthy();
    expect(useAfTaskNavStore.getState().byProject[PROJ_A]?.scrollTop).toBe(5871);
    fireEvent.click(topToggle);
    flushOneFrame();
    flushOneFrame();
    expect(Math.abs(scrollBox.scrollTop - 5871)).toBeLessThan(1);
    expect(document.activeElement).toBe(runBtn048);
  });
});
