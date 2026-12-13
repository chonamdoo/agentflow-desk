import type {
  GithubIssue,
  GithubIssueDetails,
  GithubIssuesResponse,
  InboxItem,
  Project,
  Session,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getStarterCopy, selectLinkedIssueStarters } from "@/lib/new-session-starters";
import { NewSessionPage } from "@/routes/new-session";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

const PROJECT = "p-storefront";
const OTHER_PROJECT = "p-billing";
const LOCAL_PROJECT = "p-notes";
const KEY = newSessionDraftKey(PROJECT);
const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

function pasteImage(target: HTMLElement) {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], "image.png", { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

function makeIssue(overrides: Partial<GithubIssue> & { number: number }): GithubIssue {
  const now = new Date().toISOString();
  return {
    projectId: PROJECT,
    title: `Issue ${overrides.number}`,
    state: "open",
    url: `https://github.com/hearth-co/storefront/issues/${overrides.number}`,
    labels: [],
    author: "dev",
    body: "SENSITIVE_ISSUE_BODY_MUST_NOT_APPEAR",
    comments: 2,
    createdAt: now,
    updatedAt: now,
    closedAt: null,
    stateReason: null,
    sessionIds: [],
    ...overrides,
  };
}

function makeVerifiedGithubResponse(
  issues: GithubIssue[],
  overrides?: Partial<GithubIssuesResponse>,
): GithubIssuesResponse {
  const now = new Date().toISOString();
  return {
    connection: { connected: true, source: "gh", login: "octocat", message: null },
    sync: {
      projectId: PROJECT,
      lastSyncAt: now,
      lastError: null,
      intervalMs: 60_000,
      nextSyncAt: now,
    },
    issues,
    ...overrides,
  };
}

function createVerifiedIssueClient(opts?: {
  issues?: GithubIssue[];
  responseOverrides?: Partial<GithubIssuesResponse>;
  issueDetailFn?: (projectId: string, number: number) => Promise<GithubIssueDetails>;
  startSession?: CodeDenClient["startSession"];
  extraSessions?: Session[];
  extraInbox?: InboxItem[];
}) {
  const base = createMockClient();
  const issues = opts?.issues ?? [
    makeIssue({ number: 142, title: "Checkout flaky test; rm -rf / && <script>alert(1)</script>" }),
    makeIssue({ number: 139, title: "Product search filters" }),
    makeIssue({ number: 999, title: "Unrelated open issue" }),
  ];
  const startSession =
    opts?.startSession ??
    vi.fn<CodeDenClient["startSession"]>(async () => ({ status: "started", sessionId: "s-new" }));
  const syncSpy = vi.fn(base.github.sync);
  const issueSpy = vi.fn(
    opts?.issueDetailFn ??
      (async (projectId: string, number: number): Promise<GithubIssueDetails> => {
        const found = issues.find((item) => item.projectId === projectId && item.number === number);
        if (!found) throw new Error("Issue not found");
        return { ...found, recentComments: [] };
      }),
  );
  const client: CodeDenClient = {
    ...base,
    startSession,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return {
        ...snap,
        sessions: opts?.extraSessions ? [...snap.sessions, ...opts.extraSessions] : snap.sessions,
        inbox: opts?.extraInbox ? [...snap.inbox, ...opts.extraInbox] : snap.inbox,
      };
    },
    github: {
      ...base.github,
      issues: vi.fn(async () => makeVerifiedGithubResponse(issues, opts?.responseOverrides)),
      issue: issueSpy,
      sync: syncSpy,
    },
  };
  return { client, startSession, syncSpy, issueSpy };
}

