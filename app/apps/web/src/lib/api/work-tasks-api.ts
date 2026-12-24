import {
  WORK_TASK_DONE_CODE,
  WORK_TASKS_NOT_STOPPED_CODE,
  type WorkTask,
  WorkTaskBoard,
  WorkTaskDetail,
  WorkTaskResponse,
  WorkTasksNotStoppedBody,
} from "@codeden/contracts";
import { ApiRequestError, type Fetcher } from "./http";

export type WorkTasksArchiveChoice = "stop";

export interface WorkTasksApi {
  board(sessionId: string): Promise<WorkTaskBoard>;
  detail(sessionId: string, taskId: string): Promise<WorkTaskDetail>;
  resume(sessionId: string, taskId: string): Promise<WorkTask>;
}

export function notStoppedCount(error: unknown): number | null {
  if (!(error instanceof ApiRequestError) || error.code !== WORK_TASKS_NOT_STOPPED_CODE) {
    return null;
  }
  const body = WorkTasksNotStoppedBody.safeParse(error.conflictBody);
  return body.success ? body.data.openCount : null;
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
