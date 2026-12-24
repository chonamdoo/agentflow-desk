import type {
  AgentConfigFile,
  AutomationListItem,
  EventEnvelope,
  Project,
  Session,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfigFilesView } from "@/components/agents/config-files-view";
import { ScheduleCard } from "@/components/automations/schedule-card";
import { useAutomationActions } from "@/components/automations/use-automation-actions";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { RemoteWarningBanner } from "@/components/github/remote-check";
import { useStartFresh } from "@/components/orchestration/start-fresh";
import { ChildTaskRow } from "@/components/shell/sidebar/project-group";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { projects as fixtureProjects } from "@/lib/api/mock/fixtures/world";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { automationKeys } from "@/lib/automations";
import { snapshotKey } from "@/lib/queries";
import { type SessionActions, useSessionActions } from "@/lib/session-actions";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { BotsPage } from "@/routes/bots";
import { ProjectPage } from "@/routes/project";
import { renderWithClient } from "./utils";

function renderAtPath(
  ui: ReactElement,
  client: CodeDenClient = createMockClient(),
  initialPath = "/",
) {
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
    client,
    queryClient,
    router,
  };
}

function SessionActionsProbe({
  target,
  onActions,
}: {
  target: Session;
  onActions: (actions: SessionActions) => void;
}) {
  onActions(useSessionActions(target));
  return <span>ready</span>;
}

function StartFreshProbe({
  target,
  onOpen,
}: {
  target: Session;
  onOpen: (open: () => void) => void;
}) {
  const fresh = useStartFresh(target, false);
  onOpen(fresh.open);
  return (
    <>
      <span>ready</span>
      {fresh.dialog}
    </>
  );
}

function ScheduleCardHarness({ item, projectId }: { item: AutomationListItem; projectId: string }) {
  const actions = useAutomationActions(projectId);
  return <ScheduleCard item={item} projectId={projectId} actions={actions} />;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("session archive active-route redirect and snapshot invalidations", () => {
  it("navigates away from active /sessions/$sessionId and invalidates snapshotKey on archive, unarchive, and rename", async () => {
    const client = createMockClient();
    const target = fixtureSessions.find((s) => s.id === "s-search") as Session;
    let latest: SessionActions | undefined;

    const { queryClient, router } = renderAtPath(
      <SessionActionsProbe
        target={target}
        onActions={(a) => {
          latest = a;
        }}
      />,
      client,
      `/sessions/${target.id}`,
    );

    await screen.findByText("ready");
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    latest?.archive();

    await waitFor(() => {
      expect(router.state.location.pathname).toBe(`/projects/${target.projectId}`);
    });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });

    invalidateSpy.mockClear();
    latest?.unarchive();
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
    });

    invalidateSpy.mockClear();
    latest?.rename("Updated title");
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
    });
  });

  it("navigates to / when archiving an active session without projectId and stays put when viewing another route", async () => {
    const client = createMockClient();
    const baseSession = fixtureSessions.find((s) => s.id === "s-search") as Session;
    const globalSession: Session = { ...baseSession, id: "s-global-active", projectId: null };
    vi.spyOn(client, "archiveSession").mockResolvedValue({
      session: { ...globalSession, archivedAt: "2026-12-04T00:00:00.000Z" },
      worktree: { status: "none", message: null },
    });

    let latest: SessionActions | undefined;
    const { router } = renderAtPath(
      <SessionActionsProbe
        target={globalSession}
        onActions={(a) => {
          latest = a;
        }}
      />,
      client,
      `/sessions/${globalSession.id}`,
    );

    await screen.findByText("ready");
    latest?.archive();
    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/");
    });

    cleanup();
    let otherLatest: SessionActions | undefined;
    const { router: otherRouter } = renderAtPath(
      <SessionActionsProbe
        target={baseSession}
        onActions={(a) => {
          otherLatest = a;
        }}
      />,
      client,
      "/inbox",
    );
    await screen.findByText("ready");
    otherLatest?.archive();
    await waitFor(() => {
      expect(client.archiveSession).toHaveBeenCalledTimes(2);
    });
    expect(otherRouter.state.location.pathname).toBe("/inbox");
  });

  it("navigates immediately from ChildTaskRow delete without blocking on a pending snapshot refetch", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const target = fixtureSessions.find((s) => s.id === "s-search") as Session;
    const projectId = target.projectId as string;

    let snapshotCalls = 0;
    let resolvePendingSnapshot: ((snap: Snapshot) => void) | undefined;
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: () => {
        snapshotCalls += 1;
        if (snapshotCalls === 1) return Promise.resolve(baseSnap);
        return new Promise<Snapshot>((resolve) => {
          resolvePendingSnapshot = resolve;
        });
      },
      archiveSession: vi.fn(async () => ({
        session: { ...target, archivedAt: "2026-12-04T00:00:00.000Z" },
        worktree: { status: "none" as const, message: null },
      })),
    };

    const { router, queryClient } = renderAtPath(
      <ChildTaskRow
        task={{
          kind: "session",
          id: target.id,
          sessionId: target.id,
          projectId,
          title: target.title ?? target.purpose,
          tooltip: target.title ?? target.purpose,
          tone: "idle",
          priority: 4,
          updatedAtMs: Date.parse(target.updatedAt),
          href: `/sessions/${target.id}`,
        }}
      />,
      client,
      `/sessions/${target.id}`,
    );

    queryClient.setQueryData(snapshotKey, baseSnap);
    fireEvent.click(await screen.findByTestId(`sidebar-project-task-delete-${target.id}`));
    const dialog = await screen.findByTestId(`delete-task-dialog-${target.id}`);
    fireEvent.click(within(dialog).getByTestId("confirm-task-delete-btn"));

    await waitFor(() => {
      expect(router.state.location.pathname).toBe(`/projects/${projectId}`);
    });
    resolvePendingSnapshot?.(baseSnap);
  });
});

