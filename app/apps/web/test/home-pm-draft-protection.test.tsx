import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { roleDraftKey } from "@/components/orchestration/role-chat";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES } from "@/lib/i18n";
import { HomePage } from "@/routes/home";
import { PmPage } from "@/routes/pm";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function makeSpiedRoleClient() {
  const base = createMockClient();
  const startSession = vi.fn(base.startSession.bind(base));
  const sendMessage = vi.fn(base.sendMessage.bind(base));
  const orchestrationSend = vi.fn(base.orchestration.send.bind(base.orchestration));
  const client = {
    ...base,
    startSession,
    sendMessage,
    orchestration: {
      ...base.orchestration,
      send: orchestrationSend,
    },
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return {
        ...snap,
        sessions: snap.sessions.filter((s) => s.role !== "orchestrator" && s.role !== "pm"),
        roleSessions: { orchestrator: null, pms: {} },
      };
    },
  };
  return { client, startSession, sendMessage, orchestrationSend };
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  act(() => useLocaleStore.getState().setLanguage("ko"));
});

describe("Home canonical starters and draft protection (#1170)", () => {
  it("renders canonical Korean copy, inserts canonical draft on empty composer, and never auto-sends", async () => {
    const { client, startSession, sendMessage, orchestrationSend } = makeSpiedRoleClient();
    renderWithClient(<HomePage />, client, { withRouter: true });

    expect(await screen.findByText("무엇을 맡길까요?")).toBeTruthy();
    expect(
      await screen.findByText("예시를 누르면 입력창에서 내용을 수정할 수 있어요."),
    ).toBeTruthy();

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box.placeholder).toBe("홈 에이전트에게 요청하세요");

    const card = screen.getByTestId("home-starter-weekly");
    expect(card.textContent).toContain("지난주 작업을 프로젝트별로 정리해 줘");
    fireEvent.click(card);

    expect(box.value).toBe("지난주 작업을 프로젝트별로 묶고, 아직 끝나지 않은 일을 먼저 보여 줘.");
    expect(box.selectionStart).toBe(box.value.length);
    expect(box.selectionEnd).toBe(box.value.length);
    expect(startSession).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(orchestrationSend).not.toHaveBeenCalled();
  });

  it("preserves whitespace without trim, appends with single newline, preserves attachment count, and supports undo on Home", async () => {
    const { client, startSession, sendMessage, orchestrationSend } = makeSpiedRoleClient();
    const draftKey = roleDraftKey("orchestrator", null);
    useComposerStore.getState().addAttachments(draftKey, [
      {
        id: "att-home-1",
        type: "file",
        name: "notes.txt",
        path: "notes.txt",
        mediaType: "text/plain",
        data: "aGVsbG8=",
      },
    ]);
    renderWithClient(<HomePage />, client, { withRouter: true });

    const box = (await screen.findByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    })) as HTMLTextAreaElement;
    const botStarter = await screen.findByTestId("home-starter-bot");
    const rawDraft = "  기존 초안 앞뒤 공백 유지  ";
    fireEvent.change(box, { target: { value: rawDraft } });

    fireEvent.click(botStarter);
    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).getByTestId("starter-overwrite-attachments").textContent).toContain("1");
    expect(box.value).toBe(rawDraft);

    fireEvent.click(within(dialog).getByTestId("starter-overwrite-keep"));
    expect(box.value).toBe(rawDraft);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);

    fireEvent.click(screen.getByTestId("home-starter-bot"));
    const dialog2 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog2).getByTestId("starter-overwrite-append"));

    const expectedBotDraft =
      "문서와 코드를 함께 검토하려고 해. 내 봇 중 누구에게 어떤 일을 부탁하면 좋을까?";
    expect(box.value).toBe(`${rawDraft}\n${expectedBotDraft}`);
    expect(box.selectionStart).toBe(box.value.length);
    expect(box.selectionEnd).toBe(box.value.length);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);

    fireEvent.click(await screen.findByTestId("starter-undo-replace"));
    expect(box.value).toBe(rawDraft);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);

    fireEvent.click(screen.getByTestId("home-starter-review"));
    const dialog3 = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(dialog3).getByTestId("starter-overwrite-replace"));
    expect(box.value).toBe("내가 확인할 일을 모아서, 오늘 결정할 것과 나중에 볼 것으로 나눠 줘.");
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(1);
    expect(startSession).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(orchestrationSend).not.toHaveBeenCalled();
  });

  it("shows loading state before snapshot resolves without flashing 0-project onboarding cards", async () => {
    const base = createMockClient();
    const fullSnap = await base.getSnapshot();
    let resolveSnapshot!: (value: Awaited<ReturnType<typeof base.getSnapshot>>) => void;
    const pendingSnapshot = new Promise<Awaited<ReturnType<typeof base.getSnapshot>>>((resolve) => {
      resolveSnapshot = resolve;
    });
    const client = {
      ...base,
      getSnapshot: () => pendingSnapshot,
    };

    renderWithClient(<HomePage />, client, { withRouter: true });

    expect(await screen.findByTestId("home-starters-loading")).toBeTruthy();
    expect(screen.queryByText(MESSAGES.ko["home.subtitleEmpty"])).toBeNull();
    expect(screen.queryByRole("button", { name: MESSAGES.ko["home.emptySuggestion1"] })).toBeNull();
    expect(screen.queryByRole("button", { name: MESSAGES.ko["home.addProject"] })).toBeNull();
    expect(screen.queryByTestId("home-starter-weekly")).toBeNull();

    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box.placeholder).toBe("홈 에이전트에게 요청하세요");

    await act(async () => {
      resolveSnapshot({
        ...fullSnap,
        sessions: fullSnap.sessions.filter((s) => s.role !== "orchestrator" && s.role !== "pm"),
        roleSessions: { orchestrator: null, pms: {} },
      });
    });

    expect(await screen.findByTestId("home-starter-weekly")).toBeTruthy();
    expect(screen.queryByTestId("home-starters-loading")).toBeNull();
    expect(screen.getByText("예시를 누르면 입력창에서 내용을 수정할 수 있어요.")).toBeTruthy();
  });

  it("keeps the real 0-project onboarding branch separated once snapshot resolves empty", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          projects: [],
          sessions: snap.sessions.filter((s) => s.role !== "orchestrator" && s.role !== "pm"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });

    expect(await screen.findByText(MESSAGES.ko["home.subtitleEmpty"])).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.ko["home.emptySuggestion1"] })).toBeTruthy();
    expect(screen.getByRole("button", { name: MESSAGES.ko["home.addProject"] })).toBeTruthy();
    expect(screen.queryByTestId("home-starter-weekly")).toBeNull();
    const box = screen.getByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    }) as HTMLTextAreaElement;
    expect(box.placeholder).toBe(MESSAGES.ko["composer.placeholder.orchestratorEmpty"]);
  });

  it("bounds multiline draft preview scrolling and caps dialog viewport height so footer actions stay reachable", async () => {
    const { client, startSession, sendMessage, orchestrationSend } = makeSpiedRoleClient();
    renderWithClient(<HomePage />, client, { withRouter: true });

    const box = (await screen.findByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    })) as HTMLTextAreaElement;
    const starterBtn = await screen.findByTestId("home-starter-weekly");
    const multilineDraft = "a\n".repeat(60);
    fireEvent.change(box, { target: { value: multilineDraft } });
    fireEvent.click(starterBtn);

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(dialog.className).toContain("max-h-[calc(100dvh-2rem)]");
    expect(dialog.className).toContain("overflow-y-auto");

    const preview = within(dialog).getByTestId("starter-overwrite-preview");
    expect(preview.className).toContain("max-h-32");
    expect(preview.className).toContain("overflow-y-auto");

    const appendBtn = within(dialog).getByTestId("starter-overwrite-append");
    const replaceBtn = within(dialog).getByTestId("starter-overwrite-replace");
    const keepBtn = within(dialog).getByTestId("starter-overwrite-keep");
    expect(appendBtn).toBeTruthy();
    expect(replaceBtn).toBeTruthy();
    expect(keepBtn).toBeTruthy();

    fireEvent.click(keepBtn);
    expect(box.value).toBe(multilineDraft);
    expect(startSession).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(orchestrationSend).not.toHaveBeenCalled();
  });

  it("keeps focus on composer textarea after Append and Replace, and restores starter trigger focus after Keep and Escape", async () => {
    const { client } = makeSpiedRoleClient();
    renderWithClient(<HomePage />, client, { withRouter: true });

    const flushFrames = async () => {
      await act(async () => {
        await new Promise<void>((resolve) => {
          requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
        });
      });
    };

    const box = (await screen.findByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    })) as HTMLTextAreaElement;
    const starterBtn = (await screen.findByTestId("home-starter-bot")) as HTMLButtonElement;
    fireEvent.change(box, { target: { value: "기존 초안" } });

    starterBtn.focus();
    fireEvent.click(starterBtn);
    const keepDialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(keepDialog).getByTestId("starter-overwrite-keep"));
    await flushFrames();
    expect(document.activeElement).toBe(starterBtn);

    starterBtn.focus();
    fireEvent.click(starterBtn);
    const escDialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.keyDown(escDialog, { key: "Escape", code: "Escape" });
    await flushFrames();
    expect(document.activeElement).toBe(starterBtn);

    starterBtn.focus();
    fireEvent.click(starterBtn);
    const appendDialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(appendDialog).getByTestId("starter-overwrite-append"));
    await flushFrames();
    expect(document.activeElement).toBe(box);

    starterBtn.focus();
    fireEvent.click(starterBtn);
    const replaceDialog = await screen.findByTestId("starter-overwrite-dialog");
    fireEvent.click(within(replaceDialog).getByTestId("starter-overwrite-replace"));
    await flushFrames();
    expect(document.activeElement).toBe(box);
  });
});

