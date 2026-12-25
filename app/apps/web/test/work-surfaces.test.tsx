import {
  CAPABILITIES_SCHEMA,
  type InboxItem,
  isWorkTaskSession,
  type Session,
  WORK_TASK_DONE_CODE,
  WORK_TASKS_CAPABILITY,
  WORK_TASKS_NOT_STOPPED_CODE,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { InboxEntry } from "@/components/inbox/inbox-entry";
import { useStartFresh } from "@/components/orchestration/start-fresh";
import { SwarmApproval } from "@/components/orchestration/swarm-approval";
import { GeneralFeatureControls } from "@/components/settings/feature-controls";
import { WorkPanel } from "@/components/work/work-panel";
import { WorkPreview } from "@/components/work/work-preview";
import { WorkRequests } from "@/components/work/work-request";
import { WorkSessionHeader } from "@/components/work/work-session";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpWorkTasksApi } from "@/lib/api/work-tasks-api";
import { type MessageParams, translate } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";
import { serverSample, workClient } from "./work-tasks-fixture";

const t = (key: Parameters<typeof translate>[1], params?: MessageParams) =>
  translate("en", key, params);

async function splitClient() {
  const client = await workClient();
  const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm" && s.projectId);
  if (!pm?.projectId) throw new Error("expected a PM conversation");
  await client.orchestration.send(
    "pm",
    pm.projectId,
    { text: `${t("work.splitRequest")}\n\nposter` },
    "queue",
  );
  const [batch] = (await client.orchestration.listBatches(pm.projectId)).batches;
  if (!batch) throw new Error("expected a plan");
  await client.orchestration.decideBatch(pm.projectId, batch.batchId, batch.planSha, "approve");
  return { client, pm };
}

function StartFreshProbe({ session }: { session: Session }) {
  const fresh = useStartFresh(session, false);
  const loaded = useSnapshotData(() => true, false);
  return (
    <>
      <button type="button" disabled={!loaded} onClick={fresh.open}>
        open
      </button>
      {fresh.dialog}
    </>
  );
}

async function openStartFresh() {
  const open = await screen.findByRole("button", { name: "open" });
  await waitFor(() => expect(open.hasAttribute("disabled")).toBe(false));
  fireEvent.click(open);
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("en")));

