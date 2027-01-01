import { QueryClient, QueryClientProvider, useQuery } from "@tanstack/react-query";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useSettings } from "@/components/settings/settings-ui";
import { SessionGithubBadges } from "@/components/thread/session-github-badges";
import { TooltipProvider } from "@/components/ui/tooltip";
import { FilesPanel } from "@/components/workbench/files-panel";
import { GitBar } from "@/components/workbench/git-bar";
import { GitHubPanel } from "@/components/workbench/github-panel";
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
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

vi.mock("@pierre/diffs/react", () => ({
  File: () => null,
  PatchDiff: () => null,
}));

vi.mock("@/lib/viewport", () => ({
  useWindowWidth: () => 1280,
  useWindowHeight: () => 900,
  useViewport: () => ({ phone: false, mobile: false, tablet: false, desktop: true }),
}));

class FakeWs {
  static readonly OPEN = 1;
  readyState = 0;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;
  send = vi.fn();
  close = vi.fn();

  emitOpen() {
    this.readyState = 1;
    this.onopen?.();
  }

  emitMessage(payload: unknown) {
    this.onmessage?.({ data: JSON.stringify(payload) });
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

function SettingsUpdateProbe({
  onReady,
}: {
  onReady: (update: ReturnType<typeof useSettings>["updateAsync"]) => void;
}) {
  const { updateAsync } = useSettings();
  onReady(updateAsync);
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
  it("W1 pauses /api/health while WS is open, resumes on disconnect or stale wake, and probes on online event", async () => {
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

      window.dispatchEvent(new Event("online"));
      await vi.advanceTimersByTimeAsync(0);
      expect(getHealth).toHaveBeenCalledTimes(1);

      emit("closed");
      await vi.advanceTimersByTimeAsync(0);
      expect(getHealth).toHaveBeenCalledTimes(2);
      await vi.advanceTimersByTimeAsync(5_000);
      expect(getHealth).toHaveBeenCalledTimes(3);

      emit("open");
      await vi.advanceTimersByTimeAsync(60_000);
      expect(getHealth).toHaveBeenCalledTimes(3);

      hiddenSpy.mockReturnValue(true);
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(30_000);
      expect(getHealth).toHaveBeenCalledTimes(3);

      hiddenSpy.mockReturnValue(false);
      document.dispatchEvent(new Event("visibilitychange"));
      await vi.advanceTimersByTimeAsync(0);
      expect(getHealth).toHaveBeenCalledTimes(4);
      await vi.advanceTimersByTimeAsync(15_000);
      expect(getHealth).toHaveBeenCalledTimes(4);
    } finally {
      stop();
    }
  });

  it("W2 coalesces concurrent getSnapshot calls per scope, cleans up rejections, and isolates scopes", async () => {
    const { snap } = await createFixture();
    vi.useFakeTimers();
    let snapFetches = 0;
    let shouldFail = false;
    const resolvers: Array<() => void> = [];
    const rejectors: Array<(err: Error) => void> = [];
    vi.stubGlobal(
      "fetch",
      vi.fn((input: RequestInfo | URL) => {
        if (String(input).includes("/api/snapshot")) {
          snapFetches += 1;
          return new Promise<Response>((resolve, reject) => {
            if (shouldFail) {
              rejectors.push(reject);
            } else {
              resolvers.push(() => resolve(Response.json(snap)));
            }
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
    const otherAccount = httpClient.getSnapshot();
    expect(snapFetches).toBe(2);

    useConnectionStore.getState().setHostMode("normal", "host-2");
    const otherHost = httpClient.getSnapshot();
    expect(snapFetches).toBe(3);

    useComposerDraftAuthEpoch.setState((n) => n + 1);
    const otherEpoch = httpClient.getSnapshot();
    expect(snapFetches).toBe(4);

    useConnectionStore.getState().setSocket("open");
    useConnectionStore.getState().setSocket("closed");
    const otherPeriod = httpClient.getSnapshot();
    expect(snapFetches).toBe(5);

    for (const resolve of resolvers) resolve();
    await Promise.all([firstBatch, otherAccount, otherHost, otherEpoch, otherPeriod]);

    shouldFail = true;
    const failing = httpClient.getSnapshot();
    expect(snapFetches).toBe(6);
    rejectors.pop()?.(new Error("boom"));
    await expect(failing).rejects.toThrow();

    shouldFail = false;
    const retryAfterReject = httpClient.getSnapshot();
    expect(snapFetches).toBe(7);
    resolvers.pop()?.();
    await retryAfterReject;
  });

  it("W2 restores snapshot invalidation on settings.updated, bypasses stale coalesce on useSettings.update, and clears on consecutive invalidateQueries", async () => {
    const { base, snap } = await createFixture();
    vi.useFakeTimers();
    let rtListener: ((msg: unknown) => void) | undefined;
    let triggerSettingsUpdate: ReturnType<typeof useSettings>["updateAsync"] | undefined;
    const pendingResolvers: Array<(next: typeof snap) => void> = [];
    const rtGetSnapshot = vi.fn(
      () =>
        new Promise<typeof snap>((resolve) => {
          pendingResolvers.push(resolve);
        }),
    );
    const updatedSettings = {
      ...snap.settings,
      sessions: {
        ...snap.settings.sessions,
        autoRetry: !snap.settings.sessions.autoRetry,
      },
    };
    const rtClient: CodeDenClient = {
      ...base,
      kind: "http",
      getSnapshot: rtGetSnapshot,
      getHealth: vi.fn(async () => base.getHealth()),
      updateSettings: vi.fn(async () => updatedSettings),
      getFeatureStatus: vi.fn(async () => base.getFeatureStatus()),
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
      <ClientProvider client={rtClient}>
        <QueryClientProvider client={rtQuery}>
          <SnapshotObserver client={rtClient} queryClient={rtQuery} />
          <SettingsUpdateProbe
            onReady={(update) => {
              triggerSettingsUpdate = update;
            }}
          />
        </QueryClientProvider>
      </ClientProvider>,
    );
    const stopRt = startRealtime(rtClient, rtQuery);
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(rtGetSnapshot).toHaveBeenCalledTimes(1);
      await act(async () => {
        pendingResolvers.shift()?.(snap);
        await vi.advanceTimersByTimeAsync(10);
      });

      await act(async () => {
        rtListener?.({
          type: "events",
          events: [
            {
              seq: snap.seq + 1,
              sessionId: null,
              ts: new Date().toISOString(),
              type: "settings.updated",
              payload: { settings: updatedSettings },
            },
          ],
        });
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(rtGetSnapshot).toHaveBeenCalledTimes(2);

      await act(async () => {
        if (!triggerSettingsUpdate) throw new Error("Expected useSettings updateAsync");
        const updatePromise = triggerSettingsUpdate({
          sessions: { autoRetry: updatedSettings.sessions.autoRetry },
        });
        await vi.advanceTimersByTimeAsync(10);
        while (pendingResolvers.length > 0) {
          pendingResolvers.shift()?.({ ...snap, seq: snap.seq + 1, settings: updatedSettings });
        }
        await updatePromise;
      });
      expect(rtGetSnapshot).toHaveBeenCalledTimes(3);

      await act(async () => {
        rtListener?.({
          type: "events",
          events: [
            {
              seq: 0,
              sessionId: null,
              type: "personal_assist.capability_changed",
              payload: { capability: "personal_assist.reply_style", available: true },
              ts: new Date().toISOString(),
            },
          ],
        });
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(rtGetSnapshot).toHaveBeenCalledTimes(4);

      await act(async () => {
        while (pendingResolvers.length > 0) {
          pendingResolvers.shift()?.({ ...snap, seq: snap.seq + 2 });
        }
        await vi.advanceTimersByTimeAsync(10);
      });

      await act(async () => {
        void rtQuery.refetchQueries({ queryKey: snapshotKey });
        expect(rtGetSnapshot).toHaveBeenCalledTimes(5);
        const firstInvalidate = rtQuery.invalidateQueries({ queryKey: snapshotKey });
        const secondInvalidate = rtQuery.invalidateQueries({ queryKey: snapshotKey });
        await vi.advanceTimersByTimeAsync(10);
        expect(rtGetSnapshot).toHaveBeenCalledTimes(7);
        while (pendingResolvers.length > 0) {
          pendingResolvers.shift()?.({ ...snap, seq: snap.seq + 3 });
        }
        await Promise.all([firstInvalidate, secondInvalidate]);
      });
    } finally {
      stopRt();
    }
  });

  it("W2 asks once more on reconnect instead of waiting on a request from the outage", async () => {
    const { base, snap } = await createFixture();
    vi.useFakeTimers();
    let emit: (state: "connecting" | "open" | "closed") => void = () => {};
    const getSnapshot = vi.fn(() => new Promise<typeof snap>(() => {}));
    const client: CodeDenClient = {
      ...base,
      getSnapshot,
      onConnectionChange: (listener) => {
        emit = listener;
        listener("open");
        return () => {};
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const stop = startRealtime(client, queryClient);
    try {
      useConnectionStore.getState().setAuth("ok");
      for (let outage = 0; outage < 2; outage += 1) {
        emit("closed");
        useConnectionStore.getState().markDisconnected(Date.now());
        useConnectionStore.getState().markHealthy(Date.now());
        await vi.advanceTimersByTimeAsync(10);
        const startedDuringOutage = getSnapshot.mock.calls.length;
        emit("open");
        await vi.advanceTimersByTimeAsync(10);
        expect(getSnapshot).toHaveBeenCalledTimes(startedDuringOutage + 1);
      }
    } finally {
      stop();
    }
  });

  it("W3 clamps jittered backoff caps, reschedules visible->hidden, resets delay on visible, and cleans up listeners", async () => {
    vi.useFakeTimers();
    const visibilitySpy = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    const docRemoveSpy = vi.spyOn(document, "removeEventListener");
    const winRemoveSpy = vi.spyOn(window, "removeEventListener");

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
    visibilitySpy.mockReturnValue("hidden");
    minSockets.at(-1)?.emitClose(1006);
    await vi.advanceTimersByTimeAsync(14_999);
    expect(minSockets).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(minSockets).toHaveLength(3);
    visibilitySpy.mockReturnValue("visible");
    stopMin();

    const capSockets: FakeWs[] = [];
    const capSock = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      random: () => 1,
      createSocket: () => {
        const ws = new FakeWs();
        capSockets.push(ws);
        return ws as unknown as WebSocket;
      },
    });
    const stopCap = capSock.subscribe(0, () => {});
    for (let i = 0; i < 8; i++) {
      capSockets.at(-1)?.emitClose(1006);
      await vi.advanceTimersByTimeAsync(10_000);
    }
    expect(capSockets.length).toBeGreaterThanOrEqual(9);
    const beforeCap = capSockets.length;
    capSockets.at(-1)?.emitClose(1006);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(capSockets.length).toBe(beforeCap + 1);

    capSockets.at(-1)?.emitClose(1006);
    visibilitySpy.mockReturnValue("hidden");
    document.dispatchEvent(new Event("visibilitychange"));
    const afterHide = capSockets.length;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(capSockets.length).toBe(afterHide);
    await vi.advanceTimersByTimeAsync(8_000);
    expect(capSockets.length).toBe(afterHide + 1);

    capSockets.at(-1)?.emitClose(1006);
    const afterSecondHiddenClose = capSockets.length;
    await vi.advanceTimersByTimeAsync(60_000);
    expect(capSockets.length).toBe(afterSecondHiddenClose + 1);

    visibilitySpy.mockReturnValue("visible");
    document.dispatchEvent(new Event("visibilitychange"));
    capSockets.at(-1)?.emitClose(1006);
    const afterResetClose = capSockets.length;
    await vi.advanceTimersByTimeAsync(600);
    expect(capSockets.length).toBe(afterResetClose + 1);

    stopCap();
    expect(docRemoveSpy).toHaveBeenCalledWith("visibilitychange", expect.any(Function));
    expect(winRemoveSpy).toHaveBeenCalledWith("online", expect.any(Function));
  });

  it("W3 detects half-open WS via ping timeout, closes socket, and resumes /api/health probe", async () => {
    const { base } = await createFixture();
    vi.useFakeTimers();
    const created: FakeWs[] = [];
    const sock = new RealtimeSocket("ws://127.0.0.1:4318/ws", {
      pingIdleMs: 25_000,
      pongTimeoutMs: 5_000,
      random: () => 0.5,
      createSocket: () => {
        const ws = new FakeWs();
        created.push(ws);
        return ws as unknown as WebSocket;
      },
    });
    const getHealth = vi.fn(async () => base.getHealth());
    const client: CodeDenClient = {
      ...base,
      getHealth,
      onConnectionChange: (listener) => sock.onState(listener),
    };
    const stopSub = sock.subscribe(0, () => {});
    const stopHb = startHostHeartbeat(client, new QueryClient());
    try {
      const ws = created[0];
      expect(ws).toBeDefined();
      ws?.emitOpen();
      ws?.emitMessage({ type: "hello", protocolVersion: 1, serverVersion: "0.1.0", seq: 1 });
      await vi.advanceTimersByTimeAsync(24_999);
      expect(ws?.send).toHaveBeenCalledTimes(1);
      expect(getHealth).toHaveBeenCalledTimes(0);

      await vi.advanceTimersByTimeAsync(1);
      expect(ws?.send).toHaveBeenCalledTimes(2);
      expect(String(ws?.send.mock.calls[1]?.[0])).toContain('"type":"ping"');

      ws?.emitMessage({ type: "pong", id: "hb-1", seq: 1 });
      await vi.advanceTimersByTimeAsync(10_000);
      expect(ws?.close).not.toHaveBeenCalled();
      expect(getHealth).toHaveBeenCalledTimes(0);

      await vi.advanceTimersByTimeAsync(15_000);
      expect(ws?.send).toHaveBeenCalledTimes(3);
      await vi.advanceTimersByTimeAsync(5_000);
      expect(ws?.close).toHaveBeenCalledTimes(1);
      expect(getHealth).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(600);
      expect(created).toHaveLength(2);
    } finally {
      stopHb();
      stopSub();
    }
  });

  it("W4 pauses idle workbench polling when WS is open, resumes on disconnect or active session, and pauses when hidden", async () => {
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

    await act(async () => {
      useConnectionStore.getState().setSocket("open");
      queryClient.setQueryData(snapshotKey, { ...snap, sessions: [activeSession] });
      view.rerender(renderWorkbench(activeSession));
      await vi.advanceTimersByTimeAsync(100);
    });
    const activeStartProject = projectStatus.mock.calls.length;
    const activeStartGit = gitStatus.mock.calls.length;
    const activeStartGh = ghSession.mock.calls.length;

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

  it("W4 keeps polling for pending PR checks in GitHubPanel and onlyOnServer active sessions in useProjectStatus", async () => {
    const { base, project, idleSession, activeSession, snap } = await createFixture();
    vi.useFakeTimers();
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    useConnectionStore.getState().resetHostConnection();
    useConnectionStore.getState().setSocket("open");

    const projectStatus = vi.fn(async () => ({ project, sessions: [activeSession] }));
    const ghSession = vi.fn(async () => ({
      connection: { connected: true, source: "gh" as const, login: "u", message: null },
      issue: null,
      pr: {
        id: `${project.id}:7`,
        projectId: project.id,
        number: 7,
        title: "PR",
        url: "https://github.com/o/r/pull/7",
        state: "open" as const,
        author: "u",
        headBranch: "feat",
        baseBranch: "main",
        headSha: "abc123",
        mergeable: "unknown" as const,
        reviewDecision: "none" as const,
        reviews: [],
        linkedIssues: [],
        commits: [],
        sessionId: idleSession.id,
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        mergedAt: null,
        closedAt: null,
        checks: {
          state: "pending" as const,
          total: 1,
          passed: 0,
          failed: 0,
          pending: 1,
          checks: [],
        },
      },
    }));
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, projectStatus },
      github: { ...base.github, session: ghSession },
      onConnectionChange: (listener) => {
        listener("open");
        return () => {};
      },
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(snapshotKey, { ...snap, sessions: [idleSession] });

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <ProjectStatusProbe projectId={project.id} />
            <GitHubPanel sessionId={idleSession.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    const initProject = projectStatus.mock.calls.length;
    const initGh = ghSession.mock.calls.length;

    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(projectStatus.mock.calls.length - initProject).toBe(4);
    expect(ghSession.mock.calls.length - initGh).toBe(2);
  });

  it("W4 invalidates github on github.updated and invalidates git-status + github session on active->idle", async () => {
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
      baseBranch: "main",
      ahead: 0,
      behind: 0,
      files: [],
    });
    queryClient.setQueryData(["github", "session", activeSession.id], {
      connection: { connected: true, source: "gh", login: "u", message: null },
      issue: null,
      pr: null,
    });
    queryClient.setQueryData(["github", "project", "p-opt"], { items: [] });

    const stopRt = startRealtime(rtClient, queryClient);
    try {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(queryClient.getQueryState(["github", "project", "p-opt"])?.isInvalidated).toBe(false);

      await act(async () => {
        rtListener?.({
          type: "events",
          events: [
            {
              seq: snap.seq + 1,
              sessionId: activeSession.id,
              ts: new Date().toISOString(),
              type: "github.updated",
              payload: {},
            },
          ],
        });
        await vi.advanceTimersByTimeAsync(50);
      });
      expect(queryClient.getQueryState(["github", "project", "p-opt"])?.isInvalidated).toBe(true);

      await act(async () => {
        queryClient.setQueryData(["github", "session", activeSession.id], {
          connection: { connected: true, source: "gh", login: "u", message: null },
          issue: null,
          pr: null,
        });
        rtListener?.({
          type: "events",
          events: [
            {
              seq: snap.seq + 2,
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
      expect(
        queryClient.getQueryState(["github", "session", activeSession.id])?.isInvalidated,
      ).toBe(true);
    } finally {
      stopRt();
    }
  });
});
