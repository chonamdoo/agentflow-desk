import type { UserInputInit } from "@codeden/contracts";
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
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import {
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

  it("separates SC1 pending notice from offline and permission block notices", async () => {
    const snap = await createMockClient().getSnapshot();
    const ghProject = snap.projects.find((p) => p.id === GITHUB_PROJECT);
    const localProject = snap.projects.find((p) => p.id === LOCAL_PROJECT);
    expect(ghProject).toBeTruthy();
    expect(localProject).toBeTruthy();
    if (!ghProject || !localProject) return;

    expect(resolveStarterIssueNoticeKind(ghProject, false, null)).toBe("sc1_pending");
    expect(resolveStarterIssueNoticeKind(ghProject, true, null)).toBe("offline");
    expect(resolveStarterIssueNoticeKind(ghProject, false, "policy_blocked")).toBe("none");
    expect(resolveStarterIssueNoticeKind(localProject, false, null)).toBe("none");
  });
});

describe("NewSessionPage SC2 starters, guide, draft protection, and lifecycle guards", () => {
  it("never calls GitHub issues/issue/sync APIs before SC1 (#1008) is wired and shows pending notice", async () => {
    const { client, startSession, githubIssues, githubIssue, githubSync } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={GITHUB_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const status = await screen.findByTestId("starter-issue-status");
    expect(status.getAttribute("data-issue-status")).toBe("sc1_pending");
    expect(status.textContent).toContain("서버 최소 조회 기능");
    expect(githubIssues).not.toHaveBeenCalled();
    expect(githubIssue).not.toHaveBeenCalled();
    expect(githubSync).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("fills draft only with caret at end on starter click, is idempotent on double-click, and never sends", async () => {
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    expect(screen.getByRole("heading", { name: "무엇을 맡길까요?" })).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "배포 전 꼭 확인할 테스트와 예상 결과를 알려 줘" }),
    ).toBeTruthy();
    expect(screen.queryByTestId("starter-issue-status")).toBeNull();

    const guideBtn = screen.getByTestId("starter-card-guide");
    fireEvent.click(guideBtn);
    const guide = await screen.findByTestId("new-session-guide");
    expect(guide.textContent).toContain("@를 입력하면");
    expect(guide.textContent).toContain("/를 입력하면");

    fireEvent.click(screen.getByTestId("starter-guide-close"));
    expect(screen.queryByTestId("new-session-guide")).toBeNull();

    const runCard = screen.getByTestId("starter-card-project_structure");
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
    fireEvent.click(screen.getByTestId("starter-card-recent_changes"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(box.value).toBe("기존 사용자 메모");

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-keep"));
    expect(box.value).toBe("기존 사용자 메모");
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);

    fireEvent.click(screen.getByTestId("starter-card-recent_changes"));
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
    fireEvent.click(screen.getByTestId("starter-card-recent_changes"));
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
    fireEvent.click(screen.getByTestId("starter-card-project_structure"));
    const dialog2 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog2).getByTestId("starter-overwrite-replace"));

    await screen.findByTestId("starter-undo-replace");
    fireEvent.compositionStart(box);
    expect(screen.queryByTestId("starter-undo-replace")).toBeNull();
    fireEvent.compositionEnd(box);
  });

  it("links to the latest failure by instant and removes cached titles immediately on lock", async () => {
    const { client } = createSpiedClient();
    const snapshot = await client.getSnapshot();
    const session = snapshot.sessions.find((s) => s.role === "agent");
    if (!session) throw new Error("Expected an agent session");
    const failed = {
      ...session,
      role: "agent" as const,
      status: "failed" as const,
      projectId: LOCAL_PROJECT,
      archivedAt: null,
    };
    client.getSnapshot = async () => ({
      ...snapshot,
      sessions: [
        { ...failed, id: "older", title: "이전 작업", updatedAt: "2026-12-13T08:00:00Z" },
        { ...failed, id: "latest", title: "실패한 작업", updatedAt: "2026-12-13T08:00:00.500Z" },
        { ...failed, id: "offset", title: "오래된 작업", updatedAt: "2026-12-13T16:59:59+09:00" },
      ],
    });
    await openInRouter(client, LOCAL_PROJECT);
    const link = await screen.findByRole("link", { name: /실패한 작업/ });
    expect(link.getAttribute("href")).toBe("/sessions/latest");
    act(() => useConnectionStore.setState({ auth: "unauthorized" }));
    expect(screen.queryByText("실패한 작업")).toBeNull();
    expect(screen.queryByRole("link", { name: /실패한 작업/ })).toBeNull();
  });

  it("re-validates lock and pause state at overwrite confirmation time and cancels cleanly on revocation", async () => {
    const { client, startSession } = createSpiedClient();
    renderWithClient(<NewSessionPage projectId={LOCAL_PROJECT} />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "보존할 초안" } });
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-card-recent_changes"));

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
    expect(
      (screen.getByTestId("starter-card-project_structure") as HTMLButtonElement).disabled,
    ).toBe(true);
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
    fireEvent.click(screen.getByTestId("starter-card-recent_changes"));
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
    expect(
      (screen.getByTestId("starter-card-project_structure") as HTMLButtonElement).disabled,
    ).toBe(true);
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
    fireEvent.click(screen.getByTestId("starter-card-project_structure"));

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).queryByTestId("starter-overwrite-append")).toBeNull();
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-replace"));
    expect(box.value).toBe(getStarterCopy("ko").examples[0]?.prompt);
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey(LOCAL_PROJECT)).attachments,
    ).toHaveLength(1);
    expect(startSession).not.toHaveBeenCalled();
  });
});