describe("work tasks outside the panel", () => {
  it("answers a task's request from the review screen", async () => {
    const { client, pm } = await splitClient();
    const snapshot = await client.getSnapshot();
    const task = (await client.workTasks?.board(pm.id))?.tasks.find(
      (entry) => entry.ref === "copy",
    );
    const session = snapshot.sessions.find((entry) => entry.id === task?.sessionId);
    if (!session || !isWorkTaskSession(session)) throw new Error("expected a task session");
    const respond = vi.spyOn(client, "respond").mockReturnValue(new Promise(() => {}));
    const item = {
      ...snapshot.inbox[0],
      id: "inbox-work",
      kind: "question",
      title: "문구 확인",
      body: null,
      sessionId: session.id,
      projectId: session.projectId,
      itemId: null,
      requestId: task?.request?.id,
      pr: null,
      status: "open",
    } as unknown as InboxItem;
    renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
    const button = await screen.findByRole("button", { name: t("work.approve") });
    fireEvent.click(button);
    await waitFor(() => expect(button.hasAttribute("disabled")).toBe(true));
    fireEvent.click(button);
    expect(respond).toHaveBeenCalledTimes(1);
    expect(respond).toHaveBeenCalledWith(session.id, task?.request?.id, {
      kind: "approval",
      decision: "allow_once",
    });
  });

  it("keeps a task's ordinary permission request on the ordinary card", async () => {
    const { client, pm } = await splitClient();
    const session = (await client.getSnapshot()).sessions.find(isWorkTaskSession);
    if (!session) throw new Error("expected a task session");
    const read = vi.spyOn(client.workTasks as NonNullable<typeof client.workTasks>, "board");
    const item = {
      ...(await client.getSnapshot()).inbox[0],
      id: "inbox-permission",
      kind: "approval",
      title: "Run a command",
      body: null,
      sessionId: session.id,
      projectId: pm.projectId,
      itemId: null,
      requestId: "areq-1",
      pr: null,
      status: "open",
    } as unknown as InboxItem;
    renderWithClient(<InboxEntry item={item} />, client, { withRouter: true });
    await screen.findAllByText("Run a command");
    expect(screen.queryByTestId("work-requests")).toBeNull();
    expect(read).not.toHaveBeenCalled();
  });

  it.each([
    ["work.archiveKeep", undefined],
    ["work.archiveStop", "stop"],
  ] as const)(
    "asks what to do with open tasks before a new conversation: %s",
    async (key, sent) => {
      const { client, pm } = await splitClient();
      const startFresh = vi
        .spyOn(client.orchestration, "startFresh")
        .mockResolvedValue({ session: { ...pm, id: "s-pm-next" }, archivedSessionId: pm.id });
      renderWithClient(<StartFreshProbe session={{ ...pm, status: "idle" }} />, client, {
        withRouter: true,
      });
      await openStartFresh();
      fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
      const choose = await screen.findByRole("button", { name: t(key) });
      expect(startFresh).not.toHaveBeenCalled();
      fireEvent.click(choose);
      await waitFor(() => expect(startFresh).toHaveBeenCalledTimes(1));
      expect(startFresh.mock.calls[0]?.[3]).toBe(sent);
    },
  );

  it("does not start over a task it could not stop without being told to", async () => {
    const { client, pm } = await splitClient();
    const startFresh = vi
      .spyOn(client.orchestration, "startFresh")
      .mockRejectedValueOnce(
        new ApiRequestError(409, WORK_TASKS_NOT_STOPPED_CODE, "not stopped", {
          conflictBody: { openCount: 1 },
        }),
      )
      .mockResolvedValue({ session: { ...pm, id: "s-pm-next" }, archivedSessionId: pm.id });
    renderWithClient(<StartFreshProbe session={{ ...pm, status: "idle" }} />, client, {
      withRouter: true,
    });
    await openStartFresh();
    fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
    fireEvent.click(await screen.findByRole("button", { name: t("work.archiveStop") }));
    fireEvent.click(await screen.findByRole("button", { name: t("work.archiveLeftKeep") }));
    await waitFor(() => expect(startFresh).toHaveBeenCalledTimes(2));
    expect(startFresh.mock.calls.map((call) => call[3])).toEqual(["stop", undefined]);
  });

  it("does not start fresh when the first dialog is closed while checking open tasks", async () => {
    const { client, pm } = await splitClient();
    const api = client.workTasks;
    const board = await api?.board(pm.id);
    if (!api || !board) throw new Error("expected a work task board");
    let finishLookup: (value: NonNullable<typeof board>) => void = () => {};
    const readBoard = vi.spyOn(api, "board").mockReturnValue(
      new Promise<typeof board>((resolve) => {
        finishLookup = resolve;
      }),
    );
    const startFresh = vi
      .spyOn(client.orchestration, "startFresh")
      .mockResolvedValue({ session: { ...pm, id: "s-pm-next" }, archivedSessionId: pm.id });
    renderWithClient(<StartFreshProbe session={{ ...pm, status: "idle" }} />, client, {
      withRouter: true,
    });
    await openStartFresh();
    fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
    await waitFor(() => expect(readBoard).toHaveBeenCalledTimes(1));
    fireEvent.keyDown(screen.getByRole("alertdialog"), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    await act(async () => {
      finishLookup({ ...board, tasks: [] });
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    expect(startFresh).not.toHaveBeenCalled();
  });

  it("keeps retrying a failed task possible while the list is beside the conversation", async () => {
    const { client, pm } = await splitClient();
    const projectId = pm.projectId as string;
    const [batch] = (await client.orchestration.listBatches(projectId)).batches;
    const [slice] = batch?.slices ?? [];
    if (!batch || !slice) throw new Error("expected a running plan");
    vi.spyOn(client.orchestration, "listBatches").mockResolvedValue({
      batches: [
        { ...batch, state: "active" },
        {
          ...batch,
          batchId: "failed-batch",
          planSha: "sha-failed-batch",
          state: "active",
          slices: [{ ...slice, status: "failed", retryable: true }],
        },
      ],
    });
    renderWithClient(
      <SwarmApproval projectId={projectId} updatedAt={pm.updatedAt} session={pm} />,
      client,
    );
    await screen.findByTestId("swarm-batch-failed-batch");
    await waitFor(() => expect(screen.queryByTestId(`swarm-batch-${batch.batchId}`)).toBeNull());
    expect(screen.getByTestId(`swarm-slice-retry-${slice.ref}`)).toBeTruthy();
  });

  it("lists work from a provider this app has never heard of", async () => {
    const { client, pm } = await splitClient();
    const board = await client.workTasks?.board(pm.id);
    const [first] = board?.tasks ?? [];
    if (!board || !first) throw new Error("expected tasks");
    const unknown = {
      ...board,
      tasks: [{ ...first, provider: "nobody-cli", status: "running" as const, reason: null }],
    };
    renderWithClient(
      <WorkPanel
        work={{ ownerId: pm.id, board: unknown, failed: false, reload: vi.fn() }}
        sessionId={pm.id}
      />,
      client,
      { withRouter: true },
    );
    const row = await screen.findByTestId(`work-task-${first.id}`);
    expect(row.textContent).toContain(first.title);
  });

  it("asks the PM to do the work here when the split is turned down", async () => {
    const client = await workClient();
    const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm" && s.projectId);
    if (!pm?.projectId) throw new Error("expected a PM conversation");
    await client.orchestration.send(
      "pm",
      pm.projectId,
      { text: `${t("work.splitRequest")}\n\nposter` },
      "queue",
    );
    const sent = vi.spyOn(client.orchestration, "send");
    renderWithClient(
      <SwarmApproval projectId={pm.projectId} updatedAt="1" session={pm} />,
      client,
      { withRouter: true },
    );
    const single = await screen.findByRole("button", { name: t("work.planSingle") });
    await waitFor(() => expect(single.hasAttribute("disabled")).toBe(false));
    fireEvent.click(single);
    await waitFor(() =>
      expect(sent).toHaveBeenCalledWith(
        "pm",
        pm.projectId,
        { text: t("work.planSingleRequest") },
        "queue",
      ),
    );
    expect(sent).toHaveBeenCalledTimes(1);
  });

  it("reloads the list instead of raising an error when the task is already done", async () => {
    const { client, pm } = await splitClient();
    const api = client.workTasks;
    const board = await api?.board(pm.id);
    const session = (await client.getSnapshot()).sessions.find(isWorkTaskSession);
    if (!api || !board || !session) throw new Error("expected a task session");
    let finished = false;
    const load = vi.spyOn(api, "board").mockImplementation(async () => ({
      ...board,
      tasks: board.tasks.map((task) =>
        task.sessionId === session.id
          ? {
              ...task,
              status: finished ? ("done" as const) : ("paused" as const),
              reason: null,
              canResume: !finished,
            }
          : task,
      ),
    }));
    vi.spyOn(api, "resume").mockImplementation(async () => {
      finished = true;
      throw new ApiRequestError(409, WORK_TASK_DONE_CODE, "The work task is already complete");
    });
    const failed = vi.spyOn(toast, "error");
    renderWithClient(<WorkSessionHeader session={session} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: t("work.resume") }));
    await screen.findByText(t("work.status.done"));
    expect(screen.queryByRole("button", { name: t("work.resume") })).toBeNull();
    expect(load.mock.calls.length).toBeGreaterThan(1);
    expect(failed).not.toHaveBeenCalled();
  });

  it.each([
    ["needs_review", "no_result"],
    ["failed", "turn_failed"],
  ] as const)(
    "offers resume and calls it once when the server allows it for %s/%s",
    async (status, reason) => {
      const { client, pm } = await splitClient();
      const api = client.workTasks;
      const board = await api?.board(pm.id);
      const session = (await client.getSnapshot()).sessions.find(isWorkTaskSession);
      if (!api || !board || !session) throw new Error("expected a task session");
      const target = board.tasks.find((task) => task.sessionId === session.id);
      if (!target) throw new Error("expected a task for the session");
      vi.spyOn(api, "board").mockResolvedValue({
        ...board,
        tasks: board.tasks.map((task) =>
          task.id === target.id ? { ...task, status, reason, canResume: true } : task,
        ),
      });
      const resume = vi.spyOn(api, "resume").mockResolvedValue({
        ...target,
        status: "running",
        reason: null,
        canResume: false,
      });
      renderWithClient(<WorkSessionHeader session={session} />, client, { withRouter: true });
      fireEvent.click(await screen.findByRole("button", { name: t("work.resume") }));
      await waitFor(() => expect(resume).toHaveBeenCalledTimes(1));
      expect(resume).toHaveBeenCalledWith(pm.id, target.id);
    },
  );

  it("shows a task's page or picture without letting it run or load anything", () => {
    renderWithClient(
      <WorkPreview title="A" format="html" content="<script>top.location='//x'</script>" />,
    );
    const frame = screen.getByTitle(t("work.preview", { title: "A" }));
    expect(frame.getAttribute("sandbox")).toBe("");
    expect(frame.getAttribute("srcdoc")).toContain("default-src 'none'");
  });

  it("offers the setting only when the server knows the feature", async () => {
    const withCapability = (known: boolean): CodeDenClient => {
      const base = createMockClient();
      return {
        ...base,
        getSnapshot: async () => {
          const snapshot = await base.getSnapshot();
          const { [WORK_TASKS_CAPABILITY]: _known, ...items } = snapshot.capabilities?.items ?? {};
          const work = { [WORK_TASKS_CAPABILITY]: { state: "unavailable", reason: "disabled" } };
          return {
            ...snapshot,
            capabilities: {
              schema: CAPABILITIES_SCHEMA,
              items: known ? { ...items, ...work } : items,
            },
          } as typeof snapshot;
        },
      };
    };
    const old = renderWithClient(<GeneralFeatureControls />, withCapability(false));
    await screen.findByTestId("feature-toggle-sessions.approvedRecall");
    expect(screen.queryByTestId("feature-toggle-sessions.pmWorkTasks")).toBeNull();
    old.unmount();

    const client = withCapability(true);
    const update = vi.fn(client.updateSettings);
    client.updateSettings = update;
    renderWithClient(<GeneralFeatureControls />, client);
    const toggle = await screen.findByTestId("feature-toggle-sessions.pmWorkTasks");
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    await waitFor(() => expect(toggle.hasAttribute("disabled")).toBe(false));
    fireEvent.click(toggle);
    await waitFor(() => expect(update).toHaveBeenCalledWith({ sessions: { pmWorkTasks: true } }));
  });
});

describe("requests as the server sends them", () => {
  const { list, details } = serverSample;
  const open = Object.values(details).filter((detail) => detail.request);
  const tasks = list.tasks.map((task) => open.find((d) => d.task.id === task.id)?.task ?? task);
  const base = `/sessions/${list.sessionId}/work-tasks`;

  async function openRequests() {
    const mock = await workClient();
    const pm = (await mock.getSnapshot()).sessions.find((s) => s.role === "pm");
    if (!pm) throw new Error("expected a PM conversation");
    const get = vi.fn(async (path: string, parse: (value: unknown) => unknown) =>
      parse(
        path === base
          ? { ...list, tasks }
          : open.find((detail) => path === `${base}/${detail.task.id}`),
      ),
    );
    const respond = vi.fn(async () => {});
    const client = {
      ...mock,
      respond,
      workTasks: httpWorkTasksApi({ get } as never),
    } as unknown as CodeDenClient;
    renderWithClient(
      <WorkRequests session={{ ...pm, id: list.sessionId, projectId: list.projectId }} />,
      client,
    );
    return respond;
  }

  it.each([
    [
      "slice-poster",
      t("work.choose", { title: "차가운 색" }),
      { kind: "answer", answers: { choice: ["option-2"] } },
      "두 가지 색으로 그렸어요",
    ],
    [
      "slice-copy",
      t("work.approve"),
      { kind: "approval", decision: "allow_once" },
      "내일 신청하세요",
    ],
    [
      "slice-survey",
      "부산",
      { kind: "answer", answers: { answer: ["부산"] } },
      "두 곳의 자료가 있어요",
    ],
    [
      "slice-mail",
      t("work.sendApprove"),
      { kind: "approval", decision: "allow_once" },
      "내일 10시에 신청을 엽니다.",
    ],
    [
      "slice-notice",
      t("work.sent"),
      { kind: "answer", answers: { choice: ["sent"] } },
      "내일 10시에 신청을 엽니다.",
    ],
  ])("answers %s with the shape the server reads", async (id, button, response, shown) => {
    const respond = await openRequests();
    const card = await screen.findByTestId(`work-request-${id}`);
    fireEvent.click(await within(card).findByRole("button", { name: button }));
    expect(card.textContent).toContain(shown);
    const request = open.find((detail) => detail.task.id === id)?.request as {
      id: string;
      sessionId: string;
    };
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith(request.sessionId, request.id, response),
    );
  });
});
