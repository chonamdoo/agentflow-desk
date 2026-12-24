import {
  isActiveSession,
  type Session,
  type Snapshot,
  WORK_TASK_PURPOSE,
} from "@codeden/contracts";
import { act, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AmbientStatusFooter, AmbientTopBar } from "@/components/shell/ambient-bar";
import { CommandPalette } from "@/components/shell/command-palette";
import { ThreadHeader } from "@/components/thread/thread-header";
import { createMockClient } from "@/lib/api/mock";
import { translate } from "@/lib/i18n";
import { useProjectStatus } from "@/lib/orchestration";
import { activeSessions } from "@/lib/session-filter";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

async function onlyATaskRuns() {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const pm = snapshot.sessions.find((s) => s.role === "pm" && s.projectId) as Session;
  const base = snapshot.sessions.find((s) => s.role === "agent" && s.projectId) as Session;
  const worker: Session = {
    ...base,
    id: "s-worker",
    role: "worker",
    provider: "local-llm",
    title: "포스터 시안",
    purpose: WORK_TASK_PURPOSE,
    projectId: pm.projectId,
    parentSessionId: pm.id,
    status: "running",
    archivedAt: null,
  };
  const next: Snapshot = {
    ...snapshot,
    af: undefined,
    sessions: [...snapshot.sessions.filter((s) => !isActiveSession(s)), worker],
  };
  vi.spyOn(client, "getSnapshot").mockResolvedValue(next);
  return { client, snapshot: next, worker, projectId: pm.projectId as string };
}

beforeEach(() => act(() => useLocaleStore.getState().setLanguage("ko")));
afterEach(() => act(() => useUiStore.getState().setPaletteOpen(false)));

function RunningWork({ projectId }: { projectId: string }) {
  const { work } = useProjectStatus(projectId);
  return (
    <ul>
      {work.map((item) => (
        <li key={item.id}>{`${item.id}|${item.purpose}`}</li>
      ))}
    </ul>
  );
}

describe("a split task's session, whose role is worker", () => {
  it("counts as running work in the top bar and the status bar", async () => {
    const { client } = await onlyATaskRuns();
    act(() => useConnectionStore.setState({ socket: "open" }));
    renderWithClient(
      <>
        <AmbientTopBar />
        <AmbientStatusFooter />
      </>,
      client,
      { withRouter: true },
    );
    expect(
      await screen.findByText(translate("ko", "ambient.workingCompact", { count: 1 })),
    ).toBeTruthy();
    expect(screen.getByText(translate("ko", "ambient.workingCount", { count: 1 }))).toBeTruthy();
  });

  it("is in the project's running work by its title, and not in its session list", async () => {
    const { client, snapshot, projectId } = await onlyATaskRuns();
    const status = await client.orchestration.projectStatus(projectId);
    vi.spyOn(client.orchestration, "projectStatus").mockResolvedValue({ ...status, sessions: [] });
    renderWithClient(<RunningWork projectId={projectId} />, client);
    const listed = await screen.findByRole("listitem");
    expect(listed.textContent).toBe("s-worker|포스터 시안");
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
    expect(activeSessions(snapshot.sessions, projectId).map((s) => s.id)).not.toContain("s-worker");
  });

  it("is found by name in the palette", async () => {
    const { client } = await onlyATaskRuns();
    act(() => useUiStore.getState().setPaletteOpen(true));
    renderWithClient(<CommandPalette />, client, { withRouter: true });
    expect(await screen.findByRole("option", { name: /포스터 시안/ })).toBeTruthy();
  });

  it("shows its state in the title row, not a role name", async () => {
    const { client, worker } = await onlyATaskRuns();
    renderWithClient(<ThreadHeader session={worker} running />, client, { withRouter: true });
    expect(await screen.findByRole("heading", { name: "포스터 시안" })).toBeTruthy();
    expect(screen.queryByText("워커")).toBeNull();
  });
});
