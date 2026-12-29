import type { Project, ProviderInfo, Session, Snapshot } from "@codeden/contracts";
import { cleanup, fireEvent, screen, within } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EffortColumn } from "@/components/composer/model-picker/effort-column";
import {
  localizeModelDescription,
  localizeModelLabel,
  searchRows,
} from "@/components/composer/model-picker/logic";
import { ModelList } from "@/components/composer/model-picker/model-list";
import { PickerTrigger } from "@/components/composer/model-picker/trigger";
import { inboxKindLabel } from "@/components/inbox/inbox-entry";
import { SessionsList } from "@/components/project/lists";
import { ArchiveProjectDialog } from "@/components/shell/sidebar/archive-project-dialog";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { quotaHeading } from "@/components/usage/format";
import { RightPanel } from "@/components/workbench/right-panel";
import { createMockClient } from "@/lib/api/mock";
import { providers as mockProviders } from "@/lib/api/mock/fixtures/world";
import { snapshotKey } from "@/lib/queries";
import { hitKindLabel } from "@/lib/search";
import { type SessionActions, useSessionActions } from "@/lib/session-actions";
import { activeSessions, comparePinnedSessions, isActiveConversation } from "@/lib/session-filter";
import { hasSessionPanel } from "@/lib/session-workspace";
import { InboxPage } from "@/routes/inbox";
import { ProjectsListPage } from "@/routes/projects";
import { SearchPage } from "@/routes/search";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

async function loadBaseSnapshot() {
  const client = createMockClient();
  const base = await client.getSnapshot();
  const baseProject = base.projects[0]!;
  const baseSession = base.sessions[0]!;
  const makeProject = (id: string, name: string): Project => ({
    ...baseProject,
    id,
    name,
    slug: id,
    path: `/repo/${id}`,
    pinned: false,
    archivedAt: null,
  });
  const makeSession = (patch: Partial<Session> & { id: string }): Session => ({
    ...baseSession,
    projectId: "p1",
    role: "agent",
    provider: "claude",
    model: "default",
    purpose: `Purpose ${patch.id}`,
    title: `Title ${patch.id}`,
    status: "idle",
    archivedAt: null,
    pinnedAt: null,
    createdAt: "2026-12-20T00:00:00Z",
    updatedAt: "2026-12-20T00:00:00Z",
    ...patch,
  });
  const makeSnapshot = (projects: Project[], sessions: Session[]): Snapshot => ({
    ...base,
    projects,
    sessions,
    inbox: [],
    archivedSessionCounts: {},
    roleSessions: { orchestrator: null, pms: {} },
  });
  return { client, makeProject, makeSession, makeSnapshot };
}

