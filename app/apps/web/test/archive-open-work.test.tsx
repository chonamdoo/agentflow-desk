import type { Session, Snapshot, WorkTasksView } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { describe, expect, it, vi } from "vitest";
import { GeneralSettings } from "@/components/settings/sections-core";
import {
  ArchiveSessionDialog,
  workTaskStatusLabel,
} from "@/components/shell/sidebar/archive-open-work-list";
import { ArchiveProjectDialog } from "@/components/shell/sidebar/archive-project-dialog";
import { ProjectGroup } from "@/components/shell/sidebar/project-group";
import { sessionMenuEntries } from "@/components/shell/sidebar/session-menu";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ApiRequestError, ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { t } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import type { SessionActions } from "@/lib/session-actions";
import { useConnectionStore } from "@/stores/connection";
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

it("keeps every day step when the previous cleanup save has not returned", async () => {
  const client = createMockClient();
  await client.updateSettings({ worktrees: { cleanup: true, afterDays: 7 } });
  const first = Promise.withResolvers<void>();
  const save = client.updateSettings.bind(client);
  const writes = vi.spyOn(client, "updateSettings").mockImplementationOnce(async (patch) => {
    await first.promise;
    return save(patch);
  });
  renderWithClient(<GeneralSettings />, client, { withRouter: true });
  const field = await screen.findByRole("textbox", {
    name: t("settings.general.daysBeforeCleanup"),
  });
  await waitFor(() => expect((field as HTMLInputElement).value).toBe("7"));
  const plus = screen.getByRole("button", { name: t("settings.general.daysIncrease") });
  try {
    for (let i = 0; i < 5; i++) fireEvent.click(plus);
    await waitFor(() => expect(writes).toHaveBeenCalledTimes(1));
    expect((field as HTMLInputElement).value).toBe("12");
  } finally {
    first.resolve();
  }
  await waitFor(async () =>
    expect((await client.getSnapshot()).settings.worktrees.afterDays).toBe(12),
  );
  expect(writes).toHaveBeenCalledTimes(2);
  expect((field as HTMLInputElement).value).toBe("12");
});

it.each(["stay", "leave", "reconnect", "switch"])(
  "keeps the final cleanup period scoped to the original server on %s",
  async (action) => {
    const connection = useConnectionStore.getState();
    const client = createMockClient();
    await client.updateSettings({ worktrees: { cleanup: true, afterDays: 14 } });
    const stored = await client.getSnapshot();
    const first = Promise.withResolvers<void>();
    const save = client.updateSettings.bind(client);
    const writes = vi.spyOn(client, "updateSettings").mockImplementationOnce(async (patch) => {
      await first.promise;
      return save(patch);
    });
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "period-a",
      checkingDrafts: false,
      hostOriginExpired: false,
      disconnected: false,
    });
    const view = renderWithClient(<GeneralSettings />, client, { withRouter: true });
    try {
      act(() => {
        view.queryClient.setQueryData(snapshotKey, stored);
      });
      const field = await screen.findByRole<HTMLInputElement>("textbox", {
        name: t("settings.general.daysBeforeCleanup"),
      });
      await waitFor(() => expect(field.value).toBe("14"));
      fireEvent.change(field, { target: { value: "3" } });
      await waitFor(() => expect(writes).toHaveBeenCalledWith({ worktrees: { afterDays: 3 } }));
      fireEvent.change(field, { target: { value: "30" } });
      expect(field.value).toBe("30");
      if (action === "reconnect") act(() => useConnectionStore.setState({ checkingDrafts: true }));
      if (action !== "stay") view.unmount();
      if (action === "switch") useConnectionStore.setState({ hostInstanceId: "period-b" });
      first.resolve();
      await waitFor(() => expect(view.queryClient.isMutating()).toBe(0));
      if (action === "reconnect") {
        expect(writes).toHaveBeenCalledTimes(1);
        useConnectionStore.setState({ checkingDrafts: false });
      }
      const expected = action === "switch" ? 3 : 30;
      await waitFor(async () =>
        expect((await client.getSnapshot()).settings.worktrees.afterDays).toBe(expected),
      );
      expect(writes).toHaveBeenCalledTimes(action === "switch" ? 1 : 2);
    } finally {
      first.resolve();
      if (action === "stay") view.unmount();
      useConnectionStore.setState(connection);
    }
  },
);