describe("RealtimeSocket resync_required fallback", () => {
  it("normalizes legacy resync_required frames into resync messages", () => {
    const sockets: Array<{
      onopen: (() => void) | null;
      onmessage: ((event: { data: unknown }) => void) | null;
      onclose: ((event: { code: number; reason: string }) => void) | null;
      readyState: number;
      send: ReturnType<typeof vi.fn>;
      close: ReturnType<typeof vi.fn>;
    }> = [];

    class FakeWebSocket {
      static readonly OPEN = 1;
      onopen: (() => void) | null = null;
      onmessage: ((event: { data: unknown }) => void) | null = null;
      onclose: ((event: { code: number; reason: string }) => void) | null = null;
      readyState = 1;
      send = vi.fn();
      close = vi.fn();
      constructor() {
        sockets.push(this);
      }
    }

    vi.stubGlobal("WebSocket", FakeWebSocket);

    const received: UiServerMessage[] = [];
    const socket = new RealtimeSocket("ws://127.0.0.1:4318/ws");
    const unsubscribe = socket.subscribe(10, (msg) => received.push(msg));

    const ws = sockets[0];
    expect(ws).toBeDefined();
    ws?.onmessage?.({
      data: JSON.stringify({
        type: "resync_required",
        reason: "retention_gap",
        headSeq: 42,
      }),
    });
    ws?.onmessage?.({
      data: JSON.stringify({
        type: "resync",
        reason: "projection_updated",
        seq: 43,
      }),
    });

    expect(received).toEqual([
      { type: "resync", reason: "gap", seq: 42 },
      { type: "resync", reason: "projection_updated", seq: 43 },
    ]);
    unsubscribe();
  });
});

