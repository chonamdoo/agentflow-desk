import {
  type InboxItem,
  type Project,
  type Session,
  type Snapshot,
  WORK_TASK_PURPOSE,
  WORK_TASKS_NOT_STOPPED_CODE,
  type WorkTask,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ArchiveProjectDialog } from "@/components/shell/sidebar/archive-project-dialog";
import { ChildTaskRow } from "@/components/shell/sidebar/project-group";
import { ThreadHeader } from "@/components/thread/thread-header";
import { ArchiveWorkDialog } from "@/components/work/archive-work-dialog";
import type { CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { notStoppedCount } from "@/lib/api/work-tasks-api";
import { type MessageParams, translate } from "@/lib/i18n";
import { findOpenWork, projectWorkSources } from "@/lib/open-work";
import { useSnapshotData } from "@/lib/queries";
import { useSessionActions } from "@/lib/session-actions";
import { InboxPage } from "@/routes/inbox";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";
import { serverSample } from "./work-tasks-fixture";

const t = (key: Parameters<typeof translate>[1], params?: MessageParams) =>
  translate("ko", key, params);

const samples = serverSample.list.tasks as unknown as WorkTask[];
const task = (patch: Partial<WorkTask> = {}) => ({ ...(samples[0] as WorkTask), ...patch });

const open = (patch: Partial<WorkTask> = {}) => task({ canPause: true, ...patch });

const notStopped = (openCount: number) =>
  new ApiRequestError(409, WORK_TASKS_NOT_STOPPED_CODE, "not stopped", {
    conflictBody: { openCount },
  });

async function workSession(client: CodeDenClient) {
  const snapshot = await client.getSnapshot();
  const base = snapshot.sessions.find((s) => s.role === "agent" && s.projectId) as Session;
  const parent = snapshot.sessions.find(
    (s) => s.role === "pm" && s.projectId === base.projectId,
  ) as Session;
  return {
    snapshot,
    parent,
    session: {
      ...base,
      role: "worker",
      purpose: WORK_TASK_PURPOSE,
      parentSessionId: parent.id,
    } as Session,
  };
}

function boards(client: CodeDenClient, read: (sessionId: string) => WorkTask[] | Error) {
  const api = client.workTasks;
  if (!api) throw new Error("expected work tasks");
  return vi.spyOn(api, "board").mockImplementation(async (sessionId) => {
    const found = read(sessionId);
    if (found instanceof Error) throw found;
    return {
      schema: "desk-work-tasks/1",
      sessionId,
      projectId: "p",
      revision: "1",
      pm: { answerCount: 0, latestAnswerAt: null },
      tasks: found,
    };
  });
}

const buttons = (dialog: HTMLElement) =>
  within(dialog)
    .getAllByRole("button")
    .map((b) => b.textContent);

const archived = (session: Session) => ({
  session: { ...session, archivedAt: new Date().toISOString() },
  worktree: { status: "removed" as const, message: null },
});

function ArchiveProbe({ session }: { session: Session }) {
  const actions = useSessionActions(session);
  return (
    <>
      <button type="button" onClick={actions.archive}>
        archive
      </button>
      <ArchiveWorkDialog />
    </>
  );
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  act(() => useUiStore.getState().setArchiveWork(null));
  vi.restoreAllMocks();
});