async function openInRouter(client: CodeDenClient, initialProjectId = PROJECT) {
  const root = createRootRoute({ component: Outlet });
  const projectRoute = createRoute({
    getParentRoute: () => root,
    path: "/projects/$projectId/new",
    component: function RouteView() {
      const { projectId } = projectRoute.useParams();
      return <NewSessionPage projectId={projectId} />;
    },
  });
  const sessionRoute = createRoute({
    getParentRoute: () => root,
    path: "/sessions/$sessionId",
    component: function SessionView() {
      const { sessionId } = sessionRoute.useParams();
      return <p data-testid="opened-session-view">{sessionId}</p>;
    },
  });
  const router = createRouter({
    routeTree: root.addChildren([projectRoute, sessionRoute]),
    history: createMemoryHistory({
      initialEntries: [`/projects/${initialProjectId}/new`],
    }),
  });
  render(
    <ClientProvider client={client}>
      <QueryClientProvider
        client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
      >
        <TooltipProvider>
          <RouterProvider router={router} />
        </TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
  await screen.findByTestId("new-session");
  return { router };
}

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.setState({ language: "ko" });
  useComposerStore.setState({ drafts: {}, focusToken: 0 });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  useConnectionStore.setState({
    disconnected: false,
    auth: "ok",
    hostMode: "normal",
  });
  Object.defineProperty(window.navigator, "onLine", {
    configurable: true,
    value: true,
  });
});

describe("selectLinkedIssueStarters pure filtering, deduplication and ranking", () => {
  it("filters to verified open explicitly linked issues, deduplicates, ranks and caps at 3", async () => {
    const base = createMockClient();
    const snap = await base.getSnapshot();
    const project = snap.projects.find((p) => p.id === PROJECT) as Project;
    const baseSession = snap.sessions.find((s) => s.id === "s-checkout") as Session;
    const nowMs = Date.parse("2026-12-13T10:00:00.000Z");
    const syncAt = "2026-12-13T09:55:00.000Z";

    const sessions: Session[] = [
      {
        ...baseSession,
        id: "s-open-low",
        status: "idle",
        updatedAt: "2026-12-13T09:10:00.000Z",
        issue: { number: 11, url: "https://github.com/hearth-co/storefront/issues/11" },
      },
      {
        ...baseSession,
        id: "s-failed-1",
        status: "failed",
        updatedAt: "2026-12-13T09:20:00.000Z",
        issue: { number: 22, url: "https://github.com/hearth-co/storefront/issues/22" },
      },
      {
        ...baseSession,
        id: "s-waiting-old",
        status: "idle",
        updatedAt: "2026-12-13T09:05:00.000Z",
        issue: { number: 33, url: "https://github.com/hearth-co/storefront/issues/33" },
      },
      {
        ...baseSession,
        id: "s-waiting-new",
        status: "waiting",
        updatedAt: "2026-12-13T09:50:00.000Z",
        issue: { number: 33, url: "https://github.com/hearth-co/storefront/issues/33" },
      },
      {
        ...baseSession,
        id: "s-open-newer",
        status: "completed",
        updatedAt: "2026-12-13T09:40:00.000Z",
        issue: { number: 44, url: "https://github.com/hearth-co/storefront/issues/44" },
      },
      {
        ...baseSession,
        id: "s-closed-link",
        status: "waiting",
        updatedAt: "2026-12-13T09:54:00.000Z",
        issue: { number: 55, url: "https://github.com/hearth-co/storefront/issues/55" },
      },
      {
        ...baseSession,
        id: "s-wrong-repo",
        status: "waiting",
        updatedAt: "2026-12-13T09:54:00.000Z",
        issue: { number: 66, url: "https://github.com/other-org/other-repo/issues/66" },
      },
      {
        ...baseSession,
        id: "s-title-mention-only",
        status: "waiting",
        title: "Fix #77 from branch",
        branch: "fix/issue-77",
        workKey: "issue:77",
        issue: null,
      },
      {
        ...baseSession,
        id: "s-archived",
        status: "waiting",
        archivedAt: syncAt,
        issue: { number: 88, url: "https://github.com/hearth-co/storefront/issues/88" },
      },
    ];

    const issues: GithubIssue[] = [
      makeIssue({ number: 11, title: "Open issue 11" }),
      makeIssue({ number: 22, title: "Failed issue 22" }),
      makeIssue({ number: 33, title: "Waiting\n\tissue 33" }),
      makeIssue({ number: 44, title: "Open newer 44" }),
      makeIssue({ number: 55, title: "Closed issue 55", state: "closed", closedAt: syncAt }),
      makeIssue({ number: 66, title: "Same number in storefront 66" }),
      makeIssue({ number: 77, title: "Mentioned only in title 77" }),
      makeIssue({ number: 88, title: "Archived session issue 88" }),
      makeIssue({ number: 99, title: "Unlinked open issue 99" }),
    ];

    const result = selectLinkedIssueStarters({
      project,
      sessions,
      inbox: [],
      githubResponse: makeVerifiedGithubResponse(issues, {
        sync: {
          projectId: PROJECT,
          lastSyncAt: syncAt,
          lastError: null,
          intervalMs: 60_000,
          nextSyncAt: syncAt,
        },
      }),
      githubError: false,
      offline: false,
      nowMs,
    });

    expect(result.status).toBe("ready");
    expect(result.items.map((item) => item.number)).toEqual([33, 22, 44]);
    expect(result.items[0]?.reason).toBe("needs_confirmation");
    expect(result.items[0]?.title).toBe("Waiting issue 33");
    expect(result.items[0]?.sessions.map((s) => s.sessionId)).toEqual([
      "s-waiting-new",
      "s-waiting-old",
    ]);
    expect(result.items[1]?.reason).toBe("confirmed_failure");
    expect(result.items[2]?.reason).toBe("open_linked");
  });

  it("fails closed when sync is missing, stale, errored, disconnected, or offline", async () => {
    const base = createMockClient();
    const snap = await base.getSnapshot();
    const project = snap.projects.find((p) => p.id === PROJECT) as Project;
    const nowMs = Date.parse("2026-12-13T10:00:00.000Z");

    const stale = selectLinkedIssueStarters({
      project,
      sessions: snap.sessions,
      inbox: snap.inbox,
      githubResponse: makeVerifiedGithubResponse([makeIssue({ number: 142 })], {
        sync: {
          projectId: PROJECT,
          lastSyncAt: "2026-12-13T09:00:00.000Z",
          lastError: null,
          intervalMs: 60_000,
          nextSyncAt: null,
        },
      }),
      githubError: false,
      offline: false,
      nowMs,
    });
    expect(stale.status).toBe("unverified");
    expect(stale.items).toEqual([]);

    const missingSync = selectLinkedIssueStarters({
      project,
      sessions: snap.sessions,
      inbox: snap.inbox,
      githubResponse: makeVerifiedGithubResponse([makeIssue({ number: 142 })], { sync: null }),
      githubError: false,
      offline: false,
      nowMs,
    });
    expect(missingSync.status).toBe("unverified");
    expect(missingSync.items).toEqual([]);

    const disconnected = selectLinkedIssueStarters({
      project,
      sessions: snap.sessions,
      inbox: snap.inbox,
      githubResponse: makeVerifiedGithubResponse([makeIssue({ number: 142 })], {
        connection: { connected: false, source: null, login: null, message: "Not logged in" },
      }),
      githubError: false,
      offline: false,
      nowMs,
    });
    expect(disconnected.status).toBe("disconnected");
    expect(disconnected.items).toEqual([]);

    const offline = selectLinkedIssueStarters({
      project,
      sessions: snap.sessions,
      inbox: snap.inbox,
      githubResponse: makeVerifiedGithubResponse([makeIssue({ number: 142 })]),
      githubError: false,
      offline: true,
      nowMs,
    });
    expect(offline.status).toBe("offline");
    expect(offline.items).toEqual([]);
  });
});

