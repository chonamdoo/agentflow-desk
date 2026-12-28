import type {
  AgentConfigFile,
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
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConfigFilesView } from "@/components/agents/config-files-view";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { snapshotKey } from "@/lib/queries";
import { type SessionActions, useSessionActions } from "@/lib/session-actions";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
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

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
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

describe("mutation invalidations and config file delete cleanup", () => {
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

    Object.defineProperty(window, "innerWidth", {
      configurable: true,
      writable: true,
      value: 390,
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
    const confirmBtn = await screen.findByRole("button", { name: /^(Delete|삭제)$/ });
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
});
