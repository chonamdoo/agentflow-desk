import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  type Project,
  ServerToClientMessage,
  type Session,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  useWorkTaskSessionState,
  WorkTaskSessionBar,
  WorkTaskSessionDock,
} from "@/components/orchestration/pm-work-task-session";
import {
  PmWorkTasksMobileTrigger,
  PmWorkTasksNarrowToggle,
  PmWorkTasksPanel,
} from "@/components/orchestration/pm-work-tasks-panel";
import { RightPanel } from "@/components/workbench/right-panel";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import {
  clearPmWorkTasksClientState,
  fetchPmWorkTasks,
  formatWorkTaskElapsedKo,
  isWorkTaskSession,
  readPmAnswerCountSeen,
  readPmConversationScroll,
  recordPmAnswerCountSeen,
  resolveWorkTaskSessionAccess,
  summarizeWorkTasks,
  WorkTaskDetailResponseSchema,
  type WorkTaskItem,
  type WorkTaskListResponse,
  WorkTaskListResponseSchema,
  workTaskStatusMeta,
  writePmConversationScroll,
} from "@/lib/pm-work-tasks";
import { activeSessions } from "@/lib/session-filter";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";

vi.mock("@/components/on-demand", () => ({
  DiffPanel: ({ sessionId }: { sessionId: string }) => (
    <div data-testid="mock-diff-panel">{sessionId}</div>
  ),
  FilesPanel: ({ sessionId }: { sessionId: string }) => (
    <div data-testid="mock-files-panel">{sessionId}</div>
  ),
}));

vi.mock("@tanstack/react-router", () => ({
  useNavigate: () => vi.fn(),
  Link: ({
    to,
    params,
    children,
    ...rest
  }: {
    to: string;
    params?: Record<string, string>;
    children: React.ReactNode;
    [key: string]: unknown;
  }) => {
    const href = params
      ? Object.entries(params).reduce((acc, [key, value]) => acc.replace(`$${key}`, value), to)
      : to;
    return (
      <a href={href} {...rest}>
        {children}
      </a>
    );
  },
}));

const FIXTURE = JSON.parse(
  readFileSync(
    resolve(process.cwd(), "../../../design/fixtures/pm-work-tasks/responses.json"),
    "utf8",
  ),
) as {
  event: unknown;
  list: {
    tasks: Array<Record<string, unknown>>;
    [key: string]: unknown;
  };
  details: Record<string, unknown>;
};

function makeQueryClient(
  pmWorkTasksAvailable: boolean,
  extra?: {
    projects?: Project[];
    sessions?: Session[];
    projectsModesAvailable?: boolean;
  },
) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  });
  client.setQueryData<Partial<Snapshot>>(["snapshot"], {
    projects: extra?.projects,
    sessions: extra?.sessions,
    capabilities: {
      schema: 1,
      items: {
        "sessions.pm_work_tasks": pmWorkTasksAvailable
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
        ...(extra?.projectsModesAvailable ? { "projects.modes": { state: "available" } } : {}),
      },
    } as Snapshot["capabilities"],
  });
  return client;
}

function renderPanel(
  pmWorkTasksAvailable: boolean,
  sessionId = "session-pm",
  extra?: Parameters<typeof makeQueryClient>[1],
  onTaskOpened?: () => void,
) {
  const qc = makeQueryClient(pmWorkTasksAvailable, extra);
  return render(
    <QueryClientProvider client={qc}>
      <ClientProvider client={createMockClient()}>
        <PmWorkTasksPanel sessionId={sessionId} onTaskOpened={onTaskOpened} />
      </ClientProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  clearPmWorkTasksClientState();
  useTranscriptsStore.getState().clearAll();
  useComposerStore.setState({ drafts: {} });
  useLayoutStore.setState({
    rightOpen: true,
    rightSheetOpen: false,
    savedRightPanel: null,
    rightTab: "diff",
    childThread: null,
    selectedFile: null,
    sideChat: null,
    activeRightSessionId: null,
    shellSessionId: null,
    rightTabSelectionSeq: 0,
    rightTabSelectedForSessionId: null,
    pendingExternalRightTab: false,
  });
  useConnectionStore.setState({
    viewOnly: false,
    hostMode: "normal",
    disconnected: false,
    hostInstanceId: null,
    accountScope: null,
    auth: "unknown",
    hostOriginExpired: false,
    checkingDrafts: false,
  });
});