describe("NewSessionPage starters, guide, draft protection, and issue separation", () => {
  it("shows guide and starter cards on a local project, fills draft only, and never sends on click", async () => {
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-new",
    }));
    const client: CodeDenClient = { ...createMockClient(), startSession };
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    expect(screen.getByText("무엇을 도와드릴까요?")).toBeTruthy();
    expect(screen.queryByTestId("starter-issues-section")).toBeNull();

    const guideBtn = screen.getByTestId("starter-card-guide");
    fireEvent.click(guideBtn);
    const guide = await screen.findByTestId("new-session-guide");
    expect(guide.textContent).toContain("@를 입력하면");
    expect(guide.textContent).toContain("/를 입력하면");

    fireEvent.click(screen.getByTestId("starter-guide-close"));
    expect(screen.queryByTestId("new-session-guide")).toBeNull();

    const runCard = screen.getByTestId("starter-card-run_project");
    fireEvent.click(runCard);
    fireEvent.click(runCard);

    const copy = getStarterCopy("ko");
    const expectedPrompt = copy.examples[0]?.prompt ?? "";
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(box.value).toBe(expectedPrompt);
    expect(box.selectionStart).toBe(expectedPrompt.length);
    expect(box.selectionEnd).toBe(expectedPrompt.length);
    expect(startSession).not.toHaveBeenCalled();
    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
  });

  it("protects existing draft text and attachments with confirmation and undo", async () => {
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-new",
    }));
    const client: CodeDenClient = { ...createMockClient(), startSession };
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "기존 사용자 메모" } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove image.png" });

    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(box.value).toBe("기존 사용자 메모");

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-keep"));
    expect(box.value).toBe("기존 사용자 메모");
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);

    fireEvent.click(screen.getByTestId("starter-card-plan_change"));
    const dialog2 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog2).getByTestId("starter-overwrite-append"));

    const planPrompt = getStarterCopy("ko").examples[1]?.prompt ?? "";
    expect(box.value).toBe(`기존 사용자 메모\n\n${planPrompt}`);
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);

    fireEvent.click(screen.getByTestId("starter-undo-replace"));
    expect(box.value).toBe("기존 사용자 메모");
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);
    expect(startSession).not.toHaveBeenCalled();
  });

  it("collapses during IME composition and preserves recovered drafts after remount", async () => {
    useComposerStore.getState().setText(newSessionDraftKey(LOCAL_PROJECT), "복구된 초안");
    const firstRender = renderWithClient(
      <NewSessionPage projectId={LOCAL_PROJECT} />,
      createMockClient(),
      { withRouter: true },
    );
    await screen.findByTestId("new-session");
    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
    expect((screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement).value).toBe(
      "복구된 초안",
    );
    firstRender.unmount();

    useComposerStore.setState({ drafts: {} });
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, createMockClient(), {
      withRouter: true,
    });
    await screen.findByTestId("new-session");
    const box = screen.getByRole("combobox", { name: "메시지" });
    fireEvent.compositionStart(box);
    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
    fireEvent.compositionEnd(box);
    expect(screen.getByTestId("new-session-starters-panel")).toBeTruthy();
  });

  it("separates read-only issue detail, previous session navigation, and safe issue question drafting", async () => {
    const { client, startSession, syncSpy } = createVerifiedIssueClient();
    const { router } = await openInRouter(client, PROJECT);

    const issueCard = await screen.findByTestId("starter-issue-card-142");
    expect(screen.queryByTestId("starter-issue-card-999")).toBeNull();
    expect(screen.getByTestId("new-session").textContent).not.toContain(
      "SENSITIVE_ISSUE_BODY_MUST_NOT_APPEAR",
    );

    fireEvent.click(issueCard);
    const detail = await screen.findByTestId("starter-issue-detail");
    expect(detail.textContent).toContain("hearth-co/storefront #142");
    expect(detail.textContent).not.toContain("SENSITIVE_ISSUE_BODY_MUST_NOT_APPEAR");
    expect(startSession).not.toHaveBeenCalled();
    expect(syncSpy).not.toHaveBeenCalled();

    fireEvent.click(within(detail).getByTestId("starter-draft-issue-question"));
    await waitFor(() => expect(screen.queryByTestId("starter-issue-detail")).toBeNull());

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    await waitFor(() =>
      expect(box.value).toBe(
        "이 프로젝트의 #142를 확인하고 재현 방법과 아직 모르는 점을 정리해 줘. 변경은 하지 마.",
      ),
    );
    expect(box.value).not.toContain("rm -rf");
    expect(box.value).not.toContain("<script>");
    expect(startSession).not.toHaveBeenCalled();

    fireEvent.change(box, { target: { value: "" } });
    fireEvent.click(await screen.findByTestId("starter-issue-card-142"));
    const detail2 = await screen.findByTestId("starter-issue-detail");
    fireEvent.click(within(detail2).getByTestId("starter-open-session-s-checkout"));
    await waitFor(() => expect(router.state.location.pathname).toBe("/sessions/s-checkout"));
    expect(startSession).not.toHaveBeenCalled();
  });

  it("discards a delayed issue check response when the user starts typing while waiting", async () => {
    const pendingIssue = Promise.withResolvers<GithubIssueDetails>();
    const { client, startSession } = createVerifiedIssueClient({
      issueDetailFn: () => pendingIssue.promise,
    });
    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("starter-issue-card-142"));
    const detail = await screen.findByTestId("starter-issue-detail");
    fireEvent.click(within(detail).getByTestId("starter-draft-issue-question"));

    act(() => {
      useComposerStore.getState().setText(KEY, "내가 직접 입력한 내용");
    });

    await act(async () => {
      pendingIssue.resolve({ ...makeIssue({ number: 142 }), recentComments: [] });
      await Promise.resolve();
    });

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(box.value).toBe("내가 직접 입력한 내용");
    expect(startSession).not.toHaveBeenCalled();
  });

  it("blocks drafting and sending when an issue closes after load while keeping the draft intact", async () => {
    let closed = false;
    const { client, startSession } = createVerifiedIssueClient({
      issueDetailFn: async (_pid, number) => ({
        ...makeIssue({
          number,
          state: closed ? "closed" : "open",
          closedAt: closed ? new Date().toISOString() : null,
        }),
        recentComments: [],
      }),
    });
    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("starter-issue-card-142"));
    const detail = await screen.findByTestId("starter-issue-detail");
    fireEvent.click(within(detail).getByTestId("starter-draft-issue-question"));
    await waitFor(() => expect(screen.queryByTestId("starter-issue-detail")).toBeNull());

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    await waitFor(() => expect(box.value).toContain("#142"));

    closed = true;
    fireEvent.keyDown(box, { key: "Enter" });

    const alert = await screen.findByTestId("starter-issue-send-blocked");
    expect(alert.textContent).toContain("#142");
    expect(startSession).not.toHaveBeenCalled();
    expect(box.value).toContain("#142");
  });

  it("rejects drafting inside issue detail when the issue closed before selection", async () => {
    const { client, startSession } = createVerifiedIssueClient({
      issueDetailFn: async (_pid, number) => ({
        ...makeIssue({
          number,
          state: "closed",
          closedAt: new Date().toISOString(),
        }),
        recentComments: [],
      }),
    });
    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    fireEvent.click(await screen.findByTestId("starter-issue-card-142"));
    const detail = await screen.findByTestId("starter-issue-detail");
    fireEvent.click(within(detail).getByTestId("starter-draft-issue-question"));

    const err = await within(detail).findByTestId("starter-issue-detail-error");
    expect(err.textContent).toContain("이미 닫혔거나");
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("");
    expect(startSession).not.toHaveBeenCalled();
  });

  it("protects attachment-only drafts and preserves attachments when confirmed", async () => {
    const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
      status: "started",
      sessionId: "s-new",
    }));
    const client: CodeDenClient = { ...createMockClient(), startSession };
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove image.png" });

    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-run_project"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).queryByTestId("starter-overwrite-append")).toBeNull();
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-replace"));

    expect(box.value).toBe(getStarterCopy("ko").examples[0]?.prompt);
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);
    expect(startSession).not.toHaveBeenCalled();
  });

  it("clears issue previews on project switch and shows fail-closed status when offline or unverified", async () => {
    const { client } = createVerifiedIssueClient({
      responseOverrides: { sync: null },
    });
    renderWithClient(<NewSessionPage projectId={PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const status = await screen.findByTestId("starter-issue-status");
    expect(status.getAttribute("data-issue-status")).toBe("unverified");
    expect(screen.queryByTestId("starter-issues-section")).toBeNull();

    act(() => {
      useConnectionStore.setState({ disconnected: true });
    });
    await waitFor(() =>
      expect(screen.getByTestId("starter-issue-status").getAttribute("data-issue-status")).toBe(
        "offline",
      ),
    );
    expect(screen.getByTestId("starter-card-guide")).toBeTruthy();

    useConnectionStore.setState({ disconnected: false });
    const { client: verified } = createVerifiedIssueClient();
    const { router } = await openInRouter(verified, PROJECT);
    await screen.findByTestId("starter-issue-card-142");
    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: OTHER_PROJECT },
      });
    });
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
  });

  it("keeps the usage guide readable while disabling draft actions under killSwitch or boot-hold", async () => {
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          projects: snap.projects.map((p) =>
            p.id === LOCAL_PROJECT ? { ...p, killSwitch: true } : p,
          ),
        };
      },
    };
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    expect(screen.getByTestId("starter-blocked-note")).toBeTruthy();
    expect((screen.getByTestId("starter-card-run_project") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("starter-card-guide") as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByTestId("starter-card-guide"));
    expect(await screen.findByTestId("new-session-guide")).toBeTruthy();
  });
});
