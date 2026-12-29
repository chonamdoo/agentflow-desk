import {
  type Artifact,
  LIVE_SURFACE_CONTRACT_SCHEMA,
  type LiveSurfaceListResponse,
  type RunnerRecord,
  type SessionFlowResponse,
  type SessionGithubResponse,
  type SessionWorkItem,
  type Snapshot,
  type UpdateProjectRequest,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { TooltipProvider } from "@/components/ui/tooltip";
import { LiveSurfaceMirrorHost } from "@/components/live-surface/live-surface-mirror";
import { ArtifactsPanel } from "@/components/workbench/artifacts-panel";
import { FlowDetailDialog } from "@/components/workbench/flow-detail-dialog";
import { RightPanel, SessionRightStack } from "@/components/workbench/right-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import { useLiveSurfaceStore } from "@/stores/live-surface";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";

const SESSION_ID = "s-checkout";
const SECOND_SESSION_ID = "s-billing";

function makeWorkItem(
  id: string,
  status: SessionWorkItem["status"],
  title: string,
): SessionWorkItem {
  return {
    id,
    sessionId: SESSION_ID,
    projectId: "p-storefront",
    originTurnSeq: 1,
    title,
    assignee: null,
    dependsOn: [],
    verbatimConstraint: null,
    status,
    evidenceRef: status === "verified_done" ? "ev-1" : null,
    revision: 1,
    pinned: false,
    humanProtected: false,
    createdAt: "2026-12-28T00:00:00.000Z",
    updatedAt: "2026-12-28T00:00:00.000Z",
  };
}

function makeWorkItemsResponse(sessionId: string, workItems: SessionWorkItem[]) {
  return {
    sessionId,
    workItems,
    completionAuthority: "run_done_only",
    isRunDoneTruth: false as const,
  };
}

function makeArtifact(id: string, name: string, kind: Artifact["kind"] = "file"): Artifact {
  return {
    id,
    kind,
    name,
    mediaType: kind === "image" ? "image/png" : "text/plain",
    path: `artifacts/${name}`,
    sizeBytes: 1024,
    sha256: null,
    projectId: "p-storefront",
    sessionId: SESSION_ID,
    threadId: "t-checkout",
    itemId: null,
    createdAt: "2026-12-28T00:00:00.000Z",
    isExecutable: false,
  };
}

function makeLiveSurfacePayload(displayName: string): LiveSurfaceListResponse {
  return {
    mobileSingleSurfaceEnforced: true,
    surfaces: [
      {
        surfaceId: "surf-1",
        sessionId: SESSION_ID,
        kind: "android",
        state: "live",
        displayName,
        actions: {
          tap: true,
          swipe: true,
          unicodeText: true,
          home: true,
          back: true,
          enter: true,
        },
        controlEpoch: 1,
        controlOwner: "none",
        canControl: true,
        activeViewers: 0,
        generation: 1,
      },
    ],
  };
}

function makeRemoteRunner(): RunnerRecord {
  return {
    id: "run-remote-1",
    backend: "docker",
    home: false,
    runnerId: "sandbox-alpha",
    sandboxRef: "ctr-1",
    projectId: "p-storefront",
    sessionId: null,
    state: "connected",
    version: "1.0.0",
    imageVersion: "1",
    createdAt: "2026-12-28T00:00:00.000Z",
    lastSeenAt: "2026-12-28T00:00:00.000Z",
    lastError: null,
  };
}

function createOverviewClient(opts?: {
  additions?: number;
  deletions?: number;
  diffMode?: "measured" | "null" | "error";
  github?: SessionGithubResponse;
  withLiveCapabilities?: boolean;
  hostMode?: string;
  onUpdateProject?: (projectId: string, patch: UpdateProjectRequest) => void;
}): CodeDenClient {
  const base = createMockClient();
  const additions = opts?.additions ?? 42;
  const deletions = opts?.deletions ?? 17;
  const diffMode = opts?.diffMode ?? "measured";
  const withLive = opts?.withLiveCapabilities ?? false;
  const hostMode = opts?.hostMode ?? "loopback";
  return {
    ...base,
    kind: "http",
    diagnostics: {
      ...base.diagnostics,
      getRealtimeAuthContext: async () => ({ mode: hostMode, remote: hostMode !== "loopback" }),
    },
    executionBackends: async () => ({
      backends: [
        {
          id: "local",
          backend: "local",
          available: true,
          code: "ok",
          version: "1.0.0",
          label: "Local",
          reason: null,
          fix: null,
        },
        {
          id: "docker",
          backend: "docker",
          available: true,
          code: "ok",
          version: "27.0.0",
          label: "Docker Sandbox",
          reason: null,
          fix: null,
        },
      ],
    }),
    updateProject: async (projectId, patch) => {
      opts?.onUpdateProject?.(projectId, patch);
      return base.updateProject(projectId, patch);
    },
    getSnapshot: async (): Promise<Snapshot> => {
      const snap = await base.getSnapshot();
      const sourceSession = snap.sessions.find((s) => s.id === SESSION_ID) ?? snap.sessions[0];
      const sessions =
        sourceSession && !snap.sessions.some((s) => s.id === SECOND_SESSION_ID)
          ? [
              ...snap.sessions,
              { ...sourceSession, id: SECOND_SESSION_ID, title: "Second session" },
            ]
          : snap.sessions;
      const baseSnap = { ...snap, sessions };
      if (!withLive) return baseSnap;
      return {
        ...baseSnap,
        capabilities: {
          schema: LIVE_SURFACE_CONTRACT_SCHEMA,
          items: {
            "live.surface": { state: "available", reason: null },
            "live.android": { state: "available", reason: null },
            "live.remote_control": { state: "available", reason: null },
          },
        } as unknown as Snapshot["capabilities"],
      };
    },
    gitStatus: async () => ({
      branch: "feat/test",
      baseBranch: "main",
      ahead: 0,
      behind: 0,
      files: [{ path: "src/app.ts", status: "M" }],
    }),
    getDiff: async () => {
      if (diffMode === "error") {
        throw new Error("diff unavailable");
      }
      if (diffMode === "null") {
        return null as unknown as Awaited<ReturnType<CodeDenClient["getDiff"]>>;
      }
      return {
        scope: { kind: "session" },
        files: [
          {
            path: "src/app.ts",
            change: "modify",
            additions,
            deletions,
            binary: false,
            patch: "@@ -1 +1 @@\n-old\n+new\n",
          },
        ],
        turns: [],
      };
    },
    github: {
      ...base.github,
      session: async () =>
        opts?.github ?? {
          connection: {
            connected: true,
            source: "gh",
            login: "tester",
            message: null,
          },
          issue: {
            number: 123,
            url: "https://github.com/org/repo/issues/123",
            title: "Wire overview card",
          },
          pr: null,
        },
    },
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function renderWithAppRouter(ui: React.ReactElement, client: CodeDenClient) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  const rootRoute = createRootRoute({ component: () => <Outlet /> });
  const indexRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => ui,
  });
  const channelsRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/channels",
    component: () => <div data-testid="channels-page">Channels</div>,
  });
  const sessionRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/sessions/$sessionId",
    component: () => <div data-testid="session-page">Session</div>,
  });
  const history = createMemoryHistory({ initialEntries: ["/"] });
  const router = createRouter({
    routeTree: rootRoute.addChildren([indexRoute, channelsRoute, sessionRoute]),
    history,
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
  return { ...view, router, queryClient };
}

beforeEach(() => {
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useLayoutStore.setState({ rightTab: "details", rightOpen: true });
    useConnectionStore.setState({
      disconnected: false,
      hostResources: null,
      hostServers: [
        {
          port: 3000,
          host: "127.0.0.1",
          source: "project",
          projectId: "p-storefront",
          label: "Vite Dev",
          url: "http://127.0.0.1:3000",
        },
      ],
      hostServersLoaded: true,
      runners: [],
      viewOnly: false,
    });
  });
});