function setMatchMediaPhone(isPhone: boolean) {
  Object.defineProperty(window, "innerWidth", {
    value: isPhone ? 390 : 1280,
    configurable: true,
    writable: true,
  });
  Object.defineProperty(window, "innerHeight", {
    value: isPhone ? 844 : 800,
    configurable: true,
    writable: true,
  });
  window.matchMedia = vi.fn().mockImplementation((query: string) => ({
    matches: query.includes("max-width") ? isPhone : false,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
}

describe("Conversation Pin Option C & Web Parity", () => {
  const origMatchMedia = window.matchMedia;
  const origInnerWidth = window.innerWidth;
  const origInnerHeight = window.innerHeight;

  beforeEach(() => {
    useLocaleStore.getState().setLanguage("ko");
    setMatchMediaPhone(false);
  });

  afterEach(() => {
    cleanup();
    window.matchMedia = origMatchMedia;
    Object.defineProperty(window, "innerWidth", {
      value: origInnerWidth,
      configurable: true,
      writable: true,
    });
    Object.defineProperty(window, "innerHeight", {
      value: origInnerHeight,
      configurable: true,
      writable: true,
    });
    useLocaleStore.getState().setLanguage("en");
  });

  it("sorts pinned sessions by pinnedAt desc and id asc", async () => {
    const { makeSession } = await loadBaseSnapshot();
    const a = makeSession({ id: "b-id", pinnedAt: "2026-12-28T10:00:00Z" });
    const b = makeSession({ id: "a-id", pinnedAt: "2026-12-28T10:00:00Z" });
    const c = makeSession({ id: "z-id", pinnedAt: "2026-12-28T12:00:00Z" });
    expect([a, b, c].sort(comparePinnedSessions).map((s) => s.id)).toEqual([
      "z-id",
      "a-id",
      "b-id",
    ]);
  });

  it("deduplicates pinned sessions into top 고정됨 · N section, keeps project folders, and shows subtitles only for project-bound sessions", async () => {
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const sPinnedProj = makeSession({
      id: "s-pin-proj",
      projectId: "p1",
      title: "Pinned Project Task",
      pinnedAt: "2026-12-28T12:00:00Z",
    });
    const sPinnedGen = makeSession({
      id: "s-pin-gen",
      projectId: null,
      title: "Pinned General Chat",
      pinnedAt: "2026-12-28T11:00:00Z",
    });
    const sUnpinned = makeSession({
      id: "s-unpin",
      projectId: "p1",
      title: "Normal Task",
      pinnedAt: null,
    });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(
      makeSnapshot([p1], [sPinnedProj, sPinnedGen, sUnpinned]),
    );

    renderWithClient(<Sidebar width={260} enableLiveBots={false} />, client, { withRouter: true });

    const pinnedSection = await screen.findByTestId("sidebar-pinned-conversations-section");
    expect(pinnedSection.textContent).toContain("고정됨 · 2");
    expect(within(pinnedSection).getByTestId("sidebar-project-task-s-pin-proj")).toBeTruthy();
    expect(within(pinnedSection).getByTestId("sidebar-project-task-s-pin-gen")).toBeTruthy();
    expect(within(pinnedSection).getByTestId("sidebar-task-subtitle-s-pin-proj").textContent).toBe(
      "Alpha",
    );
    expect(within(pinnedSection).queryByTestId("sidebar-task-subtitle-s-pin-gen")).toBeNull();

    const projTasks = screen.getByTestId("sidebar-project-tasks-p1");
    expect(within(projTasks).queryByTestId("sidebar-project-task-s-pin-proj")).toBeNull();
    expect(within(projTasks).getByTestId("sidebar-project-task-s-unpin")).toBeTruthy();
  });

  it("allows collapsing pinned section when >= 5 pinned and auto-expands on new pin", async () => {
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const sessions = [1, 2, 3, 4, 5].map((i) =>
      makeSession({
        id: `sp-${i}`,
        projectId: "p1",
        title: `Pinned ${i}`,
        pinnedAt: `2026-12-28T10:0${i}:00Z`,
      }),
    );
    vi.spyOn(client, "getSnapshot").mockResolvedValue(makeSnapshot([p1], sessions));

    const view = renderWithClient(<Sidebar width={260} enableLiveBots={false} />, client, {
      withRouter: true,
    });

    const toggle = await screen.findByTestId("sidebar-pinned-conversations-toggle");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByTestId("sidebar-project-task-sp-1")).toBeNull();

    const updated = [
      ...sessions,
      makeSession({
        id: "sp-6",
        projectId: "p1",
        title: "Pinned 6",
        pinnedAt: "2026-12-28T12:00:00Z",
      }),
    ];
    vi.spyOn(client, "getSnapshot").mockResolvedValue(makeSnapshot([p1], updated));
    await view.queryClient.invalidateQueries();
    expect(await screen.findByTestId("sidebar-project-task-sp-6")).toBeTruthy();
    expect(
      screen.getByTestId("sidebar-pinned-conversations-toggle").getAttribute("aria-expanded"),
    ).toBe("true");
  });

  it("sorts pinned sessions to top in project detail list and renders pin indicator", async () => {
    const { client, makeSession } = await loadBaseSnapshot();
    const olderPinned = makeSession({
      id: "s-old-pin",
      projectId: "p1",
      pinnedAt: "2026-12-28T09:00:00Z",
      updatedAt: "2026-12-10T00:00:00Z",
    });
    const newerUnpinned = makeSession({
      id: "s-new-unpin",
      projectId: "p1",
      pinnedAt: null,
      updatedAt: "2026-12-28T20:00:00Z",
    });
    const ordered = activeSessions([newerUnpinned, olderPinned], "p1");
    expect(ordered.map((s) => s.id)).toEqual(["s-old-pin", "s-new-unpin"]);

    renderWithClient(<SessionsList sessions={ordered} />, client, { withRouter: true });
    expect(await screen.findByTestId("project-session-pin-indicator-s-old-pin")).toBeTruthy();
    expect(screen.queryByTestId("project-session-pin-indicator-s-new-unpin")).toBeNull();
  });

  it("shows recent conversations on empty /search and opens bottom sheet filters on mobile", async () => {
    setMatchMediaPhone(true);
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const s1 = makeSession({
      id: "s-recent-1",
      projectId: "p1",
      title: "Recent Pinned Chat",
      pinnedAt: "2026-12-28T10:00:00Z",
    });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(makeSnapshot([p1], [s1]));

    renderWithClient(<SearchPage q="" filters={{}} />, client, { withRouter: true });

    const recent = await screen.findByTestId("search-recent-list");
    expect(within(recent).getByText("Recent Pinned Chat")).toBeTruthy();
    expect(within(recent).getByTestId("search-hit-pin-s-recent-1")).toBeTruthy();
    expect(screen.queryByTestId("search-location-chips")).toBeNull();

    fireEvent.click(screen.getByTestId("mobile-search-filter-btn"));
    const sheet = await screen.findByTestId("mobile-search-filter-sheet");
    expect(within(sheet).getByTestId("search-filter-status")).toBeTruthy();
    expect(within(sheet).getByTestId("search-filter-provider")).toBeTruthy();
  });

  it("renders dedicated mobile projects list page with pinned project and projectless conversations", async () => {
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const pinnedProj = makeSession({
      id: "s-pp",
      projectId: "p1",
      title: "Pinned In Alpha",
      pinnedAt: "2026-12-28T12:00:00Z",
    });
    const pinnedGen = makeSession({
      id: "s-pg",
      projectId: null,
      title: "Pinned General",
      pinnedAt: "2026-12-28T11:00:00Z",
    });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(makeSnapshot([p1], [pinnedProj, pinnedGen]));

    renderWithClient(<ProjectsListPage />, client, { withRouter: true });
    const pinnedSection = await screen.findByTestId("projects-pinned-conversations-section");
    expect(within(pinnedSection).getByTestId("projects-pinned-row-s-pp")).toBeTruthy();
    expect(within(pinnedSection).queryByTestId("projects-pinned-row-s-pg")).toBeNull();
    expect(screen.getByTestId("projects-list-item-p1")).toBeTruthy();
  });

  it("excludes orchestrator, worker, side chat, work task, and archived sessions from pin eligibility", async () => {
    const { makeSession } = await loadBaseSnapshot();
    expect(isActiveConversation(makeSession({ id: "a1", role: "agent" }))).toBe(true);
    expect(isActiveConversation(makeSession({ id: "pm1", role: "pm" }))).toBe(true);
    expect(isActiveConversation(makeSession({ id: "o1", role: "orchestrator" }))).toBe(false);
    expect(isActiveConversation(makeSession({ id: "w1", role: "worker" }))).toBe(false);
    expect(
      isActiveConversation(
        makeSession({ id: "w2", role: "worker", pinnedAt: "2026-12-28T00:00:00Z" }),
      ),
    ).toBe(true);
    expect(
      isActiveConversation(
        makeSession({
          id: "w3",
          role: "worker",
          pinnedAt: "2026-12-28T00:00:00Z",
          archivedAt: "2026-12-28T01:00:00Z",
        }),
      ),
    ).toBe(false);
    expect(
      isActiveConversation(
        makeSession({ id: "ar1", role: "agent", archivedAt: "2026-12-28T00:00:00Z" }),
      ),
    ).toBe(false);
    expect(
      isActiveConversation(
        makeSession({
          id: "sc1",
          role: "agent",
          forkedFrom: { sessionId: "a1", checkpoint: null, kind: "side_chat" },
        }),
      ),
    ).toBe(false);
    expect(
      isActiveConversation(makeSession({ id: "wt1", role: "agent", purpose: "work_task" })),
    ).toBe(false);
  });

  it("rolls back only the target session pinnedAt on error and does not clobber other sessions", async () => {
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const target = makeSession({ id: "s-target", projectId: "p1", pinnedAt: null });
    const other = makeSession({
      id: "s-other",
      projectId: "p1",
      title: "Original Other",
      pinnedAt: null,
    });
    const initialSnap = makeSnapshot([p1], [target, other]);
    vi.spyOn(client, "getSnapshot").mockResolvedValue(initialSnap);
    let rejectPin!: (err: Error) => void;
    vi.spyOn(client, "updateSession").mockImplementation(
      () =>
        new Promise((_resolve, reject) => {
          rejectPin = reject;
        }),
    );

    let actions!: SessionActions;
    function Probe({ s }: { s: Session }) {
      actions = useSessionActions(s);
      return <span>probe</span>;
    }

    const view = renderWithClient(<Probe s={target} />, client, { withRouter: true });
    view.queryClient.setQueryData(snapshotKey, initialSnap);
    await screen.findByText("probe");

    actions.togglePin();
    await vi.waitFor(() => {
      const snap = view.queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(snap?.sessions.find((s) => s.id === "s-target")?.pinnedAt).toBeTruthy();
    });

    view.queryClient.setQueryData<Snapshot>(snapshotKey, (snap) =>
      snap
        ? {
            ...snap,
            sessions: snap.sessions.map((s) =>
              s.id === "s-other" ? { ...s, title: "Updated Other" } : s,
            ),
          }
        : snap,
    );

    rejectPin(new Error("pin failed"));
    await vi.waitFor(() => {
      const snap = view.queryClient.getQueryData<Snapshot>(snapshotKey);
      expect(snap?.sessions.find((s) => s.id === "s-target")?.pinnedAt).toBeNull();
      expect(snap?.sessions.find((s) => s.id === "s-other")?.title).toBe("Updated Other");
    });
  });

  it("restores original pre-M1 pinnedAt baseline when consecutive pin and unpin both fail", async () => {
    const runCase = async (initialPinnedAt: string | null) => {
      const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
      const p1 = makeProject("p1", "Alpha");
      const target = makeSession({
        id: initialPinnedAt ? "s-consec-pinned" : "s-consec-unpinned",
        projectId: "p1",
        pinnedAt: initialPinnedAt,
      });
      const initialSnap = makeSnapshot([p1], [target]);
      vi.spyOn(client, "getSnapshot").mockResolvedValue(initialSnap);
      const rejectors: Array<(err: Error) => void> = [];
      const updateSpy = vi.spyOn(client, "updateSession").mockImplementation(
        () =>
          new Promise((_resolve, reject) => {
            rejectors.push(reject);
          }),
      );

      let actions1!: SessionActions;
      let actions2!: SessionActions;
      const flippedSession = {
        ...target,
        pinnedAt: initialPinnedAt ? null : "2026-12-28T09:00:00Z",
      };
      function Probe({ first, second }: { first: Session; second: Session }) {
        actions1 = useSessionActions(first);
        actions2 = useSessionActions(second);
        return <span>probe</span>;
      }

      const view = renderWithClient(<Probe first={target} second={flippedSession} />, client, {
        withRouter: true,
      });
      view.queryClient.setQueryData(snapshotKey, initialSnap);
      await screen.findByText("probe");

      actions1.togglePin();
      await vi.waitFor(() => {
        expect(updateSpy).toHaveBeenCalledTimes(1);
        const current = view.queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.sessions.find((s) => s.id === target.id)?.pinnedAt;
        if (initialPinnedAt === null) {
          expect(current).toBeTruthy();
        } else {
          expect(current).toBeNull();
        }
      });

      actions2.togglePin();
      await vi.waitFor(() => {
        const current = view.queryClient
          .getQueryData<Snapshot>(snapshotKey)
          ?.sessions.find((s) => s.id === target.id)?.pinnedAt;
        expect(current).toBe(initialPinnedAt);
      });

      rejectors[0]!(new Error("m1 failed"));
      await vi.waitFor(() => {
        expect(updateSpy).toHaveBeenCalledTimes(2);
      });

      rejectors[1]!(new Error("m2 failed"));
      await vi.waitFor(() => {
        expect(actions1.pinPending).toBe(false);
        expect(actions2.pinPending).toBe(false);
      });

      const finalPinnedAt = view.queryClient
        .getQueryData<Snapshot>(snapshotKey)
        ?.sessions.find((s) => s.id === target.id)?.pinnedAt;
      expect(finalPinnedAt).toBe(initialPinnedAt);
      cleanup();
    };

    await runCase(null);
    await runCase("2026-12-28T08:00:00Z");
  });

  it("keeps project status badge and ArchiveProjectDialog aware of pinned running sessions while deduplicating child rows", async () => {
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const pinnedRunning = makeSession({
      id: "s-pin-run",
      projectId: "p1",
      title: "Pinned Running Task",
      status: "running",
      pinnedAt: "2026-12-28T12:00:00Z",
    });
    const idleTask = makeSession({
      id: "s-idle",
      projectId: "p1",
      title: "Idle Task",
      status: "idle",
      pinnedAt: null,
    });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(
      makeSnapshot([p1], [pinnedRunning, idleTask]),
    );

    renderWithClient(<Sidebar width={260} enableLiveBots={false} />, client, { withRouter: true });

    const pinnedSection = await screen.findByTestId("sidebar-pinned-conversations-section");
    expect(within(pinnedSection).getByTestId("sidebar-project-task-s-pin-run")).toBeTruthy();
    const projectTasks = screen.getByTestId("sidebar-project-tasks-p1");
    expect(within(projectTasks).queryByTestId("sidebar-project-task-s-pin-run")).toBeNull();
    expect(within(projectTasks).getByTestId("sidebar-project-task-s-idle")).toBeTruthy();

    const statusBadge = screen.getByTestId("sidebar-project-status");
    expect(statusBadge.getAttribute("data-status")).toBe("working");
    expect(statusBadge.textContent).toContain("1");

    expect(screen.queryByTestId("sidebar-status-filter")).toBeNull();
    expect(screen.queryByTestId("sidebar-filter-running")).toBeNull();
    expect(screen.queryByTestId("statusbar-stop-trigger")).toBeNull();

    cleanup();
    renderWithClient(
      <ArchiveProjectDialog
        project={p1}
        sessions={[pinnedRunning, idleTask]}
        open
        onOpenChange={() => {}}
      />,
      client,
      { withRouter: true },
    );
    const confirmBtn = await screen.findByTestId("archive-project-confirm-p1");
    expect((confirmBtn as HTMLButtonElement).disabled).toBe(true);
  });

  it("filters owner-only search results by provider/status and shows unresolved notice for missing status records", async () => {
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const sRun = makeSession({
      id: "s-run",
      projectId: "p1",
      provider: "claude",
      status: "running",
    });
    const sIdle = makeSession({ id: "s-idle", projectId: "p1", provider: "codex", status: "idle" });
    const snap = {
      ...makeSnapshot([p1], [sRun, sIdle]),
      capabilities: {
        ...((await client.getSnapshot()).capabilities ?? {}),
        "sessions.conversation_quote": { state: "available" as const },
      },
    };
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snap as Snapshot);
    vi.spyOn(client, "getSessions").mockResolvedValue([sRun]);
    client.recall = {
      searchOwner: vi.fn().mockResolvedValue({
        hits: [
          {
            sessionId: "s-run",
            itemId: "i-1",
            projectId: "p1",
            snippet: "deploy check",
            createdAt: "2026-12-28T10:00:00Z",
          },
          {
            sessionId: "s-idle",
            itemId: "i-2",
            projectId: "p1",
            snippet: "deploy check",
            createdAt: "2026-12-28T09:00:00Z",
          },
        ],
        nextCursor: "c-next",
      }),
      source: vi.fn(),
      listMemories: vi.fn(),
      approveMemory: vi.fn(),
      revokeMemory: vi.fn(),
    } as NonNullable<typeof client.recall>;

    renderWithClient(
      <SearchPage
        q="deploy"
        filters={{ speaker: "owner", provider: "claude", status: "running" }}
      />,
      client,
      { withRouter: true },
    );

    const list = await screen.findByTestId("recall-owner-results");
    expect(within(list).getByTestId("recall-owner-hit-i-1")).toBeTruthy();
    expect(within(list).queryByTestId("recall-owner-hit-i-2")).toBeNull();
    expect(screen.getByRole("status")).toBeTruthy();

    cleanup();
    vi.spyOn(client, "getSessions").mockResolvedValue([]);
    vi.spyOn(client, "searchTranscripts").mockResolvedValue({
      query: "deploy",
      hits: [
        {
          sessionId: "s-missing",
          itemId: "i-miss",
          threadId: "t-1",
          anchorItemId: "i-miss",
          kind: "user_message",
          snippet: "deploy missing",
          createdAt: "2026-12-28T09:00:00Z",
        },
      ],
      nextCursor: null,
    });
    renderWithClient(<SearchPage q="deploy" filters={{ status: "running" }} />, client, {
      withRouter: true,
    });
    expect(await screen.findByRole("status")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("상태를 확인할 수 없는 결과");
  });

  it("keeps desktop inbox DismissView visible when filter is not all", async () => {
    const client = createMockClient();
    const base = await client.getSnapshot();
    const prItem = base.inbox.find((entry) => entry.id === "ib-pr")!;
    vi.spyOn(client, "getSnapshot").mockResolvedValue({ ...base, inbox: [prItem] });
    vi.spyOn(client, "listConflicts").mockResolvedValue([]);
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ approvals: [] })));

    renderWithClient(<InboxPage />, client, { withRouter: true });
    const mergeBtn = await screen.findByRole("button", { name: /^머지/ });
    fireEvent.click(mergeBtn);

    const dismissBtn = await screen.findByRole("button", { name: "Dismiss 1" });
    let el: HTMLElement | null = dismissBtn;
    while (el) {
      expect(el.className).not.toContain("sr-only");
      el = el.parentElement;
    }
    vi.unstubAllGlobals();
  });

  it("matches localized model labels in searchRows and allows long names to truncate", () => {
    const baseProvider = mockProviders[0] as ProviderInfo;
    const provider: ProviderInfo = {
      ...baseProvider,
      id: "claude",
      displayName: "Claude",
      models: [
        {
          id: "default",
          label: "Default (recommended)",
          description: "Best for everyday, complex tasks",
          efforts: ["low", "high"],
          isDefault: true,
        },
        {
          id: "very-long",
          label: "Very Long Model Label That Should Truncate Safely",
          efforts: ["low"],
        },
      ],
    };

    useLocaleStore.getState().setLanguage("ko");
    const matched = searchRows([provider], "기본 (권장)");
    expect(matched.map((r) => r.model.id)).toEqual(["default"]);

    renderWithClient(
      <ModelList
        inputRef={createRef<HTMLInputElement>()}
        query=""
        onQueryChange={() => {}}
        rows={[{ key: "claude:very-long", provider, model: provider.models[1]! }]}
        selectedKey={null}
        highlight="claude:very-long"
        onHighlight={() => {}}
        onPick={() => {}}
      />,
      createMockClient(),
    );
    const labelEl = screen.getByText("Very Long Model Label That Should Truncate Safely");
    expect(labelEl.className).toContain("shrink");
    expect(labelEl.className).not.toContain("shrink-0");
    expect(labelEl.className).toContain("truncate");
  });

  it("localizes model labels, descriptions, and badges across ko and en modes", () => {
    const koTranslate = (
      key:
        | "composer.model.defaultRecommended"
        | "composer.model.defaultShort"
        | "composer.model.defaultWithName",
      vars?: Record<string, string>,
    ) => {
      if (key === "composer.model.defaultRecommended") return "기본 (권장)";
      if (key === "composer.model.defaultShort") return "기본";
      return `기본 (${vars?.name ?? ""})`;
    };

    expect(localizeModelLabel("Default (recommended)", "ko", koTranslate)).toBe("기본 (권장)");
    expect(localizeModelLabel("Default (recommended)", "en", koTranslate)).toBe(
      "Default (recommended)",
    );
    expect(localizeModelDescription("Opus 5.5 · Best for everyday, complex tasks", "ko")).toBe(
      "Opus 5.5 · 일상적이고 복잡한 작업에 가장 좋아요",
    );

    const baseProvider = mockProviders[0] as ProviderInfo;
    const provider: ProviderInfo = {
      ...baseProvider,
      id: "claude",
      displayName: "Claude",
      models: [
        {
          id: "default",
          label: "Default (recommended)",
          description: "Best for everyday, complex tasks",
          efforts: ["low", "high"],
          isDefault: true,
        },
        { id: "sonnet", label: "Sonnet", efforts: ["low", "high"] },
      ],
    };

    useLocaleStore.getState().setLanguage("en");
    renderWithClient(
      <ModelList
        inputRef={createRef<HTMLInputElement>()}
        query=""
        onQueryChange={() => {}}
        rows={[
          { key: "claude:default", provider, model: provider.models[0]! },
          { key: "claude:sonnet", provider, model: provider.models[1]! },
        ]}
        selectedKey="claude:default"
        highlight="claude:default"
        onHighlight={() => {}}
        isCustom={(r) => r.model.id === "sonnet"}
        isHidden={(r) => r.model.id === "sonnet"}
        onPick={() => {}}
      />,
      createMockClient(),
    );

    expect(screen.getByText("Default")).toBeTruthy();
    expect(screen.getByText("Custom")).toBeTruthy();
    expect(screen.getByText("Hidden")).toBeTruthy();
    expect(screen.queryByText("직접 추가")).toBeNull();

    cleanup();
    useLocaleStore.getState().setLanguage("ko");
    renderWithClient(
      <PickerTrigger
        providerId="unlisted-provider"
        provider={undefined}
        resolved={{ model: undefined, followsDefault: false, missing: null }}
        modelId={null}
        effort={null}
        levels={[]}
        placeholder="모델"
        ready
      />,
      createMockClient(),
    );
    expect(screen.getByText("unlisted-provider · 기본 모델")).toBeTruthy();
  });

  it("exposes session panel for pm/worker sessions and localizes search, inbox, and usage labels", async () => {
    const { makeSession } = await loadBaseSnapshot();
    expect(
      hasSessionPanel(
        makeSession({ id: "pm-panel", role: "pm", worktreePath: null, rootThreadId: "t1" }),
      ),
    ).toBe(true);
    expect(
      hasSessionPanel(
        makeSession({ id: "worker-panel", role: "worker", worktreePath: null, rootThreadId: "t2" }),
      ),
    ).toBe(true);
    expect(
      hasSessionPanel(
        makeSession({ id: "orch", role: "orchestrator", worktreePath: null, rootThreadId: "t3" }),
      ),
    ).toBe(false);
    expect(hitKindLabel({ kind: "assistant_message" }, "ko")).toBe("답변");
    expect(hitKindLabel({ kind: "user_message" }, "ko")).toBe("요청");
    expect(hitKindLabel({ kind: "assistant_message" }, "en")).toBe("Reply");
    expect(hitKindLabel({ kind: "user_message" }, "en")).toBe("Prompt");
    expect(inboxKindLabel("approval", "ko")).toBe("승인");
    expect(inboxKindLabel("pr_review", "ko")).toBe("머지");
    expect(inboxKindLabel("approval", "en")).toBe("approval");
    expect(
      quotaHeading(
        {
          provider: "codex",
          windowId: "custom",
          label: "Weekly",
          usedPercent: 15,
          resetsAt: null,
          observedAt: "2026-12-28T00:00:00Z",
          usedPercentAt: "2026-12-28T00:00:00Z",
          stale: false,
          status: "ok",
          windowMinutes: 10080,
        },
        "ko",
      ),
    ).toBe("이번 주");
  });

  it("shows localized hit kind badges on mobile search, localized effort tooltip, Korean inbox inspector kind, and keeps embedded PM /btw side-chat-only", async () => {
    setMatchMediaPhone(true);
    const { client, makeProject, makeSession, makeSnapshot } = await loadBaseSnapshot();
    const p1 = makeProject("p1", "Alpha");
    const s1 = makeSession({ id: "s-hit-1", projectId: "p1", title: "Search Hit Session" });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(makeSnapshot([p1], [s1]));
    vi.spyOn(client, "searchTranscripts").mockResolvedValue({
      query: "deploy",
      hits: [
        {
          sessionId: "s-hit-1",
          itemId: "i-reply",
          threadId: "t-1",
          anchorItemId: "i-reply",
          kind: "assistant_message",
          snippet: "deploy finished cleanly",
          createdAt: "2026-12-28T09:00:00Z",
        },
        {
          sessionId: "s-hit-1",
          itemId: "i-prompt",
          threadId: "t-1",
          anchorItemId: "i-prompt",
          kind: "user_message",
          snippet: "please deploy now",
          createdAt: "2026-12-28T08:59:00Z",
        },
      ],
      nextCursor: null,
    });

    renderWithClient(<SearchPage q="deploy" filters={{}} />, client, { withRouter: true });
    expect((await screen.findByTestId("search-hit-kind-i-reply")).textContent).toBe("답변");
    expect(screen.getByTestId("search-hit-kind-i-prompt").textContent).toBe("요청");

    cleanup();
    renderWithClient(
      <EffortColumn
        modelLabel="Default (recommended)"
        levels={["low", "high"]}
        value="low"
        onPick={() => {}}
        onBack={() => {}}
      />,
      client,
    );
    expect(screen.getByText("기본값").getAttribute("title")).toBe("기본값");

    cleanup();
    setMatchMediaPhone(false);
    const inboxClient = createMockClient();
    const base = await inboxClient.getSnapshot();
    const prItem = base.inbox.find((entry) => entry.id === "ib-pr")!;
    vi.spyOn(inboxClient, "getSnapshot").mockResolvedValue({ ...base, inbox: [prItem] });
    vi.spyOn(inboxClient, "listConflicts").mockResolvedValue([]);
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ approvals: [] })));

    renderWithClient(<InboxPage focusItemId={prItem.id} />, inboxClient, { withRouter: true });
    const inspector = await screen.findByTestId("inbox-inspector");
    expect(within(inspector).queryByText("pr_review")).toBeNull();
    expect(within(inspector).getAllByText("머지").length).toBeGreaterThanOrEqual(2);
    vi.unstubAllGlobals();

    cleanup();
    const pmClient = createMockClient();
    const pmSession = makeSession({
      id: "pm-embedded",
      projectId: "p1",
      role: "pm",
      worktreePath: null,
      rootThreadId: "t-pm",
    });
    const sideSession = makeSession({
      id: "side-embedded",
      projectId: "p1",
      role: "agent",
      purpose: "side_chat",
      parentSessionId: "pm-embedded",
      rootThreadId: "t-side",
    });
    vi.spyOn(pmClient, "getSnapshot").mockResolvedValue(
      makeSnapshot([p1], [pmSession, sideSession]),
    );
    vi.spyOn(pmClient, "getSessionSnapshot").mockResolvedValue({
      session: sideSession,
      threads: [],
      turns: [],
      items: [],
      pendingApprovals: [],
      pendingQuestions: [],
    } as never);
    useLayoutStore.getState().openSideChat("pm-embedded", "side-embedded");
    useLayoutStore.getState().openRightTab("details");
    renderWithClient(<RightPanel sessionId="pm-embedded" width={420} />, pmClient, {
      withRouter: true,
    });
    await screen.findByTestId("side-chat-panel");
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    expect(screen.queryByRole("tab", { name: "변경" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "세부 정보" })).toBeNull();
    useLayoutStore.getState().closeSideChat();
  });
});
