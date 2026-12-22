import {
  type InboxItem,
  type Project,
  type Session,
  type Snapshot,
  WORK_TASK_PURPOSE,
  WORK_TASKS_ACTIVE_CODE,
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
import { type MessageParams, translate } from "@/lib/i18n";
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

const active = (tasks: readonly unknown[]) =>
  new ApiRequestError(409, WORK_TASKS_ACTIVE_CODE, "open tasks", { conflictBody: { tasks } });

const unstarted = (id: string) =>
  task({ id, title: `남은 작업 ${id}`, status: "needs_review", reason: "start_unknown" });

async function workSession(client: CodeDenClient) {
  const snapshot = await client.getSnapshot();
  const base = snapshot.sessions.find((s) => s.role === "agent" && s.projectId) as Session;
  const parent = snapshot.sessions.find((s) => s.role === "pm") as Session;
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
  it("only offers to stop the task, and sends stop", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    const archive = vi
      .spyOn(client, "archiveSession")
      .mockRejectedValueOnce(active([task()]))
      .mockResolvedValue({
        session: { ...session, archivedAt: new Date().toISOString() },
        worktree: { status: "removed", message: null },
      });
    const done = vi.spyOn(toast, "success");
    renderWithClient(<ArchiveProbe session={session} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: "archive" }));
    const dialog = await screen.findByRole("alertdialog", { name: t("work.sessionTitle") });
    expect(
      within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual([t("work.cancel"), t("work.sessionStop")]);
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.sessionStop") }));
    await waitFor(() =>
      expect(archive).toHaveBeenLastCalledWith(session.id, { force: false, workTasks: "stop" }),
    );
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(done).toHaveBeenCalledWith(t("work.sessionArchived"), expect.anything());
  });

  it("can be archived from its own menu, though its role is not agent", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    const archive = vi.spyOn(client, "archiveSession").mockRejectedValueOnce(active([task()]));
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
    await screen.findByRole("alertdialog", { name: t("work.sessionTitle") });
    expect(archive).toHaveBeenCalledTimes(1);
  });

  it("offers only another try when the task could not be stopped", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    const archive = vi
      .spyOn(client, "archiveSession")
      .mockRejectedValueOnce(active([task()]))
      .mockRejectedValue(active([unstarted("a")]));
    renderWithClient(<ArchiveProbe session={session} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: "archive" }));
    fireEvent.click(await screen.findByRole("button", { name: t("work.sessionStop") }));
    const retry = await screen.findByRole("button", { name: t("work.retryStop") });
    expect(screen.getByText(t("work.sessionLeftStart"))).toBeTruthy();
    expect(screen.queryByText(t("work.stillNotStopped"))).toBeNull();
    expect(within(screen.getByRole("alertdialog")).getAllByRole("button")).toHaveLength(2);
    fireEvent.click(retry);
    await screen.findByText(t("work.stillNotStopped"));
    expect(archive).toHaveBeenCalledTimes(3);
    expect(archive).toHaveBeenLastCalledWith(session.id, { force: false, workTasks: "stop" });
  });

  it("keeps other refusals out of this dialog", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    vi.spyOn(client, "archiveSession").mockRejectedValue(
      new ApiRequestError(409, "turn_running", "still answering"),
    );
    const failed = vi.spyOn(toast, "error");
    renderWithClient(<ArchiveProbe session={session} />, client, { withRouter: true });
    fireEvent.click(await screen.findByRole("button", { name: "archive" }));
    await waitFor(() => expect(failed).toHaveBeenCalledWith("still answering"));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("asks the same from the sidebar row", async () => {
    const client = createMockClient();
    const { session } = await workSession(client);
    vi.spyOn(client, "archiveSession").mockRejectedValue(active([task()]));
    renderWithClient(
      <>
        <ChildTaskRow
          task={{
            kind: "session",
            id: session.id,
            sessionId: session.id,
            projectId: session.projectId as string,
            role: session.role,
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
    await screen.findByRole("alertdialog", { name: t("work.sessionTitle") });
    expect(screen.queryByTestId(`delete-task-dialog-${session.id}`)).toBeNull();
  });
});

describe("removing a project with open tasks", () => {
  async function setup() {
    const client = createMockClient();
    const { snapshot, session } = await workSession(client);
    const project = snapshot.projects.find((p) => p.id === session.projectId) as Project;
    const running = { ...session, status: "running" as const };
    vi.spyOn(client, "getSnapshot").mockResolvedValue({
      ...snapshot,
      af: undefined,
      sessions: [running],
    } as Snapshot);
    const render = (isAfProject = false) =>
      renderWithClient(
        <ArchiveProjectDialog
          isAfProject={isAfProject}
          project={project}
          sessions={[running]}
          open
          onOpenChange={() => {}}
        />,
        client,
        { withRouter: true },
      );
    return { client, project, render };
  }

  it("lists every open task and removes the project only after stopping them all", async () => {
    const { client, project, render } = await setup();
    const remove = vi
      .spyOn(client, "archiveProject")
      .mockRejectedValueOnce(
        active([task({ parentSessionId: "s-old", parentArchived: true }), task({ id: "b" })]),
      )
      .mockResolvedValue(undefined);
    const done = vi.spyOn(toast, "success");
    render();
    fireEvent.click(await screen.findByTestId(`archive-project-confirm-${project.id}`));
    const dialog = await screen.findByRole("alertdialog", {
      name: t("work.projectTitle", { count: 2 }),
    });
    expect(remove).toHaveBeenLastCalledWith(project.id);
    expect(within(dialog).getAllByRole("listitem")[0]?.textContent).toContain(
      t("work.fromArchivedChat"),
    );
    expect(within(dialog).getAllByRole("listitem")[1]?.textContent).not.toContain(
      t("work.fromArchivedChat"),
    );
    expect(
      within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual([t("work.cancel"), t("work.projectStop")]);
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.projectStop") }));
    await waitFor(() => expect(remove).toHaveBeenLastCalledWith(project.id, { workTasks: "stop" }));
    await waitFor(() =>
      expect(done).toHaveBeenCalledWith(t("work.projectRemoved"), {
        description: t("work.projectStopped", { count: 2 }),
      }),
    );
  });

  it("asks the same way for a project registered with AgentFlow", async () => {
    const { client, project, render } = await setup();
    const remove = vi
      .spyOn(client, "afOp")
      .mockRejectedValueOnce(active([task()]))
      .mockRejectedValueOnce(active([unstarted("a")]))
      .mockResolvedValue({ code: 0, stdout: "", stderr: "", timedOut: false });
    const legacy = vi.spyOn(client, "archiveProject");
    render(true);
    fireEvent.click(await screen.findByTestId(`archive-project-confirm-${project.id}`));
    fireEvent.click(await screen.findByRole("button", { name: t("work.projectStop") }));
    fireEvent.click(await screen.findByRole("button", { name: t("work.retryStop") }));
    await waitFor(() => expect(remove).toHaveBeenCalledTimes(3));
    expect(remove.mock.calls).toEqual([
      ["project-remove", { id: project.id }],
      ["project-remove", { id: project.id, workTasks: "stop" }],
      ["project-remove", { id: project.id, workTasks: "stop" }],
    ]);
    expect(legacy).not.toHaveBeenCalled();
  });

  it("keeps the project and says what is left when a task could not be stopped", async () => {
    const { client, project, render } = await setup();
    vi.spyOn(client, "archiveProject")
      .mockRejectedValueOnce(active([task(), task({ id: "b" }), task({ id: "c" })]))
      .mockRejectedValue(active([unstarted("a")]));
    render();
    fireEvent.click(await screen.findByTestId(`archive-project-confirm-${project.id}`));
    fireEvent.click(await screen.findByRole("button", { name: t("work.projectStop") }));
    const dialog = await screen.findByRole("alertdialog", {
      name: t("work.projectLeftTitle", { count: 1 }),
    });
    expect(dialog.textContent).toContain(t("work.projectHalted", { count: 2 }));
    expect(
      within(dialog)
        .getAllByRole("button")
        .map((b) => b.textContent),
    ).toEqual([t("work.cancel"), t("work.retryStop")]);
    fireEvent.click(within(dialog).getByRole("button", { name: t("work.retryStop") }));
    await screen.findByText(t("work.stillNotStopped"));
    expect(screen.getByRole("alertdialog").textContent).toContain(
      t("work.projectHalted", { count: 2 }),
    );
  });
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
