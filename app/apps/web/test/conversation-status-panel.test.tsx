import type { Session } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { RightPanel } from "@/components/workbench/right-panel";
import { createMockClient } from "@/lib/api/mock";
import { hasOverviewPanel } from "@/lib/session-workspace";
import { useLayoutStore } from "@/stores/layout";
import { renderWithClient } from "./utils";

function makeSession(overrides: Partial<Session>): Session {
  return {
    id: "s-base",
    projectId: "p-1",
    scope: { projectId: "p-1" },
    startedBy: { kind: "user" },
    autonomy: "supervised",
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
      rightTab: "diff",
      activeRightSessionId: "s-1",
      dismissedRightForSession: {},
    });
  });

  afterEach(() => {
    cleanup();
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

  it("restores an auto-folded right thread for mirror without overriding user-hidden state", () => {
    useLayoutStore.setState({
      rightOpen: false,
      rightSheetOpen: false,
      rightTab: "diff",
      savedRightPanel: "work-items",
    });
    useLayoutStore.getState().restoreSavedRightForMirror();
    expect(useLayoutStore.getState()).toMatchObject({
      rightOpen: true,
      rightSheetOpen: false,
      rightTab: "work-items",
      savedRightPanel: null,
    });

    useLayoutStore.getState().toggleRight(false, "s-1");
    useLayoutStore.getState().restoreSavedRightForMirror();
    expect(useLayoutStore.getState()).toMatchObject({
      rightOpen: false,
      savedRightPanel: null,
    });
  });

  it("shows dock title when no tabs exist and preserves per-session scroll across toggles", async () => {
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const orchA = makeSession({
      id: "s-orch-a",
      projectId: null,
      role: "orchestrator",
      title: "General A",
      purpose: "General A",
      rootThreadId: null,
    });
    const orchB = makeSession({
      id: "s-orch-b",
      projectId: null,
      role: "orchestrator",
      title: "General B",
      purpose: "General B",
      rootThreadId: null,
    });
    const client = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnap,
        sessions: [...baseSnap.sessions, orchA, orchB],
      }),
    };

    function Switcher() {
      const [activeId, setActiveId] = useState(orchA.id);
      return (
        <>
          <button type="button" onClick={() => setActiveId(orchA.id)}>
            switch-a
          </button>
          <button type="button" onClick={() => setActiveId(orchB.id)}>
            switch-b
          </button>
          <RightPanel sessionId={activeId} width={380} fill />
        </>
      );
    }

    const view = renderWithClient(<Switcher />, client, {
      withRouter: true,
    });
    await screen.findByTestId("overview-session-status");
    expect(screen.queryByRole("tablist")).toBeNull();
    expect(view.container.querySelector('[data-part="dock"] b')?.textContent).toBeTruthy();

    const scrollA = view.container.querySelector<HTMLElement>('[data-panel-scroll="details"]');
    expect(scrollA).toBeTruthy();
    if (scrollA) {
      scrollA.scrollTop = 180;
      fireEvent.scroll(scrollA);
    }

    fireEvent.click(screen.getByRole("button", { name: "switch-b" }));
    const scrollB = view.container.querySelector<HTMLElement>('[data-panel-scroll="details"]');
    expect(scrollB).toBe(scrollA);
    await waitFor(() => expect(scrollB?.scrollTop).toBe(0));
    if (scrollB) {
      scrollB.scrollTop = 60;
      fireEvent.scroll(scrollB);
    }

    fireEvent.click(screen.getByRole("button", { name: "switch-a" }));
    const scrollAReturn = view.container.querySelector<HTMLElement>('[data-panel-scroll="details"]');
    expect(scrollAReturn).toBe(scrollA);
    await waitFor(() => expect(scrollAReturn?.scrollTop).toBe(180));

    fireEvent.click(screen.getByRole("button", { name: "switch-b" }));
    const scrollBReturn = view.container.querySelector<HTMLElement>('[data-panel-scroll="details"]');
    expect(scrollBReturn).toBe(scrollA);
    await waitFor(() => expect(scrollBReturn?.scrollTop).toBe(60));
    view.unmount();

    const restored = renderWithClient(
      <RightPanel sessionId={orchA.id} width={380} fill />,
      client,
      { withRouter: true },
    );
    await screen.findByTestId("overview-session-status");
    const scrollARestored = restored.container.querySelector<HTMLElement>(
      '[data-panel-scroll="details"]',
    );
    await waitFor(() => expect(scrollARestored?.scrollTop).toBe(180));
  });
});