it.each(["same", "switch", "switch-before-response"])(
  "scopes queued cleanup days and late responses to one server (%s)",
  async (transition) => {
    const before = useConnectionStore.getState();
    const scope = {
      origin: "http://127.0.0.1:4318",
      hostEnvironmentId: "env-a",
      accountScope: "acct-a",
      deviceId: "dev-a",
    };
    const switchHost = () =>
      useConnectionStore.setState({
        hostInstanceId: "host-b",
        draftScope: { ...scope, origin: "http://127.0.0.1:4319", hostEnvironmentId: "env-b" },
        checkingDrafts: false,
      });
    const client = createMockClient();
    await client.updateSettings({ worktrees: { cleanup: true, afterDays: 7 } });
    const first = Promise.withResolvers<void>();
    const save = client.updateSettings.bind(client);
    const writes = vi.spyOn(client, "updateSettings").mockImplementationOnce(async (patch) => {
      await first.promise;
      return save(patch);
    });
    useConnectionStore.setState({
      auth: "ok",
      hostInstanceId: "host-a",
      accountScope: "acct-a",
      draftScope: scope,
      checkingDrafts: false,
      hostOriginExpired: false,
      disconnected: false,
      connectionPeriod: 0,
    });
    const other = await client.getSnapshot();
    const view = renderWithClient(<GeneralSettings />, client, { withRouter: true });
    try {
      const field = await screen.findByRole<HTMLInputElement>("textbox", {
        name: t("settings.general.daysBeforeCleanup"),
      });
      await waitFor(() => expect(field.value).toBe("7"));
      const plus = screen.getByRole("button", { name: t("settings.general.daysIncrease") });
      for (let i = 0; i < 5; i++) fireEvent.click(plus);
      await waitFor(() => expect(writes).toHaveBeenCalledTimes(1));
      expect(field.value).toBe("12");
      act(() => {
        if (transition === "switch-before-response") {
          switchHost();
          view.queryClient.setQueryData(snapshotKey, {
            ...other,
            settings: {
              ...other.settings,
              worktrees: { ...other.settings.worktrees, afterDays: 24 },
            },
          });
        } else
          useConnectionStore.setState({
            draftScope: null,
            checkingDrafts: true,
            connectionPeriod: 1,
          });
      });
      first.resolve();
      await waitFor(() => expect(view.queryClient.isMutating()).toBe(0));
      const cached = transition === "switch-before-response" ? 24 : 8;
      expect(
        view.queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.worktrees.afterDays,
      ).toBe(cached);
      expect(writes).toHaveBeenCalledTimes(1);
      if (transition !== "switch-before-response") {
        expect(field.value).toBe("12");
        act(() => {
          if (transition === "same")
            useConnectionStore.setState({ draftScope: scope, checkingDrafts: false });
          else switchHost();
        });
      }
      const same = transition === "same";
      await waitFor(() => expect(field.value).toBe(same ? "12" : String(cached)));
      await waitFor(async () =>
        expect((await client.getSnapshot()).settings.worktrees.afterDays).toBe(same ? 12 : 8),
      );
      expect(writes).toHaveBeenCalledTimes(same ? 2 : 1);
      if (same) expect(writes).toHaveBeenLastCalledWith({ worktrees: { afterDays: 12 } });
    } finally {
      first.resolve();
      view.unmount();
      useConnectionStore.setState(before);
    }
  },
);