describe("PM work tasks contracts and panel", () => {
  it("parses canonical fixture list, details, ws event, and nullable/omitted kind", () => {
    const list = WorkTaskListResponseSchema.parse(FIXTURE.list);
    expect(list.tasks.length).toBeGreaterThan(0);
    for (const detail of Object.values(FIXTURE.details)) {
      const parsed = WorkTaskDetailResponseSchema.parse(detail);
      expect(parsed.task.id.length).toBeGreaterThan(0);
    }
    const nullableKindList = structuredClone(FIXTURE.list);
    (nullableKindList.tasks[0] as Record<string, unknown>).kind = null;
    delete (nullableKindList.tasks[1] as Record<string, unknown>).kind;
    const parsedNullable = WorkTaskListResponseSchema.parse(nullableKindList);
    expect(parsedNullable.tasks[0]?.kind).toBeNull();
    expect(parsedNullable.tasks[1]?.kind).toBeUndefined();

    const wsEvent = ServerToClientMessage.parse(FIXTURE.event);
    expect(wsEvent.type).toBe("work_tasks");
    if (wsEvent.type === "work_tasks") {
      expect(wsEvent.revision).toBe(list.revision);
    }
  });

  it("hides work_task sessions from activeSessions and maps contract statuses and unknown states/reasons", () => {
    const regular = {
      id: "s-regular",
      projectId: "p-1",
      role: "agent",
      purpose: "work",
      updatedAt: "2026-12-23T05:00:00Z",
      archivedAt: null,
    } as Session;
    const child = {
      id: "s-task",
      projectId: "p-1",
      role: "agent",
      purpose: "work_task",
      parentSessionId: "s-pm",
      updatedAt: "2026-12-23T05:01:00Z",
      archivedAt: null,
    } as Session;
    expect(isWorkTaskSession(child)).toBe(true);
    expect(isWorkTaskSession(regular)).toBe(false);
    expect(activeSessions([regular, child], "p-1").map((s) => s.id)).toEqual(["s-regular"]);
    expect(workTaskStatusMeta("waiting", "dependency")).toEqual({
      labelKo: "대기",
      tone: "idle",
    });
    expect(workTaskStatusMeta("running", null)).toEqual({
      labelKo: "진행 중",
      tone: "running",
    });
    expect(workTaskStatusMeta("paused", "user")).toEqual({
      labelKo: "멈춤",
      tone: "idle",
    });
    for (const reason of [
      "provider_disabled",
      "unknown_provider",
      "unsupported_af_coding_provider",
      "provider_not_selected",
    ]) {
      expect(workTaskStatusMeta("paused", reason)).toEqual({ labelKo: "멈춤", tone: "idle" });
    }
    expect(workTaskStatusMeta("needs_review", "provider_mcp_unsupported")).toEqual({
      labelKo: "확인 필요",
      tone: "needs",
    });
    for (const reason of ["worker_permission", "worker_not_attached"]) {
      expect(workTaskStatusMeta("needs_review", reason)).toEqual({
        labelKo: "막힘",
        tone: "needs",
      });
    }
    expect(workTaskStatusMeta("future_unknown_state")).toEqual({
      labelKo: "확인 필요",
      tone: "needs",
    });
    expect(workTaskStatusMeta("running", "future_unknown_reason")).toEqual({
      labelKo: "확인 필요",
      tone: "needs",
    });
    const baseTask = WorkTaskListResponseSchema.parse(FIXTURE.list).tasks[0] as WorkTaskItem;
    expect(
      summarizeWorkTasks([
        { ...baseTask, status: "running", reason: null },
        { ...baseTask, id: "t-u1", status: "future_unknown_state", reason: null },
        { ...baseTask, id: "t-u2", status: "waiting", reason: "future_unknown_reason" },
        { ...baseTask, id: "t-done", status: "done", reason: null },
      ]),
    ).toEqual({
      total: 4,
      activeCount: 1,
      needsReviewCount: 2,
      doneCount: 1,
    });
  });

  it("renders nothing and makes zero fetches when sessions.pm_work_tasks is disabled", () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    renderPanel(false);
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("renders dynamic provider rows, hides null changedFiles, expands detail, and toggles pause/resume", async () => {
    const baseList = structuredClone(FIXTURE.list);
    const first = baseList.tasks[0] as Record<string, unknown>;
    first.provider = "future-provider-x";
    first.changedFiles = null;
    first.status = "needs_review";
    first.reason = "worker_permission";
    first.activity = "프로젝트 권한을 ‘자동’ 이상으로 고르면 이어서 시작해요.";
    first.unblock = "project_permission";
    const second = baseList.tasks[1] as Record<string, unknown>;
    second.canPause = false;
    second.canResume = true;
    second.status = "paused";

    const detailBody = structuredClone(FIXTURE.details.choiceOpen) as Record<string, unknown>;
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/pause") && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            task: { ...first, status: "paused", canPause: false, canResume: true },
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      if (url.endsWith("/work-tasks/slice-poster")) {
        return new Response(JSON.stringify(detailBody), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify(baseList), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderPanel(true);

    const panel = await screen.findByTestId("pm-work-tasks-panel");
    expect(panel).toBeTruthy();
    expect(screen.getByTestId("pm-work-task-provider-slice-poster").textContent).toBe(
      "future-provider-x",
    );
    expect(screen.getByTestId("pm-work-task-row-slice-poster").textContent).not.toContain(
      "바뀐 파일",
    );
    expect(screen.getByTestId("pm-work-task-open-slice-poster").getAttribute("href")).toBe(
      "/sessions/session-poster",
    );
    expect(screen.getByTestId("pm-work-task-status-slice-poster").textContent).toBe("막힘");
    expect(screen.getByTestId("pm-work-task-row-slice-poster").textContent).toContain(
      "이어서 시작해요",
    );
    expect(screen.getByTestId("pm-unblock-project_permission").getAttribute("href")).toBe(
      `/projects/${FIXTURE.list.projectId}`,
    );

    fireEvent.click(screen.getByTestId("pm-work-task-detail-toggle-slice-poster"));
    const detail = await screen.findByTestId("pm-work-task-detail-slice-poster");
    expect(detail.textContent).toContain("두 가지 색으로 그렸어요");
    expect(screen.queryByTestId("pm-work-task-attempts-slice-poster")).toBeNull();

    fireEvent.click(screen.getByTestId("pm-work-task-pause-slice-poster"));
    await waitFor(() => {
      expect(
        fetchMock.mock.calls.some(
          ([url, init]) =>
            String(url).endsWith("/work-tasks/slice-poster/pause") && init?.method === "POST",
        ),
      ).toBe(true);
    });
  });

  it("disables pause and resume controls when viewOnly or hostMode lock is active", async () => {
    useConnectionStore.setState({ viewOnly: true, hostMode: "normal" });
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify(FIXTURE.list), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
      ),
    );
    const view = renderPanel(true);
    const pauseBtn = (await screen.findByTestId(
      "pm-work-task-pause-slice-poster",
    )) as HTMLButtonElement;
    expect(pauseBtn.disabled).toBe(true);
    view.unmount();

    useConnectionStore.setState({ viewOnly: false, hostMode: "boot-hold" });
    renderPanel(true);
    const heldPauseBtn = (await screen.findByTestId(
      "pm-work-task-pause-slice-poster",
    )) as HTMLButtonElement;
    expect(heldPauseBtn.disabled).toBe(true);
  });

  it("keeps cached panel visible on refetch error and uses read error copy", async () => {
    let listCalls = 0;
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/work-tasks/slice-poster")) {
        return new Response(JSON.stringify({ error: { code: "http_500", message: "boom" } }), {
          status: 500,
          headers: { "content-type": "application/json" },
        });
      }
      listCalls += 1;
      if (listCalls === 1) {
        return new Response(JSON.stringify(FIXTURE.list), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({ error: { code: "http_500", message: "boom" } }), {
        status: 500,
        headers: { "content-type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const qc = makeQueryClient(true);
    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={createMockClient()}>
          <PmWorkTasksPanel sessionId="session-pm" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    fireEvent.click(screen.getByTestId("pm-work-task-detail-toggle-slice-poster"));
    const detailAlert = await screen.findByRole("alert");
    expect(detailAlert.textContent).toBe("작업 정보를 불러오지 못했어요. 다시 시도해 주세요.");

    await act(async () => {
      await qc.refetchQueries({ queryKey: ["pm-work-tasks", "session-pm", "list"] });
    });
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    expect((await screen.findByTestId("pm-work-tasks-error")).textContent).toBe(
      "작업 정보를 불러오지 못했어요. 다시 시도해 주세요.",
    );
  });

  it("tracks seen PM answerCount when opening a work task session", async () => {
    const listBody = structuredClone(FIXTURE.list);
    (listBody.pm as Record<string, unknown>).answerCount = 4;
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify(listBody), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
      ),
    );
    renderPanel(true, "session-pm-seen");
    fireEvent.click(await screen.findByTestId("pm-work-task-open-slice-poster"));
    expect(readPmAnswerCountSeen("session-pm-seen")).toBe(4);
    recordPmAnswerCountSeen("session-pm-seen", 6);
    expect(readPmAnswerCountSeen("session-pm-seen")).toBe(6);
  });

  it("shows prior attempts only when present and hides them when omitted", async () => {
    const detailWithAttempts = {
      ...(structuredClone(FIXTURE.details.choiceOpen) as Record<string, unknown>),
      attempts: [
        {
          attempt: 1,
          sessionId: "session-poster-old",
          status: "failed",
          reason: "turn_failed",
          startedAt: "2026-12-23T04:00:00Z",
          endedAt: "2026-12-23T04:05:00Z",
        },
      ],
    };
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/work-tasks/slice-poster")) {
        return new Response(JSON.stringify(detailWithAttempts), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify(FIXTURE.list), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", fetchMock);
    const closePanel = vi.fn();
    renderPanel(true, "session-pm", undefined, closePanel);
    fireEvent.click(await screen.findByTestId("pm-work-task-detail-toggle-slice-poster"));
    const attempts = await screen.findByTestId("pm-work-task-attempts-slice-poster");
    expect(attempts.textContent).toContain("1번째");
    const link = within(attempts).getByRole("link", { name: "대화 보기" });
    expect(link.getAttribute("href")).toBe("/sessions/session-poster-old");
    fireEvent.click(link);
    expect(closePanel).toHaveBeenCalledTimes(1);
  });

  it("renders work tasks for general and mixed project PM sessions without opening coding PR controls", async () => {
    const fetchMock = vi.fn(
      async () =>
        new Response(JSON.stringify(FIXTURE.list), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
    );
    vi.stubGlobal("fetch", fetchMock);

    for (const mode of ["general", "mixed"] as const) {
      const project = {
        id: `p-${mode}`,
        projectMode: mode,
      } as Project;
      const pmSession = {
        id: `pm-${mode}`,
        projectId: project.id,
        role: "pm",
      } as Session;
      const view = renderPanel(true, pmSession.id, {
        projects: [project],
        sessions: [pmSession],
        projectsModesAvailable: true,
      });
      const panel = await screen.findByTestId("pm-work-tasks-panel");
      expect(panel.textContent).toContain("포스터 시안");
      expect(panel.querySelector("a[href*='/pr']")).toBeNull();
      view.unmount();
    }
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("skips fetches for non-PM and projectless sessions", () => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    const agentSession = { id: "s-agent", projectId: "p-1", role: "agent" } as Session;
    const projectlessPm = { id: "s-pm-no-proj", projectId: null, role: "pm" } as Session;

    const view1 = renderPanel(true, agentSession.id, { sessions: [agentSession] });
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();
    view1.unmount();

    renderPanel(true, projectlessPm.id, { sessions: [projectlessPm] });
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("shows retryable error alert on initial fetch failure and hides quietly on empty success", async () => {
    let calls = 0;
    const fetchMock = vi.fn(async () => {
      calls += 1;
      if (calls === 1) {
        return new Response(JSON.stringify({ error: { code: "http_500", message: "boom" } }), {
          status: 500,
          headers: { "content-type": "application/json" },
        });
      }
      if (calls === 2) {
        return new Response(JSON.stringify(FIXTURE.list), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify({ ...FIXTURE.list, tasks: [] }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    const view = renderPanel(true, "session-pm-init-err");
    const alert = await screen.findByTestId("pm-work-tasks-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("작업 정보를 불러오지 못했어요. 다시 시도해 주세요.");
    fireEvent.click(screen.getByTestId("pm-work-tasks-error-retry"));
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    view.unmount();

    renderPanel(true, "session-pm-empty");
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(3));
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();
    expect(screen.queryByTestId("pm-work-tasks-error")).toBeNull();
  });

  it("filters tasks by status, highlights active task, and formats real elapsedMs only when present", async () => {
    const listBody = structuredClone(FIXTURE.list);
    (listBody.tasks[0] as Record<string, unknown>).elapsedMs = 120_000;
    (listBody.tasks[0] as Record<string, unknown>).todo = { done: 1, total: 3 };
    (listBody.tasks[1] as Record<string, unknown>).status = "running";
    (listBody.tasks[1] as Record<string, unknown>).reason = null;
    (listBody.tasks[1] as Record<string, unknown>).elapsedMs = null;

    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify(listBody), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
      ),
    );

    const qc = makeQueryClient(true);
    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={createMockClient()}>
          <PmWorkTasksPanel sessionId="session-pm" activeTaskSessionId="session-poster" variant="rail" />
        </ClientProvider>
      </QueryClientProvider>,
    );

    const activeRow = await screen.findByTestId("pm-work-task-row-slice-poster");
    expect(activeRow.getAttribute("data-active")).toBe("true");
    expect(activeRow.textContent).toContain("할 일 1/3");
    expect(activeRow.textContent).toContain("2분");
    expect(formatWorkTaskElapsedKo(null)).toBeNull();

    fireEvent.click(screen.getByTestId("pm-work-tasks-filter-running"));
    expect(screen.queryByTestId("pm-work-task-row-slice-poster")).toBeNull();
    expect(screen.getByTestId("pm-work-task-row-slice-copy")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-work-tasks-filter-all"));
    expect(screen.getByTestId("pm-work-task-row-slice-poster")).toBeTruthy();
  });

  it("blocks sends and mutations on prior attempt, mismatched project/PM, loading, error, offline, viewOnly, and disabled capability", () => {
    const parsedList: WorkTaskListResponse = WorkTaskListResponseSchema.parse(FIXTURE.list);
    const parentPm = { id: "session-pm", role: "pm", projectId: "project-1" } as Session;
    const activeSession = {
      id: "session-poster",
      projectId: "project-1",
      purpose: "work_task",
      parentSessionId: "session-pm",
      archivedAt: null,
    } as Session;
    const priorAttemptSession = {
      id: "session-poster-old",
      projectId: "project-1",
      purpose: "work_task",
      parentSessionId: "session-pm",
      archivedAt: null,
    } as Session;

    const base = {
      session: activeSession,
      parentSession: parentPm,
      capabilityAvailable: true,
      listStatus: "success" as const,
      listData: parsedList,
      viewOnly: false,
      offline: false,
      hostMode: "normal" as const,
      draftsLocked: false,
      projectArchived: false,
    };

    expect(resolveWorkTaskSessionAccess(base)).toMatchObject({
      canSend: true,
      canMutate: true,
      isPriorAttempt: false,
      blockReason: null,
    });
    expect(
      resolveWorkTaskSessionAccess({ ...base, session: priorAttemptSession }),
    ).toMatchObject({
      canSend: false,
      canMutate: false,
      isPriorAttempt: true,
      blockReason: "prior_attempt",
    });
    expect(
      resolveWorkTaskSessionAccess({
        ...base,
        listData: { ...parsedList, projectId: "project-other" },
      }),
    ).toMatchObject({ canSend: false, blockReason: "project_mismatch" });
    expect(
      resolveWorkTaskSessionAccess({
        ...base,
        listData: { ...parsedList, sessionId: "session-pm-other" },
      }),
    ).toMatchObject({ canSend: false, blockReason: "pm_mismatch" });
    expect(
      resolveWorkTaskSessionAccess({ ...base, listStatus: "loading", listData: undefined }),
    ).toMatchObject({ canSend: false, blockReason: "loading", readOnlyNotice: null });
    expect(
      resolveWorkTaskSessionAccess({ ...base, listStatus: "error", listData: undefined }),
    ).toMatchObject({ canSend: false, blockReason: "lookup_error" });
    expect(resolveWorkTaskSessionAccess({ ...base, offline: true })).toMatchObject({
      canSend: false,
      canMutate: false,
      blockReason: "offline",
    });
    expect(resolveWorkTaskSessionAccess({ ...base, viewOnly: true })).toMatchObject({
      canSend: false,
      canMutate: false,
      blockReason: "view_only",
    });
    expect(resolveWorkTaskSessionAccess({ ...base, capabilityAvailable: false })).toMatchObject({
      canSend: false,
      canMutate: false,
      blockReason: "capability_disabled",
    });
  });

  it("renders work task back bar with unread count, live todos, and per-send external approval via respond", async () => {
    const listBody = structuredClone(FIXTURE.list);
    (listBody.pm as Record<string, unknown>).answerCount = 5;
    recordPmAnswerCountSeen("session-pm", 3);

    const sendDetail = structuredClone(FIXTURE.details.sendOpen);
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL) => {
        const url = String(input);
        if (url.endsWith("/work-tasks/slice-mail")) {
          return new Response(JSON.stringify(sendDetail), {
            status: 200,
            headers: { "content-type": "application/json" },
          });
        }
        return new Response(JSON.stringify(listBody), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }),
    );

    const mailSession = {
      id: "session-mail",
      projectId: "project-1",
      role: "agent",
      purpose: "work_task",
      parentSessionId: "session-pm",
      provider: "claude",
      archivedAt: null,
    } as Session;
    const pmSession = {
      id: "session-pm",
      projectId: "project-1",
      role: "pm",
      purpose: "pm",
      provider: "claude",
      archivedAt: null,
    } as Session;

    useTranscriptsStore.setState({
      byId: {
        "session-mail": {
          sessionId: "session-mail",
          rootThreadId: "thread-mail",
          threads: {
            "thread-mail": {
              id: "thread-mail",
              parentThreadId: null,
              itemIds: ["todo-1"],
              activeTurnId: null,
            },
          },
          items: {
            "todo-1": {
              threadId: "thread-mail",
              turnId: "turn-1",
              createdAt: "2026-12-23T05:00:00Z",
              item: {
                id: "todo-1",
                kind: "todo_list",
                status: "completed",
                todos: [
                  { text: "수신처 확인", status: "completed" },
                  { text: "발송 승인 대기", status: "in_progress" },
                ],
              },
            },
          },
        } as never,
      },
    });

    const mockClient = createMockClient();
    const respondSpy = vi.spyOn(mockClient, "respond").mockResolvedValue(undefined);
    const qc = makeQueryClient(true, { sessions: [pmSession, mailSession] });

    function Harness() {
      const state = useWorkTaskSessionState(mailSession);
      return (
        <>
          <WorkTaskSessionBar session={mailSession} state={state} />
          <WorkTaskSessionDock session={mailSession} state={state} />
        </>
      );
    }

    render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={mockClient}>
          <Harness />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect((await screen.findByTestId("work-task-back-to-pm-count")).textContent).toBe("+2");
    expect((await screen.findByTestId("pm-work-task-todos-slice-mail")).textContent).toContain(
      "수신처 확인",
    );
    const decision = await screen.findByTestId("pm-task-decision-slice-mail");
    expect(decision.textContent).toContain("홍보 메일");
    expect(decision.textContent).toContain("press@example.com, partner@example.com");
    expect(decision.textContent).toContain("신청 안내");
    expect(screen.getByTestId("pm-send-body-slice-mail").textContent).toBe(
      "내일 10시에 신청을 엽니다.",
    );

    fireEvent.click(screen.getByTestId("pm-send-approve-slice-mail"));
    await waitFor(() => {
      expect(respondSpy).toHaveBeenCalledWith("session-mail", "wreq-mail", {
        kind: "approval",
        decision: "allow_once",
      });
    });
  });

  it("reads the PM list again when the initial host identity arrives during page load", async () => {
    useConnectionStore.setState({ hostInstanceId: null, accountScope: null });
    const get = vi.fn()
      .mockImplementationOnce(async () => {
        useConnectionStore.setState({ hostInstanceId: "host-a" });
        return Response.json({ ...FIXTURE.list, tasks: [] });
      })
      .mockImplementationOnce(async () => Response.json(FIXTURE.list));
    vi.stubGlobal("fetch", get);
    const list = await fetchPmWorkTasks("session-pm");
    expect(list.tasks).toHaveLength(FIXTURE.list.tasks.length);
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("aborts stale work-task fetches on connection switch and isolates per-conversation scroll positions", async () => {
    useConnectionStore.setState({ hostInstanceId: "host-a", accountScope: "acct-1" });
    writePmConversationScroll("session-pm", "thread-pm", { scrollTop: 320, atEnd: false });
    writePmConversationScroll("session-poster", "thread-poster", { scrollTop: 95, atEnd: false });
    expect(readPmConversationScroll("session-pm", "thread-pm")).toEqual({
      scrollTop: 320,
      atEnd: false,
    });
    expect(readPmConversationScroll("session-poster", "thread-poster")).toEqual({
      scrollTop: 95,
      atEnd: false,
    });

    const deferred: { resolve: ((res: Response) => void) | null } = { resolve: null };
    vi.stubGlobal(
      "fetch",
      vi.fn(
        () =>
          new Promise<Response>((resolve) => {
            deferred.resolve = resolve;
          }),
      ),
    );
    const pending = fetchPmWorkTasks("session-pm");
    useConnectionStore.setState({ hostInstanceId: "host-b" });
    expect(readPmConversationScroll("session-pm", "thread-pm")).toBeNull();
    deferred.resolve?.(
      new Response(JSON.stringify(FIXTURE.list), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    await expect(pending).rejects.toMatchObject({ name: "AbortError" });
  });

  it("renders narrow desktop toggle and mobile above-composer trigger with shared task list sheet", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify(FIXTURE.list), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
      ),
    );

    Object.defineProperty(window, "innerWidth", { value: 900, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
    const narrowQc = makeQueryClient(true);
    const narrowView = render(
      <QueryClientProvider client={narrowQc}>
        <ClientProvider client={createMockClient()}>
          <PmWorkTasksNarrowToggle sessionId="session-pm" />
        </ClientProvider>
      </QueryClientProvider>,
    );
    const narrowBtn = await screen.findByTestId("pm-work-tasks-toggle");
    expect(narrowBtn.textContent).toContain("작업");
    fireEvent.click(narrowBtn);
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    narrowView.unmount();

    Object.defineProperty(window, "innerWidth", { value: 390, configurable: true });
    Object.defineProperty(window, "innerHeight", { value: 844, configurable: true });
    const mobileQc = makeQueryClient(true);
    render(
      <QueryClientProvider client={mobileQc}>
        <ClientProvider client={createMockClient()}>
          <PmWorkTasksMobileTrigger sessionId="session-pm" />
        </ClientProvider>
      </QueryClientProvider>,
    );
    const mobileBtn = await screen.findByTestId("pm-work-tasks-mobile-trigger");
    expect(mobileBtn.textContent).toContain("작업");
    fireEvent.click(mobileBtn);
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
  });

  it("honors external right-panel tab opens including same-tab re-selection, manual PM return, and preserves drafts", async () => {
    class MockResizeObserver {
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify(FIXTURE.list), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
      ),
    );

    const mockClient = createMockClient();
    const baseSnapshot = await mockClient.getSnapshot();
    const baseProject = baseSnapshot.projects[0]!;
    const baseSession = baseSnapshot.sessions[0]!;
    const project: Project = { ...baseProject, id: "project-1", name: "Alpha" };
    const pmSession: Session = {
      ...baseSession,
      id: "session-pm",
      projectId: "project-1",
      role: "pm",
      purpose: "pm",
      parentSessionId: null,
      worktreePath: null,
      rootThreadId: "thread-pm",
      archivedAt: null,
    };
    const taskSession: Session = {
      ...baseSession,
      id: "session-poster",
      projectId: "project-1",
      role: "agent",
      purpose: "work_task",
      parentSessionId: "session-pm",
      worktreePath: null,
      rootThreadId: "thread-poster",
      archivedAt: null,
    };

    const snapshot: Snapshot = {
      ...baseSnapshot,
      projects: [project],
      sessions: [pmSession, taskSession],
      capabilities: {
        schema: 1,
        items: {
          "sessions.pm_work_tasks": { state: "available" },
        },
      } as Snapshot["capabilities"],
    };
    vi.spyOn(mockClient, "getSnapshot").mockResolvedValue(snapshot);

    useComposerStore.getState().setText("session-pm", "PM 초안 보호");
    useComposerStore.getState().setText("session-poster", "담당 초안 보호");
    useLayoutStore.setState({
      rightTab: "diff",
      rightOpen: true,
      activeRightSessionId: "session-pm",
      shellSessionId: "session-pm",
      rightTabSelectedForSessionId: null,
      pendingExternalRightTab: false,
    });

    const qc = new QueryClient({
      defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
    });
    qc.setQueryData<Snapshot>(["snapshot"], snapshot);

    const view = render(
      <QueryClientProvider client={qc}>
        <ClientProvider client={mockClient}>
          <RightPanel sessionId="session-pm" width={420} allowSessionTabs />
        </ClientProvider>
      </QueryClientProvider>,
    );

    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    expect(screen.getByRole("tab", { name: /Work tasks|작업 목록/ }).getAttribute("aria-selected")).toBe(
      "true",
    );

    act(() => {
      useLayoutStore.getState().openRightTab("diff");
    });
    expect(await screen.findByTestId("mock-diff-panel")).toBeTruthy();
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();
    expect(screen.getByRole("tab", { name: /Diff|변경/ }).getAttribute("aria-selected")).toBe("true");

    act(() => {
      useLayoutStore.getState().openRightTab("details");
    });
    expect(screen.getByRole("tab", { name: /Details|세부 정보/ }).getAttribute("aria-selected")).toBe(
      "true",
    );

    fireEvent.click(screen.getByRole("tab", { name: /Work tasks|작업 목록/ }));
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    expect(screen.getByRole("tab", { name: /Work tasks|작업 목록/ }).getAttribute("aria-selected")).toBe(
      "true",
    );

    act(() => {
      useLayoutStore.getState().setActiveRightSessionId("session-poster");
    });
    view.rerender(
      <QueryClientProvider client={qc}>
        <ClientProvider client={mockClient}>
          <RightPanel sessionId="session-poster" width={420} allowSessionTabs />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();

    act(() => {
      useLayoutStore.getState().openFileInPanel("session-poster", "src/app.tsx");
    });
    expect(await screen.findByTestId("mock-files-panel")).toBeTruthy();
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();
    expect(screen.getByRole("tab", { name: /Files|폴더/ }).getAttribute("aria-selected")).toBe(
      "true",
    );

    fireEvent.click(screen.getByRole("tab", { name: /Work tasks|작업 목록/ }));
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();

    act(() => {
      useLayoutStore.getState().openRightTab("diff");
    });
    expect(await screen.findByTestId("mock-diff-panel")).toBeTruthy();

    act(() => {
      useLayoutStore.getState().setActiveRightSessionId("session-pm");
    });
    view.rerender(
      <QueryClientProvider client={qc}>
        <ClientProvider client={mockClient}>
          <RightPanel sessionId="session-pm" width={420} allowSessionTabs />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();

    act(() => {
      useLayoutStore.getState().setActiveRightSessionId(null);
      useLayoutStore.getState().setShellSessionId(null);
      useLayoutStore.getState().openRightTab("github");
      useLayoutStore.getState().setActiveRightSessionId("session-poster");
    });
    view.rerender(
      <QueryClientProvider client={qc}>
        <ClientProvider client={mockClient}>
          <RightPanel sessionId="session-poster" width={420} allowSessionTabs />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(
      screen.getByRole("tab", { name: /Issue \/ PR|이슈 · PR/ }).getAttribute("aria-selected"),
    ).toBe("true");
    expect(screen.queryByTestId("pm-work-tasks-panel")).toBeNull();

    const pending = {
      ...pmSession,
      rootThreadId: null,
      branch: null,
      scope: { ...pmSession.scope, paths: ["src/ui"] },
    };
    act(() => {
      qc.setQueryData<Snapshot>(["snapshot"], { ...snapshot, sessions: [pending, taskSession] });
      useLayoutStore.getState().setActiveRightSessionId("session-pm");
    });
    view.rerender(
      <QueryClientProvider client={qc}>
        <ClientProvider client={mockClient}>
          <RightPanel sessionId="session-pm" width={420} allowSessionTabs={false} />
        </ClientProvider>
      </QueryClientProvider>,
    );
    expect(await screen.findByTestId("pm-work-tasks-panel")).toBeTruthy();
    expect(screen.queryByRole("tab", { name: /Diff|변경/ })).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: /Details|세부 정보/ }));
    expect(await screen.findByText("src/ui")).toBeTruthy();

    expect(getDraft(useComposerStore.getState(), "session-pm").text).toBe("PM 초안 보호");
    expect(getDraft(useComposerStore.getState(), "session-poster").text).toBe("담당 초안 보호");
  });
});
