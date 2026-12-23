import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";

const live = vi.hoisted(() => new Set<(event: unknown) => void>());
const lifecycle = vi.hoisted(() => new Set<(event: unknown) => void>());
vi.mock("@/lib/realtime", async (original) => ({
  ...(await original<typeof import("@/lib/realtime")>()),
  onLiveEvent: (listener: (event: unknown) => void) => {
    live.add(listener);
    return () => live.delete(listener);
  },
  onWorkflowLifecycleEvent: (listener: (event: unknown) => void) => {
    lifecycle.add(listener);
    return () => lifecycle.delete(listener);
  },
}));

type Answer = (response: Response) => void;
const lists: { readonly botId: string; readonly answer: Answer }[] = [];
const writes: { readonly call: string; readonly answer: Answer }[] = [];
const reports: string[] = [];
let runLoads = 0;

const settle = (action: () => void) =>
  act(async () => {
    action();
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

const flow = (botId: string, name: string) => ({
  workflowId: `wf-${botId}`,
  name,
  description: "",
  enabled: false,
  version: 1,
  trigger: { type: "manual" },
  skillIds: [],
  definition: {
    steps: [
      {
        kind: "check",
        stepName: "c",
        predicate: { stateKey: "ready", op: "equals", expected: true },
        outputKey: "c",
      },
    ],
  },
});

const waitingRun = {
  workflowRunId: "run-1",
  workflowId: "wf-a",
  workflowVersion: 1,
  botId: "a",
  status: "WAITING_HANDOFF",
  currentStepIndex: 0,
  totalSteps: 1,
  sharedState: {},
  createdAt: 1,
  updatedAt: 1,
};

const answerList = (index: number, name: string | null) =>
  settle(() => {
    const list = lists[index];
    if (!list) throw new Error(`load ${index + 1} was never started`);
    list.answer(
      name === null
        ? Response.json({ error: { message: "refused" } }, { status: 503 })
        : Response.json({ workflows: [flow(list.botId, name)] }),
    );
  });

const scheduleEvent = (botId: string) =>
  settle(() => {
    for (const listener of live) {
      listener({ type: "schedule.updated", payload: { botId, runId: "r" } });
    }
  });

const ui = (botId: string) => (
  <WorkflowBuilder
    botId={botId}
    onDefinitionsChanged={(defs) => reports.push(defs.map(({ name }) => name).join())}
  />
);

beforeEach(() => {
  lists.length = 0;
  writes.length = 0;
  reports.length = 0;
  runLoads = 0;
  vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
    const { pathname } = new URL(String(input), "http://localhost");
    const method = init?.method ?? "GET";
    if (method !== "GET") {
      return new Promise((answer) => {
        writes.push({ call: `${method} ${pathname}`, answer });
      });
    }
    if (pathname === "/api/bots/workflows") {
      runLoads += 1;
      return Promise.resolve(Response.json({ workflows: [waitingRun] }));
    }
    const botId = /^\/api\/bots\/([^/]+)\/workflows$/.exec(pathname)?.[1];
    if (!botId) {
      return Promise.resolve(
        Response.json({
          steps: [],
          handoffs: [{ handoffId: "h-1", workflowRunId: "run-1", state: "dispatched" }],
        }),
      );
    }
    return new Promise((answer) => {
      lists.push({ botId, answer });
    });
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const FAILED = /워크플로우를 새로 불러오지 못했습니다/;

it.each([
  {
    order: "older succeeds after newer failed",
    steps: [
      [2, null],
      [1, "old"],
    ],
    list: "old",
    failed: true,
  },
  {
    order: "older succeeds before newer fails",
    steps: [
      [1, "old"],
      [2, null],
    ],
    list: "old",
    failed: true,
  },
  {
    order: "older succeeds after newer succeeded",
    steps: [
      [2, "new"],
      [1, "old"],
    ],
    list: "new",
    failed: false,
  },
  {
    order: "older succeeds before newer succeeds",
    steps: [
      [1, "old"],
      [2, "new"],
    ],
    list: "new",
    failed: false,
  },
  {
    order: "older fails after newer succeeded",
    steps: [
      [2, "new"],
      [1, null],
    ],
    list: "new",
    failed: false,
  },
  {
    order: "older fails before newer succeeds",
    steps: [
      [1, null],
      [2, "new"],
    ],
    list: "new",
    failed: false,
  },
  {
    order: "both fail, newer first",
    steps: [
      [2, null],
      [1, null],
    ],
    list: null,
    failed: true,
  },
  {
    order: "both fail, older first",
    steps: [
      [1, null],
      [2, null],
    ],
    list: null,
    failed: true,
  },
] as const)("two overlapping loads: $order", async ({ steps, list, failed }) => {
  render(ui("a"));
  await scheduleEvent("a");
  expect(lists).toHaveLength(2);
  for (const [load, name] of steps) await answerList(load - 1, name);
  expect(screen.queryByText("old") !== null).toBe(list === "old");
  expect(screen.queryByText("new") !== null).toBe(list === "new");
  expect(screen.queryByText(FAILED) !== null).toBe(failed);
  expect(reports.at(-1)).toBe(list ?? "");
  expect(lists).toHaveLength(2);

  await scheduleEvent("a");
  await answerList(2, "latest");
  expect(screen.getByText("latest")).toBeTruthy();
  expect(screen.queryByText(FAILED)).toBeNull();
});

const actions = {
  save: async () => {
    fireEvent.click(screen.getByRole("button", { name: "편집" }));
    fireEvent.click(screen.getByTestId("workflow-save-btn"));
  },
  delete: async () => {
    fireEvent.click(screen.getByRole("button", { name: "삭제" }));
  },
  run: async () => {
    fireEvent.click(screen.getByTestId("workflow-run-wf-a"));
  },
  handoff: async () => {
    await settle(() => fireEvent.click(screen.getByRole("button", { name: "단계 보기" })));
    fireEvent.click(screen.getByRole("button", { name: "승인" }));
  },
  cancel: async () => {
    await settle(() => fireEvent.click(screen.getByRole("button", { name: "단계 보기" })));
    fireEvent.click(screen.getByRole("button", { name: "실행 중단" }));
  },
};

it.each(
  (["save", "delete", "run", "handoff", "cancel"] as const).flatMap((action) =>
    (["same panel", "other bot", "back again", "back, first load pending"] as const).map(
      (place) => ({ action, place }),
    ),
  ),
)(
  "a finished $action reaches only the open panel of its bot: $place",
  async ({ action, place }) => {
    const view = render(ui("a"));
    await answerList(0, "before");
    await actions[action]();
    expect(writes).toHaveLength(1);
    let loads = 1;
    if (place !== "same panel") {
      view.rerender(ui("b"));
      await answerList(1, "bee");
      loads = 2;
    }
    if (place.startsWith("back")) {
      view.rerender(ui("a"));
      loads = 3;
      if (place === "back again") await answerList(2, "before");
    }
    expect(lists).toHaveLength(loads);
    reports.length = 0;
    await settle(() =>
      writes[0]?.answer(
        Response.json({
          workflow: flow("a", "after"),
          workflowRun: waitingRun,
          handoff: {},
          steps: [],
        }),
      ),
    );
    if (place === "other bot") {
      expect(lists).toHaveLength(loads);
      expect(reports).toEqual([]);
      expect(screen.getByText("bee")).toBeTruthy();
      return;
    }
    expect(lists.slice(loads).map(({ botId }) => botId)).toEqual(["a"]);
    await answerList(loads, "after");
    if (place === "back, first load pending") await answerList(2, "before");
    expect(screen.getByText("after")).toBeTruthy();
    expect(screen.queryByText("before")).toBeNull();
    expect(reports).toEqual(["after"]);
  },
);

it("a failed reload after a write keeps the confirmed list and says so", async () => {
  render(ui("a"));
  await answerList(0, "before");
  await actions.delete();
  await settle(() => writes[0]?.answer(Response.json({})));
  await answerList(1, null);
  expect(screen.getByText("before")).toBeTruthy();
  expect(screen.getByText(FAILED)).toBeTruthy();
  expect(reports).toEqual(["", "before"]);
});

it.each([
  { arrives: "alone", withSchedule: false, botId: "a", loads: 1 },
  { arrives: "together with its schedule event", withSchedule: true, botId: "a", loads: 1 },
  { arrives: "for another bot", withSchedule: false, botId: "b", loads: 0 },
])(
  "a run created elsewhere loads the runs $loads time(s) when it arrives $arrives",
  async ({ withSchedule, botId, loads }) => {
    render(ui("a"));
    await answerList(0, "before");
    runLoads = 0;
    await settle(() => {
      for (const listener of lifecycle)
        listener({ type: "workflow.run.created", workflowRunId: "r", botId });
      if (withSchedule)
        for (const listener of live)
          listener({ type: "schedule.updated", payload: { botId, runId: "r" } });
    });
    expect(runLoads).toBe(loads);
  },
);
