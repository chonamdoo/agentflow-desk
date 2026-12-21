import type { Capabilities, Project, Session, StarterIssueItem } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { roleDraftKey } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES, translate } from "@/lib/i18n";
import { applyStarterDraftText, applySuggestionDraftText } from "@/lib/new-session-starters";
import { HomePage } from "@/routes/home";
import { NewSessionPage } from "@/routes/new-session";
import { PmPage } from "@/routes/pm";
import { SessionPage } from "@/routes/session";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

function pasteImage(target: HTMLElement, name = "memo.png") {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], name, { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

function makeCapabilities(starterIssuesAvailable: boolean): Capabilities {
  return {
    schema: 1,
    items: {
      "sessions.starter_issues": starterIssuesAvailable
        ? { state: "available" }
        : { state: "unavailable", reason: "not_built" },
    },
  };
}

function makeLocalProject(template: Project, id: string, name: string, path: string): Project {
  const { github: _github, ...rest } = template as Project & { github?: unknown };
  return {
    ...rest,
    id,
    name,
    slug: id.toLowerCase().replace(/[^a-z0-9-]/g, "-"),
    kind: "local",
    path,
    defaultBranch: "main",
    isGitRepo: false,
    killSwitch: false,
    archivedAt: null,
  };
}

const SAMPLE_ISSUE: StarterIssueItem = {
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

function SwitchablePmHost({
  initialProjectId,
  targets,
}: {
  readonly initialProjectId: string;
  readonly targets: readonly { readonly testId: string; readonly projectId: string }[];
}) {
  const [pid, setPid] = useState(initialProjectId);
  return (
    <>
      {targets.map((target) => (
        <button
          key={target.testId}
          type="button"
          data-testid={target.testId}
          onClick={() => setPid(target.projectId)}
        >
          {target.projectId}
        </button>
      ))}
      <PmPage projectId={pid} />
    </>
  );
}

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  useConnectionStore.setState({ auth: "ok", hostMode: "normal", disconnected: false });
  act(() => useLocaleStore.getState().setLanguage("ko"));
});

describe("Starter identity boundaries", () => {
  const scope = {
    origin: "https://desk.test",
    hostEnvironmentId: "host",
    accountScope: "first",
    deviceId: "device",
  };

  it("waits for draft identity before reading project starter issues", async () => {
    const base = createMockClient();
    const list = vi.fn(async () => ({
      status: "ok" as const,
      repo: SAMPLE_ISSUE.repo,
      syncedAt: "2026-12-14T00:05:00.000Z",
      staleAfterSec: 900,
      items: [SAMPLE_ISSUE],
    }));
    useConnectionStore.setState({ checkingDrafts: true, draftScope: null });
    const view = renderWithClient(
      <PmPage projectId="p-storefront" />,
      {
        ...base,
        starterIssues: { list, revalidate: vi.fn() },
        getSnapshot: async () => ({
          ...(await base.getSnapshot()),
          capabilities: makeCapabilities(true),
          sessions: [],
          roleSessions: { orchestrator: null, pms: {} },
        }),
      },
      { withRouter: true },
    );
    try {
      await screen.findByTestId("role-chat-start");
      expect(list).not.toHaveBeenCalled();
      act(() => useConnectionStore.setState({ checkingDrafts: false, draftScope: scope }));
      expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();
      expect(list).toHaveBeenCalledTimes(1);
    } finally {
      view.unmount();
      useConnectionStore.getState().setAuth("unauthorized");
      useConnectionStore.getState().setAuth("ok");
    }
  });

  it.each([
    ["home-starter-todo", <HomePage key="home-starter-todo" />, "starter-undo-replace"],
    [
      "pm-starter-writing",
      <PmPage key="pm-starter-writing" projectId="p-storefront" />,
      "starter-undo-replace",
    ],
    [
      "pm-starter-issue-draft-918",
      <PmPage key="pm-starter-issue-draft-918" projectId="p-storefront" />,
      "pm-starter-undo-replace",
    ],
    [
      "starter-card-plan_change",
      <NewSessionPage key="starter-card-plan_change" projectId="p-notes" />,
      "starter-undo-replace",
    ],
  ] as const)(
    "drops %s previews on suspension and undo on identity change",
    async (id, page, undo) => {
      const base = createMockClient();
      const client: CodeDenClient = {
        ...base,
        starterIssues: {
          list: async () => ({
            status: "ok",
            repo: SAMPLE_ISSUE.repo,
            syncedAt: "2026-12-14T00:05:00.000Z",
            staleAfterSec: 900,
            items: [SAMPLE_ISSUE],
          }),
          revalidate: vi.fn(),
        },
        getSnapshot: async () => ({
          ...(await base.getSnapshot()),
          capabilities: makeCapabilities(true),
          sessions: [],
          roleSessions: { orchestrator: null, pms: {} },
        }),
      };
      useConnectionStore.setState({ draftScope: scope });
      const view = renderWithClient(page, client, { withRouter: true });
      try {
        const isNew = id === "starter-card-plan_change";
        const box = (await screen.findByRole(isNew ? "combobox" : "textbox", {
          name: MESSAGES.ko["composer.messageAria"],
        })) as HTMLTextAreaElement;
        const open = async () => {
          fireEvent.click(await screen.findByTestId(id));
          return screen.findByTestId("starter-overwrite-dialog");
        };
        fireEvent.change(box, { target: { value: "비공개 초안" } });
        if (isNew) fireEvent.click(await screen.findByTestId("starter-reopen"));
        expect((await open()).textContent).toContain("비공개 초안");
        act(() => useConnectionStore.setState({ draftScope: null, checkingDrafts: true }));
        expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
        expect(box.value).toBe("");
        act(() => useConnectionStore.setState({ draftScope: scope, checkingDrafts: false }));
        expect(box.value).toBe("비공개 초안");
        expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull();
        fireEvent.click(within(await open()).getByTestId("starter-overwrite-replace"));
        const applied = box.value;
        expect(screen.getByTestId(undo)).toBeTruthy();
        act(() =>
          useConnectionStore.setState({ draftScope: { ...scope, accountScope: "second" } }),
        );
        expect(box.value).toBe("");
        fireEvent.change(box, { target: { value: applied } });
        expect(screen.queryByTestId(undo)).toBeNull();
      } finally {
        view.unmount();
        useConnectionStore.getState().setAuth("unauthorized");
        useConnectionStore.getState().setAuth("ok");
      }
    },
  );
});