describe("archiving a task's own session", () => {
  async function setup(tasks?: (sessionId: string) => WorkTask[] | Error) {
    const client = createMockClient();
    const { session, parent } = await workSession(client);
    boards(client, tasks ?? (() => [open({ sessionId: session.id }), open({ id: "other" })]));
    const archive = vi.spyOn(client, "archiveSession").mockResolvedValue(archived(session));
    renderWithClient(<ArchiveProbe session={session} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: "archive" }));
    return { session, parent, archive };
  }

  const dialogNamed = (name: string) => screen.findByRole("alertdialog", { name });

  it("asks first, with only its own task and three choices", async () => {
    const { archive } = await setup();
    const dialog = await dialogNamed(t("work.sessionTitle"));
    expect(within(dialog).getAllByRole("listitem")).toHaveLength(1);
    expect(buttons(dialog)).toEqual([
      t("work.cancel"),
      t("work.stopArchive"),
      t("work.keepArchive"),
    ]);
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.cancel") }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(archive).not.toHaveBeenCalled();
  });

  it("archives and leaves the task alone without sending a choice", async () => {
    const { session, archive } = await setup();
    fireEvent.click(await screen.findByRole("button", { name: t("work.keepArchive") }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(archive.mock.calls).toEqual([[session.id, { force: false }]]);
  });

  it("stops the task and then archives", async () => {
    const done = vi.spyOn(toast, "success");
    const { session, archive } = await setup();
    fireEvent.click(await screen.findByRole("button", { name: t("work.stopArchive") }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(archive.mock.calls).toEqual([[session.id, { force: false, workTasks: "stop" }]]);
    expect(done).toHaveBeenCalledWith(t("work.sessionArchived"), expect.anything());
  });

  it("says the task did not stop, and can still archive without stopping", async () => {
    const { session, archive } = await setup();
    archive.mockRejectedValueOnce(notStopped(1)).mockRejectedValueOnce(notStopped(1));
    fireEvent.click(await screen.findByRole("button", { name: t("work.stopArchive") }));
    const dialog = await dialogNamed(t("work.archiveLeftTitle", { count: 1 }));
    expect(dialog.textContent).toContain(t("work.sessionLeft"));
    expect(screen.queryByText(t("work.stillNotStopped"))).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.retryStop") }));
    await screen.findByText(t("work.stillNotStopped"));
    fireEvent.click(screen.getByRole("button", { name: t("work.keepArchive") }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(archive.mock.calls.at(-1)).toEqual([session.id, { force: false }]);
  });

  it("archives at once when nothing can be paused", async () => {
    const { session, archive } = await setup(() => [task({ canPause: false })]);
    await waitFor(() => expect(archive.mock.calls).toEqual([[session.id, { force: false }]]));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("says it could not read the tasks and does not block archiving", async () => {
    const { session, archive } = await setup(() => new ApiRequestError(500, "internal", "boom"));
    const dialog = await dialogNamed(t("work.unreadTitle"));
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.keepArchive") }));
    await waitFor(() => expect(archive.mock.calls).toEqual([[session.id, { force: false }]]));
  });

  it("asks from its own menu, though its role is not agent", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    boards(client, () => [open({ sessionId: session.id })]);
    const archive = vi.spyOn(client, "archiveSession");
    renderWithClient(
      <>
        <ThreadHeader session={session} running={false} />
        <ArchiveWorkDialog />
      </>,
      client,
      { withRouter: true },
    );
    fireEvent.keyDown(await screen.findByRole("button", { name: t("thread.more") }), {
      key: "Enter",
    });
    fireEvent.click(await screen.findByRole("menuitem", { name: t("thread.archiveSession") }));
    await dialogNamed(t("work.sessionTitle"));
    expect(archive).not.toHaveBeenCalled();
  });

  it("keeps other refusals out of this dialog", async () => {
    const failed = vi.spyOn(toast, "error");
    const client = createMockClient();
    const { session } = await workSession(client);
    boards(client, () => []);
    vi.spyOn(client, "archiveSession").mockRejectedValue(
      new ApiRequestError(409, "turn_running", "still answering"),
    );
    renderWithClient(<ArchiveProbe session={session} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: "archive" }));
    await waitFor(() => expect(failed).toHaveBeenCalledWith("still answering"));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("asks the same from the sidebar row", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    boards(client, () => [open({ sessionId: session.id })]);
    const archive = vi.spyOn(client, "archiveSession");
    renderWithClient(
      <>
        <ChildTaskRow
          task={{
            kind: "session",
            id: session.id,
            sessionId: session.id,
            projectId: session.projectId as string,
            title: "포스터",
            tooltip: "포스터",
            tone: "running",
            priority: 0,
            updatedAtMs: 0,
            href: `/sessions/${session.id}`,
            session,
          }}
        />
        <ArchiveWorkDialog />
      </>,
      client,
      { withRouter: true },
    );
    fireEvent.click(await screen.findByTestId(`sidebar-project-task-delete-${session.id}`));
    fireEvent.click(await screen.findByTestId("confirm-task-delete-btn"));
    await dialogNamed(t("work.sessionTitle"));
    expect(screen.queryByTestId(`delete-task-dialog-${session.id}`)).toBeNull();
    expect(archive).not.toHaveBeenCalled();
  });
});

function SnapshotLoader() {
  useSnapshotData((s) => s.sessions, []);
  return null;
}

describe("removing a project with open tasks", () => {
  async function setup(read?: (sessionId: string) => WorkTask[] | Error) {
    const client = createMockClient();
    const { snapshot, session, parent } = await workSession(client);
    const project = snapshot.projects.find((p) => p.id === session.projectId) as Project;
    const running = { ...session, status: "running" as const };
    const oldParent = { ...parent, archivedAt: "2026-12-01T00:00:00.000Z" };
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      af: undefined,
      sessions: [oldParent, running],
    } as Snapshot);
    const board = boards(client, read ?? (() => [open(), open({ id: "b" })]));
    const render = async (isAfProject = false) => {
      renderWithClient(
        <>
          <SnapshotLoader />
          <ArchiveProjectDialog
            isAfProject={isAfProject}
            project={project}
            sessions={[running]}
            open
            onOpenChange={() => {}}
          />
        </>,
        client,
        { withRouter: true },
      );
      await waitFor(() => expect(client.getSnapshot).toHaveBeenCalled());
      fireEvent.click(await screen.findByTestId(`archive-project-confirm-${project.id}`));
    };
    return { client, project, parent, board, render };
  }

  const asked = () =>
    screen.findByRole("alertdialog", { name: t("work.projectTitle", { count: 2 }) });

  it("reads the archived conversation's tasks and asks before removing", async () => {
    const { client, parent, board, render } = await setup();
    const remove = vi.spyOn(client, "archiveProject").mockResolvedValue(undefined);
    await render();
    const dialog = await asked();
    expect(board.mock.calls).toEqual([[parent.id]]);
    expect(within(dialog).getAllByRole("listitem")[0]?.textContent).toContain(
      t("work.fromArchivedChat"),
    );
    expect(buttons(dialog)).toEqual([t("work.cancel"), t("work.stopRemove"), t("work.keepRemove")]);
    expect(remove).not.toHaveBeenCalled();
  });

  it("removes without stopping when the tasks are left alone", async () => {
    const { client, project, render } = await setup();
    const remove = vi.spyOn(client, "archiveProject").mockResolvedValue(undefined);
    await render();
    fireEvent.click(within(await asked()).getByRole("button", { name: t("work.keepRemove") }));
    await waitFor(() => expect(remove.mock.calls).toEqual([[project.id]]));
  });

  it("stops every task and then removes", async () => {
    const { client, project, render } = await setup();
    const remove = vi.spyOn(client, "archiveProject").mockResolvedValue(undefined);
    const done = vi.spyOn(toast, "success");
    await render();
    fireEvent.click(within(await asked()).getByRole("button", { name: t("work.stopRemove") }));
    await waitFor(() => expect(remove.mock.calls).toEqual([[project.id, { workTasks: "stop" }]]));
    await waitFor(() =>
      expect(done).toHaveBeenCalledWith(t("work.projectRemoved"), {
        description: t("work.projectStopped", { count: 2 }),
      }),
    );
  });

  it("says what did not stop, retries, and can remove without stopping", async () => {
    const { client, project, render } = await setup();
    const remove = vi
      .spyOn(client, "afOp")
      .mockRejectedValueOnce(notStopped(1))
      .mockRejectedValueOnce(notStopped(1))
      .mockResolvedValue({ code: 0, stdout: "", stderr: "", timedOut: false });
    const legacy = vi.spyOn(client, "archiveProject");
    await render(true);
    fireEvent.click(within(await asked()).getByRole("button", { name: t("work.stopRemove") }));
    const dialog = await screen.findByRole("alertdialog", {
      name: t("work.projectLeftTitle", { count: 1 }),
    });
    expect(dialog.textContent).toContain(t("work.projectLeft"));
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.retryStop") }));
    await screen.findByText(t("work.stillNotStopped"));
    fireEvent.click(screen.getByRole("button", { name: t("work.keepRemove") }));
    await waitFor(() => expect(remove).toHaveBeenCalledTimes(3));
    expect(remove.mock.calls).toEqual([
      ["project-remove", { id: project.id, workTasks: "stop" }],
      ["project-remove", { id: project.id, workTasks: "stop" }],
      ["project-remove", { id: project.id }],
    ]);
    expect(legacy).not.toHaveBeenCalled();
  });

  it("says it could not read the tasks and does not block removal", async () => {
    const { client, project, render } = await setup(
      () => new ApiRequestError(500, "internal", "boom"),
    );
    const remove = vi.spyOn(client, "archiveProject").mockResolvedValue(undefined);
    await render();
    const dialog = await screen.findByRole("alertdialog", { name: t("work.unreadTitle") });
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.keepRemove") }));
    await waitFor(() => expect(remove.mock.calls).toEqual([[project.id]]));
  });

  it("removes at once when there is no open task", async () => {
    const { client, project, render } = await setup(
      () => new ApiRequestError(404, "work_tasks_not_found", "none"),
    );
    const remove = vi.spyOn(client, "archiveProject").mockResolvedValue(undefined);
    await render();
    await waitFor(() => expect(remove.mock.calls).toEqual([[project.id]]));
  });
});

it("calls a chat's tasks archived only when that chat is no longer open", () => {
  const pm = (id: string, archivedAt: string | null) =>
    ({ id, role: "pm", projectId: "p-1", archivedAt }) as Session;
  const taskSession = {
    id: "work",
    role: "worker",
    projectId: "p-1",
    purpose: WORK_TASK_PURPOSE,
    parentSessionId: "not-listed",
    archivedAt: null,
  } as Session;
  const sessions = [pm("now", null), pm("earlier", "2026-12-01T00:00:00.000Z"), taskSession];
  expect(projectWorkSources(sessions, "p-1", { includeArchived: true })).toEqual([
    { sessionId: "now", archived: false },
    { sessionId: "earlier", archived: true },
    { sessionId: "not-listed", archived: true },
  ]);
});

it.each([
  [{ code: "capability_unavailable", capability: "sessions.pm_work_tasks", reason: "disabled" }, 0],
  [{ code: "http_error" }, 1],
])("treats a turned-off feature as no task list, but not another 503: %o", async (error, asked) => {
  vi.stubGlobal(
    "fetch",
    vi.fn(
      async () =>
        new Response(JSON.stringify({ error: { message: "no", ...error } }), {
          status: 503,
          headers: { "content-type": "application/json" },
        }),
    ),
  );
  const client = createHttpClient("http://127.0.0.1:4999");
  const found = await findOpenWork(client.workTasks, [{ sessionId: "pm" }]);
  vi.unstubAllGlobals();
  expect(found?.unread ? 1 : 0).toBe(asked);
});

it("reads how many tasks did not stop from the server's refusal", async () => {
  vi.stubGlobal(
    "fetch",
    vi.fn(
      async () =>
        new Response(
          JSON.stringify({
            error: { code: WORK_TASKS_NOT_STOPPED_CODE, message: "not stopped" },
            openCount: 2,
          }),
          { status: 409, headers: { "content-type": "application/json" } },
        ),
    ),
  );
  const client = createHttpClient("http://127.0.0.1:4999");
  const refusal = await client.archiveProject("p-1", { workTasks: "stop" }).catch((e) => e);
  vi.unstubAllGlobals();
  expect(notStoppedCount(refusal)).toBe(2);
});

it("sends the choice in the body of the project removal", async () => {
  const fetched = vi.fn(
    async (_url: string, _init?: RequestInit) => new Response(null, { status: 204 }),
  );
  vi.stubGlobal("fetch", fetched);
  const client = createHttpClient("http://127.0.0.1:4999");
  await client.archiveProject("p-1", { workTasks: "stop" });
  await client.archiveProject("p-1");
  vi.unstubAllGlobals();
  const sent = fetched.mock.calls.map(([url, init]) => [init?.method, url, init?.body]);
  expect(sent).toEqual([
    ["DELETE", "http://127.0.0.1:4999/api/projects/p-1", '{"workTasks":"stop"}'],
    ["DELETE", "http://127.0.0.1:4999/api/projects/p-1", undefined],
  ]);
});

it("keeps showing what a task needs after its conversation was archived", async () => {
  const client = createMockClient();
  const { snapshot, session, parent } = await workSession(client);
  const item = {
    ...snapshot.inbox[0],
    id: "wreq-archived",
    requestId: "wreq-archived",
    kind: "question",
    title: "포스터를 골라 주세요",
    body: null,
    sessionId: session.id,
    projectId: session.projectId,
    itemId: null,
    pr: null,
    status: "open",
  } as unknown as InboxItem;
  vi.spyOn(client, "getSnapshot").mockResolvedValue({
    ...snapshot,
    inbox: [item],
    sessions: [session, { ...parent, archivedAt: new Date().toISOString() }],
  });
  renderWithClient(<InboxPage />, client, { withRouter: true });
  expect((await screen.findAllByText("포스터를 골라 주세요")).length).toBeGreaterThan(0);
});