describe("snapshot-reducer AF project.archived and roleSessions sync", () => {
  it("applies project.archived in AF mode and updates roleSessions on session.created", async () => {
    const baseSnap = await createMockClient().getSnapshot();
    const project = baseSnap.projects[0] as Project;
    const baseSession = baseSnap.sessions[0] as Session;
    const afSnap: Snapshot = {
      ...baseSnap,
      seq: 20,
      projects: [project],
      roleSessions: { orchestrator: "s-old-orch", pms: { [project.id]: "s-old-pm" } },
      af: {
        projects: [{ id: project.id, path: project.path, kit: null, cards: [], runs: [] }],
        cards: [],
        runs: [],
      },
    };

    const afterArchive = applyDomainEvent(afSnap, {
      seq: 21,
      sessionId: null,
      ts: "2026-12-04T00:00:00.000Z",
      type: "project.archived",
      payload: { projectId: project.id },
    } as EventEnvelope);
    expect(afterArchive.projects).toEqual([]);
    expect(afterArchive.af?.projects).toEqual([]);

    const newOrch: Session = {
      ...baseSession,
      id: "s-new-orch",
      role: "orchestrator",
      projectId: null,
      archivedAt: null,
    };
    const afterOrch = applyDomainEvent(afterArchive, {
      seq: 22,
      sessionId: newOrch.id,
      ts: "2026-12-04T00:00:01.000Z",
      type: "session.created",
      payload: { session: newOrch },
    } as EventEnvelope);
    expect(afterOrch.roleSessions?.orchestrator).toBe("s-new-orch");

    const newPm: Session = {
      ...baseSession,
      id: "s-new-pm",
      role: "pm",
      projectId: "proj-2",
      archivedAt: null,
    };
    const afterPm = applyDomainEvent(afterOrch, {
      seq: 23,
      sessionId: newPm.id,
      ts: "2026-12-04T00:00:02.000Z",
      type: "session.created",
      payload: { session: newPm },
    } as EventEnvelope);
    expect(afterPm.roleSessions?.pms["proj-2"]).toBe("s-new-pm");

    const afterOrchArchived = applyDomainEvent(afterPm, {
      seq: 24,
      sessionId: newOrch.id,
      ts: "2026-12-04T00:00:03.000Z",
      type: "session.updated",
      payload: {
        session: {
          ...newOrch,
          status: "stopped",
          archivedAt: "2026-12-04T00:00:03.000Z",
        },
      },
    } as EventEnvelope);
    expect(afterOrchArchived.roleSessions?.orchestrator).toBeNull();

    const afterPmArchived = applyDomainEvent(afterOrchArchived, {
      seq: 25,
      sessionId: newPm.id,
      ts: "2026-12-04T00:00:04.000Z",
      type: "session.updated",
      payload: {
        session: {
          ...newPm,
          status: "stopped",
          archivedAt: "2026-12-04T00:00:04.000Z",
        },
      },
    } as EventEnvelope);
    expect(afterPmArchived.roleSessions?.pms["proj-2"]).toBeUndefined();
  });

  it("keeps archivedSessionCounts consistent across optimistic archive and subsequent WS session.updated", async () => {
    const client = createMockClient();
    const baseSnap = await client.getSnapshot();
    const target = fixtureSessions.find((s) => s.id === "s-search") as Session;
    const projectId = target.projectId as string;
    const archivedSession: Session = {
      ...target,
      status: "stopped",
      archivedAt: "2026-12-04T00:00:10.000Z",
    };
    vi.spyOn(client, "archiveSession").mockResolvedValue({
      session: archivedSession,
      worktree: { status: "none", message: null, unpushed: null },
    });

    let latest: SessionActions | undefined;
    const { queryClient } = renderAtPath(
      <SessionActionsProbe
        target={target}
        onActions={(a) => {
          latest = a;
        }}
      />,
      client,
      `/sessions/${target.id}`,
    );

    const beforeCount = baseSnap.archivedSessionCounts[projectId] ?? 0;
    queryClient.setQueryData<Snapshot>(snapshotKey, baseSnap);
    await screen.findByText("ready");

    latest?.archive();
    await waitFor(() => {
      const cached = queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(cached?.archivedSessionCounts[projectId]).toBe(beforeCount + 1);
    });

    const optimistic = queryClient.getQueryData<Snapshot>(snapshotKey) as Snapshot;
    const afterWs = applyDomainEvent(optimistic, {
      seq: optimistic.seq + 1,
      sessionId: target.id,
      ts: "2026-12-04T00:00:11.000Z",
      type: "session.updated",
      payload: { session: archivedSession },
    } as EventEnvelope);
    expect(afterWs.archivedSessionCounts[projectId]).toBe(beforeCount + 1);
  });
});

