import {
  CAPABILITIES_SCHEMA,
  type InboxItem,
  isWorkTaskSession,
  type Session,
  WORK_TASK_DONE_CODE,
  WORK_TASKS_ACTIVE_CODE,
  WORK_TASKS_CAPABILITY,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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
import { inboxCounts } from "@/lib/inbox";
import { snapshotKey } from "@/lib/queries";
import { useWorkBoard } from "@/lib/work-tasks";
import { InboxPage } from "@/routes/inbox";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";
import { serverSample } from "./work-tasks-fixture";

const t = (key: Parameters<typeof translate>[1], params?: MessageParams) =>
  translate("en", key, params);

async function splitClient() {
  const client = createMockClient();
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
  return (
    <>
      <button type="button" onClick={fresh.open}>
        open
      </button>
      {fresh.dialog}
    </>
  );
}

function BoardProbe({ session }: { session: Session }) {
  return <p>{useWorkBoard(session).board ? "board read" : "board pending"}</p>;
}

function ReopenableBoard({ session }: { session: Session }) {
  const [shown, setShown] = useState(true);
  return (
    <>
      <button type="button" onClick={() => setShown((value) => !value)}>
        toggle
      </button>
      {shown ? <BoardProbe session={session} /> : null}
    </>
  );
}

async function inboxWithRequest() {
  const { client, pm } = await splitClient();
  await client.updateSettings({ sessions: { pmWorkTasks: true } });
  const read = client.getSnapshot.bind(client);
  const task = (await client.workTasks?.board(pm.id))?.tasks.find((entry) => entry.ref === "copy");
  const first = await read();
  const session = first.sessions.find((entry) => entry.id === task?.sessionId);
  if (!session || !task?.request) throw new Error("expected a task request");
  const requestId = task.request.id;
  const item = {
    ...first.inbox[0],
    id: requestId,
    requestId,
    kind: "approval",
    title: "문구 확인",
    body: null,
    sessionId: session.id,
    projectId: session.projectId,
    itemId: null,
    pr: null,
    issue: null,
    status: "open",
  } as unknown as InboxItem;
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const snapshot = await read();
    const board = await client.workTasks?.board(pm.id);
    return {
      ...snapshot,
      inbox: board?.tasks.some((entry) => entry.request?.id === requestId) ? [item] : [],
      capabilities: {
        schema: CAPABILITIES_SCHEMA,
        items: {
          ...snapshot.capabilities?.items,
          [WORK_TASKS_CAPABILITY]: snapshot.settings.sessions.pmWorkTasks
            ? { state: "available" }
            : { state: "unavailable", reason: "disabled" },
        },
      },
    } as typeof snapshot;
  });
  vi.spyOn(client, "listConflicts").mockResolvedValue([]);
  vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ approvals: [] })));
  return { client, session, requestId };
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("en")));
afterEach(() => vi.unstubAllGlobals());

