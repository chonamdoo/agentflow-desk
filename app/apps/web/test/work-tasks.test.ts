import {
  CAPABILITIES_SCHEMA,
  type Capabilities,
  WORK_TASKS_CAPABILITY,
  WorkTask,
  WorkTaskBoard,
  WorkTaskDetail,
  WorkTasksUpdatedMessage,
} from "@codeden/contracts";
import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { withSplitCommand } from "@/components/composer/side-chat-command";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { type MessageKey, type MessageParams, translate } from "@/lib/i18n";
import { activeSessions } from "@/lib/session-filter";
import { applyWorkTasksMessage, onWorkTasksMessage, workTasksKey } from "@/lib/work-task-events";
import {
  elapsedLabel,
  parseSplitDraft,
  splitRequest,
  stripSummary,
  taskLine,
  tasksInGroup,
  workBoardOwnerId,
  workTasksAvailable,
} from "@/lib/work-tasks";
import { resolveRightPanelLayout, useLayoutStore } from "@/stores/layout";
import { unreadAnswers } from "@/stores/work-seen";
import { serverSample } from "./work-tasks-fixture";

const ko = (key: MessageKey, params?: MessageParams) => translate("ko", key, params);
const task = (more: Record<string, unknown> = {}) =>
  WorkTask.parse({
    ...serverSample.list.tasks[0],
    status: "running",
    reason: null,
    activity: null,
    startedAt: null,
    request: null,
    ...more,
  });
const board = (revision: string) => WorkTaskBoard.parse({ ...serverSample.list, revision });
const pmId = serverSample.list.sessionId;
const message = (revision: string) =>
  WorkTasksUpdatedMessage.parse({ ...serverSample.event, revision });

describe("work task contract", () => {
  it("reads every task the server sends without changing its state", () => {
    const read = board("1").tasks;
    expect(read).toHaveLength(serverSample.list.tasks.length);
    expect(read).toMatchObject(serverSample.list.tasks);
    for (const task of read) expect(taskLine(task, ko)).not.toBe("상태를 확인해 주세요");
  });

  it.each(Object.entries(serverSample.details))("reads the %s detail as sent", (_name, sent) => {
    const read = WorkTaskDetail.parse(sent);
    expect(read).toMatchObject(sent);
    expect(Boolean(read.request)).toBe(read.task.status === "needs_review");
  });

  it("asks for a look instead of guessing when the server sends an unknown state", () => {
    expect(task({ status: "teleporting" }).status).toBe("needs_review");
    expect(task({ status: "done", reason: "brand_new" }).status).toBe("needs_review");
    expect(taskLine(task({ status: "paused", reason: "brand_new" }), ko)).toBe(
      "상태를 확인해 주세요",
    );
    expect(task({ status: "waiting", reason: "slot" }).status).toBe("waiting");
  });

  it.each([
    ["needs_review", "run_blocked"],
    ["failed", "cancelled"],
  ])("keeps a %s task whose reason is %s as the server says", (status, reason) => {
    const read = task({ status, reason });
    expect(read.status).toBe(status);
    expect(taskLine(read, ko)).not.toBe("상태를 확인해 주세요");
  });

  it("rejects a board of another schema", () => {
    expect(WorkTaskBoard.safeParse({ ...board("1"), schema: "desk-work-tasks/2" }).success).toBe(
      false,
    );
  });

  it("is on only when the server says so", () => {
    const capabilities = (state?: string) =>
      ({
        schema: CAPABILITIES_SCHEMA,
        items: state ? { [WORK_TASKS_CAPABILITY]: { state } } : {},
      }) as unknown as Capabilities;
    expect(workTasksAvailable(undefined)).toBe(false);
    expect(workTasksAvailable(capabilities())).toBe(false);
    expect(workTasksAvailable(capabilities("unavailable"))).toBe(false);
    expect(workTasksAvailable(capabilities("available"))).toBe(true);
  });
});

