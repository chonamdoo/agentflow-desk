import type { StarterIssuesListResponse, UserInputInit } from "@codeden/contracts";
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
import {
  buildStarterIssueDraftPrompt,
  canApplyUndoDraft,
  getStarterCopy,
  resolveStarterBlockKind,
  resolveStarterIssueNoticeKind,
} from "@/lib/new-session-starters";
import { NewSessionPage } from "@/routes/new-session";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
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
  const sessionRoute = createRoute({
    getParentRoute: () => root,
    path: "/sessions/$sessionId",
    component: function SessionView() {
      const { sessionId } = sessionRoute.useParams();
      return <p data-testid="session-route">{sessionId}</p>;
    },
  });
  const homeRoute = createRoute({
    getParentRoute: () => root,
    path: "/",
    component: () => <p data-testid="home-route">Home</p>,
  });
  const router = createRouter({
    routeTree: root.addChildren([projectRoute, sessionRoute, homeRoute]),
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
    expect(
      canApplyUndoDraft({
        undo,
        liveDraft: matchingDraft,
        isComposing: false,
        projectId: LOCAL_PROJECT,
        currentGeneration: 3,
      }),
    ).toBe(true);
    expect(
      canApplyUndoDraft({
        undo,
        liveDraft: { ...matchingDraft, text: "old\n\nnew edited" },
        isComposing: false,
        projectId: LOCAL_PROJECT,
        currentGeneration: 3,
      }),
    ).toBe(false);
    expect(
      canApplyUndoDraft({
        undo,
        liveDraft: matchingDraft,
        isComposing: true,
        projectId: LOCAL_PROJECT,
        currentGeneration: 3,
      }),
    ).toBe(false);
    expect(
      canApplyUndoDraft({
        undo,
        liveDraft: matchingDraft,
        isComposing: false,
        projectId: LOCAL_PROJECT,
        currentGeneration: 4,
      }),
    ).toBe(false);
  });

  it("separates starter issue notice states across capability, offline, sync, and block states", async () => {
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
        offline: false,
        blockKind: null,
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: "never_synced",
        itemCount: 0,
      }),
    ).toBe("never_synced");
    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        offline: false,
        blockKind: null,
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: "stale",
        itemCount: 0,
      }),
    ).toBe("stale");
    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        offline: false,
        blockKind: null,
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: "ok",
        itemCount: 0,
      }),
    ).toBe("empty");
    expect(
      resolveStarterIssueNoticeKind({
        project: ghProject,
        offline: false,
        blockKind: null,
        capabilityAvailable: true,
        loading: false,
        queryError: false,
        responseStatus: "ok",
        itemCount: 1,
      }),
    ).toBe("none");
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
        responseStatus: "never_synced",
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
        responseStatus: "unlinked",
        itemCount: 0,
      }),
    ).toBe("none");
  });
});

