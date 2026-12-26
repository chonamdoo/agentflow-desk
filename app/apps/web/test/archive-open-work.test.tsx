import type { Session, WorkTasksView } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ArchiveProjectDialog } from "@/components/shell/sidebar/archive-project-dialog";
import { ProjectGroup } from "@/components/shell/sidebar/project-group";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { renderWithClient } from "./utils";

function makeWorkTasksView(
  sessionId: string,
  projectId: string,
  tasks: WorkTasksView["tasks"],
): WorkTasksView {
  return {
    schema: "desk-work-tasks/1",
    sessionId,
    projectId,
    revision: "0123456789abcdef",
    tasks,
  };
}

async function createWorkTasksClient() {
  const client = createMockClient();
  const base = await client.getSnapshot();
  const project = base.projects[0];
  const baseSession = base.sessions.find((s) => s.projectId === project?.id && s.role === "agent");
  if (!project || !baseSession) {
    throw new Error("Expected seeded project and agent session");
  }
  const snapshot = {
    ...base,
    capabilities: {
      schema: 1 as const,
      items: {
        ...base.capabilities?.items,
        "sessions.pm_work_tasks": { state: "available" as const },
      },
    },
  };
  return { client, snapshot, project, baseSession };
}

describe("archive and project removal with open work tasks (#2778)", () => {
  it("offers stop-and-archive, keep-and-archive, and cancel when archiving a session with open tasks", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const pmSession: Session = {
      ...baseSession,
      id: "pm-open-1",
      role: "pm",
      title: "PM chat",
      status: "idle",
      archivedAt: null,
    };
    const nextSnapshot = {
      ...snapshot,
      sessions: [...snapshot.sessions, pmSession],
    };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    client.getSessionWorkTasks = vi.fn().mockResolvedValue(
      makeWorkTasksView(pmSession.id, project.id, [
        { id: "task-1", title: "Poster draft", status: "running", sessionId: "wt-1" },
        { id: "task-2", title: "Done draft", status: "done", sessionId: "wt-2" },
        { id: "task-3", title: "Unstarted draft", status: "not_started", sessionId: null },
        {
          id: "task-4",
          title: "Cancelled draft",
          status: "failed",
          reason: "cancelled",
          sessionId: null,
        },
      ]),
    );
    const archiveSession = vi.fn(async () => ({
      session: { ...pmSession, archivedAt: new Date().toISOString() },
      worktree: { status: "none" as const, message: null },
    }));
    client.archiveSession = archiveSession;

    const rendered = renderWithClient(
      <ProjectGroup
        project={project}
        sessions={[pmSession]}
        position={{ index: 0, count: 1 }}
        forceExpand
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const deleteBtn = await screen.findByTestId(`sidebar-project-task-delete-${pmSession.id}`);
    fireEvent.click(deleteBtn);

    const dialog = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
    await within(dialog).findByTestId("open-work-task-task-1");
    expect(within(dialog).queryByTestId("open-work-task-task-2")).toBeNull();
    expect(within(dialog).queryByTestId("open-work-task-task-3")).toBeNull();
    expect(within(dialog).queryByTestId("open-work-task-task-4")).toBeNull();

    const stopBtn = within(dialog).getByTestId("archive-stop-work-tasks-btn");
    const keepBtn = within(dialog).getByTestId("archive-keep-work-tasks-btn");
    expect(stopBtn.textContent).toContain("작업을 멈추고 보관하기");
    expect(keepBtn.textContent).toContain("작업은 두고 보관하기");
    expect(dialog.querySelector('[data-slot="alert-dialog-cancel"]')).toBeTruthy();

    fireEvent.click(keepBtn);
    await waitFor(() => {
      expect(archiveSession).toHaveBeenCalledWith(pmSession.id, { force: false });
    });

    fireEvent.click(deleteBtn);
    const dialog2 = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
    fireEvent.click(await within(dialog2).findByTestId("archive-stop-work-tasks-btn"));
    await waitFor(() => {
      expect(archiveSession).toHaveBeenCalledWith(pmSession.id, {
        force: false,
        workTasks: "stop",
      });
    });
  });

  it("shows stop-all and cancel for project removal, labels archived parents, and retries on 409 work_tasks_not_stopped", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const archivedPm: Session = {
      ...baseSession,
      id: "pm-archived-1",
      role: "pm",
      title: "Archived PM",
      status: "idle",
      archivedAt: "2026-12-20T00:00:00.000Z",
    };
    const nextSnapshot = {
      ...snapshot,
      sessions: [archivedPm],
    };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    client.getSessionWorkTasks = vi
      .fn()
      .mockResolvedValue(
        makeWorkTasksView(archivedPm.id, project.id, [
          { id: "task-9", title: "Release prep", status: "needs_review", sessionId: "wt-9" },
        ]),
      );
    const archiveProject = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiRequestError(409, "work_tasks_not_stopped", "Some tasks could not be stopped", {
          conflictBody: { error: { code: "work_tasks_not_stopped" }, openCount: 1 },
        }),
      )
      .mockResolvedValueOnce(undefined);
    client.archiveProject = archiveProject;

    const rendered = renderWithClient(
      <ArchiveProjectDialog
        project={project}
        sessions={[]}
        open
        onOpenChange={() => undefined}
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const dialog = await screen.findByTestId(`archive-project-dialog-${project.id}`);
    await within(dialog).findByTestId("open-work-task-task-9");
    expect(within(dialog).getByTestId("open-work-task-parent-archived-task-9").textContent).toBe(
      "보관한 대화의 작업",
    );
    expect(within(dialog).queryByTestId("archive-keep-work-tasks-btn")).toBeNull();
    const stopAllBtn = within(dialog).getByTestId("archive-project-stop-work-tasks-btn");
    expect(stopAllBtn.textContent).toBe("모두 멈추고 프로젝트 제거하기");

    fireEvent.click(stopAllBtn);
    await within(dialog).findByTestId("archive-project-retry-stop-btn");
    expect(
      within(dialog).getByTestId("archive-project-open-work-list-error").textContent,
    ).toContain("1개");
    expect(archiveProject).toHaveBeenCalledWith(project.id, { workTasks: "stop" });

    fireEvent.click(within(dialog).getByTestId("archive-project-retry-stop-btn"));
    await waitFor(() => {
      expect(archiveProject).toHaveBeenCalledTimes(2);
    });
  });

  it("does not mix turn_running or request_open 409 errors into work_tasks_not_stopped retry state", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const pmSession: Session = {
      ...baseSession,
      id: "pm-other-409",
      role: "pm",
      title: "Other 409 PM",
      status: "idle",
      archivedAt: null,
    };
    const nextSnapshot = { ...snapshot, sessions: [pmSession] };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    client.getSessionWorkTasks = vi
      .fn()
      .mockResolvedValue(
        makeWorkTasksView(pmSession.id, project.id, [
          { id: "task-x", title: "Active item", status: "running", sessionId: "wt-x" },
        ]),
      );
    client.archiveSession = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(409, "turn_running", "A turn is running"))
      .mockRejectedValueOnce(new ApiRequestError(409, "request_open", "A request is open"));

    const rendered = renderWithClient(
      <ProjectGroup
        project={project}
        sessions={[pmSession]}
        position={{ index: 0, count: 1 }}
        forceExpand
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const deleteBtn = await screen.findByTestId(`sidebar-project-task-delete-${pmSession.id}`);
    fireEvent.click(deleteBtn);
    const dialog = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
    fireEvent.click(await within(dialog).findByTestId("archive-stop-work-tasks-btn"));

    await waitFor(() => {
      expect(screen.queryByTestId("archive-retry-stop-btn")).toBeNull();
    });

    fireEvent.click(deleteBtn);
    const dialog2 = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
    fireEvent.click(await within(dialog2).findByTestId("archive-stop-work-tasks-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("archive-retry-stop-btn")).toBeNull();
    });
  });
});
