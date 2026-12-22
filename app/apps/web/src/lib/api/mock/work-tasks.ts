import {
  type RuntimeResponse,
  WORK_TASK_PURPOSE,
  WORK_TASKS_ACTIVE_CODE,
  WORK_TASKS_SCHEMA,
  WorkTask,
  type WorkTaskBoard,
  type WorkTaskDetail,
  type WorkTaskResult,
} from "@codeden/contracts";
import { translate } from "@/lib/i18n";
import { dispatchWorkTasksMessage } from "@/lib/work-task-events";
import type { SwarmBatchDetail } from "../feature-apis";
import { ApiRequestError } from "../http";
import type { WorkTasksApi, WorkTasksArchiveChoice } from "../work-tasks-api";
import { makeSession } from "./fixtures/helpers";
import { uid } from "./live";
import type { MockWorld } from "./world";

const delay = <T>(value: T, ms = 60): Promise<T> =>
  new Promise((resolve) => setTimeout(() => resolve(structuredClone(value)), ms));

interface Board {
  revision: number;
  answers: number;
  tasks: WorkTask[];
  batch: SwarmBatchDetail;
  contents: Map<string, unknown>;
  results: Map<string, unknown>;
}

const poster = (fill: string) =>
  `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 260"><rect width="200" height="260" fill="${fill}"/><text x="100" y="130" text-anchor="middle" font-size="22" fill="white">봄밤 낭독회</text></svg>`;

const PLAN = [
  {
    ref: "dev",
    kind: "dev",
    title: "신청 화면에 모집 기간 표시",
    completion: "human_approval",
    provider: "claude",
    model: "opus",
    after: [],
  },
  {
    ref: "poster",
    kind: "design",
    title: "포스터 시안",
    completion: "human_choice",
    provider: "codex",
    model: "gpt-6.1-sol",
    after: [],
  },
  {
    ref: "copy",
    kind: "ad",
    title: "모집 문구",
    completion: "human_approval",
    provider: "claude",
    model: "sonnet",
    after: [],
  },
  {
    ref: "publish",
    kind: "ad",
    title: "예약 게시 준비",
    completion: "human_approval",
    provider: "claude",
    model: "sonnet",
    after: ["poster", "copy"],
  },
] as const;

function isSplitRequest(text: string): boolean {
  return (["ko", "en"] as const).some((lang) =>
    text.startsWith(translate(lang, "work.splitRequest")),
  );
}

export class MockWorkTasks {
  private readonly boards = new Map<string, Board>();

  constructor(private readonly world: MockWorld) {}

  api(): WorkTasksApi {
    return {
      board: (sessionId) => delay(this.view(sessionId)),
      detail: (sessionId, taskId) => delay(this.detail(sessionId, taskId)),
      resume: async (sessionId, taskId) => {
        const board = this.board(sessionId);
        this.change(sessionId, taskId, { status: "running", reason: null, canResume: false });
        const task = board.tasks.find((entry) => entry.id === taskId);
        if (!task) throw new ApiRequestError(404, "work_task_not_found", "Task not found");
        return delay(task);
      },
    };
  }

  onPmMessage(sessionId: string, text: string): void {
    const session = this.world.session(sessionId);
    if (session?.role !== "pm" || !session.projectId || !isSplitRequest(text)) return;
    const batchId = uid("batch");
    const taskText = text.split("\n\n").slice(1).join("\n\n");
    const tasks = PLAN.map((plan) =>
      WorkTask.parse({
        id: `${batchId}-${plan.ref}`,
        ref: plan.ref,
        batchId,
        kind: plan.kind,
        title: plan.title,
        status: "not_started",
        reason: "plan_not_approved",
        completion: plan.completion,
        waitingFor: plan.after.map((ref) => ({
          ref,
          title: PLAN.find((entry) => entry.ref === ref)?.title,
        })),
        provider: plan.provider,
        model: plan.model,
      }),
    );
    const batch: SwarmBatchDetail = {
      batchId,
      planSha: `sha-${batchId}`,
      state: "proposed",
      baseOid: "0".repeat(40),
      slices: PLAN.map((plan) => ({
        ref: plan.ref,
        sliceId: `${batchId}-${plan.ref}`,
        attemptCount: 1,
        state: "scoped",
        status: "proposed",
        task: `${plan.title}: ${taskText}`,
        ownedPaths: [],
        acceptanceCommand: "",
        provider: plan.provider,
        model: plan.model,
        effort: null,
        afRunId: null,
        retryable: false,
      })),
    };
    this.boards.set(sessionId, {
      revision: 1,
      answers: 1,
      tasks,
      batch,
      contents: new Map(),
      results: new Map(),
    });
    this.notify(sessionId);
    this.world.updateSession(sessionId, {});
  }

