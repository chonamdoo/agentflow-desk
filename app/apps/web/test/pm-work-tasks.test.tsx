import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  CONTEXT_HANDOFF_NOTICE_CODE,
  ServerToClientMessage,
  type Session,
  Session as SessionSchema,
  UiServerMessage,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import { providerTabs } from "@/components/composer/model-picker/logic";
import {
  hopToHandoffStep,
  parseContextHandoffNoticeData,
} from "@/components/thread/context-handoff-line";
import {
  captureSessionAgentsGeneration,
  clearObservedSessionAgentsRevisions,
  handleSessionAgentsWsUpdate,
  isSessionAgentsUnobserved,
  reconcileSessionAgentsRevision,
  SessionAgentsApiError,
  sessionAgentsKey,
} from "@/components/workbench/session-agents-api";
import {
  agentReasonLabel,
  canNavigateAgentTarget,
  executeSessionAgentsLoadMore,
  navigateAgentTarget,
} from "@/components/workbench/session-agents-panel";
import { isCapabilityAvailable } from "@/lib/capabilities";
import {
  isTeamLimitStopped,
  isWorkTaskSession,
  summarizeTeamChildrenParts,
  summarizeWorkTasks,
  teamMemberStatusMeta,
  teamStateMeta,
  WorkTaskDetailResponseSchema,
  type WorkTaskItem,
  WorkTaskListResponseSchema,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import { activeSessions } from "@/lib/session-filter";
import { useLayoutStore } from "@/stores/layout";

const FIXTURE = JSON.parse(
  readFileSync(
    resolve(import.meta.dirname, "../../../../design/fixtures/pm-work-tasks/responses.json"),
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

describe("PM work tasks contracts", () => {
  it("parses canonical fixture list, details, ws event, and nullable/omitted kind", async () => {
    const list = WorkTaskListResponseSchema.parse(FIXTURE.list);
    expect(list.tasks.length).toBeGreaterThan(0);
    expect(list.pm.team?.state).toBe("running");
    expect(list.pm.children?.running).toBe(1);
    expect(list.pm.children?.done).toBe(1);
    for (const detail of Object.values(FIXTURE.details)) {
      const parsed = WorkTaskDetailResponseSchema.parse(detail);
      expect(parsed.task.id.length).toBeGreaterThan(0);
    }
    const questionDetail = WorkTaskDetailResponseSchema.parse(FIXTURE.details.questionOpen);
    expect(questionDetail.childItems?.length).toBe(8);
    expect(questionDetail.task.team?.limitTokens).toBe(1_000_000);
    const unconfirmedMember = questionDetail.childItems?.find((m) => m.unconfirmed);
    expect(unconfirmedMember).toBeDefined();
    expect(
      teamMemberStatusMeta(
        unconfirmedMember ?? { status: "cancelled", waiting: null, unconfirmed: true },
      ),
    ).toEqual({
      labelKo: "확인할 수 없음",
      tone: "needs",
    });
    expect(summarizeTeamChildrenParts(null, ["children"])).toEqual(["확인할 수 없음"]);
    expect(teamStateMeta("future_unknown")).toEqual({ labelKo: "확인할 수 없음", tone: "needs" });
    expect(
      isTeamLimitStopped({
        state: "stopped",
        stopReason: "budget",
        usedTokens: 1_000_000,
        limitTokens: 1_000_000,
        usageComplete: true,
      }),
    ).toBe(true);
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

    const agentsWsEvent = UiServerMessage.parse({
      type: "session_agents",
      action: "updated",
      projectId: "proj-1",
      sessionId: "sess-1",
      revision: "rev-000000000001",
      at: "2027-01-02T05:02:00.000Z",
    });
    expect(agentsWsEvent.type).toBe("session_agents");
    if (agentsWsEvent.type === "session_agents") {
      expect(agentsWsEvent.sessionId).toBe("sess-1");
      expect(agentsWsEvent.revision).toBe("rev-000000000001");
    }
    const agentsWsNoProject = ServerToClientMessage.parse({
      type: "session_agents",
      action: "updated",
      projectId: null,
      sessionId: "sess-2",
      revision: "rev-000000000002",
      at: "2027-01-02T05:03:00.000Z",
    });
    expect(agentsWsNoProject.type).toBe("session_agents");

    const parsedNotice = parseContextHandoffNoticeData({
      id: "chnd-1",
      kind: "notice",
      status: "completed",
      level: "info",
      code: CONTEXT_HANDOFF_NOTICE_CODE,
      message: "⇄ 컨텍스트 인계 [claude] → [codex]",
      data: {
        seqIndex: 3,
        sources: [
          {
            provider: "claude",
            model: "claude-opus-4-6",
            accountId: "acc-owner",
            accountDisplayName: "업무 계정",
            switchedAt: "2027-01-02T05:00:00Z",
          },
          {
            provider: "codex",
            model: "gpt-5.4",
            accountId: "acc-hidden",
            switchedAt: "2027-01-02T05:01:00Z",
          },
        ],
        target: {
          provider: "gemini",
          model: "gemini-2.5-pro",
          switchedAt: "2027-01-02T05:02:00Z",
        },
      },
    });
    expect(parsedNotice?.seqIndex).toBe(3);
    expect(parsedNotice?.sources).toHaveLength(2);
    const firstSource = parsedNotice?.sources[0];
    const secondSource = parsedNotice?.sources[1];
    expect(firstSource).toBeDefined();
    expect(secondSource).toBeDefined();
    if (firstSource && secondSource) {
      expect(hopToHandoffStep(firstSource, []).accountBadge).toBe("업무 계정");
      expect(hopToHandoffStep(secondSource, []).accountBadge).toBeNull();
    }
    expect(
      isSessionAgentsUnobserved({
        observation: "unsupported",
        counts: null,
      }),
    ).toBe(true);
    expect(
      isSessionAgentsUnobserved({
        observation: "observed",
        counts: {
          running: 0,
          waiting: 0,
          blocked: 0,
          done: 0,
          failed: 0,
          cancelled: 0,
          unconfirmed: 0,
          active: 0,
          past: 0,
          total: 0,
        },
      }),
    ).toBe(false);
    expect(
      SessionSchema.shape.contextHandoff.safeParse(
        parsedNotice ? { ...parsedNotice, updatedAt: "2027-01-02T05:02:00Z" } : null,
      ).success,
    ).toBe(true);
    expect(isCapabilityAvailable(undefined, "sessions.agents")).toBe(false);
    expect(isCapabilityAvailable(undefined, "sessions.handoff")).toBe(false);
    expect(
      isCapabilityAvailable(
        {
          schema: 1,
          items: {
            "sessions.agents": { state: "unavailable", reason: "disabled" },
            "sessions.handoff": { state: "available" },
          },
        },
        "sessions.agents",
      ),
    ).toBe(false);
    expect(
      isCapabilityAvailable(
        {
          schema: 1,
          items: {
            "sessions.agents": { state: "available" },
            "sessions.handoff": { state: "available" },
          },
        },
        "sessions.agents",
      ),
    ).toBe(true);

    clearObservedSessionAgentsRevisions();
    const raceClient = new QueryClient();
    const startGenBeforeWs = captureSessionAgentsGeneration("s-race");
    let aborted = false;
    let resolveFirst: ((val: { revision: string }) => void) | undefined;
    const inFlight = raceClient
      .fetchQuery({
        queryKey: sessionAgentsKey("s-race", "active"),
        queryFn: ({ signal }) =>
          new Promise<{ revision: string }>((resolve, reject) => {
            signal.addEventListener("abort", () => {
              aborted = true;
              reject(new Error("aborted"));
            });
            resolveFirst = resolve;
          }),
      })
      .catch(() => null);
    const invalidated = await handleSessionAgentsWsUpdate(raceClient, "s-race", "rev-2");
    expect(invalidated).toBe(true);
    expect(aborted).toBe(true);
    resolveFirst?.({ revision: "rev-1" });
    await inFlight;
    raceClient.setQueryData(sessionAgentsKey("s-race", "active"), { revision: "rev-1" });
    reconcileSessionAgentsRevision(raceClient, "s-race", startGenBeforeWs, "rev-1");
    await Promise.resolve();
    expect(raceClient.getQueryState(sessionAgentsKey("s-race", "active"))?.isInvalidated).toBe(
      true,
    );
    const startGenAfterWs = captureSessionAgentsGeneration("s-race");
    raceClient.setQueryData(sessionAgentsKey("s-race", "active"), { revision: "rev-3" });
    reconcileSessionAgentsRevision(raceClient, "s-race", startGenAfterWs, "rev-3");
    await Promise.resolve();
    expect(raceClient.getQueryState(sessionAgentsKey("s-race", "active"))?.isInvalidated).toBe(
      false,
    );
    raceClient.setQueryData(sessionAgentsKey("s-race", "active"), { revision: "rev-2" });
    const redundant = await handleSessionAgentsWsUpdate(raceClient, "s-race", "rev-2");
    expect(redundant).toBe(false);
    clearObservedSessionAgentsRevisions();

    expect(canNavigateAgentTarget({ type: "run", runId: "run-1" }, "p-1")).toBe(false);
    expect(canNavigateAgentTarget({ type: "task", sessionId: "s-pm", taskId: "t-2" }, "p-1")).toBe(
      true,
    );
    const navCalls: string[] = [];
    navigateAgentTarget(
      { type: "task", sessionId: "s-pm", taskId: "t-2" },
      {
        currentSessionId: "s-pm",
        openChildThread: () => navCalls.push("child"),
        openWorkTaskDetail: (sid, tid) => navCalls.push(`task:${sid}:${tid}`),
        navigateToSession: (sid) => navCalls.push(`session:${sid}`),
        navigateToTeammate: () => navCalls.push("teammate"),
      },
    );
    navigateAgentTarget(
      {
        type: "teammate",
        sessionId: "s-pm",
        threadId: "th-old",
        turnId: "turn-1",
        itemId: "item-old",
      },
      {
        currentSessionId: "s-pm",
        openChildThread: (sid, tid, item) => navCalls.push(`child:${sid}:${tid}:${item ?? ""}`),
        openWorkTaskDetail: () => navCalls.push("task"),
        navigateToSession: () => navCalls.push("session"),
        navigateToTeammate: (sid, tid, item) =>
          navCalls.push(`nav-mate:${sid}:${tid}:${item ?? ""}`),
      },
    );
    expect(navCalls).toEqual([
      "task:s-pm:t-2",
      "nav-mate:s-pm:th-old:item-old",
      "child:s-pm:th-old:item-old",
    ]);
    useLayoutStore.getState().openWorkTaskDetail("s-pm", "t-2");
    const firstFocus = useLayoutStore.getState();
    expect(firstFocus.rightTab).toBe("work-tasks");
    expect(firstFocus.rightOpen).toBe(true);
    expect(firstFocus.focusedWorkTask?.sessionId).toBe("s-pm");
    expect(firstFocus.focusedWorkTask?.taskId).toBe("t-2");
    const firstSeq = firstFocus.focusedWorkTask?.seq ?? 0;
    useLayoutStore.getState().openWorkTaskDetail("s-pm", "t-3");
    const secondFocus = useLayoutStore.getState();
    expect(secondFocus.focusedWorkTask?.taskId).toBe("t-3");
    expect(secondFocus.focusedWorkTask?.seq).toBeGreaterThan(firstSeq);
    useLayoutStore.getState().openRightTab("agents", "s-pm");
    expect(useLayoutStore.getState().focusedWorkTask).toBeNull();

    let loadMoreActive = true;
    let staleRefetchCount = 0;
    let rejectStale: ((reason?: unknown) => void) | undefined;
    const staleWhileDisabling = executeSessionAgentsLoadMore({
      sessionId: "s-pm",
      scope: "active",
      cursor: "cur-1",
      expectedRevision: "rev-1",
      isActive: () => loadMoreActive,
      fetchPage: () =>
        new Promise((_resolve, reject) => {
          rejectStale = reject;
        }),
      refetchFirstPage: async () => {
        staleRefetchCount += 1;
        return { revision: "rev-2" };
      },
    });
    loadMoreActive = false;
    rejectStale?.(new SessionAgentsApiError(409, "agents_cursor_stale", "stale"));
    expect(await staleWhileDisabling).toEqual({ kind: "aborted" });
    expect(staleRefetchCount).toBe(0);

    loadMoreActive = true;
    let resolveNullPage: ((val: null) => void) | undefined;
    const nullWhileDisabling = executeSessionAgentsLoadMore({
      sessionId: "s-pm",
      scope: "active",
      cursor: "cur-2",
      expectedRevision: "rev-1",
      isActive: () => loadMoreActive,
      fetchPage: () =>
        new Promise((resolve) => {
          resolveNullPage = resolve;
        }),
      refetchFirstPage: async () => {
        staleRefetchCount += 1;
        return { revision: "rev-2" };
      },
    });
    loadMoreActive = false;
    resolveNullPage?.(null);
    expect(await nullWhileDisabling).toEqual({ kind: "aborted" });
    expect(staleRefetchCount).toBe(0);

    const staleWhileActive = await executeSessionAgentsLoadMore({
      sessionId: "s-pm",
      scope: "active",
      cursor: "cur-3",
      expectedRevision: "rev-1",
      isActive: () => true,
      fetchPage: async () => {
        throw new SessionAgentsApiError(409, "agents_cursor_stale", "stale");
      },
      refetchFirstPage: async () => {
        staleRefetchCount += 1;
        return { revision: "rev-2" };
      },
    });
    expect(staleWhileActive).toEqual({ kind: "stale_reloaded", revision: "rev-2" });
    expect(staleRefetchCount).toBe(1);

    const mappedReasonCodes = [
      "superseded",
      "turn",
      "approval",
      "usage_limit",
      "declined",
      "question",
      "result",
      "dependency",
      "slot",
      "host_hold",
      "turn_failed",
      "start_unknown",
      "estop",
      "user",
      "server_restarted",
      "turn_interrupted",
      "no_result",
      "run_needs_you",
      "run_blocked",
      "start_failed",
      "run_failed",
      "cancelled",
      "send",
      "send_check",
      "provider_mcp_unsupported",
      "worker_permission",
      "worker_not_attached",
      "provider_disabled",
      "unknown_provider",
      "unsupported_af_coding_provider",
      "provider_not_selected",
      "withdrawn",
    ] as const;
    for (const code of mappedReasonCodes) {
      const koLabel = agentReasonLabel(code, "ko");
      const enLabel = agentReasonLabel(code, "en");
      expect(koLabel, code).toBeTruthy();
      expect(koLabel, code).not.toBe("확인 필요");
      expect(enLabel, code).toBeTruthy();
      expect(enLabel, code).not.toBe("Needs review");
    }
    expect(agentReasonLabel("estop", "ko")).toBe("긴급 중지");
    expect(agentReasonLabel("no_result", "ko")).toBe("제출된 결과 없음");
    expect(agentReasonLabel("worker_not_attached", "ko")).toBe("작업자 연결 끊김");
    expect(agentReasonLabel("withdrawn", "ko")).toBe("철회됨");
    expect(agentReasonLabel("future_unknown_code", "ko")).toBe("확인 필요");
    expect(agentReasonLabel("future_unknown_code", "en")).toBe("Needs review");

    const pickerProviders = [
      {
        id: "claude",
        displayName: "Claude",
        enabled: true,
        models: [],
        capabilities: { liveAutonomy: false, planMode: false },
      },
      {
        id: "codex",
        displayName: "Codex",
        enabled: true,
        models: [],
        capabilities: { liveAutonomy: false, planMode: false },
      },
    ] as unknown as Parameters<typeof providerTabs>[0];
    const inThreadTabs = providerTabs(pickerProviders, undefined, "claude", {
      handoff: { blocked: null, lasting: false, inThread: true },
    });
    const codexTab = inThreadTabs.find((tab) => tab.kind === "provider" && tab.id === "codex");
    expect(codexTab?.kind).toBe("provider");
    if (codexTab?.kind === "provider") {
      expect(codexTab.handoff).toBe("ready");
      expect(codexTab.lockedReason).toMatch(/Codex로 컨텍스트 인계|Hand off context to Codex/);
      expect(codexTab.lockedReason).not.toMatch(/새 Codex 대화|new Codex session/);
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
});