afterEach(() => {
  useLiveSurfaceStore.getState().closeMirror();
  vi.unstubAllGlobals();
});

describe("O2 Web Right Overview Card (8/8 wiring)", () => {
  it("renders all 8 real-data rows with O1 flow contract and handles navigation/dialogs cleanly", async () => {
    const initialFlow: SessionFlowResponse = {
      sessionId: SESSION_ID,
      editable: true,
      steps: [
        {
          id: "st-1",
          label: "설계 확인",
          status: "waiting_human",
          ownerKind: "human",
          ownerName: "나",
          providerId: null,
        },
        {
          id: "st-2",
          label: "코드 작성",
          status: "active",
          ownerKind: "provider",
          ownerName: "Gemini",
          providerId: "gemini",
        },
      ],
    };
    let savedFlowBody: unknown = null;
    const updatedProjectCalls: Array<{ projectId: string; patch: UpdateProjectRequest }> = [];
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        if (init?.method === "PATCH") {
          const parsed = JSON.parse(String(init.body ?? "{}")) as {
            steps: SessionFlowResponse["steps"];
          };
          savedFlowBody = parsed;
          return jsonResponse({ sessionId: SESSION_ID, editable: true, steps: parsed.steps });
        }
        return jsonResponse(initialFlow);
      }
      if (url.includes("/api/artifacts?")) {
        return jsonResponse([
          makeArtifact("art-1", "report.txt", "file"),
          makeArtifact("art-2", "preview.png", "image"),
        ]);
      }
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(
          makeWorkItemsResponse(SESSION_ID, [
            makeWorkItem("w1", "verified_done", "첫 번째"),
            makeWorkItem("w2", "verified_done", "두 번째"),
            makeWorkItem("w3", "verified_done", "세 번째"),
            makeWorkItem("w4", "open", "네 번째"),
          ]),
        );
      }
      if (url.includes(`/api/sessions/${SESSION_ID}/live-surfaces`)) {
        return jsonResponse(makeLiveSurfacePayload("Pixel 10"));
      }
      if (url.includes("/api/live-surfaces/surf-1/ticket")) {
        return jsonResponse({
          surfaceId: "surf-1",
          ticket: "tkt-1",
          wsPath: "/ws/live-surface?surfaceId=surf-1",
          expiresAt: "2026-12-30T00:00:00.000Z",
        });
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);
    act(() => {
      useConnectionStore.setState({ runners: [makeRemoteRunner()] });
    });

    const client = createOverviewClient({
      additions: 42,
      deletions: 17,
      withLiveCapabilities: true,
      onUpdateProject: (projectId, patch) => {
        updatedProjectCalls.push({ projectId, patch });
      },
    });
    const { queryClient } = renderWithAppRouter(
      <>
        <SessionRightStack sessionId={SESSION_ID} showOverview />
        <LiveSurfaceMirrorHost sessionId={SESSION_ID} mode="docked" />
      </>,
      client,
    );

    expect(await screen.findByText("설계 확인")).toBeTruthy();
    expect(screen.getByText("사람 확인 대기")).toBeTruthy();
    expect(screen.getByText("코드 작성")).toBeTruthy();
    expect(screen.getAllByTestId("nara-provider-mark").length).toBeGreaterThanOrEqual(1);

    const hostRow = await screen.findByTestId("host-location-row");
    fireEvent.click(hostRow);
    const popover = await screen.findByTestId("host-switcher-popover");
    expect(popover.textContent).toContain("로컬");
    const runnerBtn = await within(popover).findByTestId("host-switcher-runner-run-remote-1");
    expect(runnerBtn.tagName).toBe("BUTTON");
    expect(runnerBtn.textContent).toContain("연결됨");
    expect(runnerBtn.textContent).not.toContain("connected");
    const dockerBtn = await within(popover).findByTestId("host-switcher-backend-docker");
    expect(dockerBtn.tagName).toBe("BUTTON");
    fireEvent.click(dockerBtn);
    await waitFor(() => {
      expect(updatedProjectCalls).toContainEqual({
        projectId: "p-storefront",
        patch: { execution: { backend: "docker" } },
      });
    });

    expect(await screen.findByTestId("host-servers-section")).toBeTruthy();
    expect((await screen.findByTestId("host-server-row")).textContent).toContain("3000");

    fireEvent.click(screen.getByTestId("overview-flow-details"));
    const flowDialog = await screen.findByTestId("flow-detail-dialog");
    const waitingStep = within(flowDialog).getByTestId("flow-detail-step-st-1");
    expect(waitingStep.getAttribute("data-state")).toBe("mine");
    expect(waitingStep.textContent).toContain("사람 확인 대기");

    fireEvent.change(within(flowDialog).getByTestId("flow-owner-input-st-2"), {
      target: { value: "Claude" },
    });
    fireEvent.click(within(flowDialog).getByTestId("flow-move-down-st-1"));
    fireEvent.click(within(flowDialog).getByTestId("flow-detail-save"));

    await waitFor(() => {
      expect(savedFlowBody).toEqual({
        steps: [
          {
            id: "st-2",
            label: "코드 작성",
            status: "active",
            ownerKind: "provider",
            ownerName: "Claude",
            providerId: null,
          },
          {
            id: "st-1",
            label: "설계 확인",
            status: "waiting_human",
            ownerKind: "human",
            ownerName: "나",
            providerId: null,
          },
        ],
      });
    });

    const cachedSnap = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(cachedSnap).toBeTruthy();

    const resultsRow = await screen.findByTestId("overview-row-results");
    expect(resultsRow.textContent).toContain("결과");
    expect(resultsRow.textContent).toContain("2");
    fireEvent.click(resultsRow);
    expect(useLayoutStore.getState().rightTab).toBe("artifacts");

    const workItemsRow = await screen.findByTestId("overview-row-work-items");
    expect(workItemsRow.textContent).toContain("할 일");
    expect(workItemsRow.textContent).toContain("3/4");
    fireEvent.click(workItemsRow);
    expect(useLayoutStore.getState().rightTab).toBe("work-items");

    const diffRow = await screen.findByTestId("overview-row-diff");
    expect(diffRow.textContent).toContain("Diff");
    expect(diffRow.textContent).toContain("+42");
    expect(diffRow.textContent).toContain("−17");
    fireEvent.click(diffRow);
    expect(useLayoutStore.getState().rightTab).toBe("diff");

    const githubRow = await screen.findByTestId("overview-row-github");
    expect(githubRow.textContent).toContain("이슈 · PR");
    expect(githubRow.textContent).toContain("1");
    fireEvent.click(githubRow);
    expect(useLayoutStore.getState().rightTab).toBe("github");

    const liveRow = await screen.findByTestId("overview-row-live-surface");
    expect(liveRow.textContent).toContain("실행 화면");
    expect(liveRow.textContent).toContain("Pixel 10");
    fireEvent.click(liveRow);
    expect(await screen.findByTestId("live-surface-panel")).toBeTruthy();
  });

  it("shows file count instead of +0 −0 when diff returns null or fails", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes("/work-items")) return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    const { unmount } = renderWithAppRouter(
      <SessionRightStack sessionId={SESSION_ID} showOverview />,
      createOverviewClient({ diffMode: "null" }),
    );
    const nullDiffRow = await screen.findByTestId("overview-row-diff");
    expect(nullDiffRow.textContent).toContain("1개 파일");
    expect(nullDiffRow.textContent).not.toContain("+0");
    expect(nullDiffRow.textContent).not.toContain("−0");
    unmount();

    renderWithAppRouter(
      <SessionRightStack sessionId={SESSION_ID} showOverview />,
      createOverviewClient({ diffMode: "error" }),
    );
    const errDiffRow = await screen.findByTestId("overview-row-diff");
    expect(errDiffRow.textContent).toContain("1개 파일");
    expect(errDiffRow.textContent).not.toContain("+0");
    expect(errDiffRow.textContent).not.toContain("−0");
  });

  it("still renders +0 −0 when diff measurement explicitly returns zero changes", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes("/work-items")) return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithAppRouter(
      <SessionRightStack sessionId={SESSION_ID} showOverview />,
      createOverviewClient({ diffMode: "measured", additions: 0, deletions: 0 }),
    );
    const diffRow = await screen.findByTestId("overview-row-diff");
    expect(diffRow.textContent).toContain("+0");
    expect(diffRow.textContent).toContain("−0");
  });

  it("closes and resets FlowDetailDialog when switching sessions so drafts never leak", async () => {
    const flowBySession: Record<string, SessionFlowResponse> = {
      [SESSION_ID]: {
        sessionId: SESSION_ID,
        editable: true,
        steps: [
          {
            id: "a-1",
            label: "A 단계 1",
            status: "done",
            ownerKind: "human",
            ownerName: "나",
          },
          {
            id: "a-2",
            label: "A 단계 2",
            status: "active",
            ownerKind: "provider",
            ownerName: "Gemini",
            providerId: "gemini",
          },
        ],
      },
      [SECOND_SESSION_ID]: {
        sessionId: SECOND_SESSION_ID,
        editable: true,
        steps: [
          {
            id: "b-1",
            label: "B 단계 1",
            status: "done",
            ownerKind: "human",
            ownerName: "나",
          },
          {
            id: "b-2",
            label: "B 단계 2",
            status: "pending",
            ownerKind: "bot",
            ownerName: "QA봇",
          },
        ],
      },
    };
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        return jsonResponse(flowBySession[SESSION_ID]);
      }
      if (url.includes(`/api/sessions/${SECOND_SESSION_ID}/flow`)) {
        return jsonResponse(flowBySession[SECOND_SESSION_ID]);
      }
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes("/work-items")) return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    const client = createOverviewClient();
    function SwitchableSessionStack() {
      const [activeId, setActiveId] = useState(SESSION_ID);
      return (
        <>
          <button
            type="button"
            data-testid="switch-session"
            onClick={() => setActiveId(SECOND_SESSION_ID)}
          >
            switch
          </button>
          <SessionRightStack sessionId={activeId} showOverview />
        </>
      );
    }
    renderWithAppRouter(<SwitchableSessionStack />, client);

    await screen.findByText("A 단계 1");
    fireEvent.click(screen.getByTestId("overview-flow-details"));
    const dialogA = await screen.findByTestId("flow-detail-dialog");
    fireEvent.change(within(dialogA).getByTestId("flow-owner-input-a-1"), {
      target: { value: "임시 초안" },
    });

    fireEvent.click(screen.getByTestId("switch-session"));

    await screen.findByText("B 단계 1");
    expect(screen.queryByTestId("flow-detail-dialog")).toBeNull();

    fireEvent.click(screen.getByTestId("overview-flow-details"));
    const dialogB = await screen.findByTestId("flow-detail-dialog");
    expect(within(dialogB).queryByTestId("flow-owner-input-a-1")).toBeNull();
    expect(
      (within(dialogB).getByTestId("flow-owner-input-b-1") as HTMLInputElement).value,
    ).toBe("나");
  });

  it("enforces viewOnly/offline on flow editing and sets viewOnly on 403 readonly_forbidden", async () => {
    const flow: SessionFlowResponse = {
      sessionId: SESSION_ID,
      editable: true,
      steps: [
        { id: "st-1", label: "설계", status: "done", ownerKind: "human", ownerName: "나" },
        { id: "st-2", label: "구현", status: "active", ownerKind: "provider", ownerName: "Gemini" },
      ],
    };
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        if (init?.method === "PATCH") {
          return jsonResponse(
            { error: { code: "readonly_forbidden", message: "Read-only session" } },
            403,
          );
        }
        return jsonResponse(flow);
      }
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes("/work-items")) return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    act(() => {
      useConnectionStore.setState({ viewOnly: true });
    });
    const { unmount } = renderWithAppRouter(
      <SessionRightStack sessionId={SESSION_ID} showOverview />,
      createOverviewClient(),
    );
    await screen.findByText("설계");
    fireEvent.click(screen.getByTestId("overview-flow-details"));
    const roDialog = await screen.findByTestId("flow-detail-dialog");
    expect(within(roDialog).queryByTestId("flow-detail-save")).toBeNull();
    unmount();

    act(() => {
      useConnectionStore.setState({ viewOnly: false });
    });
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    render(
      <QueryClientProvider client={queryClient}>
        <FlowDetailDialog
          open
          sessionId={SESSION_ID}
          steps={flow.steps}
          editable
          onOpenChange={() => {}}
        />
      </QueryClientProvider>,
    );
    fireEvent.click(screen.getByTestId("flow-detail-save"));
    await waitFor(() => {
      expect(useConnectionStore.getState().viewOnly).toBe(true);
    });
  });

  it("hides flow section when steps < 2 or endpoint returns 404, and hides results when count is 0", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        return jsonResponse({
          sessionId: SESSION_ID,
          editable: true,
          steps: [
            { id: "only", label: "단일 단계", status: "active", ownerKind: "human", ownerName: "나" },
          ],
        });
      }
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      }
      if (url.includes(`/api/sessions/${SESSION_ID}/live-surfaces`)) {
        return jsonResponse({ surfaces: [], mobileSingleSurfaceEnforced: true });
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithAppRouter(
      <SessionRightStack sessionId={SESSION_ID} showOverview />,
      createOverviewClient(),
    );

    await screen.findByTestId("overview-row-diff");
    expect(screen.queryByTestId("overview-flow-details")).toBeNull();
    expect(screen.queryByText("단일 단계")).toBeNull();
    expect(screen.queryByTestId("overview-row-results")).toBeNull();
    expect(screen.queryByTestId("overview-row-work-items")).toBeNull();
    expect(screen.queryByTestId("overview-row-live-surface")).toBeNull();
  });

  it("renders graceful empty fallback on flow 404 and displays NaraOut tiles in ArtifactsPanel", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        return jsonResponse({ error: { code: "not_found", message: "No flow" } }, 404);
      }
      if (url.includes("/api/artifacts?")) {
        return jsonResponse([
          makeArtifact("art-1", "summary.md", "file"),
          makeArtifact("art-2", "shot.png", "image"),
        ]);
      }
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    useLayoutStore.setState({ rightTab: "artifacts" });
    renderWithAppRouter(
      <>
        <SessionRightStack sessionId={SESSION_ID} showOverview />
        <ArtifactsPanel sessionId={SESSION_ID} />
      </>,
      createOverviewClient(),
    );

    const panel = await screen.findByTestId("artifacts-panel");
    expect(await within(panel).findByText("summary.md")).toBeTruthy();
    expect(within(panel).getByText("shot.png")).toBeTruthy();
    expect(panel.querySelector('[data-part="out"]')).toBeTruthy();
    expect(screen.queryByTestId("overview-flow-details")).toBeNull();
  });

  it("mounts the artifacts tab inside RightPanel", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/artifacts?")) {
        return jsonResponse([makeArtifact("art-1", "bundle.txt", "file")]);
      }
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    useLayoutStore.setState({ rightTab: "artifacts", rightOpen: true });
    renderWithAppRouter(<RightPanel sessionId={SESSION_ID} width={460} />, createOverviewClient());

    expect(await screen.findByTestId("artifacts-panel")).toBeTruthy();
    expect(await screen.findByText("bundle.txt")).toBeTruthy();
  });

  it("preserves live step status updates in FlowDetailDialog PATCH payload", async () => {
    const initialSteps: SessionFlowResponse["steps"] = [
      {
        id: "st-1",
        label: "검토",
        status: "waiting_human",
        ownerKind: "human",
        ownerName: "나",
        providerId: null,
      },
      {
        id: "st-2",
        label: "구현",
        status: "active",
        ownerKind: "provider",
        ownerName: "Gemini",
        providerId: "gemini",
      },
    ];
    const liveSteps: SessionFlowResponse["steps"] = [
      { ...initialSteps[0]!, status: "active" },
      { ...initialSteps[1]!, status: "done" },
    ];
    let savedBody: unknown = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`) && init?.method === "PATCH") {
        const parsed = JSON.parse(String(init.body ?? "{}")) as {
          steps: SessionFlowResponse["steps"];
        };
        savedBody = parsed;
        return jsonResponse({ sessionId: SESSION_ID, editable: true, steps: parsed.steps });
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    const { rerender } = render(
      <QueryClientProvider client={queryClient}>
        <FlowDetailDialog
          open
          sessionId={SESSION_ID}
          steps={initialSteps}
          editable
          onOpenChange={() => {}}
        />
      </QueryClientProvider>,
    );

    const dialog = await screen.findByTestId("flow-detail-dialog");
    expect(within(dialog).getByTestId("flow-detail-step-st-1").getAttribute("data-state")).toBe(
      "mine",
    );
    fireEvent.change(within(dialog).getByTestId("flow-owner-input-st-2"), {
      target: { value: "Claude" },
    });
    fireEvent.click(within(dialog).getByTestId("flow-move-down-st-1"));

    rerender(
      <QueryClientProvider client={queryClient}>
        <FlowDetailDialog
          open
          sessionId={SESSION_ID}
          steps={liveSteps}
          editable
          onOpenChange={() => {}}
        />
      </QueryClientProvider>,
    );

    expect(within(dialog).getByTestId("flow-detail-step-st-1").getAttribute("data-state")).toBe(
      "now",
    );
    expect(within(dialog).getByTestId("flow-detail-step-st-2").getAttribute("data-state")).toBe(
      "ok",
    );
    fireEvent.click(within(dialog).getByTestId("flow-detail-save"));

    await waitFor(() => {
      expect(savedBody).toEqual({
        steps: [
          {
            id: "st-2",
            label: "구현",
            status: "done",
            ownerKind: "provider",
            ownerName: "Claude",
            providerId: null,
          },
          {
            id: "st-1",
            label: "검토",
            status: "active",
            ownerKind: "human",
            ownerName: "나",
            providerId: null,
          },
        ],
      });
    });
  });

  it("keeps live surface dialog mounted when showOverview flips false", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/live-surfaces`)) {
        return jsonResponse(makeLiveSurfacePayload("Pixel 10"));
      }
      if (url.includes("/api/live-surfaces/surf-1/ticket")) {
        return jsonResponse({
          surfaceId: "surf-1",
          ticket: "tkt-1",
          wsPath: "/ws/live-surface?surfaceId=surf-1",
          expiresAt: "2026-12-30T00:00:00.000Z",
        });
      }
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    function ToggleableOverview() {
      const [showOverview, setShowOverview] = useState(true);
      return (
        <>
          <button
            type="button"
            data-testid="toggle-overview"
            onClick={() => setShowOverview((prev) => !prev)}
          >
            toggle
          </button>
          <SessionRightStack sessionId={SESSION_ID} showOverview={showOverview} />
          <LiveSurfaceMirrorHost sessionId={SESSION_ID} mode="docked" />
        </>
      );
    }

    renderWithAppRouter(<ToggleableOverview />, createOverviewClient({ withLiveCapabilities: true }));

    const liveRow = await screen.findByTestId("overview-row-live-surface");
    fireEvent.click(liveRow);
    expect(await screen.findByTestId("live-surface-panel")).toBeTruthy();

    fireEvent.click(screen.getByTestId("toggle-overview"));
    expect(screen.queryByTestId("overview-row-live-surface")).toBeNull();
    expect(screen.getByTestId("live-surface-panel")).toBeTruthy();
  });

  it("deduplicates local backend row in HostLocationRow when remote or on docker backend", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/artifacts?")) return jsonResponse([]);
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(makeWorkItemsResponse(SESSION_ID, []));
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    const baseClient = createOverviewClient({ hostMode: "tailnet" });
    const dockerClient: CodeDenClient = {
      ...baseClient,
      getSnapshot: async (): Promise<Snapshot> => {
        const snap = await baseClient.getSnapshot();
        return {
          ...snap,
          projects: snap.projects.map((project) =>
            project.id === "p-storefront"
              ? { ...project, execution: { ...project.execution, backend: "docker" } }
              : project,
          ),
        };
      },
    };

    renderWithAppRouter(<SessionRightStack sessionId={SESSION_ID} showOverview />, dockerClient);

    fireEvent.click(await screen.findByTestId("host-location-row"));
    const popover = await screen.findByTestId("host-switcher-popover");
    expect(within(popover).getByTestId("host-switcher-current")).toBeTruthy();
    expect(await within(popover).findByTestId("host-switcher-backend-docker")).toBeTruthy();
    expect(within(popover).queryByTestId("host-switcher-backend-local")).toBeNull();
  });
});