  batches(projectId: string): SwarmBatchDetail[] {
    return [...this.boards]
      .filter(([id]) => this.world.session(id)?.projectId === projectId)
      .map(([, board]) => board.batch);
  }

  decide(batchId: string, action: "approve" | "reject"): void {
    for (const [sessionId, board] of this.boards) {
      if (board.batch.batchId !== batchId) continue;
      if (action === "reject") {
        this.boards.delete(sessionId);
        this.notify(sessionId);
        return;
      }
      board.batch = { ...board.batch, state: "active" };
      this.start(sessionId, board);
      return;
    }
    throw new ApiRequestError(404, "swarm_batch_not_found", "Batch not found");
  }

  answer(requestId: string, response: RuntimeResponse): boolean {
    if (!requestId.startsWith("wreq-")) return false;
    for (const [sessionId, board] of this.boards) {
      const task = board.tasks.find((entry) => entry.request?.id === requestId);
      if (!task) continue;
      const rejected =
        (response.kind === "approval" && response.decision === "deny") ||
        (response.kind === "answer" && Boolean(response.answers.feedback));
      board.results.set(task.id, board.contents.get(requestId));
      board.answers += 1;
      this.change(sessionId, task.id, {
        status: rejected ? "running" : "done",
        reason: null,
        activity: null,
        request: null,
        endedAt: rejected ? null : new Date().toISOString(),
      });
      this.releaseWaiting(sessionId, board);
      return true;
    }
    throw new ApiRequestError(409, "request_already_resolved", "Request already answered");
  }

  settleBeforeArchive(sessionId: string, choice: WorkTasksArchiveChoice | undefined): void {
    const open = this.boards
      .get(sessionId)
      ?.tasks.filter((task) => task.status !== "done" && task.status !== "not_started");
    if (!open?.length || choice === "keep") return;
    if (!choice) {
      throw new ApiRequestError(409, WORK_TASKS_ACTIVE_CODE, "Some work tasks are not finished", {
        conflictBody: { tasks: open },
      });
    }
    for (const task of open) {
      this.change(sessionId, task.id, { status: "paused", reason: "user", canResume: true });
    }
  }

  private start(sessionId: string, board: Board): void {
    const startedAt = new Date().toISOString();
    const work = board.tasks.filter((task) => task.waitingFor.length === 0);
    for (const task of board.tasks) {
      if (work.includes(task)) this.open(sessionId, task, startedAt);
      else this.change(sessionId, task.id, { status: "waiting", reason: "dependency" });
    }
    const [dev, design, copy] = work;
    if (dev) {
      this.change(sessionId, dev.id, {
        activity: "모집 기간을 넣는 중",
        todo: { done: 2, total: 4 },
        changedFiles: 3,
      });
    }
    if (design) {
      this.ask(sessionId, design.id, "result", "포스터 시안을 골라 주세요", {
        summary: "고르면 게시 준비에 쓰고, 나머지는 보관해요.",
        options: [
          { id: "a", title: "A안", format: "svg", content: poster("steelblue") },
          { id: "b", title: "B안", format: "svg", content: poster("sienna") },
        ],
      });
    }
    if (copy) {
      this.ask(sessionId, copy.id, "result", "모집 문구를 확인해 주세요", {
        summary: "따뜻한 말투로 썼어요.",
        format: "markdown",
        content: "**봄밤 낭독회**\n\n함께 읽을 스무 분을 찾아요. 3월 20일까지 신청해 주세요.",
      });
    }
  }

