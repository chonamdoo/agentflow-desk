import type { Project, ProviderInfo, Session, Snapshot } from "@codeden/contracts";
import { cleanup, fireEvent, screen, within } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  localizeModelDescription,
  localizeModelLabel,
} from "@/components/composer/model-picker/logic";
import { ModelList } from "@/components/composer/model-picker/model-list";
import { PickerTrigger } from "@/components/composer/model-picker/trigger";
import { SessionsList } from "@/components/project/lists";
import { Sidebar } from "@/components/shell/sidebar/sidebar";
import { createMockClient } from "@/lib/api/mock";
import { providers as mockProviders } from "@/lib/api/mock/fixtures/world";
import { activeSessions, comparePinnedSessions } from "@/lib/session-filter";
import { ProjectsListPage } from "@/routes/projects";
import { SearchPage } from "@/routes/search";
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

  it("renders dedicated mobile projects list page with pinned project conversations only", async () => {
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
    vi.spyOn(client, "getSnapshot").mockResolvedValue(
      makeSnapshot([p1], [pinnedProj, pinnedGen]),
    );

    renderWithClient(<ProjectsListPage />, client, { withRouter: true });
    const pinnedSection = await screen.findByTestId("projects-pinned-conversations-section");
    expect(within(pinnedSection).getByTestId("projects-pinned-row-s-pp")).toBeTruthy();
    expect(within(pinnedSection).queryByTestId("projects-pinned-row-s-pg")).toBeNull();
    expect(screen.getByTestId("projects-list-item-p1")).toBeTruthy();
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
    expect(
      localizeModelDescription("Opus 5.5 · Best for everyday, complex tasks", "ko"),
    ).toBe("Opus 5.5 · 일상적이고 복잡한 작업에 가장 좋아요");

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
});
