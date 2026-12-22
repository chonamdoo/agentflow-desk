import {
  isWorkTaskSession,
  type Session,
  type SessionSnapshot,
  type Snapshot,
  type WorkTaskBoard,
} from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionsList } from "@/components/project/lists";
import { ThreadView } from "@/components/thread/thread-view";
import { WorkPanel } from "@/components/work/work-panel";
import { WorkRequests } from "@/components/work/work-request";
import { WorkSessionHeader } from "@/components/work/work-session";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { type MessageParams, translate } from "@/lib/i18n";
import { useWorkBoard } from "@/lib/work-tasks";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const t = (key: Parameters<typeof translate>[1], params?: MessageParams) =>
  translate("ko", key, params);

const archivedAt = "2026-12-23T08:00:00.000Z";

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => {
  act(() =>
    useTranscriptsStore.setState({ byId: {}, lruOrder: [], activeSessionId: null, pinnedIds: {} }),
  );
  vi.restoreAllMocks();
});

async function archive(client: CodeDenClient, pick: (session: Session) => boolean) {
  const snapshot = await client.getSnapshot();
  const found = snapshot.sessions.find(pick);
  if (!found) throw new Error("expected a session");
  const session: Session = { ...found, status: "idle", archivedAt };
  const sessions = snapshot.sessions.map((entry) => (entry.id === session.id ? session : entry));
  const loaded = await client.getSessionSnapshot(session.id);
  vi.spyOn(client, "getSnapshot").mockResolvedValue({ ...snapshot, sessions } as Snapshot);
  vi.spyOn(client, "getSessionSnapshot").mockResolvedValue({
    ...loaded,
    session,
  } as SessionSnapshot);
  return session;
}

async function splitClient() {
  const client = createMockClient();
  const pm = (await client.getSnapshot()).sessions.find((s) => s.role === "pm" && s.projectId);
  if (!pm?.projectId) throw new Error("expected a PM conversation");
  await client.orchestration.send(
    "pm",
    pm.projectId,
    { text: `${translate("en", "work.splitRequest")}\n\nposter` },
    "queue",
  );
  const [batch] = (await client.orchestration.listBatches(pm.projectId)).batches;
  if (!batch) throw new Error("expected a plan");
  await client.orchestration.decideBatch(pm.projectId, batch.batchId, batch.planSha, "approve");
  return { client, pmId: pm.id };
}

function ArchivedPanel({ session }: { session: Session }) {
  const work = useWorkBoard(session);
  return (
    <>
      <span data-testid="owner">{work.ownerId ?? "none"}</span>
      <WorkRequests session={session} />
      <WorkPanel work={work} sessionId={session.id} />
    </>
  );
}

describe("reading an archived conversation", () => {
  it("replaces the composer and brings the chat back when asked", async () => {
    const client = createMockClient();
    const session = await archive(client, (s) => s.role === "agent" && Boolean(s.projectId));
    const unarchive = vi.spyOn(client, "unarchiveSession").mockResolvedValue(undefined as never);
    const done = vi.spyOn(toast, "success");
    renderWithClient(<ThreadView sessionId={session.id} />, client, { withRouter: true });
    const notice = await screen.findByTestId("archived-notice");
    expect(notice.textContent).toContain(t("thread.archivedReadonly"));
    expect(screen.queryByRole("combobox")).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("thread.unarchive") }));
    await waitFor(() => expect(unarchive).toHaveBeenCalledWith(session.id));
    await waitFor(() =>
      expect(done).toHaveBeenCalledWith(
        t("thread.restored", { title: session.title ?? session.purpose }),
        { description: t("thread.restoredList") },
      ),
    );
  });

  it("points an archived PM chat at the current one instead of restoring it", async () => {
    const client = createMockClient();
    const session = await archive(client, (s) => s.role === "pm" && Boolean(s.projectId));
    renderWithClient(<ThreadView sessionId={session.id} />, client, { withRouter: true });
    const notice = await screen.findByTestId("archived-notice");
    expect(notice.textContent).toContain(t("thread.archivedRole"));
    expect(screen.getByRole("link", { name: t("thread.openCurrentPm") }).getAttribute("href")).toBe(
      `/projects/${session.projectId}/pm`,
    );
    expect(screen.queryByRole("button", { name: t("thread.unarchive") })).toBeNull();
    expect(screen.queryByRole("combobox")).toBeNull();
  });
});

