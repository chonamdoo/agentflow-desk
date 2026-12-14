import type { Capabilities, Project, StarterIssueItem } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { roleDraftKey } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES } from "@/lib/i18n";
import { applyStarterDraftText, applySuggestionDraftText } from "@/lib/new-session-starters";
import { HomePage } from "@/routes/home";
import { NewSessionPage } from "@/routes/new-session";
import { PmPage } from "@/routes/pm";
import { getDraft, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

function pasteImage(target: HTMLElement) {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], "memo.png", { type: "image/png" });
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

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
  useConnectionStore.setState({ auth: "ok", hostMode: "normal", disconnected: false });
  act(() => useLocaleStore.getState().setLanguage("ko"));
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
        index === 17 ? "동네 산책 에세이" : `프로젝트 ${index + 1}`,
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
    expect(screen.getByText("무엇을 도와드릴까요?")).toBeTruthy();
    expect(screen.getByText("한 줄의 메모부터 함께 시작해요.")).toBeTruthy();
    expect(screen.getByText("보내기 전에 내용을 고칠 수 있어요.")).toBeTruthy();
    expect(screen.getByTestId("home-starter-writing").textContent).toContain("글 다듬기");
    expect(screen.getByTestId("home-starter-todo").textContent).toContain("할 일 정리하기");
    expect(screen.getByTestId("home-starter-resume-project").textContent).toContain(
      "프로젝트 이어가기",
    );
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
    fireEvent.change(search, { target: { value: "산책" } });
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
      "동네 소식지",
      "/workspace/newsletter",
    );
    const writingProject = makeLocalProject(
      template,
      "p-writing",
      "동네 산책 에세이",
      "/workspace/essay",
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
    expect(screen.getByTestId("pm-project-context-pill").textContent).toContain("동네 소식지");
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
  });

  it("shows localized Korean header and visible project name in both header and canvas on /new, and blocks send on closed starter issue", async () => {
    const base = createMockClient();
    const startSession = vi.fn(base.startSession);
    const revalidate = vi.fn(async () => ({
      valid: false,
      status: "closed" as const,
      repo: "acme/storefront",
      number: 918,
      syncedAt: "2026-12-14T00:06:00.000Z",
      staleAfterSec: 900,
      item: null,
    }));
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

    expect(await screen.findByTestId("starter-issue-card-918")).toBeTruthy();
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
    const select = await screen.findByTestId("home-project-target-select");
    fireEvent.change(select, { target: { value: "p-storefront" } });

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "읽기 전용 권한 테스트" } });
    fireEvent.click(screen.getByRole("button", { name: MESSAGES.ko["role.send"] }));

    const errorCard = await screen.findByTestId("home-project-request-error");
    expect(errorCard.getAttribute("data-error-code")).toBe("forbidden");
    expect(errorCard.textContent).toContain("읽기 전용 권한");
    expect(box.value).toBe("읽기 전용 권한 테스트");
  });
});
