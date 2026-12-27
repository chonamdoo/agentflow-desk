import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SessionGithubBadges } from "@/components/thread/session-github-badges";
import { TooltipProvider } from "@/components/ui/tooltip";
import { FilesPanel } from "@/components/workbench/files-panel";
import { GitBar } from "@/components/workbench/git-bar";
import { useRightPanelAutoOpen } from "@/components/workbench/right-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { startHostHeartbeat } from "@/lib/host-connection";
import { useProjectStatus } from "@/lib/orchestration";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { snapshotQueryOptions } from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";

vi.mock("@pierre/diffs/react", () => ({
  File: () => null,
  PatchDiff: () => null,
}));

vi.mock("@/lib/viewport", () => ({
  useWindowWidth: () => 1280,
  useViewport: () => ({ phone: false, mobile: false, tablet: false, desktop: true }),
}));

class FakeWs {
  static readonly OPEN = 1;
  readyState = 1;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;
  send = vi.fn();
  close = vi.fn();

  emitOpen() {
    this.onopen?.();
  }

  emitClose(code = 1006, reason = "") {
    this.onclose?.({ code, reason });
  }
}

function ProjectStatusProbe({ projectId }: { projectId: string }) {
  useProjectStatus(projectId);
  return null;
}

function RightPanelAutoOpenProbe({ sessionId }: { sessionId: string }) {
  useRightPanelAutoOpen(sessionId, true);
  return null;
}

function SnapshotObserver({
  client,
  queryClient,
}: {
  client: CodeDenClient;
  queryClient: QueryClient;
}) {
  useQuery(snapshotQueryOptions(client, queryClient));
  return null;
}

async function createFixture() {
  const base = createMockClient();
  const baseSnap = await base.getSnapshot();
  const baseProject = baseSnap.projects[0];
  if (!baseProject) throw new Error("Expected fixture project");
  const project = {
    ...baseProject,
    id: "p-opt",
    name: "opt-repo",
    kind: "github" as const,
    github: {
      owner: "o",
      repo: "r",
      defaultBranch: "main",
      remoteUrl: "https://github.com/o/r.git",
    },
  };
  const baseSession = baseSnap.sessions.find((s) => s.role === "agent") ?? baseSnap.sessions[0];
  if (!baseSession) throw new Error("Expected fixture session");
  const idleSession = makeSession({
    ...baseSession,
    id: "s-idle",
    projectId: project.id,
    role: "agent",
    status: "completed",
    provider: baseSession.provider,
    purpose: "Idle test",
    workKey: "issue:1",
    title: "Idle test",
    cwd: "/repo/wt",
    worktreePath: "/repo/wt",
    archivedAt: null,
    issue: { number: 1, title: "issue", url: "https://example.com/1" },
  });
  const activeSession = makeSession({
    ...idleSession,
    id: "s-active",
    status: "running",
  });
  const snap = {
    ...baseSnap,
    seq: 10,
    projects: [project],
    sessions: [idleSession],
  };
  return { base, project, idleSession, activeSession, snap };
}

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
});