  private open(sessionId: string, task: WorkTask, startedAt: string): void {
    const parent = this.world.session(sessionId);
    const id = uid("s-work");
    this.world.emitDomain({
      type: "session.created",
      sessionId: null,
      payload: {
        session: makeSession({
          id,
          projectId: parent?.projectId ?? null,
          role: "worker",
          parentSessionId: sessionId,
          status: "running",
          provider: task.provider ?? "claude",
          model: task.model ?? null,
          purpose: WORK_TASK_PURPOSE,
          title: task.title,
          workKey: `work:${task.id}`,
          rootThreadId: `t-${id}`,
          createdAt: startedAt,
        }),
      },
    });
    this.change(sessionId, task.id, {
      status: "running",
      reason: null,
      sessionId: id,
      startedAt,
    });
  }

  private ask(
    sessionId: string,
    taskId: string,
    type: string,
    title: string,
    content: WorkTaskResult,
  ): void {
    const task = this.board(sessionId).tasks.find((entry) => entry.id === taskId);
    if (!task?.sessionId) return;
    const id = `wreq-${uid("r")}`;
    this.board(sessionId).contents.set(id, content);
    this.change(sessionId, taskId, {
      status: "needs_review",
      reason: type,
      request: {
        id,
        type,
        sessionId: task.sessionId,
        title,
        options: (content.options ?? []).map((option) => ({
          id: option.id ?? "",
          title: option.title,
        })),
        createdAt: new Date().toISOString(),
      },
    });
  }

  private releaseWaiting(sessionId: string, board: Board): void {
    const done = new Set(
      board.tasks.filter((task) => task.status === "done").map((task) => task.ref),
    );
    for (const task of board.tasks) {
      if (task.status !== "waiting") continue;
      if (!task.waitingFor.every((other) => done.has(other.ref))) continue;
      this.open(sessionId, task, new Date().toISOString());
    }
  }

  private board(sessionId: string): Board {
    const board = this.boards.get(sessionId);
    if (!board) throw new ApiRequestError(404, "work_tasks_not_found", "No work tasks");
    return board;
  }

  private view(sessionId: string): WorkTaskBoard {
    const session = this.world.session(sessionId);
    if (session?.role !== "pm" || !session.projectId) {
      throw new ApiRequestError(404, "work_tasks_not_found", "Not a PM conversation");
    }
    const board = this.boards.get(sessionId);
    return {
      schema: WORK_TASKS_SCHEMA,
      sessionId,
      projectId: session.projectId,
      revision: String(board?.revision ?? 0),
      pm: { answerCount: board?.answers ?? 0, latestAnswerAt: null },
      tasks: board?.tasks ?? [],
    };
  }

  private detail(sessionId: string, taskId: string): WorkTaskDetail {
    const board = this.board(sessionId);
    const task = board.tasks.find((entry) => entry.id === taskId);
    if (!task) throw new ApiRequestError(404, "work_task_not_found", "Task not found");
    return {
      task,
      request: task.request
        ? { ...task.request, content: board.contents.get(task.request.id) }
        : null,
      result: board.results.get(taskId) ?? null,
    };
  }

  private change(sessionId: string, taskId: string, patch: Partial<WorkTask>): void {
    const board = this.board(sessionId);
    board.tasks = board.tasks.map((task) => (task.id === taskId ? { ...task, ...patch } : task));
    board.revision += 1;
    this.notify(sessionId);
  }

  private notify(sessionId: string): void {
    dispatchWorkTasksMessage({
      type: "work_tasks",
      action: "updated",
      projectId: this.world.session(sessionId)?.projectId ?? "",
      sessionId,
      revision: String(this.boards.get(sessionId)?.revision ?? 0),
      at: new Date().toISOString(),
    });
  }
}
