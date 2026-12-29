import type { Session } from "@codeden/contracts";
import { beforeEach, describe, expect, it } from "vitest";
import { hasOverviewPanel } from "@/lib/session-workspace";
import { useLayoutStore } from "@/stores/layout";

function makeSession(overrides: Partial<Session>): Session {
  return {
    id: "s-base",
    projectId: "p-1",
    role: "agent",
    title: "Test",
    purpose: "Test",
    provider: "claude",
    model: "claude-sonnet-4-5",
    status: "idle",
    cwd: "/tmp/repo",
    worktreePath: null,
    branch: null,
    baseBranch: null,
    worktreeRemovedAt: null,
    rootThreadId: "t-1",
    archivedAt: null,
    pinnedAt: null,
    forkedFrom: null,
    af_run: null,
    createdAt: "2026-12-29T00:00:00.000Z",
    updatedAt: "2026-12-29T00:00:00.000Z",
    ...overrides,
  } as Session;
}

describe("conversation status panel (#4275)", () => {
  beforeEach(() => {
    useLayoutStore.setState({
      rightOpen: true,
      rightSheetOpen: false,
      savedRightPanel: null,
      activeRightSessionId: "s-1",
      dismissedRightForSession: {},
    });
  });

  it("exposes overview panel for both work and general conversations", () => {
    expect(hasOverviewPanel(undefined)).toBe(false);
    expect(hasOverviewPanel(makeSession({ role: "agent", worktreePath: "/tmp/wt" }))).toBe(true);
    expect(hasOverviewPanel(makeSession({ role: "pm", projectId: "p-1" }))).toBe(true);
    expect(
      hasOverviewPanel(makeSession({ role: "orchestrator", projectId: null, rootThreadId: null })),
    ).toBe(true);
    expect(hasOverviewPanel(makeSession({ purpose: "everyday", projectId: null }))).toBe(true);
  });

  it("keeps user thread visibility across session switches and ignores auto-open", () => {
    const store = useLayoutStore.getState();
    expect(store.rightOpen).toBe(true);

    store.toggleRight(false, "s-1");
    expect(useLayoutStore.getState().rightOpen).toBe(false);

    useLayoutStore.getState().setActiveRightSessionId("s-2");
    useLayoutStore.getState().autoOpenRightForSession("s-2");
    expect(useLayoutStore.getState().rightOpen).toBe(false);

    useLayoutStore.getState().toggleRight(true, "s-2");
    expect(useLayoutStore.getState().rightOpen).toBe(true);

    useLayoutStore.getState().setActiveRightSessionId("s-1");
    expect(useLayoutStore.getState().rightOpen).toBe(true);
  });
});