describe("work task text", () => {
  it("names what a waiting task waits for", () => {
    const waiting = task({
      status: "waiting",
      reason: "dependency",
      waitingFor: [{ ref: "a", title: "시안" }, { ref: "copy" }],
    });
    expect(taskLine(waiting, ko)).toBe("앞 작업이 끝나면 시작해요 · 시안, copy");
    expect(taskLine(task({ status: "waiting" }), ko)).toBe("곧 시작해요");
    expect(taskLine(task({ activity: "글을 쓰는 중" }), ko)).toBe("글을 쓰는 중");
  });

  it("puts every status in exactly one group", () => {
    const tasks = [
      "not_started",
      "waiting",
      "running",
      "needs_review",
      "paused",
      "failed",
      "done",
    ].map((status) => task({ id: status, status }));
    const ids = (group: Parameters<typeof tasksInGroup>[1]) =>
      tasksInGroup(tasks, group).map((entry) => entry.id);
    expect(ids("live")).toEqual(["running", "needs_review", "paused", "failed"]);
    expect(ids("waiting")).toEqual(["not_started", "waiting"]);
    expect(ids("finished")).toEqual(["done"]);
  });

  it("puts what needs the user first in the strip", () => {
    const running = task();
    const needs = task({ id: "t2", status: "needs_review", reason: "result" });
    expect(stripSummary([running, needs], ko)).toEqual({
      tone: "needs",
      text: "확인 필요 1 · 작업 2개",
    });
    expect(stripSummary([running], ko).text).toBe("작업 1개 진행 중");
    expect(stripSummary([task({ status: "done" })], ko)).toEqual({
      tone: "done",
      text: "작업 1개",
    });
  });

  it("measures time to the end, or to now while running", () => {
    const startedAt = "2026-12-23T00:00:00.000Z";
    const now = Date.parse("2026-12-23T03:05:00.000Z");
    expect(elapsedLabel(task({ startedAt }), now, ko)).toBe("3시간 5분");
    expect(
      elapsedLabel(
        task({ startedAt, elapsedMs: null, endedAt: "2026-12-23T00:12:00.000Z" }),
        now,
        ko,
      ),
    ).toBe("12분");
    expect(elapsedLabel(task(), now, ko)).toBeNull();
  });
});

describe("/swarm", () => {
  it.each([
    ["/swarm 포스터 만들기", "포스터 만들기"],
    ["/SWARM  두 줄\n일", "두 줄\n일"],
    ["/swarm", ""],
    ["/swarm   ", ""],
    ["/swarming 일", null],
    ["일 /swarm", null],
  ])("reads %j as %j", (text, expected) => {
    expect(parseSplitDraft(text)).toBe(expected);
  });

  it("asks for a plan first and keeps the task as written", () => {
    expect(splitRequest("포스터\n만들기", ko)).toMatch(
      /아직 시작하지 말고, 제가 계획을 보고 승인하면 시작해 주세요\.\n\n포스터\n만들기$/,
    );
  });

  it("replaces a provider command of the same name", () => {
    const commands = withSplitCommand(
      [
        { name: "Swarm", description: "other", kind: "command" },
        { name: "review", description: "r", kind: "command" },
      ],
      ko,
    );
    expect(commands.map((command) => command.name)).toEqual(["swarm", "review"]);
  });
});

describe("work board updates", () => {
  it("reloads a board only when its revision changed", async () => {
    const queryClient = new QueryClient();
    queryClient.setQueryData(workTasksKey(pmId), board("4"));
    const invalidate = vi.spyOn(queryClient, "invalidateQueries");
    applyWorkTasksMessage(queryClient, message("4"));
    expect(invalidate).not.toHaveBeenCalled();
    applyWorkTasksMessage(queryClient, message("5"));
    await vi.waitFor(() =>
      expect(invalidate).toHaveBeenCalledWith({ queryKey: workTasksKey(pmId) }),
    );
  });

  it("does not keep an old answer when a change arrives during the first load", async () => {
    const queryClient = new QueryClient();
    const replies: ((value: WorkTaskBoard) => void)[] = [];
    const observer = new QueryObserver(queryClient, {
      queryKey: workTasksKey(pmId),
      queryFn: () => new Promise<WorkTaskBoard>((resolve) => replies.push(resolve)),
    });
    const stop = observer.subscribe(() => {});
    await vi.waitFor(() => expect(replies).toHaveLength(1));
    applyWorkTasksMessage(queryClient, message("5"));
    await vi.waitFor(() => expect(replies).toHaveLength(2));
    replies[0]?.(board("4"));
    replies[1]?.(board("5"));
    await vi.waitFor(() => expect(observer.getCurrentResult().data?.revision).toBe("5"));
    stop();
  });

  it("delivers the socket frame and does not take it for a session event", async () => {
    const socketLike: {
      readyState: number;
      onopen?: () => void;
      onmessage?: (event: { data: string }) => void;
      send: () => void;
      close: () => void;
    } = { readyState: 1, send: () => {}, close: () => {} };
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws", {
      createSocket: () => socketLike as unknown as WebSocket,
    });
    const events = vi.fn();
    const heard = vi.fn();
    const off = onWorkTasksMessage(heard);
    const stop = socket.subscribe(0, events);
    await vi.waitFor(() => expect(socketLike.onmessage).toBeTruthy());
    socketLike.onopen?.();
    socketLike.onmessage?.({ data: JSON.stringify(message("9")) });
    socketLike.onmessage?.({ data: JSON.stringify({ type: "work_tasks", sessionId: 3 }) });
    expect(heard).toHaveBeenCalledTimes(1);
    expect(heard.mock.calls[0]?.[0]).toMatchObject({ sessionId: pmId, revision: "9" });
    expect(events).not.toHaveBeenCalled();
    stop();
    off();
  });

  it("counts only answers that came after the last look", () => {
    expect(unreadAnswers(undefined, 7)).toBe(0);
    expect(unreadAnswers(5, 7)).toBe(2);
    expect(unreadAnswers(9, 7)).toBe(0);
  });
});