describe("deleted active project and active room recovery", () => {
  it("renders a recovery state with Home link when ProjectPage snapshot has no matching project", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => ({ ...baseSnap, projects: [] }),
    };

    renderAtPath(
      <ProjectPage projectId="proj-deleted" tab="chat" />,
      client,
      "/projects/proj-deleted",
    );

    const recovery = await screen.findByTestId("project-not-found");
    const homeLink = within(recovery).getByRole("link");
    expect(homeLink.getAttribute("href")).toBe("/");
  });

  it("clears selectedRoomId and navigates to /bots when the active room disappears from hydrated.rooms", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (rawUrl: string | URL | Request) => {
        const url =
          typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
        const json = (body: unknown) =>
          new Response(JSON.stringify(body), {
            status: 200,
            headers: { "content-type": "application/json" },
          });
        if (url.endsWith("/api/bots/status")) {
          return json({
            estop: false,
            estopEpoch: 1,
            runDriverRunning: true,
            classBEnabled: false,
          });
        }
        if (url.endsWith("/api/bots")) {
          return json({ bots: [] });
        }
        if (url.endsWith("/api/bots/rooms")) {
          return json({
            rooms: [
              {
                roomId: "room-kept",
                name: "Kept Room",
                memberCount: 2,
                activeChainStatus: "idle",
              },
            ],
          });
        }
        if (url.endsWith("/api/bots/approvals")) {
          return json({ approvals: [] });
        }
        if (url.endsWith("/api/bots/packs")) {
          return json({ packs: [] });
        }
        if (url.endsWith("/api/studios")) {
          return json({ studios: [] });
        }
        if (url.endsWith("/api/projects")) {
          return json({ projects: [] });
        }
        if (url.endsWith("/api/bots/library")) {
          return json({ entries: [] });
        }
        if (url.endsWith("/api/bots/board")) {
          return json({ epoch: 1, rows: [] });
        }
        return json({});
      }),
    );

    const { router } = renderAtPath(
      <BotsPage routeRoomId="room-deleted" />,
      createMockClient(),
      "/bots?room=room-deleted",
    );

    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/bots");
      expect(router.state.location.searchStr).toBe("");
    });
  });

  it("clears rooms and navigates to /bots when the last room is deleted even with initialRooms", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (rawUrl: string | URL | Request) => {
        const url =
          typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
        const json = (body: unknown) =>
          new Response(JSON.stringify(body), {
            status: 200,
            headers: { "content-type": "application/json" },
          });
        if (url.endsWith("/api/bots/status")) {
          return json({
            estop: false,
            estopEpoch: 1,
            runDriverRunning: true,
            classBEnabled: false,
          });
        }
        if (url.endsWith("/api/bots")) {
          return json({ bots: [] });
        }
        if (url.endsWith("/api/bots/rooms")) {
          return json({ rooms: [] });
        }
        if (url.endsWith("/api/bots/approvals")) {
          return json({ approvals: [] });
        }
        if (url.endsWith("/api/bots/packs")) {
          return json({ packs: [] });
        }
        if (url.endsWith("/api/studios")) {
          return json({ studios: [] });
        }
        if (url.endsWith("/api/projects")) {
          return json({ projects: [] });
        }
        if (url.endsWith("/api/bots/library")) {
          return json({ entries: [] });
        }
        if (url.endsWith("/api/bots/board")) {
          return json({ epoch: 1, rows: [] });
        }
        return json({});
      }),
    );

    const { router } = renderAtPath(
      <BotsPage
        routeRoomId="room-last"
        initialRooms={[
          {
            roomId: "room-last",
            name: "Last Room",
            memberCount: 1,
            activeChainStatus: "idle",
          },
        ]}
      />,
      createMockClient(),
      "/bots?room=room-last",
    );

    await waitFor(() => {
      expect(router.state.location.pathname).toBe("/bots");
      expect(router.state.location.searchStr).toBe("");
    });
  });
});

