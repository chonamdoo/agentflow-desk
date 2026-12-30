import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  type Project,
  ServerToClientMessage,
  type Session,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PmWorkTasksPanel } from "@/components/orchestration/pm-work-tasks-panel";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import {
  isWorkTaskSession,
  readPmAnswerCountSeen,
  recordPmAnswerCountSeen,
  summarizeWorkTasks,
  WorkTaskDetailResponseSchema,
  type WorkTaskItem,
  WorkTaskListResponseSchema,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import { activeSessions } from "@/lib/session-filter";
import { useConnectionStore } from "@/stores/connection";

vi.mock("@tanstack/react-router", () => ({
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
) {
  const qc = makeQueryClient(pmWorkTasksAvailable, extra);
  return render(
    <QueryClientProvider client={qc}>
      <ClientProvider client={createMockClient()}>
        <PmWorkTasksPanel sessionId={sessionId} />
      </ClientProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useConnectionStore.setState({ viewOnly: false, hostMode: "normal" });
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
    renderPanel(true);
    fireEvent.click(await screen.findByTestId("pm-work-task-detail-toggle-slice-poster"));
    const attempts = await screen.findByTestId("pm-work-task-attempts-slice-poster");
    expect(attempts.textContent).toContain("1번째");
    expect(attempts.querySelector("a")?.getAttribute("href")).toBe("/sessions/session-poster-old");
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
});