describe("archive and project removal with open work tasks (#2778)", () => {
  it("offers stop-and-archive, keep-and-archive, and cancel when archiving a session with open tasks and uses Korean labels", async () => {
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
        { id: "task-5", title: "Review draft", status: "needs_review", sessionId: "wt-5" },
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
    const row1 = await within(dialog).findByTestId("open-work-task-task-1");
    expect(row1.textContent).toContain("진행 중");
    expect(row1.textContent).not.toContain("running");
    const row5 = within(dialog).getByTestId("open-work-task-task-5");
    expect(row5.textContent).toContain("확인 필요");
    expect(row5.textContent).not.toContain("needs_review");
    expect(workTaskStatusLabel("waiting")).toBe("대기 중");
    expect(workTaskStatusLabel("weird_future")).toBe("상태 확인 필요");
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

  it("refetches and excludes paused tasks on session 409 work_tasks_not_stopped and retries with stop", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const pmSession: Session = {
      ...baseSession,
      id: "pm-retry-1",
      role: "pm",
      title: "PM retry chat",
      status: "idle",
      archivedAt: null,
    };
    const nextSnapshot = { ...snapshot, sessions: [pmSession] };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    client.getSessionWorkTasks = vi
      .fn()
      .mockResolvedValueOnce(
        makeWorkTasksView(pmSession.id, project.id, [
          { id: "task-a", title: "Already stops", status: "running", sessionId: "wt-a" },
          { id: "task-b", title: "Stuck task", status: "waiting", sessionId: "wt-b" },
        ]),
      )
      .mockResolvedValueOnce(
        makeWorkTasksView(pmSession.id, project.id, [
          { id: "task-a", title: "Already stops", status: "paused", sessionId: "wt-a" },
          { id: "task-b", title: "Stuck task", status: "waiting", sessionId: "wt-b" },
        ]),
      );
    const archiveSession = vi
      .fn()
      .mockRejectedValueOnce(
        new ApiRequestError(409, "work_tasks_not_stopped", "Some tasks could not be stopped", {
          conflictBody: { error: { code: "work_tasks_not_stopped" }, openCount: 1 },
        }),
      )
      .mockResolvedValueOnce({
        session: { ...pmSession, archivedAt: new Date().toISOString() },
        worktree: { status: "none" as const, message: null },
      });
    client.archiveSession = archiveSession;

    const rendered = renderWithClient(
      <ArchiveSessionDialog
        sessionId={pmSession.id}
        projectId={project.id}
        title={pmSession.title ?? pmSession.purpose}
        session={pmSession}
        open
        onOpenChange={() => undefined}
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const dialog = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
    await within(dialog).findByTestId("open-work-task-task-a");
    fireEvent.click(within(dialog).getByTestId("archive-stop-work-tasks-btn"));

    const retryBtn = await within(dialog).findByTestId("archive-retry-stop-btn");
    await waitFor(() => {
      expect(within(dialog).queryByTestId("open-work-task-task-a")).toBeNull();
    });
    expect(within(dialog).getByTestId("open-work-task-task-b")).toBeTruthy();

    fireEvent.click(retryBtn);
    await waitFor(() => {
      expect(archiveSession).toHaveBeenCalledTimes(2);
    });
    expect(archiveSession).toHaveBeenLastCalledWith(pmSession.id, {
      force: false,
      workTasks: "stop",
    });
  });

  it("queries parent work tasks for a work-task child session and filters to its own sessionId", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const childSession: Session = {
      ...baseSession,
      id: "wt-self",
      role: "agent",
      parentSessionId: "pm-parent-99",
      title: "Worker chat",
      status: "idle",
      archivedAt: null,
    };
    const nextSnapshot = { ...snapshot, sessions: [childSession] };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    const getSessionWorkTasks = vi.fn().mockResolvedValue(
      makeWorkTasksView("pm-parent-99", project.id, [
        { id: "task-self", title: "Own task", status: "running", sessionId: "wt-self" },
        { id: "task-other", title: "Sibling task", status: "running", sessionId: "wt-other" },
      ]),
    );
    client.getSessionWorkTasks = getSessionWorkTasks;

    const rendered = renderWithClient(
      <ArchiveSessionDialog
        sessionId={childSession.id}
        projectId={project.id}
        title={childSession.title ?? childSession.purpose}
        session={childSession}
        open
        onOpenChange={() => undefined}
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const dialog = await screen.findByTestId(`delete-task-dialog-${childSession.id}`);
    await within(dialog).findByTestId("open-work-task-task-self");
    expect(within(dialog).queryByTestId("open-work-task-task-other")).toBeNull();
    expect(getSessionWorkTasks).toHaveBeenCalledWith("pm-parent-99");
  });

  it("shows stop-all and cancel for project removal, merges archived PMs, refetches on 409, and retries with stop", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const archivedPm: Session = {
      ...baseSession,
      id: "pm-archived-old",
      role: "pm",
      title: "Old Archived PM",
      status: "idle",
      archivedAt: "2026-11-01T00:00:00.000Z",
    };
    const nextSnapshot = {
      ...snapshot,
      sessions: [],
    };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    client.listArchivedSessions = vi.fn().mockResolvedValue({
      sessions: [archivedPm],
      nextCursor: null,
    });
    client.getSessionWorkTasks = vi
      .fn()
      .mockResolvedValueOnce(
        makeWorkTasksView(archivedPm.id, project.id, [
          { id: "task-9", title: "Release prep", status: "needs_review", sessionId: "wt-9" },
          { id: "task-10", title: "Old draft", status: "running", sessionId: "wt-10" },
        ]),
      )
      .mockResolvedValueOnce(
        makeWorkTasksView(archivedPm.id, project.id, [
          { id: "task-9", title: "Release prep", status: "needs_review", sessionId: "wt-9" },
          { id: "task-10", title: "Old draft", status: "paused", sessionId: "wt-10" },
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
      <ArchiveProjectDialog project={project} sessions={[]} open onOpenChange={() => undefined} />,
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
    await waitFor(() => {
      expect(within(dialog).queryByTestId("open-work-task-task-10")).toBeNull();
    });
    expect(within(dialog).getByTestId("open-work-task-task-9")).toBeTruthy();
    expect(
      within(dialog).getByTestId("archive-project-open-work-list-error").textContent,
    ).toContain("1개");
    expect(archiveProject).toHaveBeenCalledWith(project.id, { workTasks: "stop" });

    fireEvent.click(within(dialog).getByTestId("archive-project-retry-stop-btn"));
    await waitFor(() => {
      expect(archiveProject).toHaveBeenCalledTimes(2);
    });
    expect(archiveProject).toHaveBeenLastCalledWith(project.id, { workTasks: "stop" });
  });

  it("passes workTasks stop to afOp project-remove for af projects and ignores non-work_tasks 409 conflicts", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const pmSession: Session = {
      ...baseSession,
      id: "pm-af-1",
      role: "pm",
      title: "AF PM",
      status: "idle",
      archivedAt: null,
    };
    const nextSnapshot = { ...snapshot, sessions: [pmSession] };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    client.getSessionWorkTasks = vi
      .fn()
      .mockResolvedValue(
        makeWorkTasksView(pmSession.id, project.id, [
          { id: "task-af", title: "AF task", status: "running", sessionId: "wt-af" },
        ]),
      );
    const afOp = vi
      .fn()
      .mockRejectedValueOnce(new ApiRequestError(409, "turn_running", "Busy"))
      .mockResolvedValueOnce({ code: 0, stdout: "", stderr: "", timedOut: false });
    client.afOp = afOp;

    const rendered = renderWithClient(
      <ArchiveProjectDialog
        project={project}
        sessions={[pmSession]}
        isAfProject
        open
        onOpenChange={() => undefined}
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const dialog = await screen.findByTestId(`archive-project-dialog-${project.id}`);
    const stopAllBtn = await within(dialog).findByTestId("archive-project-stop-work-tasks-btn");
    fireEvent.click(stopAllBtn);
    await waitFor(() => {
      expect(afOp).toHaveBeenCalledWith("project-remove", { id: project.id, workTasks: "stop" });
    });
    expect(within(dialog).queryByTestId("archive-project-retry-stop-btn")).toBeNull();

    fireEvent.click(stopAllBtn);
    await waitFor(() => {
      expect(afOp).toHaveBeenCalledTimes(2);
    });
    expect(afOp).toHaveBeenLastCalledWith("project-remove", { id: project.id, workTasks: "stop" });
  });

  it("disables confirm while checking open work and shows error instead of empty list on failure", async () => {
    const { client, snapshot, project, baseSession } = await createWorkTasksClient();
    const pmSession: Session = {
      ...baseSession,
      id: "pm-err-1",
      role: "pm",
      title: "PM err",
      status: "idle",
      archivedAt: null,
    };
    const nextSnapshot = { ...snapshot, sessions: [pmSession] };
    client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
    const deferred = Promise.withResolvers<WorkTasksView | null>();
    client.getSessionWorkTasks = vi.fn(() => deferred.promise);

    const rendered = renderWithClient(
      <ArchiveProjectDialog
        project={project}
        sessions={[pmSession]}
        open
        onOpenChange={() => undefined}
      />,
      client,
      { withRouter: true },
    );
    rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

    const dialog = await screen.findByTestId(`archive-project-dialog-${project.id}`);
    const confirmBtn = within(dialog).getByTestId(
      `archive-project-confirm-${project.id}`,
    ) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(true);

    await waitFor(() => {
      expect(client.getSessionWorkTasks).toHaveBeenCalledWith(pmSession.id);
    });
    deferred.reject(new Error("boom"));
    const checkErr = await within(dialog).findByTestId(
      "archive-project-open-work-list-check-error",
    );
    expect(checkErr.textContent).toContain("남은 작업을 확인하지 못했어요");
    expect(confirmBtn.disabled).toBe(true);
  });

  it("routes session context menu archive entry through onRequestArchive callback", () => {
    const archive = vi.fn();
    const onRequestArchive = vi.fn();
    const actions: SessionActions = {
      open: vi.fn(),
      copyLink: vi.fn(async () => undefined),
      copyMarkdown: vi.fn(),
      downloadMarkdown: vi.fn(),
      copyJson: vi.fn(),
      downloadJson: vi.fn(),
      rename: vi.fn(),
      canStop: false,
      stop: vi.fn(),
      archived: false,
      pinned: false,
      canPin: true,
      pinPending: false,
      togglePin: vi.fn(),
      archive,
      unarchiveBlockedReason: null,
      unarchivePending: false,
      unarchive: vi.fn(),
      canDelete: false,
      deleteBlocked: null,
      deleting: false,
      deleteSession: vi.fn(async () => null),
      reviewWorktreeRemoval: vi.fn(),
      canFork: false,
      forkBlocked: null,
      fork: vi.fn(),
      canHandoff: false,
      handoffBlocked: null,
      handoff: vi.fn(),
      canReview: false,
      reviewBlocked: null,
      review: vi.fn(),
      canMakeAutomation: false,
      makeAutomation: vi.fn(),
    };
    const entries = sessionMenuEntries(actions, vi.fn(), undefined, onRequestArchive);
    const archiveEntry = entries.find((entry) => entry !== "separator" && entry.label === "보관");
    const fallbackEntry = entries.find(
      (entry) => entry !== "separator" && entry.label === "Archive",
    );
    const chosen = archiveEntry ?? fallbackEntry;
    expect(chosen && chosen !== "separator").toBe(true);
    if (chosen && chosen !== "separator") chosen.onSelect();
    expect(onRequestArchive).toHaveBeenCalledTimes(1);
    expect(archive).not.toHaveBeenCalled();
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

  it("announces kept_changes with unpushed container work via announceArchive warning toast", async () => {
    const warnSpy = vi.spyOn(toast, "warning");
    try {
      const { client, snapshot, project, baseSession } = await createWorkTasksClient();
      const pmSession: Session = {
        ...baseSession,
        id: "pm-kept-unpushed",
        role: "pm",
        title: "Unpushed PM",
        status: "idle",
        archivedAt: null,
      };
      const nextSnapshot = { ...snapshot, sessions: [pmSession] };
      client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
      client.getSessionWorkTasks = vi
        .fn()
        .mockResolvedValue(makeWorkTasksView(pmSession.id, project.id, []));
      const archiveSession = vi
        .fn()
        .mockResolvedValueOnce({
          session: { ...pmSession, archivedAt: new Date().toISOString() },
          worktree: {
            status: "kept_changes" as const,
            message: "Unpushed commits remain",
            unpushed: {
              current: "feat/demo",
              uncommitted: 1,
              branches: [{ name: "feat/demo", commits: 2 }],
              stashes: 0,
            },
          },
        })
        .mockResolvedValueOnce({
          session: { ...pmSession, archivedAt: new Date().toISOString() },
          worktree: { status: "removed" as const, message: null },
        });
      client.archiveSession = archiveSession;

      const rendered = renderWithClient(
        <ArchiveSessionDialog
          sessionId={pmSession.id}
          projectId={project.id}
          title={pmSession.title ?? pmSession.purpose}
          session={pmSession}
          open
          onOpenChange={() => undefined}
        />,
        client,
        { withRouter: true },
      );
      rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

      const dialog = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
      const confirmBtn = within(dialog).getByTestId("confirm-task-delete-btn") as HTMLButtonElement;
      await waitFor(() => {
        expect(confirmBtn.disabled).toBe(false);
      });
      fireEvent.click(confirmBtn);

      await waitFor(() => {
        expect(warnSpy).toHaveBeenCalledWith(
          "Session archived. Its container was kept: it holds work that isn't pushed.",
          expect.objectContaining({
            action: expect.objectContaining({ label: "Push the branch first" }),
            cancel: expect.objectContaining({ label: "Delete anyway" }),
          }),
        );
      });
      const options = warnSpy.mock.calls.at(-1)?.[1] as { cancel?: { onClick?: () => void } };
      options.cancel?.onClick?.();
      await waitFor(() => {
        expect(archiveSession).toHaveBeenCalledWith(pmSession.id, { force: true });
      });
    } finally {
      warnSpy.mockRestore();
    }
  });

  it("announces failed worktree removal via announceArchive warning toast and retries with workTasks", async () => {
    const warnSpy = vi.spyOn(toast, "warning");
    try {
      const { client, snapshot, project, baseSession } = await createWorkTasksClient();
      const pmSession: Session = {
        ...baseSession,
        id: "pm-worktree-failed",
        role: "pm",
        title: "Failed worktree PM",
        status: "idle",
        archivedAt: null,
      };
      const nextSnapshot = { ...snapshot, sessions: [pmSession] };
      client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
      client.getSessionWorkTasks = vi
        .fn()
        .mockResolvedValue(
          makeWorkTasksView(pmSession.id, project.id, [
            { id: "task-f", title: "Active task", status: "running", sessionId: "wt-f" },
          ]),
        );
      const archiveSession = vi
        .fn()
        .mockResolvedValueOnce({
          session: { ...pmSession, archivedAt: new Date().toISOString() },
          worktree: {
            status: "failed" as const,
            message: "Permission denied",
          },
        })
        .mockResolvedValueOnce({
          session: { ...pmSession, archivedAt: new Date().toISOString() },
          worktree: { status: "removed" as const, message: null },
        });
      client.archiveSession = archiveSession;

      const rendered = renderWithClient(
        <ArchiveSessionDialog
          sessionId={pmSession.id}
          projectId={project.id}
          title={pmSession.title ?? pmSession.purpose}
          session={pmSession}
          open
          onOpenChange={() => undefined}
        />,
        client,
        { withRouter: true },
      );
      rendered.queryClient.setQueryData(snapshotKey, nextSnapshot);

      const dialog = await screen.findByTestId(`delete-task-dialog-${pmSession.id}`);
      fireEvent.click(await within(dialog).findByTestId("archive-stop-work-tasks-btn"));

      await waitFor(() => {
        expect(warnSpy).toHaveBeenCalledWith(
          "Session archived, but its worktree couldn't be removed yet",
          expect.objectContaining({
            description: "Permission denied",
            action: expect.objectContaining({ label: "Try again" }),
          }),
        );
      });
      const options = warnSpy.mock.calls.at(-1)?.[1] as { action?: { onClick?: () => void } };
      options.action?.onClick?.();
      await waitFor(() => {
        expect(archiveSession).toHaveBeenLastCalledWith(pmSession.id, {
          force: false,
          workTasks: "stop",
        });
      });
    } finally {
      warnSpy.mockRestore();
    }
  });

  it("shows archiveChatDone with openArchive action when worktree status is none, and omits it for null projectId", async () => {
    const successSpy = vi.spyOn(toast, "success");
    try {
      const { client, snapshot, project, baseSession } = await createWorkTasksClient();
      const projSession: Session = {
        ...baseSession,
        id: "proj-archive-toast",
        role: "agent",
        title: "Project chat",
        status: "idle",
        archivedAt: null,
      };
      const everydaySession: Session = {
        ...baseSession,
        id: "everyday-archive-null-proj",
        projectId: null,
        role: "agent",
        title: "Everyday chat",
        status: "idle",
        archivedAt: null,
      };
      const nextSnapshot = { ...snapshot, sessions: [projSession, everydaySession] };
      client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
      client.getSessionWorkTasks = vi.fn().mockResolvedValue(null);
      client.archiveSession = vi.fn(async (id: string) => ({
        session: {
          ...(id === projSession.id ? projSession : everydaySession),
          archivedAt: new Date().toISOString(),
        },
        worktree: { status: "none" as const, message: null },
      }));

      const first = renderWithClient(
        <ArchiveSessionDialog
          sessionId={projSession.id}
          projectId={project.id}
          title={projSession.title ?? projSession.purpose}
          session={projSession}
          open
          onOpenChange={() => undefined}
        />,
        client,
        { withRouter: true },
      );
      first.queryClient.setQueryData(snapshotKey, nextSnapshot);
      const firstConfirmBtn = (await screen.findByTestId(
        "confirm-task-delete-btn",
      )) as HTMLButtonElement;
      await waitFor(() => {
        expect(firstConfirmBtn.disabled).toBe(false);
      });
      fireEvent.click(firstConfirmBtn);
      await waitFor(() => {
        expect(successSpy).toHaveBeenCalledWith(
          expect.stringMatching(/대화를 보관했어요|Chat archived/),
          expect.objectContaining({
            action: expect.objectContaining({
              label: expect.stringMatching(/보관함 열기|Open the archive/),
            }),
            cancel: expect.objectContaining({
              label: "Undo",
            }),
          }),
        );
      });
      first.unmount();
      successSpy.mockClear();

      const removedClient = await createWorkTasksClient();
      const removedSession: Session = {
        ...removedClient.baseSession,
        id: "proj-archive-removed-toast",
        role: "agent",
        title: "Removed worktree chat",
        status: "idle",
        archivedAt: null,
      };
      const removedSnapshot = { ...removedClient.snapshot, sessions: [removedSession] };
      removedClient.client.getSnapshot = vi.fn().mockResolvedValue(removedSnapshot);
      removedClient.client.getSessionWorkTasks = vi.fn().mockResolvedValue(null);
      removedClient.client.archiveSession = vi.fn(async () => ({
        session: { ...removedSession, archivedAt: new Date().toISOString() },
        worktree: { status: "removed" as const, message: "Clean tree removed" },
      }));
      const removedView = renderWithClient(
        <ArchiveSessionDialog
          sessionId={removedSession.id}
          projectId={removedClient.project.id}
          title={removedSession.title ?? removedSession.purpose}
          session={removedSession}
          open
          onOpenChange={() => undefined}
        />,
        removedClient.client,
        { withRouter: true },
      );
      removedView.queryClient.setQueryData(snapshotKey, removedSnapshot);
      const removedConfirmBtn = (await screen.findByTestId(
        "confirm-task-delete-btn",
      )) as HTMLButtonElement;
      await waitFor(() => {
        expect(removedConfirmBtn.disabled).toBe(false);
      });
      fireEvent.click(removedConfirmBtn);
      await waitFor(() => {
        expect(successSpy).toHaveBeenCalledWith(
          expect.stringMatching(/대화를 보관했어요|Chat archived/),
          expect.objectContaining({
            description: "Session archived and its worktree removed · Clean tree removed",
            action: expect.objectContaining({
              label: expect.stringMatching(/보관함 열기|Open the archive/),
            }),
            cancel: expect.objectContaining({
              label: "Undo",
            }),
          }),
        );
      });
      removedView.unmount();
      successSpy.mockClear();

      const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
      queryClient.setQueryData(snapshotKey, nextSnapshot);
      const router = createRouter({
        routeTree: createRootRoute({
          component: () => (
            <ArchiveSessionDialog
              sessionId={everydaySession.id}
              projectId={null}
              title={everydaySession.title ?? everydaySession.purpose}
              session={everydaySession}
              active
              open
              onOpenChange={() => undefined}
            />
          ),
        }),
        history: createMemoryHistory({
          initialEntries: [`/sessions/${everydaySession.id}`],
        }),
      });
      const second = render(
        <ClientProvider client={client}>
          <QueryClientProvider client={queryClient}>
            <TooltipProvider>
              <RouterProvider router={router} />
            </TooltipProvider>
          </QueryClientProvider>
        </ClientProvider>,
      );
      const secondConfirmBtn = (await screen.findByTestId(
        "confirm-task-delete-btn",
      )) as HTMLButtonElement;
      await waitFor(() => {
        expect(secondConfirmBtn.disabled).toBe(false);
      });
      fireEvent.click(secondConfirmBtn);
      await waitFor(() => {
        expect(successSpy).toHaveBeenCalledWith(
          expect.stringMatching(/대화를 보관했어요|Chat archived/),
          expect.objectContaining({
            action: expect.objectContaining({
              label: "Undo",
            }),
          }),
        );
      });
      await waitFor(() => {
        expect(router.state.location.pathname).toBe("/");
      });
      second.unmount();
    } finally {
      successSpy.mockRestore();
    }
  });

  it("recovers already-archived dialog request on disconnect without resending and distinguishes server switch", async () => {
    const prevConnection = useConnectionStore.getState();
    const warnSpy = vi.spyOn(toast, "warning");
    const errorSpy = vi.spyOn(toast, "error");
    const successSpy = vi.spyOn(toast, "success");
    try {
      useConnectionStore.setState({
        auth: "ok",
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        hostOriginExpired: false,
        disconnected: false,
      });
      const { client, snapshot, project, baseSession } = await createWorkTasksClient();
      const targetSession: Session = {
        ...baseSession,
        id: "dialog-disconnect-recover",
        role: "agent",
        title: "Recover dialog chat",
        status: "idle",
        archivedAt: null,
        worktreePath: "/tmp/wt/dialog-recover",
        worktreeRemovedAt: null,
      };
      const archivedSession: Session = {
        ...targetSession,
        archivedAt: "2026-12-31T01:10:00.000Z",
      };
      const nextSnapshot = { ...snapshot, sessions: [targetSession] };
      client.getSnapshot = vi.fn().mockResolvedValue(nextSnapshot);
      client.getSessionWorkTasks = vi.fn().mockResolvedValue(null);
      client.getSessions = vi.fn().mockResolvedValue([archivedSession]);
      const archiveSession = vi
        .fn()
        .mockRejectedValueOnce(new ApiRequestError(0, "network", "Can't reach the Nara server"));
      client.archiveSession = archiveSession;

      const onOpenChange = vi.fn();
      const view = renderWithClient(
        <ArchiveSessionDialog
          sessionId={targetSession.id}
          projectId={project.id}
          title={targetSession.title ?? targetSession.purpose}
          session={targetSession}
          open
          onOpenChange={onOpenChange}
        />,
        client,
        { withRouter: true },
      );
      view.queryClient.setQueryData(snapshotKey, nextSnapshot);
      const confirmBtn = (await screen.findByTestId(
        "confirm-task-delete-btn",
      )) as HTMLButtonElement;
      await waitFor(() => expect(confirmBtn.disabled).toBe(false));
      fireEvent.click(confirmBtn);

      await waitFor(() => {
        expect(warnSpy).toHaveBeenCalledWith(
          expect.stringMatching(
            /작업 폴더 정리 결과를 확인하지 못했어요|cleanup result could not be confirmed/,
          ),
          expect.objectContaining({
            action: expect.objectContaining({ label: "Undo" }),
          }),
        );
      });
      expect(archiveSession).toHaveBeenCalledTimes(1);
      expect(errorSpy).not.toHaveBeenCalled();
      expect(onOpenChange).toHaveBeenCalledWith(false);
      view.unmount();

      warnSpy.mockClear();
      errorSpy.mockClear();
      successSpy.mockClear();
      const switchArchive = vi.fn().mockImplementationOnce(async () => {
        useConnectionStore.setState({ hostInstanceId: "host-b" });
        throw new ApiRequestError(0, "network", "Can't reach the Nara server");
      });
      const switchGetSessions = vi.fn();
      client.archiveSession = switchArchive;
      client.getSessions = switchGetSessions;
      const switchOpenChange = vi.fn();
      const view2 = renderWithClient(
        <ArchiveSessionDialog
          sessionId={targetSession.id}
          projectId={project.id}
          title={targetSession.title ?? targetSession.purpose}
          session={targetSession}
          open
          onOpenChange={switchOpenChange}
        />,
        client,
        { withRouter: true },
      );
      view2.queryClient.setQueryData(snapshotKey, nextSnapshot);
      const confirmBtn2 = (await screen.findByTestId(
        "confirm-task-delete-btn",
      )) as HTMLButtonElement;
      await waitFor(() => expect(confirmBtn2.disabled).toBe(false));
      fireEvent.click(confirmBtn2);

      await waitFor(() => {
        expect(warnSpy).toHaveBeenCalledWith(
          expect.stringMatching(/연결된 서버가 바뀌어|connected server changed/),
        );
      });
      expect(switchArchive).toHaveBeenCalledTimes(1);
      expect(switchGetSessions).not.toHaveBeenCalled();
      expect(errorSpy).not.toHaveBeenCalled();
      expect(successSpy).not.toHaveBeenCalled();
      view2.unmount();
    } finally {
      warnSpy.mockRestore();
      errorSpy.mockRestore();
      successSpy.mockRestore();
      useConnectionStore.setState({
        auth: prevConnection.auth,
        hostInstanceId: prevConnection.hostInstanceId,
        accountScope: prevConnection.accountScope,
        hostOriginExpired: prevConnection.hostOriginExpired,
        disconnected: prevConnection.disconnected,
      });
    }
  });
});
