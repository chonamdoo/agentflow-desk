import {
  ProviderCapabilities,
  type StarterIssueItem,
  type StarterIssueRevalidationResponse,
  type StarterIssuesListResponse,
  type UserInputInit,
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
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ApiRequestError, ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { invalidateGithubQueries } from "@/lib/github-checks";
import {
  canApplyUndoDraft,
  getStarterCopy,
  isSessionDirectlyFailed,
  isStarterIssuesAllowedForMaterial,
  latestFailedStarterTurn,
  resolveStarterBlockKind,
  resolveStarterIssueNoticeKind,
  selectLatestProjectAgentSession,
} from "@/lib/new-session-starters";
import { NewSessionPage } from "@/routes/new-session";
import { PmPage } from "@/routes/pm";
import {
  getDraft,
  newSessionDraftKey,
  purgePersistedComposerDrafts,
  useComposerStore,
} from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
import { readComposerSelection, readComposerText, setComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

const capturedSendHandlers: Array<
  (input: UserInputInit, mode: "send" | "queue" | "steer") => void
> = [];

vi.mock("@/components/composer/composer", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/composer/composer")>();
  return {
    ...actual,
    Composer: (props: Parameters<typeof actual.Composer>[0]) => {
      capturedSendHandlers.push(props.onSend);
      return actual.Composer(props);
    },
  };
});

const GITHUB_PROJECT = "p-storefront";
const OTHER_PROJECT = "p-billing";
const LOCAL_PROJECT = "p-notes";
const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

function pasteImage(target: HTMLElement) {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], "image.png", { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

function createSpiedClient(overrides?: Partial<CodeDenClient>) {
  const base = createMockClient();
  const startSession = vi.fn<CodeDenClient["startSession"]>(async () => ({
    status: "started",
    sessionId: "s-new",
  }));
  const githubIssues = vi.fn(base.github.issues);
  const githubIssue = vi.fn(base.github.issue);
  const githubSync = vi.fn(base.github.sync);
  const client: CodeDenClient = {
    ...base,
    startSession,
    github: {
      ...base.github,
      issues: githubIssues,
      issue: githubIssue,
      sync: githubSync,
    },
    ...overrides,
  };
  return { client, startSession, githubIssues, githubIssue, githubSync };
}

function createIssueClient() {
  const item: StarterIssueItem = {
    repo: "acme/storefront",
    number: 918,
    title: "알림 중복 발송 확인",
    state: "open",
    reasonKind: "failed_work",
    lastActivityAt: "2026-12-14T00:00:00.000Z",
    latestSessionId: "s-918",
    latestSessionTitle: "알림 점검",
    linkedSessionCount: 1,
    linkSource: "session",
  };
  const listResult: StarterIssuesListResponse = {
    status: "ok",
    repo: item.repo,
    syncedAt: item.lastActivityAt,
    staleAfterSec: 900,
    items: [item],
  };
  const detailResult: StarterIssueRevalidationResponse = {
    valid: true,
    status: "ok",
    repo: item.repo,
    number: item.number,
    syncedAt: item.lastActivityAt,
    staleAfterSec: 900,
    item,
  };
  const list = vi.fn(async () => listResult);
  const revalidate = vi.fn(async () => detailResult);
  return {
    ...createSpiedClient({ starterIssues: { list, revalidate } }),
    list,
    revalidate,
    listResult,
    detailResult,
  };
}

async function openInRouter(client: CodeDenClient, initialProjectId = GITHUB_PROJECT) {
  const root = createRootRoute({ component: Outlet });
  const projectRoute = createRoute({
    getParentRoute: () => root,
    path: "/projects/$projectId/new",
    component: function RouteView() {
      const { projectId } = projectRoute.useParams();
      return <NewSessionPage projectId={projectId} />;
    },
  });
  const homeRoute = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => <p data-testid="home-route">Home</p>,
  });
  const router = createRouter({
    routeTree: root.addChildren([projectRoute, homeRoute]),
    history: createMemoryHistory({
      initialEntries: [`/projects/${initialProjectId}/new`],
    }),
  });
  const rendered = render(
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
  return { router, ...rendered };
}

beforeEach(() => {
  capturedSendHandlers.length = 0;
  localStorage.clear();
  useLocaleStore.setState({ language: "ko" });
  useComposerStore.setState({ drafts: {}, focusToken: 0 });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  useConnectionStore.setState({
    disconnected: false,
    auth: "ok",
    checkingDrafts: false,
    hostMode: "normal",
  });
  Object.defineProperty(window.navigator, "onLine", {
    configurable: true,
    value: true,
  });
});

describe("new-session-starters pure helpers", () => {
  it("distinguishes block kinds cleanly by precedence", () => {
    expect(
      resolveStarterBlockKind({
        policyMessage: "Policy denied",
        authLocked: true,
        killSwitch: true,
        archived: false,
        hostHeld: false,
        hasProvider: true,
      }),
    ).toBe("auth_locked");
    expect(
      resolveStarterBlockKind({
        policyMessage: "Policy denied",
        authLocked: false,
        killSwitch: true,
        archived: false,
        hostHeld: false,
        hasProvider: true,
      }),
    ).toBe("stopped_or_paused");
    expect(
      resolveStarterBlockKind({
        policyMessage: "Policy denied",
        authLocked: false,
        killSwitch: false,
        archived: false,
        hostHeld: false,
        hasProvider: true,
      }),
    ).toBe("policy_blocked");
    expect(
      resolveStarterBlockKind({
        policyMessage: null,
        authLocked: false,
        killSwitch: false,
        archived: false,
        hostHeld: false,
        hasProvider: false,
      }),
    ).toBe("no_provider");
    expect(
      resolveStarterBlockKind({
        policyMessage: null,
        authLocked: false,
        killSwitch: false,
        archived: false,
        hostHeld: false,
        hasProvider: true,
      }),
    ).toBeNull();
  });

  it("allows undo only when live draft matches applied snapshot and IME is inactive", () => {
    const undo = {
      projectId: LOCAL_PROJECT,
      previousText: "old",
      appliedText: "old\n\nnew",
      appliedAttachmentIds: ["a1"],
      appliedStarterIssue: null,
      generation: 3,
    };
    const matchingDraft = {
      text: "old\n\nnew",
      attachments: [
        {
          id: "a1",
          type: "file" as const,
          name: "a.txt",
          path: "/tmp/a.txt",
        },
      ],
    };
    const matching = {
      undo,
      liveDraft: matchingDraft,
      liveStarterIssue: null,
      isComposing: false,
      projectId: LOCAL_PROJECT,
      currentGeneration: 3,
    };
    expect(canApplyUndoDraft(matching)).toBe(true);
    expect(
      canApplyUndoDraft({
        ...matching,
        liveDraft: { ...matchingDraft, text: "old\n\nnew edited" },
      }),
    ).toBe(false);
    expect(canApplyUndoDraft({ ...matching, isComposing: true })).toBe(false);
    expect(canApplyUndoDraft({ ...matching, currentGeneration: 4 })).toBe(false);
    const issue = { repo: "acme/storefront", number: 918, title: "알림", syncedAt: null };
    expect(canApplyUndoDraft({ ...matching, undo: { ...undo, appliedStarterIssue: issue } })).toBe(
      false,
    );
  });

  it("separates starter-issue capability, offline, and permission block notices", async () => {
    const snap = await createMockClient().getSnapshot();
    const ghProject = snap.projects.find((p) => p.id === GITHUB_PROJECT);
    const localProject = snap.projects.find((p) => p.id === LOCAL_PROJECT);
    expect(ghProject).toBeTruthy();
    expect(localProject).toBeTruthy();
    if (!ghProject || !localProject) return;

    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        offline: false,
        blockKind: null,
        capabilityAvailable: false,
        loading: false,
        queryError: false,
        responseStatus: null,
        itemCount: 0,
      }),
    ).toBe("unsupported");
    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        offline: true,
        blockKind: null,
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: null,
        itemCount: 0,
      }),
    ).toBe("offline");
    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        offline: false,
        blockKind: "policy_blocked",
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: null,
        itemCount: 0,
      }),
    ).toBe("none");
    expect(
      resolveStarterIssueNoticeKind({
        project: localProject,
        offline: false,
        blockKind: null,
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: null,
        itemCount: 0,
      }),
    ).toBe("none");
  });
});

