import {
  type Artifact,
  LIVE_SURFACE_CONTRACT_SCHEMA,
  type LiveSurfaceListResponse,
  type SessionGithubResponse,
  type SessionWorkItem,
  type Snapshot,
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
import { TooltipProvider } from "@/components/ui/tooltip";
import { ArtifactsPanel } from "@/components/workbench/artifacts-panel";
import type { SessionFlow } from "@/components/workbench/overview-api";
import { RightPanel, SessionRightStack } from "@/components/workbench/right-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";

const SESSION_ID = "s-checkout";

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

function makeWorkItemsResponse(workItems: SessionWorkItem[]) {
  return {
    sessionId: SESSION_ID,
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

function createOverviewClient(opts?: {
  additions?: number;
  deletions?: number;
  github?: SessionGithubResponse;
  withLiveCapabilities?: boolean;
  hostMode?: string;
}): CodeDenClient {
  const base = createMockClient();
  const additions = opts?.additions ?? 42;
  const deletions = opts?.deletions ?? 17;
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
    getSnapshot: async (): Promise<Snapshot> => {
      const snap = await base.getSnapshot();
      if (!withLive) return snap;
      return {
        ...snap,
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
    getDiff: async () => ({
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
    }),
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
  const history = createMemoryHistory({ initialEntries: ["/"] });
  const router = createRouter({
    routeTree: rootRoute.addChildren([indexRoute, channelsRoute]),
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
  vi.unstubAllGlobals();
});

describe("O2 Web Right Overview Card (8/8 wiring)", () => {
  it("renders all 8 real-data rows and handles navigation/dialogs cleanly", async () => {
    const initialFlow: SessionFlow = {
      editable: true,
      steps: [
        { id: "st-1", label: "설계 확인", owner: "나", state: "ok" },
        { id: "st-2", label: "코드 작성", owner: "Gemini", ownerProvider: "gemini", state: "now" },
      ],
    };
    let savedFlowBody: unknown = null;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        if (init?.method === "PATCH") {
          savedFlowBody = JSON.parse(String(init.body ?? "{}"));
          return jsonResponse(savedFlowBody);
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
          makeWorkItemsResponse([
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

    const client = createOverviewClient({
      additions: 42,
      deletions: 17,
      withLiveCapabilities: true,
    });
    const { router } = renderWithAppRouter(
      <SessionRightStack sessionId={SESSION_ID} showOverview />,
      client,
    );

    const hostRow = await screen.findByTestId("host-location-row");
    fireEvent.click(hostRow);
    const popover = await screen.findByTestId("host-switcher-popover");
    expect(popover.textContent).toContain("로컬");
    expect(await within(popover).findByText("Docker Sandbox")).toBeTruthy();
    expect(router.state.location.pathname).toBe("/");
    fireEvent.keyDown(document.body, { key: "Escape" });

    expect(await screen.findByTestId("host-servers-section")).toBeTruthy();
    expect((await screen.findByTestId("host-server-row")).textContent).toContain("3000");

    const flowSection = await screen.findByText("설계 확인");
    expect(flowSection).toBeTruthy();
    expect(screen.getByText("코드 작성")).toBeTruthy();
    expect(screen.getAllByTestId("nara-provider-mark").length).toBeGreaterThanOrEqual(1);

    fireEvent.click(screen.getByTestId("overview-flow-details"));
    const flowDialog = await screen.findByTestId("flow-detail-dialog");
    const ownerInput = within(flowDialog).getByTestId("flow-owner-input-st-1");
    fireEvent.change(ownerInput, { target: { value: "리뷰어" } });
    fireEvent.click(within(flowDialog).getByTestId("flow-move-down-st-1"));
    fireEvent.click(within(flowDialog).getByTestId("flow-detail-save"));

    await waitFor(() => {
      expect(savedFlowBody).toEqual({
        steps: [
          {
            id: "st-2",
            label: "코드 작성",
            owner: "Gemini",
            ownerProvider: "gemini",
            state: "now",
          },
          { id: "st-1", label: "설계 확인", owner: "리뷰어", state: "ok" },
        ],
      });
    });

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
    expect(diffRow.innerHTML).toContain("--diff-add");
    expect(diffRow.innerHTML).toContain("--diff-del");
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
    expect(await screen.findByRole("dialog")).toBeTruthy();
  });

  it("hides flow section when steps < 2 or endpoint returns 404, and hides results when count is 0", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes(`/api/sessions/${SESSION_ID}/flow`)) {
        return jsonResponse({
          steps: [{ id: "only", label: "단일 단계", owner: "나", state: "now" }],
        });
      }
      if (url.includes("/api/artifacts?")) {
        return jsonResponse([]);
      }
      if (url.includes(`/api/sessions/${SESSION_ID}/work-items`)) {
        return jsonResponse(makeWorkItemsResponse([]));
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
        return jsonResponse(makeWorkItemsResponse([]));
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
        return jsonResponse(makeWorkItemsResponse([]));
      }
      return jsonResponse({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    useLayoutStore.setState({ rightTab: "artifacts", rightOpen: true });
    renderWithAppRouter(<RightPanel sessionId={SESSION_ID} width={460} />, createOverviewClient());

    expect(await screen.findByTestId("artifacts-panel")).toBeTruthy();
    expect(await screen.findByText("bundle.txt")).toBeTruthy();
  });
});