describe("work left running by an archived PM chat", () => {
  it("keeps the list and its controls", async () => {
    const { client, pmId } = await splitClient();
    const session = await archive(client, (s) => s.id === pmId);
    renderWithClient(<ArchivedPanel session={session} />, client, { withRouter: true });
    await waitFor(() => expect(screen.getByTestId("owner").textContent).toBe(pmId));
    await screen.findByRole("button", { name: t("work.approve") });
    const board = await client.workTasks?.board(pmId);
    for (const task of board?.tasks ?? []) {
      if (task.status === "done" || !task.sessionId) continue;
      expect(screen.getByTestId(`work-task-${task.id}`).getAttribute("href")).toBe(
        `/sessions/${task.sessionId}`,
      );
    }
    const respond = vi.spyOn(client, "respond");
    fireEvent.click(screen.getByRole("button", { name: t("work.approve") }));
    await waitFor(() => expect(respond).toHaveBeenCalledTimes(1));
  });

  it("shows no empty list when nothing was left", async () => {
    const client = createMockClient();
    const session = await archive(client, (s) => s.role === "pm" && Boolean(s.projectId));
    const board: WorkTaskBoard = {
      sessionId: session.id,
      projectId: session.projectId as string,
      tasks: [],
    } as never;
    if (!client.workTasks) throw new Error("expected work tasks");
    const read = vi.spyOn(client.workTasks, "board").mockResolvedValue(board);
    renderWithClient(<ArchivedPanel session={session} />, client, { withRouter: true });
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(screen.getByTestId("owner").textContent).toBe("none");
    expect(screen.queryByTestId("work-panel")).toBeNull();
  });

  it("sends a task's reader back to the archived chat that owns it", async () => {
    const { client, pmId } = await splitClient();
    await archive(client, (s) => s.id === pmId);
    const task = (await client.getSnapshot()).sessions.find(isWorkTaskSession);
    if (!task) throw new Error("expected a task session");
    renderWithClient(<WorkSessionHeader session={task} />, client, { withRouter: true });
    expect((await screen.findByTestId("work-back-to-pm")).getAttribute("href")).toBe(
      `/sessions/${pmId}`,
    );
  });

  it("does not offer to continue a task whose own session is archived", async () => {
    const { client, pmId } = await splitClient();
    const board = await client.workTasks?.board(pmId);
    const first = board?.tasks.find((entry) => entry.sessionId);
    if (!board || !first || !client.workTasks) throw new Error("expected a started task");
    vi.spyOn(client.workTasks, "board").mockResolvedValue({
      ...board,
      tasks: [{ ...first, status: "paused", reason: "user", canResume: true }],
    });
    const open = (await client.getSnapshot()).sessions.find((s) => s.id === first.sessionId);
    if (!open) throw new Error("expected the task's session");
    const view = renderWithClient(<WorkSessionHeader session={open} />, client, {
      withRouter: true,
    });
    await screen.findByRole("button", { name: t("work.resume") });
    view.unmount();
    renderWithClient(<WorkSessionHeader session={{ ...open, archivedAt }} />, client, {
      withRouter: true,
    });
    await screen.findByTestId("work-assigned");
    expect(screen.queryByRole("button", { name: t("work.resume") })).toBeNull();
  });
});

describe("the archived list", () => {
  it("opens every row, and restores all but the PM and main chats", async () => {
    const client = createMockClient();
    const { sessions } = await client.getSnapshot();
    const of = (role: Session["role"]) => {
      const found = sessions.find((s) => s.role === role);
      if (!found) throw new Error(`expected a ${role} session`);
      return { ...found, title: role, archivedAt };
    };
    renderWithClient(
      <SessionsList sessions={[of("agent"), of("pm"), of("orchestrator")]} />,
      client,
      { withRouter: true },
    );
    for (const title of ["agent", "pm", "orchestrator"]) {
      await screen.findByRole("link", { name: t("thread.openNamed", { title }) });
    }
    expect(
      screen
        .getAllByRole("button", { name: /보관 해제$/ })
        .map((b) => b.getAttribute("aria-label")),
    ).toEqual([t("thread.unarchiveNamed", { title: "agent" })]);
  });
});