describe("issue 3309 web network optimizations", () => {
  it("W1 pauses /api/health while WS is open and resumes immediately on disconnect or stale wake", async () => {
    const { base } = await createFixture();
    vi.useFakeTimers();
    const hiddenSpy = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    const listeners = new Set<(state: "connecting" | "open" | "closed") => void>();
    const getHealth = vi.fn(async () => base.getHealth());
    const client: CodeDenClient = {
      ...base,
      getHealth,
      onConnectionChange: (listener) => {
        listeners.add(listener);
        listener("open");
        return () => listeners.delete(listener);
      },
    };
    const emit = (state: "connecting" | "open" | "closed") => {
      for (const listener of listeners) listener(state);
    };

    const stop = startHostHeartbeat(client, new QueryClient());
    try {
      await vi.advanceTimersByTimeAsync(60_000);
      expect(getHealth).toHaveBeenCalledTimes(0);

      emit("closed");
      await vi.advanceTimersByTimeAsync(0);
      expect(getHealth).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(5_000);
      expect(getHealth).toHaveBeenCalledTimes(2);

      emit("open");
      await vi.advanceTimersByTimeAsync(60_000);
      expect(getHealth).toHaveBeenCalledTimes(2);

      hiddenSpy.mockReturnValue(true);
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(30_000);
      expect(getHealth).toHaveBeenCalledTimes(2);

      hiddenSpy.mockReturnValue(false);
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(0);
      expect(getHealth).toHaveBeenCalledTimes(3);
      await vi.advanceTimersByTimeAsync(15_000);
      expect(getHealth).toHaveBeenCalledTimes(3);
    } finally {
      stop();
    }
  });

  it("W2 coalesces concurrent getSnapshot calls per scope and skips redundant snapshot invalidation on settings.updated", async () => {
    const { base, snap } = await createFixture();
    vi.useFakeTimers();
    let snapFetches = 0;
    const resolvers: Array<() => void> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        if (String(input).includes("/api/snapshot")) {
          snapFetches += 1;
          return new Promise<Response>((resolve) => {
            resolvers.push(() => resolve(Response.json(snap)));
          });
        }
        return Promise.resolve(Response.json({}));
      }),
    );

    const httpClient = createHttpClient("http://desk");
    useConnectionStore.getState().setAccountScope("acct-a");
    const firstBatch = Promise.all([
      httpClient.getSnapshot(),
      httpClient.getSnapshot(),
      httpClient.getSnapshot(),
      httpClient.getSnapshot(),
    ]);
    expect(snapFetches).toBe(1);

    useConnectionStore.getState().setAccountScope("acct-b");
    const otherScope = httpClient.getSnapshot();
    expect(snapFetches).toBe(2);

    for (const resolve of resolvers) resolve();
    await firstBatch;
    await otherScope;

    const afterSettle = httpClient.getSnapshot();
    expect(snapFetches).toBe(3);
    resolvers.at(-1)?.();
    await afterSettle;

    let rtListener: ((msg: unknown) => void) | undefined;
    const rtGetSnapshot = vi.fn(async () => snap);
    const rtClient: CodeDenClient = {
      ...base,
      kind: "http",
      getSnapshot: rtGetSnapshot,
      getHealth: vi.fn(async () => base.getHealth()),
      onConnectionChange: (listener) => {
        listener("open");
        return () => {};
      },
      subscribe: (_seq, listener) => {
        rtListener = listener as (msg: unknown) => void;
        return () => {};
      },
    };
    const rtQuery = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: Number.POSITIVE_INFINITY } },
    });
    render(
      <QueryClientProvider client={rtQuery}>
        <SnapshotObserver client={rtClient} queryClient={rtQuery} />
      </QueryClientProvider>,
    );
    const stopRt = startRealtime(rtClient, rtQuery);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(50);
    });
    const beforeSettings = rtGetSnapshot.mock.calls.length;
    expect(beforeSettings).toBe(1);

    await act(async () => {
      rtListener?.({
        type: "events",
        events: [
          {
            seq: snap.seq + 1,
            sessionId: null,
            ts: new Date().toISOString(),
            type: "settings.updated",
            payload: {
              settings: {
                ...snap.settings,
                sessions: {
                  ...snap.settings.sessions,
                  autoRetry: !snap.settings.sessions.autoRetry,
                },
              },
            },
          },
        ],
      });
      await vi.advanceTimersByTimeAsync(50);
    });
    expect(rtGetSnapshot.mock.calls.length - beforeSettings).toBe(0);
    expect(rtQuery.getQueryState(snapshotKey)?.isInvalidated).toBe(false);
    expect(rtQuery.getQueryData<typeof snap>(snapshotKey)?.settings.sessions.autoRetry).toBe(
      !snap.settings.sessions.autoRetry,
    );
    stopRt();
  });

  it("W3 applies bounded jitter to reconnect backoff, throttles hidden tabs, and reconnects promptly when visible", async () => {
    vi.useFakeTimers();
    const visibilitySpy = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");

    const minSockets: FakeWs[] = [];
    const minSock = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      random: () => 0,
      createSocket: () => {
        const ws = new FakeWs();
        minSockets.push(ws);
        return ws as unknown as WebSocket;
      },
    });
    const stopMin = minSock.subscribe(0, () => {});
    minSockets[0]?.emitClose(1006);
    await vi.advanceTimersByTimeAsync(399);
    expect(minSockets).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(minSockets).toHaveLength(2);
    stopMin();

    const maxSockets: FakeWs[] = [];
    const maxSock = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      random: () => 1,
      createSocket: () => {
        const ws = new FakeWs();
        maxSockets.push(ws);
        return ws as unknown as WebSocket;
      },
    });
    const stopMax = maxSock.subscribe(0, () => {});
    maxSockets[0]?.emitClose(1006);
    await vi.advanceTimersByTimeAsync(599);
    expect(maxSockets).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(maxSockets).toHaveLength(2);
    stopMax();

    visibilitySpy.mockReturnValue("hidden");
    const hiddenSockets: FakeWs[] = [];
    const closed = new WeakSet<FakeWs>();
    const hiddenSock = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      random: () => 0.5,
      createSocket: () => {
        const ws = new FakeWs();
        hiddenSockets.push(ws);
        return ws as unknown as WebSocket;
      },
    });
    const stopHidden = hiddenSock.subscribe(0, () => {});
    for (let i = 0; i < 600; i++) {
      const last = hiddenSockets.at(-1);
      if (last && !closed.has(last)) {
        closed.add(last);
        last.emitClose(1006);
      }
      await vi.advanceTimersByTimeAsync(100);
    }
    expect(hiddenSockets.length).toBeLessThanOrEqual(3);

    const beforeVisible = hiddenSockets.length;
    visibilitySpy.mockReturnValue("visible");
    document.dispatchEvent(new Event("visibilitychange"));
    expect(hiddenSockets.length).toBe(beforeVisible + 1);
    stopHidden();
  });

  it("W4 pauses idle workbench polling when WS is open and resumes when active or disconnected", async () => {
    const { base, project, idleSession, activeSession, snap } = await createFixture();
    vi.useFakeTimers();
    const visibilitySpy = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    useConnectionStore.getState().resetHostConnection();
    useConnectionStore.getState().setSocket("open");

    const projectStatus = vi.fn(async () => ({ project, sessions: [] }));
    const gitStatus = vi.fn(async () => ({
      branch: "main",
      baseBranch: "main",
      ahead: 0,
      behind: 0,
      files: [],
    }));
    const listFiles = vi.fn(async () => ({ root: "/repo/wt", entries: [], truncated: false }));
    const getDiff = vi.fn(async () => ({
      scope: { kind: "session" as const },
      turns: [],
      files: [],
      truncated: false,
      baseRef: "main",
    }));
    const ghSession = vi.fn(async () => ({
      connection: { connected: true, source: "gh" as const, login: "u", message: null },
      issue: null,
      pr: null,
    }));
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, projectStatus },
      gitStatus,
      listFiles,
      getDiff,
      github: { ...base.github, session: ghSession },
      onConnectionChange: (listener) => {
        listener("open");
        return () => {};
      },
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: 0 } },
    });
    queryClient.setQueryData(snapshotKey, snap);

    const renderWorkbench = (session: typeof idleSession) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <ProjectStatusProbe projectId={project.id} />
            <GitBar sessionId={session.id} title="wb" />
            <FilesPanel sessionId={session.id} />
            <RightPanelAutoOpenProbe sessionId={session.id} />
            <SessionGithubBadges session={session} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );

    const view = render(renderWorkbench(idleSession));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    const initProject = projectStatus.mock.calls.length;
    const initGit = gitStatus.mock.calls.length;
    const initGh = ghSession.mock.calls.length;

    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(projectStatus.mock.calls.length - initProject).toBe(0);
    expect(gitStatus.mock.calls.length - initGit).toBe(0);
    expect(ghSession.mock.calls.length - initGh).toBe(0);

    await act(async () => {
      useConnectionStore.getState().setSocket("closed");
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(projectStatus.mock.calls.length - initProject).toBe(4);
    expect(gitStatus.mock.calls.length - initGit).toBe(4);
    expect(ghSession.mock.calls.length - initGh).toBe(2);

    const afterDisconnectProject = projectStatus.mock.calls.length;
    const afterDisconnectGit = gitStatus.mock.calls.length;
    const afterDisconnectGh = ghSession.mock.calls.length;

    await act(async () => {
      useConnectionStore.getState().setSocket("open");
      queryClient.setQueryData(snapshotKey, { ...snap, sessions: [activeSession] });
      view.rerender(renderWorkbench(activeSession));
      await vi.advanceTimersByTimeAsync(100);
    });
    const activeStartProject = projectStatus.mock.calls.length;
    const activeStartGit = gitStatus.mock.calls.length;
    const activeStartGh = ghSession.mock.calls.length;
    expect(activeStartProject).toBeGreaterThanOrEqual(afterDisconnectProject);
    expect(activeStartGit).toBeGreaterThanOrEqual(afterDisconnectGit);
    expect(activeStartGh).toBeGreaterThanOrEqual(afterDisconnectGh);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(projectStatus.mock.calls.length - activeStartProject).toBe(4);
    expect(gitStatus.mock.calls.length - activeStartGit).toBe(4);
    expect(ghSession.mock.calls.length - activeStartGh).toBe(2);

    const beforeHiddenProject = projectStatus.mock.calls.length;
    const beforeHiddenGit = gitStatus.mock.calls.length;
    const beforeHiddenGh = ghSession.mock.calls.length;
    await act(async () => {
      visibilitySpy.mockReturnValue("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(projectStatus.mock.calls.length - beforeHiddenProject).toBe(0);
    expect(gitStatus.mock.calls.length - beforeHiddenGit).toBe(0);
    expect(ghSession.mock.calls.length - beforeHiddenGh).toBe(0);
  });

  it("W4 invalidates git-status when a session transitions from active to idle over WS", async () => {
    const { base, activeSession, snap } = await createFixture();
    vi.useFakeTimers();
    let rtListener: ((msg: unknown) => void) | undefined;
    const rtClient: CodeDenClient = {
      ...base,
      kind: "http",
      getSnapshot: vi.fn(async () => ({ ...snap, sessions: [activeSession] })),
      getHealth: vi.fn(async () => base.getHealth()),
      onConnectionChange: (listener) => {
        listener("open");
        return () => {};
      },
      subscribe: (_seq, listener) => {
        rtListener = listener as (msg: unknown) => void;
        return () => {};
      },
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: Number.POSITIVE_INFINITY } },
    });
    queryClient.setQueryData(["git-status", activeSession.id], {
      branch: "main",
      ahead: 0,
      behind: 0,
      files: [],
    });
    const stopRt = startRealtime(rtClient, queryClient);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(50);
    });
    expect(queryClient.getQueryState(["git-status", activeSession.id])?.isInvalidated).toBe(false);

    await act(async () => {
      rtListener?.({
        type: "events",
        events: [
          {
            seq: snap.seq + 1,
            sessionId: activeSession.id,
            ts: new Date().toISOString(),
            type: "session.updated",
            payload: { session: { ...activeSession, status: "completed" } },
          },
        ],
      });
      await vi.advanceTimersByTimeAsync(50);
    });
    expect(queryClient.getQueryState(["git-status", activeSession.id])?.isInvalidated).toBe(true);
    stopRt();
  });
});