describe("PM SuggestionGrid draft protection regression (#1170)", () => {
  it("protects existing PM draft and attachments with single-newline append, replace, cancel, undo, and zero auto-send", async () => {
    const { client, startSession, sendMessage, orchestrationSend } = makeSpiedRoleClient();
    const snap = await client.getSnapshot();
    const projectId = snap.projects[0]?.id;
    if (!projectId) throw new Error("Expected at least one mock project");

    const draftKey = roleDraftKey("pm", projectId);
    useComposerStore.getState().addAttachments(draftKey, [
      {
        id: "att-pm-1",
        type: "file",
        name: "spec.md",
        path: "spec.md",
        mediaType: "text/markdown",
        data: "c3BlYw==",
      },
      {
        id: "att-pm-2",
        type: "file",
        name: "trace.log",
        path: "trace.log",
        mediaType: "text/plain",
        data: "bG9n",
      },
    ]);

    renderWithClient(<PmPage projectId={projectId} />, client, { withRouter: true });
    const box = (await screen.findByRole("textbox", {
      name: MESSAGES.ko["composer.messageAria"],
    })) as HTMLTextAreaElement;

    const pmDraft = "  PM 기존 메모  ";
    fireEvent.change(box, { target: { value: pmDraft } });

    const pmStarter = screen.getByRole("button", { name: MESSAGES.ko["pm.suggestion1"] });
    fireEvent.click(pmStarter);

    const dialog = await screen.findByTestId("starter-overwrite-dialog");
    expect(within(dialog).getByTestId("starter-overwrite-attachments").textContent).toContain("2");
    fireEvent.click(within(dialog).getByTestId("starter-overwrite-append"));

    expect(box.value).toBe(`${pmDraft}\n${MESSAGES.ko["pm.suggestion1"]}`);
    expect(box.selectionStart).toBe(box.value.length);
    expect(box.selectionEnd).toBe(box.value.length);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(2);

    fireEvent.click(await screen.findByTestId("starter-undo-replace"));
    expect(box.value).toBe(pmDraft);
    expect(getDraft(useComposerStore.getState(), draftKey).attachments).toHaveLength(2);
    expect(startSession).not.toHaveBeenCalled();
    expect(sendMessage).not.toHaveBeenCalled();
    expect(orchestrationSend).not.toHaveBeenCalled();
  });
});
