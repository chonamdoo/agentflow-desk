import {
  WORK_TASK_DONE_CODE,
  WORK_TASKS_ACTIVE_CODE,
  type WorkTask,
  WorkTaskBoard,
  WorkTaskDetail,
  WorkTaskResponse,
  WorkTasksActiveBody,
} from "@codeden/contracts";
import { ApiRequestError, type Fetcher } from "./http";

export type WorkTasksArchiveChoice = "keep" | "stop";

export interface WorkTasksApi {
  board(sessionId: string): Promise<WorkTaskBoard>;
  detail(sessionId: string, taskId: string): Promise<WorkTaskDetail>;
  resume(sessionId: string, taskId: string): Promise<WorkTask>;
}

export function openWorkTasks(error: unknown): WorkTask[] | null {
  if (!(error instanceof ApiRequestError) || error.code !== WORK_TASKS_ACTIVE_CODE) return null;
  const body = WorkTasksActiveBody.safeParse(error.conflictBody);
  return body.success && body.data.tasks.length > 0 ? body.data.tasks : null;
}

export function isWorkTaskDoneError(error: unknown): boolean {
  return error instanceof ApiRequestError && error.code === WORK_TASK_DONE_CODE;
}

export function httpWorkTasksApi(http: Fetcher): WorkTasksApi {
  const enc = encodeURIComponent;
  const path = (sessionId: string, rest = "") => `/sessions/${enc(sessionId)}/work-tasks${rest}`;
  return {
    board: (sessionId) => http.get(path(sessionId), (v) => WorkTaskBoard.parse(v)),
    detail: (sessionId, taskId) =>
      http.get(path(sessionId, `/${enc(taskId)}`), (v) => WorkTaskDetail.parse(v)),
    resume: (sessionId, taskId) =>
      http.post(
        path(sessionId, `/${enc(taskId)}/resume`),
        {},
        (v) => WorkTaskResponse.parse(v).task,
      ),
  };
}