describe("NewSessionPage SC2 starters, guide, draft protection, and lifecycle guards", () => {
  it("never calls legacy GitHub issues/issue/sync APIs and gates starter-issues by capability", async () => {
    const { client, startSession, githubIssues, githubIssue, githubSync } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const status = await screen.findByTestId("starter-issue-status");
    expect(status.getAttribute("data-issue-status")).toBe("never_synced");
    expect(githubIssues).not.toHaveBeenCalled();
    expect(githubIssue).not.toHaveBeenCalled();
    expect(githubSync).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("fills draft only with caret at end on starter click, is idempotent on double-click, and never sends", async () => {
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    expect(screen.getByText("시작 예시")).toBeTruthy();
    expect(screen.queryByTestId("starter-issue-status")).toBeNull();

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

    const expectedPrompt = getStarterCopy("ko").examples[0]?.prompt ?? "";
    const box = screen.getByRole("combobox", { name: "메시지" });
    expect(readComposerText(box)).toBe(expectedPrompt);
    expect(readComposerSelection(box).start).toBe(expectedPrompt.length);
    expect(readComposerSelection(box).end).toBe(expectedPrompt.length);
    expect(startSession).not.toHaveBeenCalled();
    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
  });

  it("protects existing draft text and attachments with confirmation, append/replace, and safe undo", async () => {
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(box, "기존 사용자 메모");
    pasteImage(box);
    await screen.findByRole("button", { name: "이미지 1, image.png 빼기" });

    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(readComposerText(box)).toBe("기존 사용자 메모[Image #1]");

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-keep"));
    expect(readComposerText(box)).toBe("기존 사용자 메모[Image #1]");
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);

    fireEvent.click(screen.getByTestId("starter-card-plan_change"));
    const dialog2 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog2).getByTestId("starter-overwrite-append"));

    const planPrompt = getStarterCopy("ko").examples[1]?.prompt ?? "";
    expect(readComposerText(box)).toBe(`기존 사용자 메모[Image #1]\n${planPrompt}`);
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);

    fireEvent.click(screen.getByTestId("starter-undo-replace"));
    expect(readComposerText(box)).toBe("기존 사용자 메모[Image #1]");
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);
    expect(startSession).not.toHaveBeenCalled();
  });

  it("blocks undo when new user input or IME composition occurs after applying a starter", async () => {
    const { client } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(box, "원래 초안");
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-replace"));

    const undoBtn = await screen.findByTestId("starter-undo-replace");
    act(() => {
      useComposerStore
        .getState()
        .setText(newSessionDraftKey(LOCAL_PROJECT), `${readComposerText(box)} 이후 직접 입력`);
    });
    fireEvent.click(undoBtn);

    expect(readComposerText(box)).toContain("이후 직접 입력");
    expect(screen.queryByTestId("starter-undo-replace")).toBeNull();

    setComposerText(box, "두 번째 초안");
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-run_project"));
    const dialog2 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog2).getByTestId("starter-overwrite-replace"));

    await screen.findByTestId("starter-undo-replace");
    fireEvent.compositionStart(box);
    expect(screen.queryByTestId("starter-undo-replace")).toBeNull();
    fireEvent.compositionEnd(box);
  });

  it("re-validates lock and pause state at overwrite confirmation time and cancels cleanly on revocation", async () => {
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(box, "보존할 초안");
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    const replaceBtn = within(dialog).getByTestId("starter-overwrite-replace");

    act(() => {
      useConnectionStore.setState({ auth: "unauthorized" });
    });
    fireEvent.click(replaceBtn);

    expect(readComposerText(box)).toBe("");
    expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
    expect(startSession).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.setState({ auth: "ok" });
    });
    expect(readComposerText(box)).toBe("");
    setComposerText(box, "보존할 초안");
    act(() => {
      useConnectionStore.setState({ hostMode: "boot-hold" });
    });
    expect(readComposerText(box)).toBe("보존할 초안");
    expect(startSession).not.toHaveBeenCalled();
    const note = await screen.findByTestId("starter-blocked-note");
    expect(note.getAttribute("data-block-kind")).toBe("stopped_or_paused");
    expect((screen.getByTestId("starter-card-run_project") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("starter-card-guide") as HTMLButtonElement).disabled).toBe(false);
  });

  it.each(["quarantine", "adopting"] as const)(
    "disables starters and send in %s until normal host operation resumes",
    async (hostMode) => {
      const { client, startSession, list } = createIssueClient();
      useConnectionStore.setState({ hostMode });
      useComposerStore.getState().setText(newSessionDraftKey(GITHUB_PROJECT), "보존할 초안");
      renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
      fireEvent.click(await screen.findByTestId("starter-reopen"));
      const reason = screen.getByTestId("new-session-blocked");
      expect(reason.closest("[hidden]")).toBeNull();
      expect(reason.textContent).toContain("프로젝트");
      const note = screen.getByTestId("starter-blocked-note");
      expect(note.getAttribute("data-block-kind")).toBe("stopped_or_paused");
      const card = screen.getByTestId("starter-card-run_project") as HTMLButtonElement;
      const send = screen.getByRole("button", { name: "전송" }) as HTMLButtonElement;
      expect(card.disabled).toBe(true);
      expect(send.disabled).toBe(true);
      expect(list).not.toHaveBeenCalled();
      fireEvent.keyDown(screen.getByRole("combobox", { name: "메시지" }), { key: "Enter" });
      expect(startSession).not.toHaveBeenCalled();

      act(() => useConnectionStore.setState({ hostMode: "normal" }));
      expect(screen.queryByTestId("starter-blocked-note")).toBeNull();
      expect(card.disabled).toBe(false);
      expect(send.disabled).toBe(false);
      expect(await screen.findByTestId("starter-issue-card-918")).toBeTruthy();
    },
  );

  it("defers issue reads while checking drafts and releases stale detail requests on recovery", async () => {
    const { client, list, revalidate, detailResult } = createIssueClient();
    const pending = Promise.withResolvers<StarterIssueRevalidationResponse>();
    revalidate.mockReturnValueOnce(pending.promise);
    useConnectionStore.setState({ checkingDrafts: true });
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    const note = await screen.findByTestId("starter-blocked-note");
    expect(note.getAttribute("data-block-kind")).toBe("auth_locked");
    expect(list).not.toHaveBeenCalled();

    act(() => useConnectionStore.setState({ checkingDrafts: false }));
    fireEvent.click(await screen.findByTestId("starter-issue-view-918"));
    expect(revalidate).toHaveBeenCalledTimes(1);
    act(() => useConnectionStore.setState({ checkingDrafts: true }));
    expect(screen.queryByTestId("starter-issues-section")).toBeNull();
    act(() => useConnectionStore.setState({ checkingDrafts: false }));
    const view = (await screen.findByTestId("starter-issue-view-918")) as HTMLButtonElement;
    expect(view.disabled).toBe(false);
    await act(async () => pending.resolve(detailResult));
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
    fireEvent.click(view);
    expect(await screen.findByTestId("starter-issue-detail")).toBeTruthy();
  });

  it("drops issue details and overwrite previews when the draft identity changes without a logout", async () => {
    const { client, revalidate } = createIssueClient();
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    const box = (await screen.findByRole("combobox", { name: "메시지" })) as HTMLTextAreaElement;
    setComposerText(box, "비공개 초안");
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(await screen.findByTestId("starter-issue-view-918"));
    fireEvent.click(await screen.findByTestId("starter-issue-draft-from-detail"));
    expect((await screen.findByTestId("starter-overwrite-dialog")).textContent).toContain(
      "비공개 초안",
    );

    act(() => purgePersistedComposerDrafts());
    const view = await screen.findByTestId("starter-issue-view-918");
    expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
    expect(readComposerText(box)).toBe("");

    const pending = Promise.withResolvers<StarterIssueRevalidationResponse>();
    revalidate.mockReturnValueOnce(pending.promise);
    fireEvent.click(view);
    act(() => purgePersistedComposerDrafts());
    await screen.findByTestId("starter-issue-view-918");
    await act(async () => pending.reject(new Error("Previous identity")));
    expect(screen.queryByTestId("starter-issue-detail-blocked")).toBeNull();
  });

  it("isolates in-flight issue lists across a route remount in a new draft identity", async () => {
    const { client, list, listResult } = createIssueClient();
    const pending = Promise.withResolvers<StarterIssuesListResponse>();
    list.mockReturnValueOnce(pending.promise);
    const { router } = await openInRouter(client, LOCAL_PROJECT);
    const githubRoute = {
      to: "/projects/$projectId/new",
      params: { projectId: GITHUB_PROJECT },
    } as const;
    await act(async () => {
      await router.navigate({ to: "/" });
    });
    await screen.findByTestId("home-route");
    await act(async () => {
      await router.navigate(githubRoute);
    });
    await waitFor(() => expect(list).toHaveBeenCalledTimes(1));
    await act(async () => {
      await router.navigate({ to: "/" });
    });
    await screen.findByTestId("home-route");
    purgePersistedComposerDrafts();
    await act(async () => {
      await router.navigate(githubRoute);
    });
    await screen.findByTestId("starter-issue-card-918");
    await act(async () => pending.resolve({ ...listResult, items: [] }));
    expect(screen.getByTestId("starter-issue-card-918")).toBeTruthy();
  });

  it("does not restore an explicitly unlinked issue when undoing an appended example", async () => {
    const { client } = createIssueClient();
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    fireEvent.click(await screen.findByTestId("starter-issue-draft-918"));
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-run_project"));
    fireEvent.click(await screen.findByTestId("starter-overwrite-append"));
    const undo = screen.getByTestId("starter-undo-replace");
    const box = screen.getByRole("combobox", { name: "메시지" });
    const appended = readComposerText(box);
    fireEvent.click(screen.getByTestId("starter-issue-unlink"));
    expect(screen.queryByTestId("starter-undo-replace")).toBeNull();
    fireEvent.click(undo);
    expect(screen.queryByTestId("starter-issue-draft-pill")).toBeNull();
    expect(readComposerText(box)).toBe(appended);
  });

  it("cancels pending guide focus restoration after unmount or project switch", async () => {
    const rafCallbacks: FrameRequestCallback[] = [];
    const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
      rafCallbacks.push(cb);
      return rafCallbacks.length;
    });
    const cancelSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => undefined);

    const { client } = createSpiedClient();
    const { unmount } = await openInRouter(client, LOCAL_PROJECT);

    const guideBtn = screen.getByTestId("starter-card-guide");
    const focusSpy = vi.spyOn(guideBtn, "focus");
    fireEvent.click(guideBtn);
    await screen.findByTestId("new-session-guide");
    fireEvent.click(screen.getByTestId("starter-guide-close"));

    unmount();
    expect(cancelSpy).toHaveBeenCalled();
    for (const cb of rafCallbacks) {
      cb(performance.now());
    }
    expect(focusSpy).not.toHaveBeenCalled();
    rafSpy.mockRestore();
    cancelSpy.mockRestore();
  });

  it("sends normally under React StrictMode without extra re-render and blocks stale send after unmount", async () => {
    const { client, startSession } = createSpiedClient();
    useComposerStore.getState().setText(newSessionDraftKey(LOCAL_PROJECT), "StrictMode 전송 초안");

    const rendered = renderWithClient(
      <StrictMode>
        <NewSessionPage projectId={LOCAL_PROJECT} />
      </StrictMode>,
      client,
      { withRouter: true },
    );
    await screen.findByTestId("new-session");
    const box = screen.getByRole("combobox", { name: "메시지" });
    expect(readComposerText(box)).toBe("StrictMode 전송 초안");

    const activeSend = capturedSendHandlers.at(-1);
    expect(activeSend).toBeDefined();

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));

    rendered.unmount();
    act(() => {
      activeSend?.({ text: "Unmounted stale send", attachments: [] }, "send");
    });
    expect(startSession).toHaveBeenCalledTimes(1);
  });

  it("blocks stale Visit-1 handleSend after A->B->A roundtrip in normal sendable state and keeps repeated Enter blocked when held", async () => {
    const { client, startSession } = createSpiedClient();
    const { router } = await openInRouter(client, GITHUB_PROJECT);

    const boxA = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(boxA, "프로젝트 A 초안");
    const visit1Send = capturedSendHandlers.at(-1);
    expect(visit1Send).toBeDefined();

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: OTHER_PROJECT },
      });
    });
    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: GITHUB_PROJECT },
      });
    });

    const boxAAgain = screen.getByRole("combobox", { name: "메시지" });
    expect(readComposerText(boxAAgain)).toBe("프로젝트 A 초안");

    act(() => {
      visit1Send?.({ text: "프로젝트 A 초안", attachments: [] }, "send");
    });
    expect(startSession).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.setState({ hostMode: "boot-hold" });
    });
    fireEvent.keyDown(boxAAgain, { key: "Enter" });
    fireEvent.keyDown(boxAAgain, { key: "Enter" });
    fireEvent.keyDown(boxAAgain, { key: "Enter" });
    expect(startSession).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.setState({ hostMode: "normal" });
    });
    fireEvent.keyDown(boxAAgain, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
  });

  it("clears pending overwrite confirmation when sending or conflict occurs and never reopens it after recovery", async () => {
    const pendingStart = Promise.withResolvers<{ status: "started"; sessionId: string }>();
    const startSession = vi.fn<CodeDenClient["startSession"]>(() => pendingStart.promise);
    const { client } = createSpiedClient({ startSession });
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(box, "전송 직전 초안");
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));
    await screen.findByTestId("starter-overwrite-dialog");

    const sendHandler = capturedSendHandlers.at(-1);
    act(() => {
      sendHandler?.({ text: "전송 직전 초안", attachments: [] }, "send");
    });
    await waitFor(() => expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull());

    await act(async () => {
      pendingStart.reject(new Error("Temporary send error"));
      await Promise.resolve();
    });
    await waitFor(() => expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull());
    expect(readComposerText(box)).toBe("전송 직전 초안");
  });

  it("distinguishes policy denial copy from offline and SC1 pending notices while keeping guide readable", async () => {
    const base = createMockClient();
    const { client, startSession } = createSpiedClient({
      kind: "http",
      sessionPolicy: {
        evaluate: async () => ({
          allowed: false,
          code: "model_not_allowed",
          reason: "Model blocked by policy",
          effectiveAutonomy: null,
        }),
        candidates: async () => [],
      },
      getSnapshot: () => base.getSnapshot(),
    });
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const blocked = await screen.findByTestId("starter-blocked-note");
    expect(blocked.getAttribute("data-block-kind")).toBe("policy_blocked");
    expect(blocked.textContent).toContain("권한 또는 실행 정책");
    expect(screen.queryByTestId("starter-issue-status")).toBeNull();
    expect((screen.getByTestId("starter-card-run_project") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("starter-card-guide") as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(screen.getByTestId("starter-card-guide"));
    expect(await screen.findByTestId("new-session-guide")).toBeTruthy();

    const box = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(box, "정책 차단 중 전송 시도");
    fireEvent.keyDown(box, { key: "Enter" });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(startSession).not.toHaveBeenCalled();
  });

  it("protects attachment-only drafts and preserves recovered drafts after remount", async () => {
    useComposerStore.getState().setText(newSessionDraftKey(LOCAL_PROJECT), "복구된 초안");
    const first = renderWithClient(
      <NewSessionPage projectId={LOCAL_PROJECT} />,
      createMockClient(),
      {
        withRouter: true,
      },
    );
    await screen.findByTestId("new-session");
    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
    expect(readComposerText(screen.getByRole("combobox", { name: "메시지" }))).toBe("복구된 초안");
    first.unmount();

    useComposerStore.setState({ drafts: {} });
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" });
    pasteImage(box);
    await screen.findByRole("button", { name: "이미지 1, image.png 빼기" });
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-run_project"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).queryByTestId("starter-overwrite-append")).toBeNull();
    expect(within(dialog).getByTestId("starter-overwrite-attachments").textContent).toContain("1");
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-replace"));
    expect(readComposerText(box)).toBe(`[Image #1]${getStarterCopy("ko").examples[0]?.prompt}`);
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);
    expect(startSession).not.toHaveBeenCalled();
  });

  const selectProjectFailedSession = (
    ...args: Parameters<typeof selectLatestProjectAgentSession>
  ) => {
    const latest = selectLatestProjectAgentSession(...args);
    return latest && isSessionDirectlyFailed(latest, []) ? latest : null;
  };

  it("selects only the latest unarchived failed agent session for the active project and clears on locks or archive", async () => {
    const baseClient = createMockClient();
    const snap = await baseClient.getSnapshot();
    const projectA = snap.projects[0];
    if (!projectA) throw new Error("expected mock project");
    const templateSession = snap.sessions[0];
    if (!templateSession) throw new Error("expected mock session");

    const failedOld = {
      ...templateSession,
      id: "sess-a-failed-old",
      projectId: projectA.id,
      role: "agent" as const,
      status: "failed" as const,
      archivedAt: null,
      title: "이전 실패 1",
      updatedAt: "2026-12-14T10:00:00.000Z",
    };
    const failedNew = {
      ...failedOld,
      id: "sess-a-failed-new",
      title: "가장 최근 실패",
      updatedAt: "2026-12-14T12:00:00.000Z",
    };
    const otherProjectFailed = {
      ...failedOld,
      id: "sess-b-failed",
      projectId: "other-project-id",
      title: "다른 프로젝트 실패",
      updatedAt: "2026-12-14T15:00:00.000Z",
    };
    const archivedFailed = {
      ...failedOld,
      id: "sess-a-archived",
      archivedAt: "2026-12-14T16:00:00.000Z",
      updatedAt: "2026-12-14T16:00:00.000Z",
    };
    const newerIdle = {
      ...failedOld,
      id: "sess-a-idle",
      status: "idle" as const,
      updatedAt: "2026-12-14T13:00:00.000Z",
    };

    const openGuard = {
      draftsLocked: false,
      hostHeld: false,
      draftAccessAllowed: true,
      blockKind: null,
    } as const;

    expect(
      selectProjectFailedSession(
        [failedOld, failedNew, otherProjectFailed, archivedFailed],
        projectA,
        openGuard,
      )?.id,
    ).toBe("sess-a-failed-new");

    expect(selectProjectFailedSession([failedNew, newerIdle], projectA, openGuard)).toBeNull();

    expect(selectProjectFailedSession([otherProjectFailed], projectA, openGuard)).toBeNull();

    expect(
      selectProjectFailedSession(
        [failedNew],
        { ...projectA, archivedAt: "2026-12-14T18:00:00.000Z" },
        openGuard,
      ),
    ).toBeNull();

    expect(
      selectProjectFailedSession([failedNew], projectA, { ...openGuard, draftsLocked: true }),
    ).toBeNull();

    expect(
      selectProjectFailedSession([failedNew], projectA, { ...openGuard, hostHeld: true }),
    ).toBeNull();

    expect(
      selectProjectFailedSession([failedNew], projectA, {
        ...openGuard,
        blockKind: "auth_locked",
      }),
    ).toBeNull();

    expect(
      selectProjectFailedSession([failedNew], projectA, {
        ...openGuard,
        blockKind: "policy_blocked",
      }),
    ).toBeNull();
  });

  it("renders failed-session link separately from #1006 starter issues, preserves draft and attachment with 0 POSTs, and clears on logout or project switch", async () => {
    const { client, startSession } = createSpiedClient();
    const baseSnap = await client.getSnapshot();
    const templateSession = baseSnap.sessions[0];
    if (!templateSession) throw new Error("expected mock session");

    const failedSession = {
      ...templateSession,
      id: "sess-local-failed-1",
      projectId: LOCAL_PROJECT,
      role: "agent" as const,
      status: "failed" as const,
      archivedAt: null,
      title: "결제 테스트 실패 세션",
      updatedAt: "2026-12-14T14:00:00.000Z",
    };
    const otherProjectFailedSession = {
      ...failedSession,
      id: "sess-other-failed-9",
      projectId: OTHER_PROJECT,
      title: "다른 프로젝트 실패 세션",
      updatedAt: "2026-12-14T15:00:00.000Z",
    };

    const baseGetSnapshot = client.getSnapshot.bind(client);
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
      const snap = await baseGetSnapshot();
      return {
        ...snap,
        sessions: [...snap.sessions, failedSession, otherProjectFailedSession],
      };
    });

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const rootRoute = createRootRoute({ component: () => <Outlet /> });
    const newSessionRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/projects/$projectId/new",
      component: () => {
        const { projectId } = newSessionRoute.useParams();
        return <NewSessionPage projectId={projectId} />;
      },
    });
    const sessionDetailRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/sessions/$sessionId",
      component: () => {
        const { sessionId } = sessionDetailRoute.useParams();
        return <div data-testid="navigated-session-view">{sessionId}</div>;
      },
    });
    const router = createRouter({
      routeTree: rootRoute.addChildren([newSessionRoute, sessionDetailRoute]),
      history: createMemoryHistory({ initialEntries: [`/projects/${LOCAL_PROJECT}/new`] }),
    });

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );

    const failureLink = await screen.findByTestId("starter-last-failure-link");
    expect(failureLink.getAttribute("data-session-id")).toBe("sess-local-failed-1");
    expect(failureLink.getAttribute("data-project-id")).toBe(LOCAL_PROJECT);
    expect(failureLink.textContent).toContain("결제 테스트 실패 세션");
    expect(failureLink.textContent).not.toContain("다른 프로젝트 실패 세션");
    expect(screen.queryByTestId("starter-issues-section")).toBeNull();

    const box = screen.getByRole("combobox", { name: "메시지" });
    setComposerText(box, "이동 전 초안 유지 확인");
    pasteImage(box);
    await screen.findByRole("button", { name: "이미지 1, image.png 빼기" });
    expect(screen.getByTestId("starter-last-failure-link")).toBeTruthy();

    fireEvent.click(screen.getByTestId("starter-last-failure-link"));
    const sessionView = await screen.findByTestId("navigated-session-view");
    expect(sessionView.textContent).toBe("sess-local-failed-1");
    expect(startSession).not.toHaveBeenCalled();

    const preserved = getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT));
    expect(preserved.text).toBe("이동 전 초안 유지 확인[Image #1]");
    expect(preserved.attachments).toHaveLength(1);

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: GITHUB_PROJECT },
      });
    });
    await waitFor(() =>
      expect(screen.getByTestId("new-session").getAttribute("data-project-id")).toBe(
        GITHUB_PROJECT,
      ),
    );
    expect(screen.queryByTestId("starter-last-failure-link")).toBeNull();

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: LOCAL_PROJECT },
      });
    });
    await screen.findByTestId("starter-last-failure-link");

    act(() => {
      useConnectionStore.setState({ auth: "unauthorized" });
    });
    await waitFor(() => expect(screen.queryByTestId("starter-last-failure-link")).toBeNull());
  });

  async function clientWithFailedTurn() {
    const { client, startSession } = createSpiedClient();
    const baseSnap = await client.getSnapshot();
    const templateSession = baseSnap.sessions[0];
    if (!templateSession) throw new Error("expected mock session");

    const idleAfterFailedTurn = {
      ...templateSession,
      id: "sess-local-idle-failed-turn",
      projectId: LOCAL_PROJECT,
      role: "agent" as const,
      status: "idle" as const,
      archivedAt: null,
      title: "실서버 턴 실패 세션",
      updatedAt: "2026-12-14T16:00:00.000Z",
    };

    const baseGetSnapshot = client.getSnapshot.bind(client);
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
      const snap = await baseGetSnapshot();
      return {
        ...snap,
        sessions: [
          ...snap.sessions.filter((item) => item.role !== "pm" || item.projectId !== LOCAL_PROJECT),
          idleAfterFailedTurn,
        ],
      };
    });

    const baseGetSessionSnapshot = client.getSessionSnapshot.bind(client);
    const snapshotSpy = vi
      .spyOn(client, "getSessionSnapshot")
      .mockImplementation(async (sessionId, query) => {
        if (sessionId === idleAfterFailedTurn.id) {
          return {
            session: { ...idleAfterFailedTurn, rootThreadId: "thread-1" },
            threads: [
              {
                id: "thread-1",
                sessionId: idleAfterFailedTurn.id,
                parentThreadId: null,
                parentItemId: null,
                title: null,
                agentType: null,
                createdAt: "2026-12-14T15:58:00.000Z",
              },
              {
                id: "thread-sub-1",
                sessionId: idleAfterFailedTurn.id,
                parentThreadId: "thread-1",
                parentItemId: "item-sub-1",
                title: null,
                agentType: "subagent",
                createdAt: "2026-12-14T15:59:30.000Z",
              },
            ],
            turns: [
              {
                id: "turn-fail-1",
                threadId: "thread-1",
                sessionId: idleAfterFailedTurn.id,
                status: "failed",
                startedAt: "2026-12-14T15:59:00.000Z",
                completedAt: "2026-12-14T16:00:00.000Z",
                error: { code: "provider_error", message: "simulated fail\nextra diagnostic" },
                rowId: 1,
              },
              {
                id: "turn-subagent-ok",
                threadId: "thread-sub-1",
                sessionId: idleAfterFailedTurn.id,
                status: "completed",
                startedAt: "2026-12-14T16:00:01.000Z",
                completedAt: "2026-12-14T16:00:02.000Z",
                error: null,
                rowId: 2,
              },
            ],
            items: [],
            earlierTurns: 0,
            seq: 1,
          };
        }
        return baseGetSessionSnapshot(sessionId, query);
      });

    return { client, startSession, snapshotSpy };
  }

  it("keeps the failure when the snapshot has no thread metadata and restores focus with disabled suggestions", async () => {
    const { client, snapshotSpy } = await clientWithFailedTurn();
    const snapshot = await client.getSessionSnapshot("sess-local-idle-failed-turn");
    snapshotSpy.mockResolvedValue({
      ...snapshot,
      session: { ...snapshot.session, rootThreadId: null },
      threads: [],
      turns: snapshot.turns.slice(0, 1),
    });
    renderWithClient(<PmPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    const guide = await screen.findByTestId("pm-d-guide");
    const dismiss = await within(guide).findByRole("button", { name: "이 추천 숨기기" });
    for (const button of within(guide).getByTestId("starter-grid").querySelectorAll("button")) {
      button.disabled = true;
    }
    dismiss.focus();
    fireEvent.click(dismiss);
    expect(document.activeElement).toBe(guide);
  });

  it("shows the same failed root turn on the PM starter and dismisses it without sending", async () => {
    const { client, startSession } = await clientWithFailedTurn();
    renderWithClient(<PmPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    const guide = await screen.findByTestId("pm-d-guide");
    const link = await within(guide).findByRole("link", { name: /이전 대화 열기/ });
    expect(link.getAttribute("href")).toBe("/sessions/sess-local-idle-failed-turn");
    expect(link.textContent).toContain("실서버 턴 실패 세션");
    expect(link.textContent).toContain("simulated fail");
    expect(link.textContent).not.toContain("extra diagnostic");
    fireEvent.click(within(guide).getByRole("button", { name: "이 추천 숨기기" }));
    expect(within(guide).queryByTestId("starter-last-failure-link")).toBeNull();
    expect(document.activeElement).toBe(within(guide).getByTestId("pm-starter-writing"));
    expect(startSession).not.toHaveBeenCalled();
  });

  it("detects failed latest turn on an idle real-server session via read-only snapshot probe and hides once a newer turn completes", async () => {
    const { client, startSession, snapshotSpy } = await clientWithFailedTurn();

    expect(
      latestFailedStarterTurn([
        {
          id: "t1",
          threadId: "th1",
          sessionId: "s1",
          status: "failed",
          startedAt: "2026-12-14T15:00:00.000Z",
          completedAt: "2026-12-14T15:01:00.000Z",
          error: null,
          rowId: 1,
        },
        {
          id: "t2",
          threadId: "th1",
          sessionId: "s1",
          status: "completed",
          startedAt: "2026-12-14T15:02:00.000Z",
          completedAt: "2026-12-14T15:03:00.000Z",
          error: null,
          rowId: 2,
        },
      ]),
    ).toBeUndefined();

    expect(
      latestFailedStarterTurn(
        [
          {
            id: "root-fail",
            threadId: "th-root",
            sessionId: "s1",
            status: "failed",
            startedAt: "2026-12-14T15:00:00.000Z",
            completedAt: "2026-12-14T15:01:00.000Z",
            error: null,
            rowId: 1,
          },
          {
            id: "subagent-ok",
            threadId: "th-sub-1",
            sessionId: "s1",
            status: "completed",
            startedAt: "2026-12-14T15:02:00.000Z",
            completedAt: "2026-12-14T15:03:00.000Z",
            error: null,
            rowId: 2,
          },
        ],
        "th-root",
      ),
    ).toMatchObject({ status: "failed", threadId: "th-root" });

    expect(
      latestFailedStarterTurn(
        [
          {
            id: "root-ok",
            threadId: "th-root",
            sessionId: "s1",
            status: "completed",
            startedAt: "2026-12-14T15:00:00.000Z",
            completedAt: "2026-12-14T15:01:00.000Z",
            error: null,
            rowId: 1,
          },
          {
            id: "subagent-fail",
            threadId: "th-sub-1",
            sessionId: "s1",
            status: "failed",
            startedAt: "2026-12-14T15:02:00.000Z",
            completedAt: "2026-12-14T15:03:00.000Z",
            error: null,
            rowId: 2,
          },
        ],
        "th-root",
      ),
    ).toBeUndefined();

    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    const link = await screen.findByTestId("starter-last-failure-link");
    expect(link.getAttribute("data-session-id")).toBe("sess-local-idle-failed-turn");
    expect(link.textContent).toContain("실서버 턴 실패 세션");
    expect(snapshotSpy).toHaveBeenCalledWith("sess-local-idle-failed-turn", {
      turns: 1,
      countEarlier: false,
    });
    expect(startSession).not.toHaveBeenCalled();
  });

  it("discards delayed out-of-order snapshot responses after switching projects", async () => {
    const { client } = createSpiedClient();
    const baseSnap = await client.getSnapshot();
    const templateSession = baseSnap.sessions[0];
    if (!templateSession) throw new Error("expected mock session");

    const localIdleSession = {
      ...templateSession,
      id: "sess-delayed-local",
      projectId: LOCAL_PROJECT,
      role: "agent" as const,
      status: "idle" as const,
      archivedAt: null,
      title: "지연 응답 실패 세션",
      updatedAt: "2026-12-14T16:10:00.000Z",
    };

    const baseGetSnapshot = client.getSnapshot.bind(client);
    vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
      const snap = await baseGetSnapshot();
      return { ...snap, sessions: [...snap.sessions, localIdleSession] };
    });

    let resolveDelayed:
      | ((value: Awaited<ReturnType<CodeDenClient["getSessionSnapshot"]>>) => void)
      | null = null;
    const baseGetSessionSnapshot = client.getSessionSnapshot.bind(client);
    vi.spyOn(client, "getSessionSnapshot").mockImplementation((sessionId, query) => {
      if (sessionId === localIdleSession.id) {
        return new Promise((resolve) => {
          resolveDelayed = resolve;
        });
      }
      return baseGetSessionSnapshot(sessionId, query);
    });

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const rootRoute = createRootRoute({ component: () => <Outlet /> });
    const newSessionRoute = createRoute({
      getParentRoute: () => rootRoute,
      path: "/projects/$projectId/new",
      component: () => {
        const { projectId } = newSessionRoute.useParams();
        return <NewSessionPage projectId={projectId} />;
      },
    });
    const router = createRouter({
      routeTree: rootRoute.addChildren([newSessionRoute]),
      history: createMemoryHistory({ initialEntries: [`/projects/${LOCAL_PROJECT}/new`] }),
    });

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <TooltipProvider>
            <RouterProvider router={router} />
          </TooltipProvider>
        </ClientProvider>
      </QueryClientProvider>,
    );

    await screen.findByTestId("new-session");
    await waitFor(() => expect(resolveDelayed).not.toBeNull());

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: OTHER_PROJECT },
      });
    });
    await waitFor(() =>
      expect(screen.getByTestId("new-session").getAttribute("data-project-id")).toBe(OTHER_PROJECT),
    );

    await act(async () => {
      resolveDelayed?.({
        session: localIdleSession,
        threads: [],
        turns: [
          {
            id: "turn-delayed-fail",
            threadId: "th-delayed",
            sessionId: localIdleSession.id,
            status: "failed",
            startedAt: "2026-12-14T16:09:00.000Z",
            completedAt: "2026-12-14T16:10:00.000Z",
            error: { code: "provider_error", message: "late fail" },
          },
        ],
        items: [],
        earlierTurns: 0,
        seq: 2,
      });
    });

    expect(screen.queryByTestId("starter-last-failure-link")).toBeNull();
  });

  it("suppresses starter issues and discards late in-flight list and detail responses on code -> manuscript switch", async () => {
    expect(isStarterIssuesAllowedForMaterial(null)).toBe(true);
    expect(isStarterIssuesAllowedForMaterial({ kind: "code" })).toBe(true);
    expect(isStarterIssuesAllowedForMaterial({ kind: "document" })).toBe(false);
    expect(isStarterIssuesAllowedForMaterial({ kind: "notes" })).toBe(false);
    expect(isStarterIssuesAllowedForMaterial({ kind: "data" })).toBe(false);
    expect(isStarterIssuesAllowedForMaterial({ kind: "other" })).toBe(false);

    const { client: baseClient, listResult, detailResult } = createIssueClient();
    const item = listResult.items[0];
    if (!item) throw new Error("expected starter issue item");
    const baseSnap = await baseClient.getSnapshot();
    const ghProject = baseSnap.projects.find((p) => p.id === GITHUB_PROJECT);
    if (!ghProject) throw new Error("expected github project");
    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        materialAllowsIssues: false,
        offline: false,
        blockKind: null,
        capabilityAvailable: true,
        loading: true,
        queryError: false,
        responseStatus: "ok",
        itemCount: 1,
      }),
    ).toBe("none");

    let resolveLateList: ((value: StarterIssuesListResponse) => void) | null = null;
    let resolveLateDetail: ((value: StarterIssueRevalidationResponse) => void) | null = null;
    let listCallCount = 0;

    const listSpy = vi.fn<NonNullable<CodeDenClient["starterIssues"]>["list"]>(() => {
      listCallCount += 1;
      if (listCallCount === 1) {
        return Promise.resolve(listResult);
      }
      return new Promise((resolve) => {
        resolveLateList = resolve;
      });
    });
    const revalidateSpy = vi.fn<NonNullable<CodeDenClient["starterIssues"]>["revalidate"]>(
      () =>
        new Promise((resolve) => {
          resolveLateDetail = resolve;
        }),
    );

    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: listSpy,
        revalidate: revalidateSpy,
      },
    });

    const codeMaterial = {
      id: "mat-code-1",
      projectId: GITHUB_PROJECT,
      sha256: "a".repeat(64),
      kind: "code" as const,
      relPath: "src/app.ts",
      title: "app.ts",
    };
    const manuscriptMaterial = {
      id: "mat-doc-1",
      projectId: GITHUB_PROJECT,
      sha256: "b".repeat(64),
      kind: "document" as const,
      relPath: "docs/manuscript.md",
      title: "manuscript.md",
    };

    act(() => {
      useNewSessionStore.getState().setMaterialRef(GITHUB_PROJECT, codeMaterial);
    });

    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId(`starter-issue-card-${item.number}`);

    fireEvent.click(screen.getByTestId(`starter-issue-view-${item.number}`));
    await waitFor(() => expect(resolveLateDetail).not.toBeNull());

    act(() => {
      useNewSessionStore.getState().setMaterialRef(GITHUB_PROJECT, manuscriptMaterial);
    });

    await waitFor(() => {
      expect(screen.queryByTestId("starter-issues-section")).toBeNull();
      expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
      expect(screen.queryByTestId("starter-issue-status")).toBeNull();
      expect(screen.queryByTestId("starter-issue-detail-blocked")).toBeNull();
    });

    await act(async () => {
      resolveLateDetail?.(detailResult);
    });
    expect(screen.queryByTestId("starter-issues-section")).toBeNull();
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();

    const codeMaterialV2 = { ...codeMaterial, id: "mat-code-2", sha256: "c".repeat(64) };
    act(() => {
      useNewSessionStore.getState().setMaterialRef(GITHUB_PROJECT, codeMaterialV2);
    });
    await waitFor(() => expect(resolveLateList).not.toBeNull());

    act(() => {
      useNewSessionStore.getState().setMaterialRef(GITHUB_PROJECT, manuscriptMaterial);
    });

    await act(async () => {
      resolveLateList?.(listResult);
    });

    expect(screen.queryByTestId("starter-issues-section")).toBeNull();
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
    expect(screen.queryByTestId("starter-issue-status")).toBeNull();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("clears starter issues and detail immediately on 401 permission revocation with zero session posts", async () => {
    const { listResult } = createIssueClient();
    const item = listResult.items[0];
    if (!item) throw new Error("expected starter issue item");
    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: vi.fn(async () => listResult),
        revalidate: vi.fn(async () => {
          throw new ApiRequestError(401, "unauthorized", "Session expired");
        }),
      },
    });

    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId(`starter-issue-card-${item.number}`);

    fireEvent.click(screen.getByTestId(`starter-issue-view-${item.number}`));

    await waitFor(() => {
      expect(useConnectionStore.getState().auth).toBe("unauthorized");
      expect(screen.queryByTestId("starter-issues-section")).toBeNull();
      expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
      expect(screen.queryByTestId("starter-issue-detail-blocked")).toBeNull();
    });
    expect(startSession).not.toHaveBeenCalled();
  });

  it("preserves raw trailing whitespace and attachments across issue draft append and undo with zero session posts", async () => {
    const { listResult, detailResult } = createIssueClient();
    const item = listResult.items[0];
    if (!item) throw new Error("expected starter issue item");
    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: vi.fn(async () => listResult),
        revalidate: vi.fn(async () => detailResult),
      },
    });

    const draftKey = newSessionDraftKey(GITHUB_PROJECT);
    act(() => {
      useComposerStore.getState().setText(draftKey, "원고 초안 메모   ");
      useComposerStore.getState().addAttachments(draftKey, [
        {
          id: "att-spec",
          type: "file",
          name: "spec.md",
          path: "spec.md",
          mediaType: "text/markdown",
          data: btoa("# Spec\n"),
        },
      ]);
    });

    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    const reopen = await screen.findByTestId("starter-reopen");
    fireEvent.click(reopen);
    await screen.findByTestId(`starter-issue-draft-${item.number}`);

    fireEvent.click(screen.getByTestId(`starter-issue-draft-${item.number}`));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).getByTestId("starter-overwrite-preview").textContent).toBe(
      "원고 초안 메모   ",
    );
    expect(within(dialog).getByTestId("starter-overwrite-attachments").textContent).toContain(
      "1개",
    );

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-append"));
    await waitFor(() => {
      const live = getDraft(useComposerStore.getState(), draftKey);
      expect(live.text.startsWith("원고 초안 메모   \n")).toBe(true);
      expect(live.text).toContain(`#${item.number}`);
      expect(live.attachments).toHaveLength(1);
      expect(live.attachments[0]?.name).toBe("spec.md");
      expect(useNewSessionStore.getState().drafts[GITHUB_PROJECT]?.starterIssue?.number).toBe(
        item.number,
      );
    });

    const undoBtn = await screen.findByTestId("starter-undo-replace");
    fireEvent.click(undoBtn);
    await waitFor(() => {
      const restored = getDraft(useComposerStore.getState(), draftKey);
      expect(restored.text).toBe("원고 초안 메모   ");
      expect(restored.attachments).toHaveLength(1);
      expect(restored.attachments[0]?.name).toBe("spec.md");
      expect(useNewSessionStore.getState().drafts[GITHUB_PROJECT]?.starterIssue).toBeUndefined();
    });
    expect(startSession).not.toHaveBeenCalled();
  });

  it("preserves plain text and image chips when appending a starter issue draft to an unsegmented draft", async () => {
    const { listResult, detailResult } = createIssueClient();
    const item = listResult.items[0];
    if (!item) throw new Error("expected starter issue item");
    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: vi.fn(async () => listResult),
        revalidate: vi.fn(async () => detailResult),
      },
    });

    const draftKey = newSessionDraftKey(GITHUB_PROJECT);
    act(() => {
      useComposerStore.setState((state) => ({
        drafts: {
          ...state.drafts,
          [draftKey]: {
            text: "기존 메모",
            attachments: [
              {
                id: "att-legacy-img",
                type: "image",
                name: "legacy.png",
                mediaType: "image/png",
                data: PNG_B64,
                previewUrl: `data:image/png;base64,${PNG_B64}`,
              },
            ],
          },
        },
      }));
    });

    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    const reopen = await screen.findByTestId("starter-reopen");
    fireEvent.click(reopen);
    await screen.findByTestId(`starter-issue-draft-${item.number}`);

    fireEvent.click(screen.getByTestId(`starter-issue-draft-${item.number}`));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-append"));

    await waitFor(() => {
      const live = getDraft(useComposerStore.getState(), draftKey);
      expect(live.attachments).toHaveLength(1);
      expect(live.attachments[0]?.id).toBe("att-legacy-img");
      expect(live.segments?.some((seg) => seg.kind === "chip" && seg.id === "att-legacy-img")).toBe(
        true,
      );
      expect(
        live.segments?.some((seg) => seg.kind === "text" && seg.text.includes("기존 메모")),
      ).toBe(true);
      expect(live.text).toContain("[Image #1]");
      expect(live.text).toContain("기존 메모");
      expect(live.text).toContain(`#${item.number}`);
    });
    expect(startSession).not.toHaveBeenCalled();
  });

  it("reuses the starter issue list when changing draft autonomy, unseen provider, and model in the same scope", async () => {
    const { client: baseClient, list } = createIssueClient();
    const baseSnapshot = await baseClient.getSnapshot();
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => ({
        ...baseSnapshot,
        runner: {
          ...baseSnapshot.runner,
          providers: [
            ...baseSnapshot.runner.providers,
            {
              id: "vendor-never-seen",
              displayName: "Vendor Never Seen",
              capabilities: ProviderCapabilities.parse({}),
              models: [{ id: "unseen-model-1", label: "Unseen Model 1", efforts: [] }],
            },
          ],
        },
      }),
    };
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("starter-issue-card-918");
    expect(list).toHaveBeenCalledTimes(1);

    act(() => {
      useNewSessionStore.getState().setChoice(GITHUB_PROJECT, { autonomy: "read_only" });
    });
    await screen.findByTestId("starter-issue-card-918");

    act(() => {
      useNewSessionStore.getState().setChoice(GITHUB_PROJECT, {
        autonomy: "auto",
        provider: "vendor-never-seen",
        model: "unseen-model-1",
      });
    });
    await screen.findByTestId("starter-issue-card-918");
    expect(screen.getByTestId("new-session-preflight").textContent).toContain("unseen-model-1");
    expect(list).toHaveBeenCalledTimes(1);
  });

  it("refetches starter issues immediately after GitHub sync invalidation even while the first fetch is pending", async () => {
    const { client, list, listResult } = createIssueClient();
    const first = Promise.withResolvers<StarterIssuesListResponse>();
    const baseItem = listResult.items[0];
    if (!baseItem) throw new Error("expected starter issue item");
    list.mockReturnValueOnce(first.promise).mockResolvedValueOnce({
      ...listResult,
      items: [{ ...baseItem, title: "동기화 후 갱신된 이슈" }],
    });
    const { queryClient } = renderWithClient(
      <NewSessionPage projectId={GITHUB_PROJECT} />,
      client,
      {
        withRouter: true,
      },
    );
    await waitFor(() => expect(list).toHaveBeenCalledTimes(1));

    await act(async () => {
      await invalidateGithubQueries(queryClient);
    });
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    expect((await screen.findByTestId("starter-issue-card-918")).textContent).toContain(
      "동기화 후 갱신된 이슈",
    );

    await act(async () => {
      first.resolve({
        ...listResult,
        items: [{ ...baseItem, title: "동기화 전 오래된 이슈" }],
      });
    });
    expect(screen.getByTestId("starter-issue-card-918").textContent).toContain(
      "동기화 후 갱신된 이슈",
    );
  });
});