describe("Issue #1193 Phase A Web: D-option neutral Home and searchable 24+ project picker", () => {
  it("renders D-option Home copy, 3 starters, 0 sends/writes on click, and searchable 25-project resume modal", async () => {
    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    const startSession = vi.fn(base.startSession);
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const projects: Project[] = Array.from({ length: 25 }, (_, index) =>
      makeLocalProject(
        template,
        `p-bulk-${index + 1}`,
        index === 17 ? "예약 안내문 교정" : `프로젝트 ${index + 1}`,
        `/workspace/project-${index + 1}`,
      ),
    );
    const client: CodeDenClient = {
      ...base,
      startSession,
      orchestration: { ...base.orchestration, send },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          projects,
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });

    expect(await screen.findByTestId("home-starter-writing")).toBeTruthy();
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();
    expect(screen.getByText("무엇을 도와드릴까요?")).toBeTruthy();
    expect(screen.getByText("AI 동료들과 함께 일하는 공간")).toBeTruthy();
    expect(screen.getByText("보내기 전에 내용을 고칠 수 있어요.")).toBeTruthy();
    expect(screen.getByTestId("home-starter-writing").textContent).toContain("글 다듬기");
    expect(screen.getByTestId("home-starter-todo").textContent).toContain("할 일 정리하기");
    expect(screen.getByTestId("home-starter-resume-project").textContent).toContain(
      "프로젝트 이어가기",
    );
    for (const starter of ["writing", "todo"]) {
      const card = screen.getByTestId(`home-starter-${starter}`);
      expect(card.querySelector(".lucide-arrow-up-right")).toBeTruthy();
    }
    expect(
      screen.getByTestId("home-starter-resume-project").querySelector(".lucide-chevron-right"),
    ).toBeTruthy();
    expect(screen.queryByText(/풀 리퀘스트/)).toBeNull();
    expect(screen.queryByText(/QA 상태/)).toBeNull();

    fireEvent.click(screen.getByTestId("home-starter-todo"));
    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box.value).toBe(MESSAGES.ko["home.starterTodoDraft"]);
    expect(send).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("home-starter-resume-project"));
    const dialog = await screen.findByTestId("home-project-picker-dialog");
    expect(within(dialog).getByTestId("home-project-picker-count").textContent).toContain("25개");

    const search = within(dialog).getByTestId("home-project-picker-search");
    fireEvent.change(search, { target: { value: "안내문" } });
    expect(within(dialog).getByTestId("home-project-picker-count").textContent).toContain("1개");
    expect(within(dialog).getByTestId("home-project-picker-item-p-bulk-18")).toBeTruthy();

    fireEvent.click(within(dialog).getByTestId("home-project-picker-item-p-bulk-18"));
    await waitFor(() => expect(screen.queryByTestId("home-project-picker-dialog")).toBeNull());
    expect(send).not.toHaveBeenCalled();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("preserves leading/trailing whitespace, line breaks, single newline append, cursor at end, attachments, undo, and IME guard", async () => {
    expect(applySuggestionDraftText("  첫 줄\n둘째 줄  ", "추가 문장", "append")).toBe(
      "  첫 줄\n둘째 줄  \n추가 문장",
    );
    expect(applyStarterDraftText("  앞뒤 공백  ", "새 문장", "append")).toBe(
      "  앞뒤 공백  \n새 문장",
    );

    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    await screen.findByTestId("home-starter-writing");

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    const originalDraft = "  첫 줄 메모\n둘째 줄 메모  ";
    fireEvent.change(box, { target: { value: originalDraft } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove memo.png" });

    fireEvent.keyDown(box, { key: "Enter", keyCode: 229 });
    expect(send).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("home-starter-todo"));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).getByTestId("starter-overwrite-preview").textContent).toBe(originalDraft);
    expect(within(dialog).getByTestId("starter-overwrite-attachments").textContent).toContain(
      "1개",
    );

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-append"));
    const expectedAppended = `${originalDraft}\n${MESSAGES.ko["home.starterTodoDraft"]}`;
    expect(box.value).toBe(expectedAppended);
    expect(box.selectionStart).toBe(expectedAppended.length);
    expect(box.selectionEnd).toBe(expectedAppended.length);
    expect(
      getDraft(useComposerStore.getState(), roleDraftKey("orchestrator", null)).attachments,
    ).toHaveLength(1);

    fireEvent.click(screen.getByTestId("starter-undo-replace"));
    expect(box.value).toBe(originalDraft);
    expect(
      getDraft(useComposerStore.getState(), roleDraftKey("orchestrator", null)).attachments,
    ).toHaveLength(1);
    expect(send).not.toHaveBeenCalled();
  });
});

