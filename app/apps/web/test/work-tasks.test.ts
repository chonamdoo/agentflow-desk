import {
  CAPABILITIES_SCHEMA,
  type Capabilities,
  WORK_TASKS_CAPABILITY,
  WorkTask,
  WorkTaskBoard,
  WorkTaskDetail,
} from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { type MessageKey, type MessageParams, translate } from "@/lib/i18n";
import { taskLine, workTasksAvailable } from "@/lib/work-tasks";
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
