import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  CONTEXT_HANDOFF_NOTICE_CODE,
  ServerToClientMessage,
  type Session,
  Session as SessionSchema,
  UiServerMessage,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import {
  hopToHandoffStep,
  parseContextHandoffNoticeData,
} from "@/components/thread/context-handoff-line";
import { isSessionAgentsUnobserved } from "@/components/workbench/session-agents-api";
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
  it("parses canonical fixture list, details, ws event, and nullable/omitted kind", () => {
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