describe("whose list a session shows", () => {
  const session = (more: object) =>
    ({ id: "s", role: "agent", purpose: "task", archivedAt: null, ...more }) as never;

  it("belongs to the PM conversation, for the PM and for its tasks", () => {
    expect(workBoardOwnerId(session({ id: "pm-1", role: "pm" }))).toBe("pm-1");
    expect(
      workBoardOwnerId(session({ role: "worker", purpose: "work_task", parentSessionId: "pm-1" })),
    ).toBe("pm-1");
    expect(workBoardOwnerId(session({ parentSessionId: "pm-1" }))).toBeNull();
    expect(workBoardOwnerId(session({ role: "pm", archivedAt: "2026-12-23" }))).toBeNull();
    expect(workBoardOwnerId(session({ role: "orchestrator" }))).toBeNull();
  });

  it("keeps task sessions out of the project's session list", () => {
    const base = { projectId: "p", updatedAt: "2026-12-23T00:00:00.000Z" };
    const listed = activeSessions(
      [
        session({ ...base, id: "plain" }),
        session({
          ...base,
          id: "work",
          role: "worker",
          purpose: "work_task",
          parentSessionId: "pm-1",
        }),
      ],
      "p",
    );
    expect(listed.map((entry) => entry.id)).toEqual(["plain"]);
  });
});

describe("work panel room", () => {
  const at = (viewportWidth: number, workList: boolean) =>
    resolveRightPanelLayout({
      viewportWidth,
      inlineSidebar: true,
      sidebarCollapsed: true,
      sidebarWidth: null,
      requestedRightWidth: null,
      sheetPanels: false,
      workList,
    }).mode;

  it("sits beside the conversation only from 1180px", () => {
    expect(at(1180, true)).toBe("inline");
    expect(at(1179, true)).toBe("sheet");
    expect(at(1179, false)).toBe("inline");
  });

  it("closes instead of covering the conversation when the window gets narrow", () => {
    const { setRightPanelContext, openRightTab } = useLayoutStore.getState();
    const context = { sessionId: "pm-1", work: { ownerId: "pm-1", autoOpen: false } };
    setRightPanelContext({ ...context, mode: "inline" });
    openRightTab("work");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
    setRightPanelContext({ ...context, mode: "sheet" });
    expect(useLayoutStore.getState().rightSheetOpen).toBe(false);
    openRightTab("work");
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
    setRightPanelContext({ sessionId: null, mode: "sheet", work: null });
  });

  it("leaves a conversation without a task list as it was when the window gets narrow", () => {
    const { setRightPanelContext, toggleRight } = useLayoutStore.getState();
    const context = { sessionId: "plain", work: null };
    setRightPanelContext({ ...context, mode: "inline" });
    toggleRight(true, "plain");
    setRightPanelContext({ ...context, mode: "sheet" });
    expect(useLayoutStore.getState().rightSheetOpen).toBe(true);
    toggleRight(false, "plain");
    setRightPanelContext({ sessionId: null, mode: "sheet", work: null });
  });
});