describe("NewSessionPage SC2 starters, guide, draft protection, and lifecycle guards", () => {
  it("uses minimal SC1 starter-issues API without calling legacy GitHub issues/sync endpoints", async () => {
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

    expect(screen.getByText("무엇을 도와드릴까요?")).toBeTruthy();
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
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(box.value).toBe(expectedPrompt);
    expect(box.selectionStart).toBe(expectedPrompt.length);
    expect(box.selectionEnd).toBe(expectedPrompt.length);
    expect(startSession).not.toHaveBeenCalled();
    expect(screen.getByTestId("new-session-starters-collapsed")).toBeTruthy();
  });

  it("protects existing draft text and attachments with confirmation, append/replace, and safe undo", async () => {
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "기존 사용자 메모" } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove image.png" });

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

  it("blocks undo when new user input or IME composition occurs after applying a starter", async () => {
    const { client } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "원래 초안" } });
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-replace"));

    const undoBtn = await screen.findByTestId("starter-undo-replace");
    act(() => {
      useComposerStore
        .getState()
        .setText(newSessionDraftKey(LOCAL_PROJECT), `${box.value} 이후 직접 입력`);
    });
    fireEvent.click(undoBtn);

    expect(box.value).toContain("이후 직접 입력");
    expect(screen.queryByTestId("starter-undo-replace")).toBeNull();

    fireEvent.change(box, { target: { value: "두 번째 초안" } });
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

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "보존할 초안" } });
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-plan_change"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    const replaceBtn = within(dialog).getByTestId("starter-overwrite-replace");

    act(() => {
      useConnectionStore.setState({ auth: "unauthorized" });
    });
    fireEvent.click(replaceBtn);

    expect(box.value).toBe("보존할 초안");
    expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
    expect(startSession).not.toHaveBeenCalled();

    act(() => {
      useConnectionStore.setState({ auth: "ok", hostMode: "boot-hold" });
    });
    const note = await screen.findByTestId("starter-blocked-note");
    expect(note.getAttribute("data-block-kind")).toBe("stopped_or_paused");
    expect((screen.getByTestId("starter-card-run_project") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId("starter-card-guide") as HTMLButtonElement).disabled).toBe(false);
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
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(box.value).toBe("StrictMode 전송 초안");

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

    const boxA = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(boxA, { target: { value: "프로젝트 A 초안" } });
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

    const boxAAgain = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(boxAAgain.value).toBe("프로젝트 A 초안");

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

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "전송 직전 초안" } });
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
    expect(box.value).toBe("전송 직전 초안");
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
    fireEvent.change(box, { target: { value: "정책 차단 중 전송 시도" } });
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
    expect((screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement).value).toBe(
      "복구된 초안",
    );
    first.unmount();

    useComposerStore.setState({ drafts: {} });
    const { client, startSession } = createSpiedClient();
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

  it("shows linked open issues before examples, separates read-only detail/session navigation from draft fill, and revalidates before explicit send", async () => {
    const sampleIssue = {
      repo: "example/storefront",
      number: 42,
      title: "Login blank screen $(rm -rf /)",
      state: "open",
      reasonKind: "needs_confirmation" as const,
      lastActivityAt: "2026-12-14T00:00:00Z",
      latestSessionId: "s-prev-42",
      latestSessionTitle: "Earlier login debug",
      linkedSessionCount: 2,
      linkSource: "session" as const,
    };
    const listSpy = vi.fn(async () => ({
      status: "ok" as const,
      repo: "example/storefront",
      syncedAt: "2026-12-14T00:05:00Z",
      staleAfterSec: 900,
      items: [sampleIssue],
    }));
    const revalidateSpy = vi.fn(async () => ({
      valid: true,
      status: "ok" as const,
      repo: "example/storefront",
      number: 42,
      syncedAt: "2026-12-14T00:06:00Z",
      staleAfterSec: 900,
      item: sampleIssue,
    }));

    const { client, startSession } = createSpiedClient({
      starterIssues: { list: listSpy, revalidate: revalidateSpy },
    });
    const { router } = await openInRouter(client, GITHUB_PROJECT);

    const issuesSection = await screen.findByTestId("starter-issues-section");
    const examplesSection = screen.getByTestId("starter-examples-section");
    expect(
      Boolean(
        issuesSection.compareDocumentPosition(examplesSection) & Node.DOCUMENT_POSITION_FOLLOWING,
      ),
    ).toBe(true);

    fireEvent.click(screen.getByTestId("starter-issue-view-42"));
    await waitFor(() =>
      expect(revalidateSpy).toHaveBeenCalledWith(GITHUB_PROJECT, 42, {
        repo: "example/storefront",
        forSend: false,
      }),
    );
    const detail = await screen.findByTestId("starter-issue-detail");
    expect(detail.textContent).toContain("#42");
    expect(detail.textContent).toContain("Login blank screen $(rm -rf /)");
    expect(startSession).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("starter-issue-open-session"));
    expect(await screen.findByTestId("session-route")).toBeTruthy();
    expect(screen.getByTestId("session-route").textContent).toBe("s-prev-42");
    expect(startSession).not.toHaveBeenCalled();

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: GITHUB_PROJECT },
      });
    });
    await screen.findByTestId("starter-issue-card-42");

    fireEvent.click(screen.getByTestId("starter-issue-draft-42"));
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(box.value).toBe(buildStarterIssueDraftPrompt("ko", 42));
    expect(box.value).not.toContain("rm -rf");
    expect(startSession).not.toHaveBeenCalled();
    expect(screen.getByTestId("starter-issue-draft-pill")).toBeTruthy();

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(revalidateSpy).toHaveBeenCalledTimes(2));
    expect(revalidateSpy).toHaveBeenLastCalledWith(GITHUB_PROJECT, 42, {
      repo: "example/storefront",
      forSend: true,
    });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
    expect(startSession.mock.calls[0]?.[0]?.issue).toEqual({
      number: 42,
      url: "https://github.com/example/storefront/issues/42",
      title: "Login blank screen $(rm -rf /)",
    });
  });

  it("blocks automatic send without losing draft or attachments when pre-send revalidation fails (closed, repo_mismatch, stale, 403, offline, unsupported)", async () => {
    const sampleIssue = {
      repo: "example/storefront",
      number: 42,
      title: "Checkout regression",
      state: "open",
      reasonKind: "failed_work" as const,
      lastActivityAt: "2026-12-14T00:00:00Z",
      latestSessionId: "s-prev-42",
      latestSessionTitle: "Failed checkout run",
      linkedSessionCount: 1,
      linkSource: "session" as const,
    };

    const cases: Array<{
      name: string;
      expectedStatus: string;
      revalidate: NonNullable<CodeDenClient["starterIssues"]>["revalidate"];
      offline?: boolean;
      dropCapability?: boolean;
    }> = [
      {
        name: "closed",
        expectedStatus: "closed",
        revalidate: async () => ({
          valid: false,
          status: "closed",
          repo: "example/storefront",
          number: 42,
          syncedAt: "2026-12-14T00:06:00Z",
          staleAfterSec: 900,
          item: null,
        }),
      },
      {
        name: "repo_mismatch",
        expectedStatus: "repo_mismatch",
        revalidate: async () => ({
          valid: false,
          status: "repo_mismatch",
          repo: "other/repo",
          number: 42,
          syncedAt: "2026-12-14T00:06:00Z",
          staleAfterSec: 900,
          item: null,
        }),
      },
      {
        name: "stale",
        expectedStatus: "stale",
        revalidate: async () => ({
          valid: false,
          status: "stale",
          repo: "example/storefront",
          number: 42,
          syncedAt: "2026-12-13T00:00:00Z",
          staleAfterSec: 900,
          item: null,
        }),
      },
      {
        name: "permission_denied",
        expectedStatus: "permission_denied",
        revalidate: async () => {
          throw new ApiRequestError(403, "readonly_scope", "Forbidden");
        },
      },
      {
        name: "offline",
        expectedStatus: "offline",
        offline: true,
        revalidate: async () => {
          throw new Error("should not call when offline");
        },
      },
      {
        name: "unsupported",
        expectedStatus: "unsupported",
        dropCapability: true,
        revalidate: async () => {
          throw new Error("should not call when capability missing");
        },
      },
    ];

    for (const tc of cases) {
      localStorage.clear();
      useComposerStore.setState({ drafts: {}, focusToken: 0 });
      useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
      useConnectionStore.setState({ disconnected: false, auth: "ok", hostMode: "normal" });

      const base = createMockClient();
      const baseSnap = await base.getSnapshot();
      const { client, startSession } = createSpiedClient({
        getSnapshot: async () =>
          tc.dropCapability
            ? {
                ...baseSnap,
                capabilities: {
                  schema: baseSnap.capabilities?.schema ?? 1,
                  items: {
                    ...baseSnap.capabilities?.items,
                    "sessions.starter_issues": {
                      state: "unavailable" as const,
                      reason: "disabled" as const,
                    },
                  },
                },
              }
            : baseSnap,
        starterIssues: {
          list: async () => ({
            status: "ok",
            repo: "example/storefront",
            syncedAt: "2026-12-14T00:05:00Z",
            staleAfterSec: 900,
            items: [sampleIssue],
          }),
          revalidate: tc.revalidate,
        },
      });

      const rendered = renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, {
        withRouter: true,
      });
      await screen.findByTestId("new-session");
      const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;

      if (tc.dropCapability) {
        const st = await screen.findByTestId("starter-issue-status");
        expect(st.getAttribute("data-issue-status")).toBe("unsupported");
        act(() => {
          useComposerStore
            .getState()
            .setText(newSessionDraftKey(GITHUB_PROJECT), buildStarterIssueDraftPrompt("ko", 42));
          useNewSessionStore.getState().setStarterIssue(GITHUB_PROJECT, {
            repo: "example/storefront",
            number: 42,
            title: sampleIssue.title,
            syncedAt: null,
          });
        });
      } else {
        await screen.findByTestId("starter-issue-card-42");
        fireEvent.click(screen.getByTestId("starter-issue-draft-42"));
      }

      pasteImage(box);
      await screen.findByRole("button", { name: "Remove image.png" });
      const expectedText = box.value;

      if (tc.offline) {
        act(() => {
          useConnectionStore.setState({ disconnected: true });
        });
      }

      fireEvent.keyDown(box, { key: "Enter" });
      const banner = await screen.findByTestId("starter-issue-send-blocked");
      expect(banner.getAttribute("data-revalidation-status"), tc.name).toBe(tc.expectedStatus);
      expect(startSession, tc.name).not.toHaveBeenCalled();
      expect(box.value, tc.name).toBe(expectedText);
      expect(
        getDraft(useComposerStore.getState(), newSessionDraftKey(GITHUB_PROJECT)).attachments,
        tc.name,
      ).toHaveLength(1);

      fireEvent.click(screen.getByTestId("starter-issue-blocked-unlink"));
      expect(screen.queryByTestId("starter-issue-send-blocked")).toBeNull();
      expect(box.value, tc.name).toBe(expectedText);
      rendered.unmount();
    }
  });

  it("never overwrites active typing or leaks across projects when delayed starter-issues response resolves, and deduplicates double Enter during revalidation", async () => {
    const delayedList = Promise.withResolvers<StarterIssuesListResponse>();
    const delayedReval = Promise.withResolvers<{
      valid: boolean;
      status: "ok";
      repo: string;
      number: number;
      syncedAt: string;
      staleAfterSec: number;
      item: null;
    }>();
    const listSpy = vi.fn((projectId: string) => {
      if (projectId === GITHUB_PROJECT) return delayedList.promise;
      return Promise.resolve<StarterIssuesListResponse>({
        status: "never_synced",
        repo: "example/billing",
        syncedAt: null,
        staleAfterSec: 900,
        items: [],
      });
    });
    const revalidateSpy = vi.fn(() => delayedReval.promise);
    const { client, startSession } = createSpiedClient({
      starterIssues: { list: listSpy, revalidate: revalidateSpy },
    });
    const { router } = await openInRouter(client, GITHUB_PROJECT);

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "사용자가 입력 중인 소중한 초안" } });

    await act(async () => {
      delayedList.resolve({
        status: "ok",
        repo: "example/storefront",
        syncedAt: "2026-12-14T00:05:00Z",
        staleAfterSec: 900,
        items: [
          {
            repo: "example/storefront",
            number: 99,
            title: "Delayed issue",
            state: "open",
            reasonKind: "linked_open",
            lastActivityAt: "2026-12-14T00:04:00Z",
            latestSessionId: null,
            latestSessionTitle: null,
            linkedSessionCount: 1,
            linkSource: "session",
          },
        ],
      });
      await Promise.resolve();
    });
    expect(box.value).toBe("사용자가 입력 중인 소중한 초안");

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: OTHER_PROJECT },
      });
    });
    expect(screen.queryByTestId("starter-issue-card-99")).toBeNull();

    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: GITHUB_PROJECT },
      });
    });
    act(() => {
      useNewSessionStore.getState().setStarterIssue(GITHUB_PROJECT, {
        repo: "example/storefront",
        number: 99,
        title: "Delayed issue",
        syncedAt: "2026-12-14T00:05:00Z",
      });
    });
    const boxBack = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.keyDown(boxBack, { key: "Enter" });
    fireEvent.keyDown(boxBack, { key: "Enter" });
    await waitFor(() => expect(revalidateSpy).toHaveBeenCalledTimes(1));

    await act(async () => {
      delayedReval.resolve({
        valid: true,
        status: "ok",
        repo: "example/storefront",
        number: 99,
        syncedAt: "2026-12-14T00:06:00Z",
        staleAfterSec: 900,
        item: null,
      });
      await Promise.resolve();
    });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));
  });

  it("aborts delayed Visit-1 revalidation after A->B->A roundtrip without starting a session or clearing restored draft (r4907487681)", async () => {
    const delayedReval = Promise.withResolvers<{
      valid: boolean;
      status: "ok";
      repo: string;
      number: number;
      syncedAt: string;
      staleAfterSec: number;
      item: null;
    }>();
    const revalidateSpy = vi.fn(() => delayedReval.promise);
    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: async () => ({
          status: "never_synced",
          repo: "example/storefront",
          syncedAt: null,
          staleAfterSec: 900,
          items: [],
        }),
        revalidate: revalidateSpy,
      },
    });
    const { router } = await openInRouter(client, GITHUB_PROJECT);

    act(() => {
      useComposerStore.getState().setText(newSessionDraftKey(GITHUB_PROJECT), "A에서 복원된 초안");
      useNewSessionStore.getState().setStarterIssue(GITHUB_PROJECT, {
        repo: "example/storefront",
        number: 42,
        title: "Stale roundtrip issue",
        syncedAt: "2026-12-14T00:05:00Z",
      });
    });

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(revalidateSpy).toHaveBeenCalledTimes(1));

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

    await act(async () => {
      delayedReval.resolve({
        valid: true,
        status: "ok",
        repo: "example/storefront",
        number: 42,
        syncedAt: "2026-12-14T00:06:00Z",
        staleAfterSec: 900,
        item: null,
      });
      await Promise.resolve();
    });
    await Promise.resolve();

    expect(startSession).not.toHaveBeenCalled();
    const boxAfter = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(boxAfter.value).toBe("A에서 복원된 초안");
  });

  it("aborts delayed conflict-decision revalidation after A->B->A roundtrip without starting a session or clearing restored draft (r4907487681)", async () => {
    const delayedDecideReval = Promise.withResolvers<{
      valid: boolean;
      status: "ok";
      repo: string;
      number: number;
      syncedAt: string;
      staleAfterSec: number;
      item: null;
    }>();
    let revalCount = 0;
    const revalidateSpy = vi.fn(async () => {
      revalCount += 1;
      if (revalCount === 1) {
        return {
          valid: true,
          status: "ok" as const,
          repo: "example/storefront",
          number: 42,
          syncedAt: "2026-12-14T00:05:00Z",
          staleAfterSec: 900,
          item: null,
        };
      }
      return delayedDecideReval.promise;
    });
    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: async () => ({
          status: "never_synced",
          repo: "example/storefront",
          syncedAt: null,
          staleAfterSec: 900,
          items: [],
        }),
        revalidate: revalidateSpy,
      },
    });
    startSession.mockResolvedValueOnce({
      status: "conflict",
      existing: [
        {
          kind: "session",
          id: "s-existing",
          sessionId: "s-existing",
          projectId: GITHUB_PROJECT,
          startedBy: { kind: "user" },
          purpose: "Existing session",
          workKey: "issue-42",
          scope: { projectId: GITHUB_PROJECT },
          progress: null,
          status: "running",
          startedAt: "2026-12-14T00:00:00Z",
        },
      ],
    });
    const { router } = await openInRouter(client, GITHUB_PROJECT);

    act(() => {
      useComposerStore.getState().setText(newSessionDraftKey(GITHUB_PROJECT), "충돌 재검증 초안");
      useNewSessionStore.getState().setStarterIssue(GITHUB_PROJECT, {
        repo: "example/storefront",
        number: 42,
        title: "Conflict issue",
        syncedAt: "2026-12-14T00:05:00Z",
      });
    });

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));

    const waitBtn = await screen.findByRole("button", { name: /Wait/i });
    fireEvent.click(waitBtn);
    await waitFor(() => expect(revalidateSpy).toHaveBeenCalledTimes(2));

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

    await act(async () => {
      delayedDecideReval.resolve({
        valid: true,
        status: "ok",
        repo: "example/storefront",
        number: 42,
        syncedAt: "2026-12-14T00:06:00Z",
        staleAfterSec: 900,
        item: null,
      });
      await Promise.resolve();
    });
    await Promise.resolve();

    expect(startSession).toHaveBeenCalledTimes(1);
    const boxAfter = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    expect(boxAfter.value).toBe("충돌 재검증 초안");
  });

  it("revalidates before opening read-only issue detail and rejects closed/403/stale/superseded responses while preserving draft (r4907487686)", async () => {
    const sampleIssue = {
      repo: "example/storefront",
      number: 42,
      title: "Detail revalidation issue",
      state: "open",
      reasonKind: "linked_open" as const,
      lastActivityAt: "2026-12-14T00:00:00Z",
      latestSessionId: "s-prev-42",
      latestSessionTitle: "Prior session",
      linkedSessionCount: 1,
      linkSource: "session" as const,
    };
    const delayedReval = Promise.withResolvers<{
      valid: boolean;
      status: "ok" | "closed";
      repo: string;
      number: number;
      syncedAt: string;
      staleAfterSec: number;
      item: typeof sampleIssue | null;
    }>();
    let callIdx = 0;
    const revalidateSpy = vi.fn(async () => {
      callIdx += 1;
      if (callIdx === 1) {
        return {
          valid: false,
          status: "closed" as const,
          repo: "example/storefront",
          number: 42,
          syncedAt: "2026-12-14T00:06:00Z",
          staleAfterSec: 900,
          item: null,
        };
      }
      if (callIdx === 2) {
        throw new ApiRequestError(403, "readonly_scope", "Forbidden");
      }
      return delayedReval.promise;
    });
    const { client, startSession } = createSpiedClient({
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "example/storefront",
          syncedAt: "2026-12-14T00:05:00Z",
          staleAfterSec: 900,
          items: [sampleIssue],
        }),
        revalidate: revalidateSpy,
      },
    });
    const { router } = await openInRouter(client, GITHUB_PROJECT);
    await screen.findByTestId("starter-issue-card-42");

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "상세 확인 중 보존될 초안" } });
    fireEvent.click(screen.getByTestId("starter-reopen"));

    fireEvent.click(screen.getByTestId("starter-issue-view-42"));
    const closedBanner = await screen.findByTestId("starter-issue-detail-blocked");
    expect(closedBanner.getAttribute("data-revalidation-status")).toBe("closed");
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
    expect(box.value).toBe("상세 확인 중 보존될 초안");

    fireEvent.click(screen.getByTestId("starter-issue-view-42"));
    await waitFor(() =>
      expect(
        screen.getByTestId("starter-issue-detail-blocked").getAttribute("data-revalidation-status"),
      ).toBe("permission_denied"),
    );
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
    expect(box.value).toBe("상세 확인 중 보존될 초안");

    fireEvent.click(screen.getByTestId("starter-issue-view-42"));
    await waitFor(() => expect(revalidateSpy).toHaveBeenCalledTimes(3));
    await act(async () => {
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: OTHER_PROJECT },
      });
      await router.navigate({
        to: "/projects/$projectId/new",
        params: { projectId: GITHUB_PROJECT },
      });
      delayedReval.resolve({
        valid: true,
        status: "ok",
        repo: "example/storefront",
        number: 42,
        syncedAt: "2026-12-14T00:07:00Z",
        staleAfterSec: 900,
        item: sampleIssue,
      });
      await Promise.resolve();
    });
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("clears previously cached issue cards and open detail immediately when list refetch fails with 403 (r4907487693)", async () => {
    const sampleIssue = {
      repo: "example/storefront",
      number: 42,
      title: "Cached card that must disappear on 403",
      state: "open",
      reasonKind: "linked_open" as const,
      lastActivityAt: "2026-12-14T00:00:00Z",
      latestSessionId: "s-prev-42",
      latestSessionTitle: "Prior session",
      linkedSessionCount: 1,
      linkSource: "session" as const,
    };
    let shouldFailRefetch = false;
    const listSpy = vi.fn(async () => {
      if (shouldFailRefetch) {
        throw new ApiRequestError(403, "forbidden", "Forbidden");
      }
      return {
        status: "ok" as const,
        repo: "example/storefront",
        syncedAt: "2026-12-14T00:05:00Z",
        staleAfterSec: 900,
        items: [sampleIssue],
      };
    });
    const revalidateSpy = vi.fn(async () => ({
      valid: true,
      status: "ok" as const,
      repo: "example/storefront",
      number: 42,
      syncedAt: "2026-12-14T00:05:00Z",
      staleAfterSec: 900,
      item: sampleIssue,
    }));
    const { client } = createSpiedClient({
      starterIssues: { list: listSpy, revalidate: revalidateSpy },
    });
    const { queryClient } = renderWithClient(
      <NewSessionPage projectId={GITHUB_PROJECT} />,
      client,
      {
        withRouter: true,
      },
    );

    await screen.findByTestId("starter-issue-card-42");
    fireEvent.click(screen.getByTestId("starter-issue-view-42"));
    await screen.findByTestId("starter-issue-detail");

    shouldFailRefetch = true;
    await act(async () => {
      await queryClient.refetchQueries({ queryKey: ["starter-issues", GITHUB_PROJECT] });
    });

    const notice = await screen.findByTestId("starter-issue-status");
    expect(notice.getAttribute("data-issue-status")).toBe("error");
    expect(screen.queryByTestId("starter-issue-card-42")).toBeNull();
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
  });

  it("maps HTTP 404, 501, and 503 capability_unavailable list errors to unsupported instead of generic error (MINOR #1)", async () => {
    const unsupportedErrors = [
      new ApiRequestError(404, "not_found", "Not Found"),
      new ApiRequestError(501, "not_implemented", "Not Implemented"),
      new ApiRequestError(503, "capability_unavailable", "Capability disabled"),
    ];
    for (const err of unsupportedErrors) {
      const { client } = createSpiedClient({
        starterIssues: {
          list: async () => {
            throw err;
          },
          revalidate: async () => {
            throw err;
          },
        },
      });
      const rendered = renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, {
        withRouter: true,
      });
      await waitFor(() =>
        expect(screen.getByTestId("starter-issue-status").getAttribute("data-issue-status")).toBe(
          "unsupported",
        ),
      );
      rendered.unmount();
    }
  });

  it("keeps starter-issue-detail-blocked visible even after invalidateQueries refetches an empty list when the last open issue closes", async () => {
    const sampleIssue = {
      repo: "example/storefront",
      number: 42,
      title: "Last open issue",
      state: "open",
      reasonKind: "linked_open" as const,
      lastActivityAt: "2026-12-14T00:00:00Z",
      latestSessionId: "s-prev-42",
      latestSessionTitle: "Prior session",
      linkedSessionCount: 1,
      linkSource: "session" as const,
    };
    let closedOnServer = false;
    const { client } = createSpiedClient({
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "example/storefront",
          syncedAt: "2026-12-14T00:05:00Z",
          staleAfterSec: 900,
          items: closedOnServer ? [] : [sampleIssue],
        }),
        revalidate: async () => ({
          valid: false,
          status: "closed",
          repo: "example/storefront",
          number: 42,
          syncedAt: "2026-12-14T00:06:00Z",
          staleAfterSec: 900,
          item: null,
        }),
      },
    });

    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("starter-issue-card-42");

    closedOnServer = true;
    fireEvent.click(screen.getByTestId("starter-issue-view-42"));

    await waitFor(() => expect(screen.queryByTestId("starter-issue-card-42")).toBeNull());
    const blocked = await screen.findByTestId("starter-issue-detail-blocked");
    expect(blocked.getAttribute("data-revalidation-status")).toBe("closed");
    expect(screen.queryByTestId("starter-issue-detail")).toBeNull();
  });
});