describe("mutation invalidations and config file delete cleanup", () => {
  it("invalidates automationKeys.all when deleting from ScheduleCard", async () => {
    const client = createMockClient();
    const listRes = await client.automations.list();
    const item = listRes.automations.find((entry) => entry.automation.source === "database") ?? {
      ...(listRes.automations[0] as AutomationListItem),
      automation: {
        ...(listRes.automations[0] as AutomationListItem).automation,
        source: "database" as const,
      },
    };
    const projectId = (fixtureProjects[0] as Project).id;
    vi.spyOn(window, "confirm").mockReturnValue(true);
    const removeSpy = vi.spyOn(client.automations, "remove").mockResolvedValue(undefined);

    const { queryClient, router } = renderAtPath(
      <ScheduleCardHarness item={item} projectId={projectId} />,
      client,
      `/projects/${projectId}/automations/${item.automation.id}`,
    );
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.click(await screen.findByRole("button", { name: "Delete automation" }));

    await waitFor(() => expect(removeSpy).toHaveBeenCalledWith(item.automation.id));
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: automationKeys.all });
    });
    await waitFor(() => {
      expect(router.state.location.pathname).toBe(`/projects/${projectId}/automations`);
    });
  });

  it("invalidates snapshotKey when RemoteWarningBanner disconnects GitHub", async () => {
    const client = createMockClient();
    const baseProject = fixtureProjects.find((p) => p.id === "p-storefront") as Project;
    const warned: Project = {
      ...baseProject,
      remoteWarning: {
        code: "github_remote_missing",
        remoteUrl: null,
        detectedAt: baseProject.createdAt,
      },
    };
    const disconnectSpy = vi
      .spyOn(client, "disconnectGithub")
      .mockResolvedValue({ project: baseProject });

    const { queryClient } = renderWithClient(<RemoteWarningBanner project={warned} />, client, {
      withRouter: true,
    });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.click(await screen.findByRole("button", { name: "Make local-only" }));

    await waitFor(() => expect(disconnectSpy).toHaveBeenCalledWith(warned.id));
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
    });
  });

  it("updates roleSessions and invalidates snapshotKey in useStartFresh", async () => {
    const client = createMockClient();
    const baseSnap = await client.getSnapshot();
    const pmSession: Session = {
      ...(fixtureSessions[0] as Session),
      id: "s-pm-old",
      role: "pm",
      projectId: "p-storefront",
      status: "idle",
      archivedAt: null,
    };
    const freshPm: Session = {
      ...pmSession,
      id: "s-pm-fresh",
    };
    const startFreshSpy = vi.spyOn(client.orchestration, "startFresh").mockResolvedValue({
      session: freshPm,
      archivedSessionId: undefined,
    });

    const beforeCount = baseSnap.archivedSessionCounts["p-storefront"] ?? 0;
    const before: Snapshot = {
      ...baseSnap,
      sessions: [pmSession],
      roleSessions: { orchestrator: null, pms: { "p-storefront": pmSession.id } },
    };
    const after: Snapshot = {
      ...before,
      sessions: [{ ...pmSession, archivedAt: pmSession.updatedAt }, freshPm],
      roleSessions: { orchestrator: null, pms: { "p-storefront": freshPm.id } },
      archivedSessionCounts: { ...before.archivedSessionCounts, "p-storefront": beforeCount + 1 },
    };
    const checked = Promise.withResolvers<void>();
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
      if (!startFreshSpy.mock.calls.length) return before;
      await checked.promise;
      return after;
    });

    let openDialog: (() => void) | undefined;
    const { queryClient } = renderAtPath(
      <StartFreshProbe
        target={pmSession}
        onOpen={(open) => {
          openDialog = open;
        }}
      />,
      client,
      `/sessions/${pmSession.id}`,
    );

    queryClient.setQueryData<Snapshot>(snapshotKey, before);

    await screen.findByText("ready");
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    act(() => {
      openDialog?.();
    });
    fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));

    await waitFor(() => expect(startFreshSpy).toHaveBeenCalled());
    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: snapshotKey });
    });
    const updated = queryClient.getQueryData<Snapshot>(snapshotKey);
    expect(updated?.roleSessions?.pms["p-storefront"]).toBe("s-pm-fresh");
    expect(updated?.sessions.find((s) => s.id === pmSession.id)?.archivedAt).toBeTruthy();
    expect(updated?.archivedSessionCounts["p-storefront"]).toBe(beforeCount + 1);
    expect(updated?.sessions.some((s) => s.id === freshPm.id)).toBe(true);
    checked.resolve();
    await waitFor(() => expect(queryClient.isFetching({ queryKey: snapshotKey })).toBe(0));
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.roleSessions).toEqual(
      after.roleSessions,
    );
  });

  it("invalidates agent-config-mcp when ConnectorCatalog upserts an MCP server", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify({}), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
      ),
    );
    const client = createMockClient();
    client.agentConfig.listMcp = vi.fn(async () => ({ servers: [] }));
    client.agentConfig.upsertMcp = vi.fn(async () => ({
      file: "~/.claude.json",
      backupPath: null,
      servers: [],
    }));

    const { queryClient } = renderWithClient(<ConnectorCatalog />, client);
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    fireEvent.click(await screen.findByTestId("catalog-mcp-preset-btn-remote-https"));
    fireEvent.click(screen.getByTestId("catalog-mcp-save-btn"));

    await waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["agent-config-mcp"] });
    });
  });

  it("resets selection and skips refetching deleted dynamic skill paths in ConfigFilesView", async () => {
    const skillA: AgentConfigFile = {
      provider: "claude",
      root: "home",
      path: ".claude/skills/alpha/SKILL.md",
      kind: "skill",
      scope: "user",
      name: "alpha",
      absolutePath: "/home/user/.claude/skills/alpha/SKILL.md",
      exists: true,
      sizeBytes: 10,
      modifiedAt: "2026-12-04T00:00:00.000Z",
    };
    const skillB: AgentConfigFile = {
      ...skillA,
      path: ".claude/skills/beta/SKILL.md",
      name: "beta",
      absolutePath: "/home/user/.claude/skills/beta/SKILL.md",
    };

    let currentFiles: AgentConfigFile[] = [skillA, skillB];
    const client = createMockClient();
    client.agentConfig.list = vi.fn(async () => ({ files: currentFiles, autoMemoryDir: null }));
    const readSpy = vi.fn(async (locator) => ({
      ...locator,
      absolutePath: `/home/user/${locator.path}`,
      exists: true,
      content: "# skill",
      sha256: "sha-1",
    }));
    client.agentConfig.read = readSpy;
    client.agentConfig.remove = vi.fn(async (locator) => {
      currentFiles = currentFiles.filter((f) => f.path !== locator.path);
      return { deleted: true, backupPath: null };
    });

    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === "(max-width: 767.98px)",
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }));

    const { container } = renderWithClient(
      <ConfigFilesView projectId={null} kinds={["skill"]} emptyText="No skills" />,
      client,
    );

    const alphaRow = await screen.findByRole("button", { name: /alpha/ });
    fireEvent.click(alphaRow);

    const deleteBtn = await screen.findByRole("button", { name: "Delete alpha" });
    const alphaReadsBefore = readSpy.mock.calls.filter(
      (args) => args[0]?.path === skillA.path,
    ).length;
    expect(alphaReadsBefore).toBe(1);

    fireEvent.click(deleteBtn);
    const confirmBtn = await screen.findByRole("button", { name: "Delete" });
    fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(client.agentConfig.remove).toHaveBeenCalledWith(
        { root: "home", projectId: undefined, path: skillA.path },
        { folder: true },
      );
    });
    await waitFor(() => {
      const aside = container.querySelector("aside");
      expect(aside?.hidden).toBe(false);
    });
    const alphaReadsAfter = readSpy.mock.calls.filter(
      (args) => args[0]?.path === skillA.path,
    ).length;
    expect(alphaReadsAfter).toBe(1);
  });

  it("keeps non-dynamic memory file delete refetching without closing phone editor, and skips transient reads on desktop dynamic delete", async () => {
    const memoryFile: AgentConfigFile = {
      provider: "claude",
      root: "home",
      path: ".claude/CLAUDE.md",
      kind: "memory",
      scope: "user",
      name: "CLAUDE.md",
      absolutePath: "/home/user/.claude/CLAUDE.md",
      exists: true,
      sizeBytes: 12,
      modifiedAt: "2026-12-04T00:00:00.000Z",
    };
    let memoryExists = true;
    const client = createMockClient();
    client.agentConfig.list = vi.fn(async () => ({
      files: [{ ...memoryFile, exists: memoryExists }],
      autoMemoryDir: null,
    }));
    const readSpy = vi.fn(async (locator) => ({
      ...locator,
      absolutePath: `/home/user/${locator.path}`,
      exists: memoryExists,
      content: memoryExists ? "# memory" : "",
      sha256: memoryExists ? "sha-mem" : null,
    }));
    client.agentConfig.read = readSpy;
    client.agentConfig.remove = vi.fn(async () => {
      memoryExists = false;
      return { deleted: true, backupPath: null };
    });

    vi.stubGlobal("matchMedia", (query: string) => ({
      matches: query === "(max-width: 767.98px)",
      media: query,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    }));

    const { container } = renderWithClient(
      <ConfigFilesView projectId={null} kinds={["memory"]} emptyText="No memory" />,
      client,
    );

    fireEvent.click(await screen.findByRole("button", { name: /CLAUDE\.md/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete CLAUDE.md" }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete" }));

    await waitFor(() => {
      expect(readSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
    });
    expect(container.querySelector("aside")?.hidden).toBe(true);
  });
});