describe("work tasks outside the panel", () => {
  it("lists a task's request in the review screen without a way to approve it there", async () => {
    const { client, pm } = await splitClient();
    const snapshot = await client.getSnapshot();
    const task = (await client.workTasks?.board(pm.id))?.tasks.find(
      (entry) => entry.ref === "copy",
    );
    const session = snapshot.sessions.find((entry) => entry.id === task?.sessionId);
    if (!session || !isWorkTaskSession(session) || !task?.request) {
      throw new Error("expected a task session");
    }
    const resolveInbox = vi.spyOn(client, "resolveInbox");
    const item = {
      ...snapshot.inbox[0],
      id: task.request.id,
      requestId: task.request.id,
      kind: "approval",
      title: "문구 확인",
      body: null,
      sessionId: session.id,
      projectId: session.projectId,
      itemId: null,
      pr: null,
      issue: null,
      status: "open",
    } as unknown as InboxItem;
    const archived = snapshot.sessions.map((entry) =>
      entry.id === pm.id ? { ...entry, archivedAt: new Date().toISOString() } : entry,
    );
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      inbox: [item],
      sessions: archived,
    });
    vi.spyOn(client, "listConflicts").mockResolvedValue([]);
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ approvals: [] })));
    renderWithClient(<InboxPage focusItemId={item.id} />, client, { withRouter: true });
    const group = await screen.findByTestId("inbox-work-requests");
    expect(group.textContent).toContain(t("inbox.group.work"));
    expect(within(group).queryAllByRole("button")).toEqual([]);
    expect(screen.queryByText(t("work.approve"))).toBeNull();
    expect(screen.queryByTestId("inbox-inspector")).toBeNull();
    expect(await screen.findByText(t("inbox.waitingMeta", { count: 1 }))).toBeTruthy();
    const row = within(group).getByRole("link", { name: /문구 확인/ });
    expect(row.closest("li")?.dataset.focused).toBe("true");
    expect(row.getAttribute("href")).toBe(`/sessions/${session.id}`);
    expect(resolveInbox).not.toHaveBeenCalled();
  });

  it("puts the tasks' requests between the approvals and the questions", async () => {
    const { client, pm } = await splitClient();
    const snapshot = await client.getSnapshot();
    const task = (await client.workTasks?.board(pm.id))?.tasks.find((entry) => entry.request);
    const base = { ...snapshot.inbox[0], status: "open", itemId: null, pr: null, issue: null };
    const inbox = [
      { ...base, id: "q-1", kind: "question", title: "질문" },
      { ...base, id: task?.request?.id, kind: "approval", sessionId: task?.sessionId },
      { ...base, id: "a-1", kind: "approval", title: "승인" },
      { ...base, id: "p-1", kind: "pr_review", title: "병합" },
    ] as unknown as InboxItem[];
    vi.spyOn(client, "getSnapshot").mockResolvedValue({ ...snapshot, inbox });
    vi.spyOn(client, "listConflicts").mockResolvedValue([]);
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ approvals: [] })));
    renderWithClient(<InboxPage />, client, { withRouter: true });
    const list = (await screen.findByTestId("inbox-work-requests")).parentElement;
    const text = list?.textContent ?? "";
    const order = ["approval", "work", "question", "pr_review"].map((id) =>
      text.indexOf(`${t(`inbox.group.${id}` as "inbox.group.work")} · 1`),
    );
    expect(order).not.toContain(-1);
    expect(order).toEqual([...order].sort((a, b) => a - b));
  });

  it("does not put another item's decision beside the task request it was opened for", async () => {
    const { client, pm } = await splitClient();
    const snapshot = await client.getSnapshot();
    const task = (await client.workTasks?.board(pm.id))?.tasks.find((entry) => entry.request);
    if (!task?.request) throw new Error("expected a request");
    const base = { ...snapshot.inbox[0], status: "open", itemId: null, pr: null, issue: null };
    const inbox = [
      { ...base, id: task.request.id, kind: "approval", sessionId: task.sessionId },
      { ...base, id: "a-1", kind: "approval", title: "승인" },
    ] as unknown as InboxItem[];
    vi.spyOn(client, "getSnapshot").mockResolvedValue({ ...snapshot, inbox });
    vi.spyOn(client, "listConflicts").mockResolvedValue([]);
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ approvals: [] })));
    renderWithClient(<InboxPage focusItemId={task.request.id} />, client, { withRouter: true });
    await screen.findByTestId("inbox-work-requests");
    await screen.findByText(t("inbox.waitingMeta", { count: 2 }));
    expect(screen.queryByTestId("inbox-inspector")).toBeNull();
  });

  it("counts a task request in the tabs that list it", () => {
    const item = {
      id: "wreq-1",
      sessionId: "s-1",
      kind: "pr_review",
      status: "open",
      createdAt: "2026-12-23T00:00:00.000Z",
    } as unknown as InboxItem;
    expect(inboxCounts([item], 0)).toEqual({ all: 1, asks: 1, reviews: 0, problems: 0 });
  });

  it("keeps the row and the count while the setting is off, and answers once it is on again", async () => {
    const { client, session, requestId } = await inboxWithRequest();
    const respond = vi.spyOn(client, "respond");
    const { queryClient } = renderWithClient(
      <>
        <InboxPage />
        <WorkRequests session={session} />
      </>,
      client,
      { withRouter: true },
    );
    const turn = (on: boolean) =>
      act(async () => {
        await client.updateSettings({ sessions: { pmWorkTasks: on } });
        await queryClient.invalidateQueries({ queryKey: snapshotKey });
      });
    const row = () => screen.getByTestId(`inbox-work-${requestId}`);
    const hint = t("inbox.workTurnOn", { setting: t("work.settingLabel") });
    const taskPage = `/sessions/${session.id}`;

    await screen.findByTestId("work-requests");
    expect(row().getAttribute("href")).toBe(taskPage);
    expect(row().textContent).not.toContain(hint);

    await turn(false);
    await waitFor(() => expect(row().getAttribute("href")).toBe("/settings/general"));
    expect(row().textContent).toContain(hint);
    expect(screen.queryByTestId("work-requests")).toBeNull();
    expect(screen.getByText(t("inbox.waitingMeta", { count: 1 }))).toBeTruthy();

    await turn(true);
    await waitFor(() => expect(row().getAttribute("href")).toBe(taskPage));
    expect(row().textContent).not.toContain(hint);
    fireEvent.click(await screen.findByRole("button", { name: t("work.approve") }));
    await waitFor(() =>
      expect(respond).toHaveBeenCalledWith(session.id, requestId, {
        kind: "approval",
        decision: "allow_once",
      }),
    );
    await act(() => queryClient.invalidateQueries({ queryKey: snapshotKey }));
    await waitFor(() => expect(screen.queryByTestId(`inbox-work-${requestId}`)).toBeNull());
  });

  it.each([
    ["ssh-attach", "success", "/settings/general"],
    ["tailscale", "success", null],
    ["unknown", "error", null],
  ])("lets only a device that may change the setting open it (%s)", async (mode, status, href) => {
    const { client, requestId } = await inboxWithRequest();
    await client.updateSettings({ sessions: { pmWorkTasks: false } });
    const identity = vi.spyOn(client.diagnostics, "getRealtimeAuthContext");
    if (status === "error") identity.mockRejectedValue(new Error("offline"));
    else identity.mockResolvedValue({ mode });
    const { queryClient } = renderWithClient(<InboxPage />, client, { withRouter: true });
    await screen.findByTestId(`inbox-work-${requestId}`);
    await waitFor(() =>
      expect(queryClient.getQueryState(["diagnostics", "realtime-auth-context"])?.status).toBe(
        status,
      ),
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, 0)));
    const row = screen.getByTestId(`inbox-work-${requestId}`);
    expect(row.getAttribute("href")).toBe(href);
    expect(row.textContent).toContain(t("inbox.workTurnOn", { setting: t("work.settingLabel") }));
    expect(screen.getByText(t("inbox.waitingMeta", { count: 1 }))).toBeTruthy();
  });

  it("names the setting the way the settings screen does", () => {
    expect(
      translate("ko", "inbox.workTurnOn", { setting: translate("ko", "work.settingLabel") }),
    ).toBe("설정의 일 나눠서 동시에 하기를 켜면 답할 수 있어요.");
  });

  it.each([
    ["work.archiveKeep", "keep"],
    ["work.archiveStop", "stop"],
  ] as const)(
    "asks what to do with open tasks before a new conversation: %s",
    async (key, sent) => {
      const client = createMockClient();
      const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm") as Session;
      const startFresh = vi
        .spyOn(client.orchestration, "startFresh")
        .mockRejectedValueOnce(
          new ApiRequestError(409, WORK_TASKS_ACTIVE_CODE, "open tasks", {
            conflictBody: { tasks: serverSample.list.tasks },
          }),
        )
        .mockResolvedValue({ session: { ...pm, id: "s-pm-next" }, archivedSessionId: pm.id });
      const idle = { ...pm, status: "idle" as const };
      renderWithClient(<StartFreshProbe session={idle} />, client, { withRouter: true });
      fireEvent.click(await screen.findByRole("button", { name: "open" }));
      fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
      fireEvent.click(await screen.findByRole("button", { name: t(key) }));
      await waitFor(() => expect(startFresh).toHaveBeenCalledTimes(2));
      expect(startFresh.mock.calls.map((call) => call[3])).toEqual([undefined, sent]);
    },
  );

  it("keeps the earlier conversation one click away when no task was left open", async () => {
    const client = createMockClient();
    const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm") as Session;
    const started = vi.spyOn(toast, "success");
    vi.spyOn(client.orchestration, "startFresh").mockResolvedValue({
      session: { ...pm, id: "s-pm-next" },
      archivedSessionId: pm.id,
    });
    renderWithClient(<StartFreshProbe session={{ ...pm, status: "idle" }} />, client, {
      withRouter: true,
    });
    fireEvent.click(await screen.findByRole("button", { name: "open" }));
    fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
    await waitFor(() =>
      expect(started).toHaveBeenCalledWith(
        "Started a fresh PM conversation",
        expect.objectContaining({ action: expect.objectContaining({ label: "Open earlier" }) }),
      ),
    );
  });

  it("names only the tasks it could not stop, and then starts beside them", async () => {
    const client = createMockClient();
    const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm") as Session;
    const refused = (tasks: unknown[]) =>
      new ApiRequestError(409, WORK_TASKS_ACTIVE_CODE, "open tasks", { conflictBody: { tasks } });
    const [first, second] = serverSample.list.tasks as { id: string; title: string }[];
    if (!first || !second) throw new Error("expected two tasks");
    const started = vi.spyOn(toast, "success");
    const startFresh = vi
      .spyOn(client.orchestration, "startFresh")
      .mockRejectedValueOnce(refused([first, second]))
      .mockRejectedValueOnce(refused([second]))
      .mockResolvedValue({ session: { ...pm, id: "s-pm-next" }, archivedSessionId: pm.id });
    renderWithClient(<StartFreshProbe session={{ ...pm, status: "idle" }} />, client, {
      withRouter: true,
    });
    const listed = () =>
      within(screen.getByTestId("open-work-tasks"))
        .getAllByRole("listitem")
        .map((row) => row.querySelector(".font-medium")?.textContent);
    fireEvent.click(await screen.findByRole("button", { name: "open" }));
    fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
    await screen.findByText(t("work.archiveTitle", { count: 2 }));
    expect(listed()).toEqual([first.title, second.title]);
    fireEvent.click(screen.getByRole("button", { name: t("work.archiveStop") }));
    await screen.findByText(t("work.archiveLeftTitle", { count: 1 }));
    expect(screen.getByText(t("work.archiveLeftStop"))).toBeTruthy();
    expect(listed()).toEqual([second.title]);
    expect(screen.queryByRole("button", { name: t("work.archiveStop") })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("work.archiveLeftKeep") }));
    await waitFor(() => expect(startFresh).toHaveBeenCalledTimes(3));
    expect(startFresh.mock.calls.map((call) => call[3])).toEqual([undefined, "stop", "keep"]);
    await waitFor(() =>
      expect(started).toHaveBeenCalledWith(
        t("work.freshStarted"),
        expect.objectContaining({ description: t("work.freshLeft", { count: 1 }) }),
      ),
    );
  });

  it("says it could not confirm the start only when that is true of every task left", async () => {
    const client = createMockClient();
    const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm") as Session;
    const [first, second] = serverSample.list.tasks;
    const unknown = { ...first, status: "needs_review", reason: "start_unknown" };
    const refused = (tasks: unknown[]) =>
      new ApiRequestError(409, WORK_TASKS_ACTIVE_CODE, "open tasks", { conflictBody: { tasks } });
    const startFresh = vi.spyOn(client.orchestration, "startFresh");
    renderWithClient(<StartFreshProbe session={{ ...pm, status: "idle" }} />, client, {
      withRouter: true,
    });
    for (const [left, body, keep] of [
      [[unknown], "work.archiveLeftStart", "work.archiveLeftKeep"],
      [[unknown, second], "work.archiveLeftStop", "work.archiveLeftKeepMany"],
    ] as const) {
      startFresh
        .mockRejectedValueOnce(refused([unknown, second]))
        .mockRejectedValueOnce(refused([...left]));
      fireEvent.click(await screen.findByRole("button", { name: "open", hidden: true }));
      fireEvent.click(await screen.findByRole("button", { name: "Start fresh" }));
      fireEvent.click(await screen.findByRole("button", { name: t("work.archiveStop") }));
      await screen.findByText(t(body));
      expect(screen.getByRole("button", { name: t(keep) })).toBeTruthy();
      fireEvent.click(screen.getByRole("button", { name: t("work.cancel") }));
    }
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
    const client = createMockClient();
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

  it("asks for the pull request checks of a task conversation too", async () => {
    const { client, pm } = await splitClient();
    const board = await client.workTasks?.board(pm.id);
    const snapshot = await client.getSnapshot();
    const task = snapshot.sessions.find(isWorkTaskSession);
    if (!board || !task) throw new Error("expected a task session");
    const pr = {
      number: 7,
      url: "https://github.com/hearth-co/storefront/pull/7",
      state: "open" as const,
    };
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      sessions: snapshot.sessions.map((s) => (s.id === task.id ? { ...s, pr } : s)),
    });
    const asked = vi.spyOn(client.github, "session");
    renderWithClient(
      <WorkPanel
        work={{ ownerId: pm.id, board, failed: false, reload: vi.fn() }}
        sessionId={pm.id}
      />,
      client,
      { withRouter: true },
    );
    await waitFor(() => expect(asked).toHaveBeenCalledWith(task.id));
  });

  it("does not reread the list only because time passed and the view reopened", async () => {
    const { client, pm } = await splitClient();
    const api = client.workTasks;
    if (!api) throw new Error("expected work tasks");
    const read = vi.spyOn(api, "board");
    renderWithClient(<ReopenableBoard session={pm} />, client);
    await screen.findByText("board read");
    const later = vi.spyOn(Date, "now").mockReturnValue(Date.now() + 60_000);
    fireEvent.click(screen.getByRole("button", { name: "toggle" }));
    fireEvent.click(screen.getByRole("button", { name: "toggle" }));
    await screen.findByText("board read");
    expect(read).toHaveBeenCalledTimes(1);
    later.mockRestore();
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
    const mock = createMockClient();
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
