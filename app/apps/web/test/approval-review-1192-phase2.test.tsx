import type {
  InboxItem,
  ItemOf,
  Project,
  Session,
  SessionSnapshot,
  Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { createAppRouter } from "@/router";
import { HomePage } from "@/routes/home";
import { InboxPage } from "@/routes/inbox";
import { SessionPage } from "@/routes/session";
import { getDraft, useComposerStore } from "@/stores/composer";
import { clearScopedComposerDraftStorage } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

function makeTestProject(baseSnap: Snapshot, id: string, name: string): Project {
  const tpl = baseSnap.projects[0];
  if (!tpl) throw new Error("expected template project in mock snapshot");
  return { ...tpl, id, name };
}

function makeTestSessionSnapshot(
  session: Session,
  item: ItemOf<"approval_request">,
): SessionSnapshot {
  const rootThread = {
    id: "t-root",
    sessionId: session.id,
    parentThreadId: null,
    parentItemId: null,
    title: null,
    agentType: null,
    createdAt: "2026-12-15T00:00:00.000Z",
  };
  return {
    seq: 1,
    session: { ...session, rootThreadId: "t-root" },
    threads: [rootThread],
    turns: [
      {
        id: "turn-1",
        sessionId: session.id,
        threadId: "t-root",
        status: "running",
        startedAt: "2026-12-15T00:00:00.000Z",
        rowId: 1,
        completedAt: null,
        error: null,
      },
    ],
    items: [
      {
        sessionId: session.id,
        threadId: "t-root",
        turnId: "turn-1",
        position: 0,
        item,
        createdAt: "2026-12-15T00:00:00.000Z",
        updatedAt: "2026-12-15T00:00:00.000Z",
      },
    ],
    earlierTurns: 0,
  };
}

afterEach(() => {
  useComposerStore.setState({ drafts: {}, pendingFocus: null, focusToken: 0 });
  useTranscriptsStore.setState({ byId: {} });
  useConnectionStore.setState({
    auth: "unknown",
    draftScope: null,
    checkingDrafts: false,
    hostInstanceId: null,
    accountScope: null,
    disconnected: false,
  });
  window.sessionStorage.clear();
  vi.restoreAllMocks();
});

function makeApprovalInboxItem(overrides: Partial<InboxItem> = {}): InboxItem {
  const id = overrides.id ?? "ib-apr-1";
  return {
    id,
    kind: "approval",
    status: "open",
    priority: "high",
    notify: "needs_you",
    projectId: "p-phase2",
    sessionId: "sess-phase2",
    threadId: null,
    itemId: "item-apr-1",
    requestId: "req-phase2-1",
    title: "파일 변경 승인 요청",
    body: "src/app.tsx 수정 승인 필요",
    issue: null,
    pr: null,
    resolution: null,
    resolvedAt: null,
    automationRunId: null,
    attempts: 0,
    createdAt: "2026-12-15T00:00:00Z",
    updatedAt: "2026-12-15T00:00:00Z",
    ...overrides,
  };
}

function makeApprovalTranscriptItem(
  overrides: Partial<ItemOf<"approval_request">> = {},
): ItemOf<"approval_request"> {
  return {
    id: overrides.id ?? "item-apr-1",
    kind: "approval_request",
    status: "in_progress",
    requestId: overrides.requestId ?? "req-phase2-1",
    action: overrides.action ?? "file_change",
    title: overrides.title ?? "Edit src/app.tsx",
    paths: overrides.paths ?? ["src/app.tsx"],
    toolName: overrides.toolName ?? "Edit",
    toolInput: overrides.toolInput ?? {
      file_path: "src/app.tsx",
      old_string: "const v = 1;",
      new_string: "const v = 2;",
    },
    options: ["allow_once", "deny"],
    ...overrides,
  };
}

describe("#1192 Web Phase 2: routes/inbox & routes/home wiring", () => {
  it("deduplicates duplicate approval requests in InboxPage, renders ApprovalReviewDetail, and handles narrow back focus restore", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-phase2", "Phase2Repo");
    const session: Session = makeSession({
      id: "sess-phase2",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Phase2 Agent",
      purpose: "Phase2 Agent",
      workKey: "task:phase2-1",
      status: "waiting",
    });
    const dupOlder = makeApprovalInboxItem({
      id: "ib-dup-old",
      updatedAt: "2026-12-15T00:00:01Z",
    });
    const dupNewer = makeApprovalInboxItem({
      id: "ib-dup-new",
      updatedAt: "2026-12-15T00:00:05Z",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [session],
      inbox: [dupOlder, dupNewer],
    };
    const transcriptItem = makeApprovalTranscriptItem();
    const client = {
      ...base,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async () => makeTestSessionSnapshot(session, transcriptItem),
    };

    renderWithClient(<InboxPage />, client, { withRouter: true });

    await screen.findByTestId("approval-review-detail");
    expect(document.getElementById("inbox-item-ib-dup-new")).toBeTruthy();
    expect(document.getElementById("inbox-item-ib-dup-old")).toBeNull();

    const openDetailBtn = screen.getByTestId("inbox-open-detail-ib-dup-new");
    openDetailBtn.focus();
    fireEvent.click(openDetailBtn);

    const backBtn = await screen.findByTestId("inbox-detail-back-btn");
    fireEvent.click(backBtn);
    await waitFor(() => {
      expect(screen.queryByTestId("inbox-detail-back-btn")).toBeNull();
    });
  });

  it("shows ambiguous-ID fallback in InboxPage and returns safely to list on fallback click", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-amb", "AmbRepo");
    const ambiguousItem = makeApprovalInboxItem({
      id: "ib-amb-1",
      projectId: project.id,
      sessionId: "sess-missing-unknown",
      requestId: "req-amb-1",
      title: "모호 식별자 승인",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [],
      inbox: [ambiguousItem],
    };
    const client = {
      ...base,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
    };

    renderWithClient(<InboxPage />, client, { withRouter: true });
    const fallback = await screen.findByTestId("approval-review-ambiguous-fallback");
    expect(fallback.textContent).toContain("session_not_uniquely_resolved");
    const backToList = screen.getByTestId("approval-review-fallback-btn");
    fireEvent.click(backToList);
    expect(screen.getByTestId("inbox-inspector")).toBeTruthy();
  });

  it("fills original session composer draft from InboxPage ApprovalReviewDetail without auto-reject or auto-send", async () => {
    const base = createMockClient();
    const respondSpy = vi.spyOn(base, "respond");
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-rev", "RevRepo");
    const session: Session = makeSession({
      id: "sess-rev",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Rev Agent",
      purpose: "Rev Agent",
      workKey: "task:rev-1",
      status: "waiting",
    });
    const item = makeApprovalInboxItem({
      id: "ib-rev-1",
      projectId: project.id,
      sessionId: session.id,
      requestId: "req-rev-1",
      itemId: "item-rev-1",
    });
    const transcriptItem = makeApprovalTranscriptItem({
      id: "item-rev-1",
      requestId: "req-rev-1",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [session],
      inbox: [item],
    };
    const client = {
      ...base,
      respond: respondSpy,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async () => makeTestSessionSnapshot(session, transcriptItem),
    };

    renderWithClient(<InboxPage />, client, { withRouter: true });
    const detail = await screen.findByTestId("approval-review-detail");
    const revInput = within(detail).getByTestId("approval-revision-input");
    fireEvent.change(revInput, { target: { value: "문서만 수정하고 코드 파일은 제외해 주세요" } });
    fireEvent.click(within(detail).getByTestId("approval-revision-fill-btn"));

    await waitFor(() => {
      const draft = getDraft(useComposerStore.getState(), session.id);
      expect(draft.text).toContain("[수정 요청 · req-rev-1]");
      expect(draft.text).toContain("문서만 수정하고 코드 파일은 제외해 주세요");
    });
    expect(respondSpy).not.toHaveBeenCalled();
  });

  it("prioritizes deduped open approvals above starter suggestions on HomePage and protects active drafts", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-home-apr", "HomeAprRepo");
    const session: Session = makeSession({
      id: "sess-home-apr",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Home Agent",
      purpose: "Home Agent",
      workKey: "task:home-apr",
      status: "waiting",
    });
    const dupA = makeApprovalInboxItem({
      id: "ib-home-old",
      projectId: project.id,
      sessionId: session.id,
      requestId: "req-home-1",
      title: "홈 우선 승인 요청",
      updatedAt: "2026-12-15T00:00:01Z",
    });
    const dupB = makeApprovalInboxItem({
      id: "ib-home-new",
      projectId: project.id,
      sessionId: session.id,
      requestId: "req-home-1",
      title: "홈 우선 승인 요청",
      updatedAt: "2026-12-15T00:00:09Z",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [session],
      roleSessions: { orchestrator: null, pms: {} },
      inbox: [dupA, dupB],
    };
    const client = {
      ...base,
      getSnapshot: async () => snap,
    };

    renderWithClient(<HomePage />, client, { withRouter: true });

    const pendingSection = await screen.findByTestId("home-pending-approvals");
    const starterBtn = await screen.findByTestId("home-starter-writing");
    expect(
      pendingSection.compareDocumentPosition(starterBtn) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();

    expect(pendingSection.textContent).toContain("확인이 필요한 요청 · 1");
    expect(within(pendingSection).getByTestId("home-pending-approvals-all-link")).toBeTruthy();
    expect(
      within(pendingSection).getByTestId("home-pending-approval-row-ib-home-new"),
    ).toBeTruthy();
    expect(
      within(pendingSection).queryByTestId("home-pending-approval-row-ib-home-old"),
    ).toBeNull();

    const composer = screen.getByRole("textbox");
    act(() => {
      fireEvent.change(composer, { target: { value: "작성 중인 초안 문장" } });
    });
    expect(await screen.findByTestId("home-draft-protected-notice")).toBeTruthy();
  });

  it("R6 synthetic UI stress (strictly separate from server LIMIT 200): handles 1,000 identical-title requests distinctly without mixing target IDs", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-1000", "Synthetic1000Repo");
    const session: Session = makeSession({
      id: "sess-1000",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Synthetic Agent",
      purpose: "Synthetic Agent",
      workKey: "task:synth-1000",
      status: "waiting",
    });
    const syntheticItems: InboxItem[] = Array.from({ length: 1000 }, (_, i) =>
      makeApprovalInboxItem({
        id: `ib-synth-${i}`,
        projectId: project.id,
        sessionId: session.id,
        requestId: `req-synth-${i}`,
        itemId: `item-synth-${i}`,
        title: "동일 제목 승인 요청",
        createdAt: `2026-12-15T00:${String(Math.floor(i / 60)).padStart(2, "0")}:${String(i % 60).padStart(2, "0")}Z`,
        updatedAt: `2026-12-15T00:${String(Math.floor(i / 60)).padStart(2, "0")}:${String(i % 60).padStart(2, "0")}Z`,
      }),
    );
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [session],
      inbox: syntheticItems,
    };
    const client = {
      ...base,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async () => ({
        seq: 1,
        session: { ...session, rootThreadId: "t-root" },
        threads: [],
        turns: [],
        items: [],
        earlierTurns: 0,
      }),
    };

    renderWithClient(<InboxPage focusItemId="ib-synth-999" />, client, { withRouter: true });
    const missingDetail = await screen.findByTestId("approval-review-missing-detail");
    expect(missingDetail.textContent).toContain("req-synth-999");
    expect(document.getElementById("inbox-item-ib-synth-999")?.dataset.focused).toBe("true");
  });

  it("focuses the matching session composer once after navigating from InboxPage approval revision handoff and does not steal focus on later navigation", async () => {
    if (!Element.prototype.scrollTo) {
      Element.prototype.scrollTo = () => {};
    }
    vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    const base = createMockClient();
    const respondSpy = vi.spyOn(base, "respond");
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-rev-nav", "RevNavRepo");
    const session: Session = makeSession({
      id: "sess-rev-nav",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Rev Nav Agent",
      purpose: "Rev Nav Agent",
      workKey: "task:rev-nav-1",
      status: "waiting",
    });
    const item = makeApprovalInboxItem({
      id: "ib-rev-nav-1",
      projectId: project.id,
      sessionId: session.id,
      requestId: "req-rev-nav-1",
      itemId: "item-rev-nav-1",
    });
    const transcriptItem = makeApprovalTranscriptItem({
      id: "item-rev-nav-1",
      requestId: "req-rev-nav-1",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [session],
      inbox: [item],
    };
    const client = {
      ...base,
      respond: respondSpy,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async () => makeTestSessionSnapshot(session, transcriptItem),
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createAppRouter(createMemoryHistory({ initialEntries: ["/inbox"] }));

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const detail = await screen.findByTestId("approval-review-detail");
    fireEvent.change(within(detail).getByTestId("approval-revision-input"), {
      target: { value: "문서만 반영하고 코드는 유지해 주세요" },
    });
    fireEvent.click(within(detail).getByTestId("approval-revision-fill-btn"));

    const composer = (await screen.findByRole("combobox")) as HTMLTextAreaElement;
    await waitFor(() => {
      expect(router.state.location.pathname).toBe(`/sessions/${session.id}`);
      expect(document.activeElement).toBe(composer);
    });
    expect(composer.value).toContain("[수정 요청 · req-rev-nav-1]");
    expect(composer.value).toContain("문서만 반영하고 코드는 유지해 주세요");
    expect(composer.selectionStart).toBe(composer.value.length);
    expect(composer.selectionEnd).toBe(composer.value.length);
    expect(useComposerStore.getState().pendingFocus).toBeNull();
    expect(respondSpy).not.toHaveBeenCalled();

    await act(async () => {
      await router.navigate({ to: "/inbox" });
    });
    await screen.findByTestId("approval-review-detail");

    await act(async () => {
      await router.navigate({
        to: "/sessions/$sessionId",
        params: { sessionId: session.id },
      });
    });
    const revisitedComposer = (await screen.findByRole("combobox")) as HTMLTextAreaElement;
    expect(document.activeElement).not.toBe(revisitedComposer);
  });

  it("focuses an already-mounted session composer when filling a revision draft from an inline ApprovalCard", async () => {
    if (!Element.prototype.scrollTo) {
      Element.prototype.scrollTo = () => {};
    }
    vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(800);
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-inline", "InlineRepo");
    const session: Session = makeSession({
      id: "sess-inline",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Inline Agent",
      purpose: "Inline Agent",
      workKey: "task:inline-1",
      status: "waiting",
    });
    const transcriptItem = makeApprovalTranscriptItem({
      id: "item-inline-1",
      requestId: "req-inline-1",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [session],
      inbox: [],
    };
    const client = {
      ...base,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async () => makeTestSessionSnapshot(session, transcriptItem),
    };

    renderWithClient(<SessionPage sessionId={session.id} />, client, { withRouter: true });

    const card = await screen.findByTestId("approval-card-req-inline-1");
    const composer = (await screen.findByRole("combobox")) as HTMLTextAreaElement;
    fireEvent.change(within(card).getByTestId("approval-revision-input"), {
      target: { value: "인라인 수정 요청" },
    });
    fireEvent.click(within(card).getByTestId("approval-revision-fill-btn"));

    await waitFor(() => {
      expect(document.activeElement).toBe(composer);
    });
    expect(composer.value).toContain("[수정 요청 · req-inline-1] 인라인 수정 요청");
    expect(composer.selectionStart).toBe(composer.value.length);
    expect(composer.selectionEnd).toBe(composer.value.length);
    expect(useComposerStore.getState().pendingFocus).toBeNull();
  });

  it("never steals focus on another session, expires pending focus on other routes, and clears stale state across profile scope changes", async () => {
    if (!Element.prototype.scrollTo) {
      Element.prototype.scrollTo = () => {};
    }
    vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-scope", "ScopeRepo");
    const targetSession: Session = makeSession({
      id: "sess-target",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Target Agent",
      purpose: "Target Agent",
      workKey: "task:target",
      status: "waiting",
    });
    const otherSession: Session = makeSession({
      id: "sess-other",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Other Agent",
      purpose: "Other Agent",
      workKey: "task:other",
      status: "waiting",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [targetSession, otherSession],
      inbox: [],
    };
    const client = {
      ...base,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async (sid: string) =>
        makeTestSessionSnapshot(
          sid === targetSession.id ? targetSession : otherSession,
          makeApprovalTranscriptItem({ id: `item-${sid}`, requestId: `req-${sid}` }),
        ),
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createAppRouter(createMemoryHistory({ initialEntries: ["/inbox"] }));

    const { unmount } = render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByTestId("inbox-filter-bar");

    act(() => {
      useComposerStore.getState().requestPendingFocus(targetSession.id, "approval_revision");
    });
    expect(useComposerStore.getState().pendingFocus?.draftKey).toBe(targetSession.id);

    await act(async () => {
      await router.navigate({
        to: "/sessions/$sessionId",
        params: { sessionId: otherSession.id },
      });
    });
    const otherComposer = (await screen.findByRole("combobox")) as HTMLTextAreaElement;
    expect(useComposerStore.getState().pendingFocus).toBeNull();
    expect(document.activeElement).not.toBe(otherComposer);

    await act(async () => {
      await router.navigate({
        to: "/sessions/$sessionId",
        params: { sessionId: targetSession.id },
      });
    });
    const targetComposer = (await screen.findByRole("combobox")) as HTMLTextAreaElement;
    expect(document.activeElement).not.toBe(targetComposer);

    unmount();

    act(() => {
      useConnectionStore.setState({
        auth: "ok",
        draftScope: {
          origin: "http://localhost:3000",
          hostEnvironmentId: "host-a",
          accountScope: "acct-a",
          deviceId: "dev-1",
        },
        hostInstanceId: "host-a",
        accountScope: "acct-a",
        checkingDrafts: false,
      });
      useComposerStore.getState().requestPendingFocus(targetSession.id, "approval_revision");
    });
    expect(useComposerStore.getState().pendingFocus?.draftKey).toBe(targetSession.id);

    act(() => {
      useConnectionStore.setState({
        auth: "ok",
        draftScope: {
          origin: "http://localhost:3000",
          hostEnvironmentId: "host-a",
          accountScope: "acct-b",
          deviceId: "dev-1",
        },
        hostInstanceId: "host-a",
        accountScope: "acct-b",
      });
    });
    expect(useComposerStore.getState().pendingFocus).toBeNull();

    act(() => {
      useComposerStore.getState().requestPendingFocus(targetSession.id, "approval_revision");
    });
    expect(useComposerStore.getState().pendingFocus?.draftKey).toBe(targetSession.id);

    act(() => {
      clearScopedComposerDraftStorage();
    });
    expect(useComposerStore.getState().pendingFocus).toBeNull();
  });

  it("expires non-null pending focus when superseded by global focus() before navigating to the target session", async () => {
    if (!Element.prototype.scrollTo) {
      Element.prototype.scrollTo = () => {};
    }
    vi.spyOn(window, "scrollTo").mockImplementation(() => {});
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const project = makeTestProject(baseSnap, "p-global-focus", "GlobalFocusRepo");
    const targetSession: Session = makeSession({
      id: "sess-global-focus",
      projectId: project.id,
      role: "agent",
      provider: "claude",
      title: "Global Focus Agent",
      purpose: "Global Focus Agent",
      workKey: "task:global-focus",
      status: "waiting",
    });
    const snap: Snapshot = {
      ...baseSnap,
      projects: [project],
      sessions: [targetSession],
      inbox: [],
    };
    const client = {
      ...base,
      getSnapshot: async () => snap,
      listConflicts: async () => [],
      getSessionSnapshot: async () =>
        makeTestSessionSnapshot(
          targetSession,
          makeApprovalTranscriptItem({
            id: `item-${targetSession.id}`,
            requestId: `req-${targetSession.id}`,
          }),
        ),
    };
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const router = createAppRouter(createMemoryHistory({ initialEntries: ["/inbox"] }));

    render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByTestId("inbox-filter-bar");

    act(() => {
      useComposerStore.getState().requestPendingFocus(targetSession.id, "approval_revision");
    });
    expect(useComposerStore.getState().pendingFocus).not.toBeNull();
    expect(useComposerStore.getState().pendingFocus?.draftKey).toBe(targetSession.id);

    act(() => {
      useComposerStore.getState().focus();
    });
    expect(useComposerStore.getState().pendingFocus).toBeNull();
    expect(useComposerStore.getState().focusToken).toBe(1);

    await act(async () => {
      await router.navigate({
        to: "/sessions/$sessionId",
        params: { sessionId: targetSession.id },
      });
    });
    const targetAfterGlobalFocus = (await screen.findByRole("combobox")) as HTMLTextAreaElement;
    expect(document.activeElement).not.toBe(targetAfterGlobalFocus);
  });
});