describe("Issue #1193 Phase A Web: Project Start (PM + NewSession) & GitHub starter-issues", () => {
  it("renders neutral starters without dev/GitHub leakage on non-GitHub mixed projects and isolates per-project drafts", async () => {
    const base = createMockClient();
    const listIssues = vi.fn();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const mixedProject = makeLocalProject(
      template,
      "p-mixed",
      "녹취 기록",
      "/workspace/recordings",
    );
    const writingProject = makeLocalProject(
      template,
      "p-writing",
      "예약 안내문 교정",
      "/workspace/booking",
    );
    const client: CodeDenClient = {
      ...base,
      starterIssues: {
        list: listIssues,
        revalidate: vi.fn(),
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          projects: [mixedProject, writingProject],
          sessions: [],
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    const view = renderWithClient(<PmPage projectId="p-mixed" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-d-guide")).toBeTruthy();
    expect(screen.getByTestId("pm-project-context-pill").textContent).toContain("녹취 기록");
    expect(screen.getByTestId("pm-starter-writing").textContent).toContain("글 다듬기");
    expect(screen.getByTestId("pm-starter-todo").textContent).toContain("할 일 정리하기");
    expect(screen.queryByTestId("pm-starter-issues")).toBeNull();
    expect(screen.queryByText(/풀 리퀘스트/)).toBeNull();
    expect(listIssues).not.toHaveBeenCalled();

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "소식지 초안" } });
    view.unmount();

    renderWithClient(<PmPage projectId="p-writing" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-d-guide")).toBeTruthy();
    const box2 = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box2.value).toBe("");
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-mixed")).text).toBe(
      "소식지 초안",
    );
  });

  it("starts a focused PM conversation with the real project and only fills the draft", async () => {
    const base = createMockClient();
    const snap = await base.getSnapshot();
    const project = snap.projects[0];
    if (!project) throw new Error("expected mock project");
    const send = vi.fn(base.orchestration.send);
    const client = {
      ...base,
      orchestration: { ...base.orchestration, send },
      getSnapshot: async () => ({
        ...snap,
        sessions: [],
        roleSessions: { orchestrator: null, pms: {} },
      }),
    };
    const view = renderWithClient(<PmPage projectId={project.id} embedded focused />, client, {
      withRouter: true,
    });
    expect((await screen.findByTestId("pm-project-context-pill")).textContent).toContain(
      project.name,
    );
    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box.placeholder).toBe(MESSAGES.ko["pm.start.placeholder"]);
    expect(screen.queryByRole("button", { name: "읽기 전용" })).toBeNull();
    expect(screen.queryByText("읽기 전용")).toBeNull();
    expect(screen.queryByText(/저장소를 읽고 읽기 전용 명령만 실행합니다/)).toBeNull();
    expect(view.container.querySelector(".pm-permission")).toBeNull();
    expect(view.container.querySelector(".message-more")).toBeNull();
    expect(
      view.container.querySelectorAll('.message-tools button[data-composer-picker="model"]'),
    ).toHaveLength(1);
    expect(view.container.querySelector(".message-tools a")).toBeNull();
    fireEvent.click(screen.getByTestId("pm-starter-structure"));
    expect(box.value).toBe(MESSAGES.ko["pm.start.structureDraft"]);
    expect(send).not.toHaveBeenCalled();
  });

  it("loads GitHub starter-issues, opens read-only detail, and blocks PM send when forSend=true revalidation fails while preserving draft", async () => {
    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    const listIssues = vi.fn(async () => ({
      status: "ok" as const,
      repo: "acme/storefront",
      syncedAt: "2026-12-14T00:05:00.000Z",
      staleAfterSec: 900,
      items: [SAMPLE_ISSUE],
    }));
    const revalidate = vi.fn(
      async (
        _projectId: string,
        issueNumber: number,
        opts?: { repo?: string; forSend?: boolean },
      ) =>
        opts?.forSend
          ? {
              valid: false,
              status: "closed" as const,
              repo: "acme/storefront",
              number: issueNumber,
              syncedAt: "2026-12-14T00:06:00.000Z",
              staleAfterSec: 900,
              item: null,
            }
          : {
              valid: true,
              status: "ok" as const,
              repo: "acme/storefront",
              number: issueNumber,
              syncedAt: "2026-12-14T00:06:00.000Z",
              staleAfterSec: 900,
              item: SAMPLE_ISSUE,
            },
    );
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send },
      starterIssues: { list: listIssues, revalidate },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: snap.sessions.filter((s) => s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-view-918"));
    expect(await screen.findByTestId("pm-starter-issue-detail")).toBeTruthy();
    expect(revalidate).toHaveBeenCalledWith("p-storefront", 918, {
      repo: "acme/storefront",
      forSend: false,
    });
    expect(send).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box.value).toContain("#918");
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();
    expect(send).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    const blocked = await screen.findByTestId("pm-starter-issue-send-blocked");
    expect(blocked.getAttribute("data-revalidation-status")).toBe("closed");
    expect(revalidate).toHaveBeenCalledWith("p-storefront", 918, {
      repo: "acme/storefront",
      forSend: true,
    });
    expect(send).not.toHaveBeenCalled();
    expect(box.value).toContain("#918");
    fireEvent.click(screen.getByTestId("pm-starter-issue-blocked-unlink"));
    expect(screen.queryByTestId("pm-starter-issue-draft-pill")).toBeNull();
    expect(box.value).toContain("#918");
    fireEvent.change(box, { target: { value: "보존할 메모" } });
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove memo.png" });
    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    fireEvent.click(screen.getByTestId("starter-overwrite-replace"));
    fireEvent.click(screen.getByTestId("pm-starter-undo-replace"));
    expect(box.value).toBe("보존할 메모");
    expect(screen.queryByTestId("pm-starter-issue-draft-pill")).toBeNull();
    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    fireEvent.click(screen.getByTestId("starter-overwrite-append"));
    expect(screen.getByTestId("pm-starter-undo-replace")).toBeTruthy();
    fireEvent.click(screen.getByTestId("pm-starter-issue-unlink"));
    expect(screen.queryByTestId("pm-starter-undo-replace")).toBeNull();
    expect(box.value).toContain("보존할 메모");
    expect(box.value).toContain("#918");
    expect(screen.getByRole("button", { name: "Remove memo.png" })).toBeTruthy();
    expect(send).not.toHaveBeenCalled();
  });

  it("shows localized Korean header and visible project name in both header and canvas on /new, and blocks send on closed starter issue", async () => {
    const base = createMockClient();
    const startSession = vi.fn(base.startSession);
    const revalidate = vi.fn<NonNullable<CodeDenClient["starterIssues"]>["revalidate"]>(
      async (_project, number, options) => ({
        valid: !options?.forSend,
        status: options?.forSend ? "closed" : "ok",
        repo: "acme/storefront",
        number,
        syncedAt: "2026-12-14T00:06:00.000Z",
        staleAfterSec: 900,
        item: options?.forSend ? null : SAMPLE_ISSUE,
      }),
    );
    const client: CodeDenClient = {
      ...base,
      startSession,
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
        };
      },
    };

    renderWithClient(<NewSessionPage projectId="p-storefront" />, client, { withRouter: true });
    await screen.findByTestId("new-session");

    expect(screen.getByTestId("new-session-project-name").textContent).toContain("Storefront");
    expect(screen.getByTestId("new-session-canvas-project").textContent).toContain("Storefront");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("새 작업 시작");
    expect(screen.queryByText("New session")).toBeNull();
    expect(screen.queryByText("Not started")).toBeNull();
    expect(screen.getByRole("button", { name: "작업 공간" }).textContent).toContain(
      "프로젝트 폴더",
    );
    expect(screen.getByRole("button", { name: "계획 모드" }).textContent).toContain("계획");
    const permission = screen.getByRole("button", { name: "권한" });
    expect(permission.textContent).toBe(
      screen.getByTestId("new-session-preflight").querySelector('[data-preflight="permission"]')
        ?.textContent,
    );

    expect(await screen.findByTestId("starter-issue-card-918")).toBeTruthy();
    fireEvent.click(screen.getByTestId("starter-issue-view-918"));
    fireEvent.click(await screen.findByTestId("starter-issue-detail-close"));
    expect(screen.queryByTestId("starter-issue-draft-from-detail")).toBeNull();
    fireEvent.click(screen.getByTestId("starter-issue-view-918"));
    fireEvent.click(await screen.findByTestId("starter-issue-draft-from-detail"));
    fireEvent.click(screen.getByTestId("starter-issue-unlink"));
    expect(startSession).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("starter-reopen"));
    fireEvent.click(screen.getByTestId("starter-issue-draft-918"));
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    pasteImage(box);
    await screen.findByRole("button", { name: "Remove memo.png" });

    fireEvent.keyDown(box, { key: "Enter" });
    const blocked = await screen.findByTestId("starter-issue-send-blocked");
    expect(blocked.getAttribute("data-revalidation-status")).toBe("closed");
    expect(startSession).not.toHaveBeenCalled();
    expect(box.value).toContain("#918");
    expect(
      getDraft(useComposerStore.getState(), newSessionDraftKey("p-storefront")).attachments,
    ).toHaveLength(1);
    fireEvent.click(screen.getByTestId("starter-issue-blocked-unlink"));
    expect(screen.queryByTestId("starter-issue-send-blocked")).toBeNull();
    expect(box.value).toContain("#918");
    expect(screen.getByRole("button", { name: "Remove memo.png" })).toBeTruthy();
    expect(startSession).not.toHaveBeenCalled();
  });

  it("preserves #1118 offline and 403 readonly guards on Home targeted PM request", async () => {
    const base = createMockClient();
    const sendHomeProjectRequest = vi.fn(async () => {
      throw new ApiRequestError(403, "forbidden", "Read-only session");
    });
    const client: CodeDenClient = {
      ...base,
      orchestration: {
        ...base.orchestration,
        sendHomeProjectRequest,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    await screen.findByTestId("home-starter-writing");
    expect(screen.queryByTestId("home-project-target-picker")).toBeNull();

    const box = screen.getByLabelText(MESSAGES.ko["composer.messageAria"]) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "/pm" } });
    const select = await screen.findByTestId("home-project-target-select");
    fireEvent.change(select, { target: { value: "p-storefront" } });
    expect(box.value).toBe("");

    fireEvent.change(box, { target: { value: "읽기 전용 권한 테스트" } });
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));

    const errorCard = await screen.findByTestId("home-project-request-error");
    expect(errorCard.getAttribute("data-error-code")).toBe("forbidden");
    expect(errorCard.textContent).toContain("읽기 전용 권한");
    expect(box.value).toBe("읽기 전용 권한 테스트");
  });

  it("enforces beforeSend, pinnedBanner, and IME guard when an existing empty PM session is active", async () => {
    const base = createMockClient();
    const sendMessage = vi.fn(base.sendMessage);
    const listIssues = vi.fn(async () => ({
      status: "ok" as const,
      repo: "acme/storefront",
      syncedAt: "2026-12-14T00:05:00.000Z",
      staleAfterSec: 900,
      items: [SAMPLE_ISSUE],
    }));
    const revalidate = vi.fn(async () => ({
      valid: false,
      status: "closed" as const,
      repo: "acme/storefront",
      number: 918,
      syncedAt: "2026-12-14T00:06:00.000Z",
      staleAfterSec: 900,
      item: null,
    }));
    const baseSnap = await base.getSnapshot();
    const templateSession = baseSnap.sessions[0];
    if (!templateSession) throw new Error("expected mock session");
    const emptyPmSession: Session = {
      ...templateSession,
      id: "s-pm-empty",
      projectId: "p-storefront",
      role: "pm",
      rootThreadId: "t-pm-empty",
      status: "idle",
      archivedAt: null,
    };
    const client: CodeDenClient = {
      ...base,
      sendMessage,
      starterIssues: { list: listIssues, revalidate },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: [emptyPmSession],
          roleSessions: { orchestrator: null, pms: { "p-storefront": emptyPmSession.id } },
        };
      },
      getSessionSnapshot: async () => ({
        seq: 1,
        session: emptyPmSession,
        threads: [
          {
            id: "t-pm-empty",
            sessionId: emptyPmSession.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: emptyPmSession.createdAt,
          },
        ],
        turns: [],
        items: [],
        earlierTurns: 0,
      }),
    };

    const pm = renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.compositionStart(box);
    fireEvent.click(screen.getByTestId("pm-starter-writing"));
    expect(box.value).toBe("");
    fireEvent.compositionEnd(box);

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    expect(box.value).toContain("#918");
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    const blocked = await screen.findByTestId("pm-starter-issue-send-blocked");
    expect(blocked.getAttribute("data-revalidation-status")).toBe("closed");
    expect(revalidate).toHaveBeenCalledWith("p-storefront", 918, {
      repo: "acme/storefront",
      forSend: true,
    });
    expect(sendMessage).not.toHaveBeenCalled();

    pm.unmount();
    renderWithClient(<SessionPage sessionId={emptyPmSession.id} />, client, { withRouter: true });
    await screen.findByText(MESSAGES.ko["composer.reviewPmIssue"]);
    const direct = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.keyDown(direct, { key: "Enter" });
    expect(direct.value).toContain("#918");
    expect(
      (screen.getByRole("button", { name: MESSAGES.ko["role.send"] }) as HTMLButtonElement)
        .disabled,
    ).toBe(true);
    expect(sendMessage).not.toHaveBeenCalled();
  });

  it("preserves selectedIssue on failed send so retry revalidates, and unlinks only after send succeeds", async () => {
    const base = createMockClient();
    let attempt = 0;
    const send = vi.fn(async () => {
      attempt += 1;
      if (attempt === 1) {
        throw new Error("temporary network failure");
      }
      return { sessionId: "s-pm-new", status: "sent" as const };
    });
    const revalidate = vi.fn(async () => ({
      valid: true,
      status: "ok" as const,
      repo: "acme/storefront",
      number: 918,
      syncedAt: "2026-12-14T00:06:00.000Z",
      staleAfterSec: 900,
      item: SAMPLE_ISSUE,
    }));
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send },
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: snap.sessions.filter((s) => s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    const initial = renderWithClient(<PmPage projectId="p-storefront" />, client, {
      withRouter: true,
    });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();
    initial.unmount();
    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(
        (
          screen.getByRole("textbox", {
            name: MESSAGES.ko["composer.messageAria"],
          }) as HTMLTextAreaElement
        ).value,
      ).toContain("#918"),
    );
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    expect(revalidate).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(screen.queryByTestId("pm-starter-issue-draft-pill")).toBeNull());
  });

  it("aborts mid-flight PM send when project switches during beforeSend revalidation", async () => {
    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    let resolveReval:
      | ((value: {
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }) => void)
      | null = null;
    const revalidate = vi.fn(
      () =>
        new Promise<{
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }>((resolve) => {
          resolveReval = resolve;
        }),
    );
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const projectB = makeLocalProject(template, "p-other", "다른 프로젝트", "/workspace/other");
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send },
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          projects: [...snap.projects, projectB],
          sessions: snap.sessions.filter((s) => s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(
      <SwitchablePmHost
        initialProjectId="p-storefront"
        targets={[{ testId: "switch-to-b", projectId: "p-other" }]}
      />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(revalidate).toHaveBeenCalledTimes(1));

    fireEvent.click(screen.getByTestId("switch-to-b"));
    await waitFor(() =>
      expect(screen.getByTestId("pm-project-context-pill").textContent).toContain("다른 프로젝트"),
    );

    await act(async () => {
      resolveReval?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:00.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    expect(send).not.toHaveBeenCalled();
  });

  it("dismisses stale StarterOverwriteDialog when switching from Project A to Project B", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const projectA = makeLocalProject(template, "p-alpha", "프로젝트 A", "/workspace/a");
    const projectB = makeLocalProject(template, "p-beta", "프로젝트 B", "/workspace/b");
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          projects: [projectA, projectB],
          sessions: [],
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(
      <SwitchablePmHost
        initialProjectId="p-alpha"
        targets={[{ testId: "switch-to-beta", projectId: "p-beta" }]}
      />,
      client,
      { withRouter: true },
    );
    expect(await screen.findByTestId("pm-starter-writing")).toBeTruthy();

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "프로젝트 A 초안" } });
    fireEvent.click(screen.getByTestId("pm-starter-todo"));
    expect(await screen.findByTestId("starter-overwrite-dialog")).toBeTruthy();

    fireEvent.click(screen.getByTestId("switch-to-beta"));
    await waitFor(() => expect(screen.queryByTestId("starter-overwrite-dialog")).toBeNull());
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-beta")).text).toBe("");
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-alpha")).text).toBe(
      "프로젝트 A 초안",
    );
  });

  it("preserves linked starter issue on Append and restores both text and linked issue on Replace + Undo in PmPage", async () => {
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate: async () => ({
          valid: true,
          status: "ok",
          repo: "acme/storefront",
          number: 918,
          syncedAt: "2026-12-14T00:06:00.000Z",
          staleAfterSec: 900,
          item: SAMPLE_ISSUE,
        }),
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: snap.sessions.filter((s) => s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    const issueDraftText = box.value;
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-todo"));
    const dialog1 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog1).getByTestId("starter-overwrite-append"));
    expect(box.value).toBe(`${issueDraftText}\n${MESSAGES.ko["pm.suggestion2Draft"]}`);
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByTestId("starter-undo-replace"));
    expect(box.value).toBe(issueDraftText);
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-writing"));
    const dialog2 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog2).getByTestId("starter-overwrite-replace"));
    expect(box.value).toBe(MESSAGES.ko["pm.suggestion1Draft"]);
    expect(screen.queryByTestId("pm-starter-issue-draft-pill")).toBeNull();

    fireEvent.click(screen.getByTestId("starter-undo-replace"));
    expect(box.value).toBe(issueDraftText);
    expect(screen.getByTestId("pm-starter-issue-draft-pill")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-todo"));
    fireEvent.click(screen.getByTestId("starter-overwrite-append"));
    expect(screen.getByTestId("starter-undo-replace")).toBeTruthy();
    fireEvent.click(screen.getByTestId("pm-starter-issue-unlink"));
    expect(screen.queryByTestId("starter-undo-replace")).toBeNull();
    expect(box.value).toBe(`${issueDraftText}\n${MESSAGES.ko["pm.suggestion2Draft"]}`);
  });

  it("blocks SuggestionGrid onAction during IME composition and renders starter arrow indicator and localized room audience label", async () => {
    expect(translate("ko", "bots.roomAudienceLabel", { members: "A, B" })).toBe("공개: A, B");
    expect(translate("en", "bots.roomAudienceLabel", { members: "A, B" })).toBe("Visible to: A, B");

    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    const resumeBtn = await screen.findByTestId("home-starter-resume-project");
    expect(resumeBtn.querySelector(".request-example-arrow")).toBeTruthy();

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    fireEvent.compositionStart(box);
    fireEvent.click(resumeBtn);
    expect(screen.queryByTestId("home-project-picker-dialog")).toBeNull();
    fireEvent.compositionEnd(box);

    useUiStore.setState({ addProjectOpen: false });
    fireEvent.click(resumeBtn);
    const picker = await screen.findByTestId("home-project-picker-dialog");
    const addBtn = within(picker).getByRole("button", { name: MESSAGES.ko["home.addProject"] });
    fireEvent.click(addBtn);
    expect(useUiStore.getState().addProjectOpen).toBe(true);
    await waitFor(() => expect(screen.queryByTestId("home-project-picker-dialog")).toBeNull());
    expect(document.activeElement).not.toBe(resumeBtn);
  });

  it("clears PmGitHubStarterIssues validatingNumber when project switches mid-flight and respects auth lock", async () => {
    const base = createMockClient();
    let resolveReval:
      | ((value: {
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }) => void)
      | null = null;
    const revalidate = vi.fn(
      () =>
        new Promise<{
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }>((resolve) => {
          resolveReval = resolve;
        }),
    );
    const baseSnap = await base.getSnapshot();
    const template = baseSnap.projects[0];
    if (!template) throw new Error("expected mock project");
    const projectB = makeLocalProject(
      template,
      "p-other-2",
      "두 번째 프로젝트",
      "/workspace/other-2",
    );
    const client: CodeDenClient = {
      ...base,
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          projects: [...snap.projects, projectB],
          sessions: snap.sessions.filter((s) => s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(
      <SwitchablePmHost
        initialProjectId="p-storefront"
        targets={[
          { testId: "to-b", projectId: "p-other-2" },
          { testId: "to-a", projectId: "p-storefront" },
        ]}
      />,
      client,
      { withRouter: true },
    );
    const viewBtn = (await screen.findByTestId("pm-starter-issue-view-918")) as HTMLButtonElement;
    fireEvent.click(viewBtn);
    await waitFor(() => expect(viewBtn.disabled).toBe(true));

    fireEvent.click(screen.getByTestId("to-b"));
    await waitFor(() =>
      expect(screen.getByTestId("pm-project-context-pill").textContent).toContain(
        "두 번째 프로젝트",
      ),
    );

    await act(async () => {
      resolveReval?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:00.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    fireEvent.click(screen.getByTestId("to-a"));
    const viewBtnAgain = (await screen.findByTestId(
      "pm-starter-issue-view-918",
    )) as HTMLButtonElement;
    expect(viewBtnAgain.disabled).toBe(false);
    expect(screen.queryByTestId("pm-starter-issue-detail")).toBeNull();
  });

  it("aborts useStartDraft.decide when starterIssue changes mid-flight during conflict resolution", async () => {
    const base = createMockClient();
    const resolveConflict = vi.fn(base.resolveConflict);
    let resolveSecondReval:
      | ((value: {
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }) => void)
      | null = null;
    let revalCalls = 0;
    const revalidate = vi.fn(() => {
      revalCalls += 1;
      if (revalCalls === 1) {
        return Promise.resolve({
          valid: true,
          status: "ok" as const,
          repo: "acme/storefront",
          number: 918,
          syncedAt: "2026-12-14T00:06:00.000Z",
          staleAfterSec: 900,
          item: SAMPLE_ISSUE,
        });
      }
      return new Promise<{
        valid: boolean;
        status: "ok";
        repo: string;
        number: number;
        syncedAt: string;
        staleAfterSec: number;
        item: StarterIssueItem;
      }>((resolve) => {
        resolveSecondReval = resolve;
      });
    });
    const startSession = vi.fn(async () => ({
      status: "conflict" as const,
      conflictId: "c-drift",
      existing: [
        {
          kind: "session" as const,
          id: "s-existing",
          sessionId: "s-existing",
          projectId: "p-storefront",
          startedBy: { kind: "pm" as const },
          purpose: "기존 작업",
          workKey: "issue-918",
          scope: { projectId: "p-storefront" },
          progress: null,
          status: "running" as const,
          startedAt: "2026-12-14T00:00:00.000Z",
        },
      ],
    }));
    const client: CodeDenClient = {
      ...base,
      startSession,
      resolveConflict,
      listConflicts: async () => [],
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
        };
      },
    };

    renderWithClient(<NewSessionPage projectId="p-storefront" />, client, { withRouter: true });
    await screen.findByTestId("new-session");
    expect(await screen.findByTestId("starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("starter-issue-draft-918"));
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(startSession).toHaveBeenCalledTimes(1));

    const waitBtn = await screen.findByRole("button", { name: /^Wait$/i });
    fireEvent.click(waitBtn);
    await waitFor(() => expect(revalidate).toHaveBeenCalledTimes(2));

    act(() => {
      useNewSessionStore.getState().setStarterIssue("p-storefront", null);
    });

    await act(async () => {
      resolveSecondReval?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:07:00.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    expect(startSession).toHaveBeenCalledTimes(1);
    expect(resolveConflict).not.toHaveBeenCalled();
  });

  it("preserves intervening text edits and new attachments during StartComposer beforeSend on success and restores safely on failure", async () => {
    const base = createMockClient();
    let shouldFail = false;
    const send = vi.fn(async (role, projectId, input) => {
      if (shouldFail) {
        throw new Error("pm start send failed");
      }
      return base.orchestration.send(role, projectId, input);
    });
    const pendingRevals: Array<
      (value: {
        valid: boolean;
        status: "ok";
        repo: string;
        number: number;
        syncedAt: string;
        staleAfterSec: number;
        item: StarterIssueItem;
      }) => void
    > = [];
    const revalidate = vi.fn(
      () =>
        new Promise<{
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }>((resolve) => {
          pendingRevals.push(resolve);
        }),
    );
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send },
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: snap.sessions.filter((s) => s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };
    const draftKey = roleDraftKey("pm", "p-storefront");

    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    const initialText = box.value;
    expect(initialText).toContain("#918");
    pasteImage(box, "first.png");
    await screen.findByRole("button", { name: "Remove first.png" });

    shouldFail = true;
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(pendingRevals).toHaveLength(1));

    pasteImage(box, "added-on-fail.png");
    await screen.findByRole("button", { name: "Remove added-on-fail.png" });

    await act(async () => {
      pendingRevals.shift()?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:00.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(box.value).toBe(initialText));
    expect(
      getDraft(useComposerStore.getState(), draftKey)
        .attachments.map((a) => a.name)
        .sort(),
    ).toEqual(["added-on-fail.png", "first.png"]);

    fireEvent.click(screen.getByRole("button", { name: "Remove added-on-fail.png" }));
    await waitFor(() =>
      expect(
        getDraft(useComposerStore.getState(), draftKey).attachments.map((a) => a.name),
      ).toEqual(["first.png"]),
    );

    shouldFail = true;
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(pendingRevals).toHaveLength(1));

    fireEvent.change(box, { target: { value: "실패 시 유지할 수정본" } });
    pasteImage(box, "keep-on-fail.png");
    await screen.findByRole("button", { name: "Remove keep-on-fail.png" });

    await act(async () => {
      pendingRevals.shift()?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:01.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(
        getDraft(useComposerStore.getState(), draftKey).attachments.map((a) => a.name),
      ).toEqual(["keep-on-fail.png", "first.png"]),
    );
    expect(box.value).toBe("실패 시 유지할 수정본");

    shouldFail = false;
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(pendingRevals).toHaveLength(1));

    fireEvent.change(box, { target: { value: "검증 중 수정한 후속 메모" } });
    pasteImage(box, "second.png");
    await screen.findByRole("button", { name: "Remove second.png" });

    await act(async () => {
      pendingRevals.shift()?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:02.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(send).toHaveBeenCalledTimes(3));
    expect(send.mock.calls[2]?.[2]?.text).toBe("실패 시 유지할 수정본");
    expect(send.mock.calls[2]?.[2]?.attachments).toHaveLength(2);
    await waitFor(() => expect(screen.queryByTestId("pm-starter-issue-draft-pill")).toBeNull());
    expect(box.value).toBe("검증 중 수정한 후속 메모");
    expect(getDraft(useComposerStore.getState(), draftKey).attachments.map((a) => a.name)).toEqual([
      "second.png",
    ]);
  });

  it("preserves intervening text edits and new attachments during SessionComposer beforeSend on success and restores safely on failure", async () => {
    const base = createMockClient();
    let shouldFail = false;
    const send = vi.fn(async (role, projectId, input, mode) => {
      if (shouldFail) {
        throw new Error("pm session send failed");
      }
      return base.orchestration.send(role, projectId, input, mode);
    });
    const pendingRevals: Array<
      (value: {
        valid: boolean;
        status: "ok";
        repo: string;
        number: number;
        syncedAt: string;
        staleAfterSec: number;
        item: StarterIssueItem;
      }) => void
    > = [];
    const revalidate = vi.fn(
      () =>
        new Promise<{
          valid: boolean;
          status: "ok";
          repo: string;
          number: number;
          syncedAt: string;
          staleAfterSec: number;
          item: StarterIssueItem;
        }>((resolve) => {
          pendingRevals.push(resolve);
        }),
    );
    const baseSnap = await base.getSnapshot();
    const templateSession = baseSnap.sessions[0];
    if (!templateSession) throw new Error("expected mock session");
    const emptyPmSession: Session = {
      ...templateSession,
      id: "s-pm-empty-before-send",
      projectId: "p-storefront",
      role: "pm",
      rootThreadId: "t-pm-empty-before-send",
      status: "idle",
      archivedAt: null,
    };
    const client: CodeDenClient = {
      ...base,
      orchestration: { ...base.orchestration, send },
      starterIssues: {
        list: async () => ({
          status: "ok",
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        }),
        revalidate,
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: [emptyPmSession],
          roleSessions: { orchestrator: null, pms: { "p-storefront": emptyPmSession.id } },
        };
      },
      getSessionSnapshot: async () => ({
        seq: 1,
        session: emptyPmSession,
        threads: [
          {
            id: "t-pm-empty-before-send",
            sessionId: emptyPmSession.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: emptyPmSession.createdAt,
          },
        ],
        turns: [],
        items: [],
        earlierTurns: 0,
      }),
    };

    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    const box = screen.getByRole("combobox", { name: "메시지" }) as HTMLTextAreaElement;
    const initialText = box.value;
    expect(initialText).toContain("#918");
    pasteImage(box, "session-first.png");
    await screen.findByRole("button", { name: "Remove session-first.png" });

    shouldFail = true;
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(pendingRevals).toHaveLength(1));

    pasteImage(box, "session-added-on-fail.png");
    await screen.findByRole("button", { name: "Remove session-added-on-fail.png" });

    await act(async () => {
      pendingRevals.shift()?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:00.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(box.value).toBe(initialText));
    expect(
      getDraft(useComposerStore.getState(), emptyPmSession.id)
        .attachments.map((a) => a.name)
        .sort(),
    ).toEqual(["session-added-on-fail.png", "session-first.png"]);

    fireEvent.click(screen.getByRole("button", { name: "Remove session-added-on-fail.png" }));
    await waitFor(() =>
      expect(
        getDraft(useComposerStore.getState(), emptyPmSession.id).attachments.map((a) => a.name),
      ).toEqual(["session-first.png"]),
    );

    shouldFail = true;
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(pendingRevals).toHaveLength(1));

    fireEvent.change(box, { target: { value: "세션 실패 시 유지할 수정본" } });
    pasteImage(box, "session-keep-on-fail.png");
    await screen.findByRole("button", { name: "Remove session-keep-on-fail.png" });

    await act(async () => {
      pendingRevals.shift()?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:01.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(send).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(
        getDraft(useComposerStore.getState(), emptyPmSession.id).attachments.map((a) => a.name),
      ).toEqual(["session-keep-on-fail.png", "session-first.png"]),
    );
    expect(box.value).toBe("세션 실패 시 유지할 수정본");

    shouldFail = false;
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));
    await waitFor(() => expect(pendingRevals).toHaveLength(1));

    fireEvent.change(box, { target: { value: "세션 검증 중 수정한 후속 메모" } });
    pasteImage(box, "session-second.png");
    await screen.findByRole("button", { name: "Remove session-second.png" });

    await act(async () => {
      pendingRevals.shift()?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:06:02.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });

    await waitFor(() => expect(send).toHaveBeenCalledTimes(3));
    expect(send.mock.calls[2]?.[2]?.text).toBe("세션 실패 시 유지할 수정본");
    expect(send.mock.calls[2]?.[2]?.attachments).toHaveLength(2);
    await waitFor(() => expect(screen.queryByTestId("pm-starter-issue-draft-pill")).toBeNull());
    expect(box.value).toBe("세션 검증 중 수정한 후속 메모");
    expect(
      getDraft(useComposerStore.getState(), emptyPmSession.id).attachments.map((a) => a.name),
    ).toEqual(["session-second.png"]);
  });

  it("hides PM GitHub starter issues and discards late list/detail responses when switching to manuscript or event notes, restores on code return, and preserves raw draft, attachments, and undo with 0 sends", async () => {
    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    const codeMaterial = {
      materialId: "pm-mat-code",
      projectId: "p-storefront",
      kind: "code" as const,
      title: "app.ts",
      relPath: "src/app.ts",
      excerpt: "export const ok = true;",
      sha256: "a".repeat(64),
      sizeBytes: 24,
      mtime: "2026-12-14T00:00:00.000Z",
      truncated: false,
    };
    const docMaterial = {
      materialId: "pm-mat-doc",
      projectId: "p-storefront",
      kind: "document" as const,
      title: "1장 초고",
      relPath: "docs/manuscript.md",
      excerpt: "원고 본문",
      sha256: "b".repeat(64),
      sizeBytes: 32,
      mtime: "2026-12-14T00:01:00.000Z",
      truncated: false,
    };
    const eventMaterial = {
      materialId: "pm-mat-notes",
      projectId: "p-storefront",
      kind: "notes" as const,
      title: "행사 일정",
      relPath: "notes/event-plan.txt",
      excerpt: "5월 세미나 메모",
      sha256: "c".repeat(64),
      sizeBytes: 28,
      mtime: "2026-12-14T00:02:00.000Z",
      truncated: false,
    };

    const listResp = {
      status: "ok" as const,
      repo: "acme/storefront",
      syncedAt: "2026-12-14T00:05:00.000Z",
      staleAfterSec: 900,
      items: [SAMPLE_ISSUE],
    };
    type RevalResp = Awaited<ReturnType<NonNullable<CodeDenClient["starterIssues"]>["revalidate"]>>;
    type ListResp = Awaited<ReturnType<NonNullable<CodeDenClient["starterIssues"]>["list"]>>;
    let resolveLateDetail: ((v: RevalResp) => void) | null = null;
    let resolveLateList: ((v: ListResp) => void) | null = null;
    let listCalls = 0;

    const client: CodeDenClient = {
      ...base,
      orchestration: {
        ...base.orchestration,
        send,
      },
      projectMaterials: {
        list: vi.fn(async () => ({
          projectId: "p-storefront",
          items: [codeMaterial, docMaterial, eventMaterial],
        })),
        preview: vi.fn(async (_projectId, materialId) => {
          const found =
            [codeMaterial, docMaterial, eventMaterial].find((m) => m.materialId === materialId) ??
            codeMaterial;
          return {
            ...found,
            content: found.excerpt,
            previewAvailable: true,
          };
        }),
      },
      starterIssues: {
        list: vi.fn<NonNullable<CodeDenClient["starterIssues"]>["list"]>(() => {
          listCalls += 1;
          if (listCalls === 1 || listCalls >= 3) {
            return Promise.resolve(listResp);
          }
          return new Promise<ListResp>((resolve) => {
            resolveLateList = resolve;
          });
        }),
        revalidate: vi.fn<NonNullable<CodeDenClient["starterIssues"]>["revalidate"]>(
          () =>
            new Promise<RevalResp>((resolve) => {
              resolveLateDetail = resolve;
            }),
        ),
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: {
            schema: 1,
            items: {
              ...makeCapabilities(true).items,
              "projects.materials": { state: "available" },
            },
          },
          sessions: [],
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-view-918"));
    await waitFor(() => expect(resolveLateDetail).not.toBeNull());

    fireEvent.click(await screen.findByTestId("pm-materials-select-pm-mat-doc"));
    await waitFor(() => {
      expect(screen.queryByTestId("pm-starter-issue-card-918")).toBeNull();
      expect(screen.queryByTestId("pm-starter-issue-detail")).toBeNull();
    });

    await act(async () => {
      resolveLateDetail?.({
        valid: true,
        status: "ok",
        repo: "acme/storefront",
        number: 918,
        syncedAt: "2026-12-14T00:05:00.000Z",
        staleAfterSec: 900,
        item: SAMPLE_ISSUE,
      });
      await Promise.resolve();
    });
    expect(screen.queryByTestId("pm-starter-issue-card-918")).toBeNull();
    expect(screen.queryByTestId("pm-starter-issue-detail")).toBeNull();

    const box = screen.getByRole("textbox", { name: "메시지" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "" } });
    fireEvent.click(screen.getByTestId("pm-materials-select-pm-mat-code"));
    await waitFor(() => expect(resolveLateList).not.toBeNull());

    fireEvent.change(box, { target: { value: "" } });
    fireEvent.click(screen.getByTestId("pm-materials-select-pm-mat-notes"));
    await act(async () => {
      resolveLateList?.(listResp);
      await Promise.resolve();
    });
    expect(screen.queryByTestId("pm-starter-issue-card-918")).toBeNull();
    expect(screen.queryByTestId("pm-starter-issue-detail")).toBeNull();

    fireEvent.change(box, { target: { value: "" } });
    fireEvent.click(screen.getByTestId("pm-materials-select-pm-mat-code"));
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.change(box, { target: { value: "PM 원고 초안   " } });
    pasteImage(box, "pm-keep.png");
    await screen.findByRole("button", { name: "Remove pm-keep.png" });

    fireEvent.click(screen.getByTestId("pm-starter-issue-draft-918"));
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).getByTestId("starter-overwrite-preview").textContent).toBe(
      "PM 원고 초안   ",
    );
    expect(within(dialog).getByTestId("starter-overwrite-attachments").textContent).toContain("1");
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-append"));

    await waitFor(() => {
      expect(box.value.startsWith("PM 원고 초안   \n")).toBe(true);
      expect(box.value).toContain("#918");
    });
    expect(screen.getByRole("button", { name: "Remove pm-keep.png" })).toBeTruthy();

    fireEvent.click(await screen.findByTestId("pm-starter-undo-replace"));
    await waitFor(() => expect(box.value).toBe("PM 원고 초안   "));
    expect(screen.getByRole("button", { name: "Remove pm-keep.png" })).toBeTruthy();
    expect(send).not.toHaveBeenCalled();
  });

  it("clears PM GitHub starter issues and detail immediately on 401 permission revocation with 0 sends", async () => {
    const base = createMockClient();
    const send = vi.fn(base.orchestration.send);
    const client: CodeDenClient = {
      ...base,
      orchestration: {
        ...base.orchestration,
        send,
      },
      starterIssues: {
        list: vi.fn(async () => ({
          status: "ok" as const,
          repo: "acme/storefront",
          syncedAt: "2026-12-14T00:05:00.000Z",
          staleAfterSec: 900,
          items: [SAMPLE_ISSUE],
        })),
        revalidate: vi.fn(async () => {
          throw new ApiRequestError(401, "unauthorized", "Session expired");
        }),
      },
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          capabilities: makeCapabilities(true),
          sessions: [],
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<PmPage projectId="p-storefront" />, client, { withRouter: true });
    expect(await screen.findByTestId("pm-starter-issue-card-918")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pm-starter-issue-view-918"));
    await waitFor(() => {
      expect(useConnectionStore.getState().auth).toBe("unauthorized");
      expect(screen.queryByTestId("pm-starter-issue-card-918")).toBeNull();
      expect(screen.queryByTestId("pm-starter-issue-detail")).toBeNull();
      expect(screen.queryByTestId("pm-starter-issue-detail-blocked")).toBeNull();
    });
    expect(send).not.toHaveBeenCalled();
  });
});
