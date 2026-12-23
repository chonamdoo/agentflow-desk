import { SessionSnapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import { RoleChat, roleDraftKey, useRoleSession } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { ThinkPage } from "@/routes/think";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

/** Browser speech recognition, installed before the voice engines load (they look it up once). */
const speech = vi.hoisted(() => {
  const state: { last: FakeRecognition | null } = { last: null };
  class FakeRecognition {
    lang = "";
    continuous = false;
    interimResults = false;
    onresult: ((e: unknown) => void) | null = null;
    onerror: ((e: unknown) => void) | null = null;
    onend: (() => void) | null = null;
    start() {
      state.last = this;
    }
    stop() {
      this.onend?.();
    }
  }
  Object.assign(window, { SpeechRecognition: FakeRecognition });
  return state;
});

const PNG_B64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const pastedImage = {
  type: "image",
  mediaType: "image/png",
  name: "image.png",
  source: { type: "base64", data: PNG_B64 },
};

type Send = CodeDenClient["orchestration"]["send"];

/**
 * The mock client on a fresh install: no orchestrator or PM session yet, so the first message
 * starts them. Dictation uses the browser engine in Afrikaans.
 */
function freshInstall(send: Send = vi.fn<Send>()): CodeDenClient {
  const client = createMockClient();
  return {
    ...client,
    getSnapshot: async () => {
      const s = await client.getSnapshot();
      s.settings.voice.dictation.engine = "browser";
      s.settings.voice.dictation.language = "af-ZA";
      return {
        ...s,
        sessions: s.sessions.filter((x) => x.role === "agent"),
        roleSessions: { orchestrator: null, pms: {} },
      };
    },
    orchestration: { ...client.orchestration, send },
  };
}

const sent = () =>
  vi.fn<Send>(async (role) => ({ sessionId: `s-${role}`, status: "sent" as const }));

/** Paste an image file into the composer the way the clipboard does. */
function pasteImage(target: HTMLElement) {
  const bytes = Uint8Array.from(atob(PNG_B64), (c) => c.charCodeAt(0));
  const file = new File([bytes], "image.png", { type: "image/png" });
  fireEvent.paste(target, { clipboardData: { files: [file] } });
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  useLocaleStore.setState({ language: "en" });
  speech.last = null;
});

function PickedPm({ projectId }: { projectId: string }) {
  return <p>picked {useRoleSession("pm", projectId)?.id}</p>;
}

describe("the PM chat picked when the server names none", () => {
  const day = (n: number) => `2026-12-0${n}T00:00:00.000Z`;

  it.each([
    ["the newest created chat", { createdAt: day(2), updatedAt: day(3) }, day(4), "s-pm-a"],
    ["the larger id at the same time", { createdAt: day(1), updatedAt: day(4) }, day(3), "s-pm-b"],
  ])("is %s, not the last updated one", async (_, a, updatedAtOfB, expected) => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    const template = snapshot.sessions.find((x) => x.role === "pm" && x.projectId);
    const projectId = template?.projectId;
    if (!template || !projectId) throw new Error("expected a mock PM session");
    const open = { ...template, archivedAt: null };
    const chatA = { ...open, id: "s-pm-a", ...a };
    const chatB = { ...open, id: "s-pm-b", createdAt: day(1), updatedAt: updatedAtOfB };

    renderWithClient(<PickedPm projectId={projectId} />, {
      ...base,
      getSnapshot: async () => ({
        ...snapshot,
        sessions: [chatB, chatA],
        roleSessions: { orchestrator: null, pms: {} },
      }),
    });

    expect(await screen.findByText(`picked ${expected}`)).toBeTruthy();
  });
});

describe("RoleChat before the role session exists", () => {
  it("offers dictation with its shortcut, in the language from Settings", async () => {
    renderWithClient(
      <RoleChat kind="pm" projectId="p-storefront" empty={() => null} />,
      freshInstall(),
    );
    // The project name shows once the snapshot (and its settings) has loaded.
    await screen.findByText("Storefront · Chat");
    expect(screen.getByTestId("role-chat-start")).toBeTruthy();
    expect(screen.getByText("Send a message to start Project.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Attach files" })).toBeTruthy();
    // "Dictate · <shortcut>" when the engine works (not "Dictation isn't available…").
    const mic = screen.getByRole("button", { name: /^Dictate · / });

    fireEvent.keyDown(window, {
      key: "M",
      code: "KeyM",
      ctrlKey: true,
      shiftKey: true,
    });
    expect(mic.getAttribute("aria-pressed")).toBe("true");
    expect(speech.last?.lang).toBe("af-ZA");

    act(() =>
      speech.last?.onresult?.({
        resultIndex: 0,
        results: { length: 1, 0: { isFinal: true, 0: { transcript: "What is running?" } } },
      }),
    );
    const key = roleDraftKey("pm", "p-storefront");
    expect(getDraft(useComposerStore.getState(), key).text).toBe("What is running?");
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe(
      "What is running?",
    );
  });

  it("attaches a pasted screenshot and sends it alone with Enter", async () => {
    const send = sent();
    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      freshInstall(send),
    );
    expect(screen.getByText("Send a message to start home chat.")).toBeTruthy();
    const box = screen.getByRole("textbox", { name: "Message" });
    const button = screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);

    pasteImage(box);
    const thumbnail = await screen.findByRole("img", { name: "image.png" });
    expect(thumbnail.getAttribute("src")).toBe(`data:image/png;base64,${PNG_B64}`);
    expect(button.disabled).toBe(false);

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    expect(send).toHaveBeenCalledWith("orchestrator", null, {
      text: "",
      attachments: [pastedImage],
    });
    expect(screen.queryByRole("img", { name: "image.png" })).toBeNull();
  });

  it("sends a suggestion's text and a pasted image together as the PM's first message", async () => {
    const send = sent();
    renderWithClient(
      <RoleChat kind="pm" projectId="p-storefront" empty={() => null} />,
      freshInstall(send),
    );
    // Suggestion chips in the empty state write to the role draft key.
    act(() =>
      useComposerStore
        .getState()
        .setText(roleDraftKey("pm", "p-storefront"), "What is in this screenshot?"),
    );
    pasteImage(screen.getByRole("textbox", { name: "Message" }));
    await screen.findByRole("button", { name: "Remove image.png" });

    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(send).toHaveBeenCalledTimes(1));
    expect(send).toHaveBeenCalledWith("pm", "p-storefront", {
      text: "What is in this screenshot?",
      attachments: [pastedImage],
    });
    expect(getDraft(useComposerStore.getState(), roleDraftKey("pm", "p-storefront"))).toEqual({
      text: "",
      attachments: [],
    });
  });

  it("renders Stop square button in composer right slot while running with empty draft", () => {
    const onStop = vi.fn();
    const onSend = vi.fn();
    renderWithClient(
      <Composer
        draftKey="stop-btn-test"
        source={{ kind: "project", projectId: "p-storefront", provider: null }}
        placeholder="Message"
        options={null}
        running
        sending={false}
        onSend={onSend}
        onStop={onStop}
      />,
      freshInstall(),
    );

    const stopBtn = screen.getByRole("button", { name: "답변 멈추기" });
    fireEvent.click(stopBtn);
    expect(onStop).toHaveBeenCalledTimes(1);

    act(() => {
      useComposerStore.getState().setText("stop-btn-test", "queued follow-up");
    });
    expect(screen.queryByRole("button", { name: "답변 멈추기" })).toBeNull();
    expect(screen.getByRole("button", { name: "Queue message" })).toBeTruthy();
  });

  it("loads Home and PM role conversations when server snapshot returns turn kind 'messages'", async () => {
    const base = createMockClient();
    const baseSnap = await base.getSnapshot();
    const template =
      baseSnap.sessions.find((x) => x.role === "orchestrator") ?? baseSnap.sessions[0];
    if (!template) throw new Error("expected mock session");
    const orchSession = {
      ...template,
      id: "s-orch-live",
      projectId: null,
      role: "orchestrator" as const,
      title: "Home",
      status: "running" as const,
      rootThreadId: "s-orch-live",
      archivedAt: null,
    };
    const getSessionSnapshot = vi.fn(async (id: string) =>
      SessionSnapshot.parse({
        session: { ...orchSession, id, rootThreadId: id },
        threads: [
          {
            id,
            sessionId: id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: "2026-12-07T12:00:00.000Z",
          },
        ],
        turns: [
          {
            id: "t-live-1",
            threadId: id,
            sessionId: id,
            status: "running",
            startedAt: "2026-12-07T12:00:00.000Z",
            completedAt: null,
            error: null,
            kind: "messages",
          },
        ],
        items: [
          {
            sessionId: id,
            threadId: id,
            turnId: "t-live-1",
            position: 1,
            item: {
              id: "i-live-1",
              kind: "user_message",
              status: "completed",
              input: { text: "First home message saved", attachments: [] },
            },
            createdAt: "2026-12-07T12:00:00.000Z",
            updatedAt: "2026-12-07T12:00:00.000Z",
          },
        ],
        approvals: [],
        seq: 1,
        earlierTurns: 0,
        hasMoreTurns: false,
      }),
    );
    const liveClient: CodeDenClient = {
      ...base,
      getSnapshot: async () => ({
        ...baseSnap,
        sessions: [orchSession, ...baseSnap.sessions.filter((x) => x.role === "agent")],
        roleSessions: { orchestrator: orchSession.id, pms: {} },
      }),
      getSessionSnapshot,
    };

    renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      liveClient,
    );
    await waitFor(() => expect(getSessionSnapshot).toHaveBeenCalled());
    await waitFor(() => {
      const state = useTranscriptsStore.getState().byId[orchSession.id];
      expect(state?.turns["t-live-1"]?.kind).toBe("work");
      expect(state?.items["i-live-1"]?.item.kind).toBe("user_message");
    });
    expect(screen.queryByText("Couldn't load this session")).toBeNull();
  });

  it("renders shared icon-only + and ↑ actions with real model picker and footer controls across Home, PM start, focused PM start, ongoing role chat, and Think (#2241)", async () => {
    const assertSharedIconActions = (
      container: HTMLElement,
      {
        attachName,
        submitName,
        expectModel = false,
        expectStandaloneContext = false,
      }: {
        attachName: string;
        submitName: string;
        expectModel?: boolean;
        expectStandaloneContext?: boolean;
      },
    ) => {
      const tools = container.querySelector(".message-tools");
      expect(tools).toBeTruthy();
      const attach = tools?.querySelector("button.message-attach") as HTMLButtonElement | null;
      const submit = tools?.querySelector(
        "button[data-composer-submit]",
      ) as HTMLButtonElement | null;
      expect(attach).toBeTruthy();
      expect(submit).toBeTruthy();
      expect(attach?.getAttribute("aria-label")).toBe(attachName);
      expect(attach?.textContent).toBe("");
      expect(attach?.querySelector("svg")).toBeTruthy();
      expect(attach?.querySelector("span")).toBeNull();
      expect(submit?.getAttribute("aria-label")).toBe(submitName);
      expect(submit?.textContent).toBe("");
      expect(submit?.querySelector("svg")).toBeTruthy();
      const dock = container.querySelector(".message-dock");
      expect(dock).toBeTruthy();
      expect(container.querySelector(".message-submit-label")).toBeNull();
      expect(container.querySelector(".pm-permission")).toBeNull();
      expect(container.querySelector(".pm-provider")).toBeNull();
      expect(container.querySelector(".pm-options")).toBeNull();
      expect(dock?.textContent).not.toMatch(/Read-only|읽기 전용/);
      expect(tools?.querySelector(".message-more")).toBeNull();
      expect(tools?.querySelector('a[href="/settings/providers"]')).toBeNull();
      expect(tools?.querySelector('[data-composer-picker="context"]') !== null).toBe(
        expectStandaloneContext,
      );
      if (expectModel) {
        expect(tools?.querySelectorAll('button[data-composer-picker="model"]')).toHaveLength(1);
        expect(tools?.querySelector(".message-voice button")).toBeTruthy();
        expect(tools?.querySelector("a")).toBeNull();
      }
      const firstAction = tools?.querySelector("button, a");
      expect(firstAction).toBe(attach);
    };

    const homeEmpty = renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      freshInstall(),
      { withRouter: true },
    );
    await waitFor(() =>
      expect(
        (
          homeEmpty.container.querySelector(
            'button[data-composer-picker="model"]',
          ) as HTMLButtonElement | null
        )?.disabled,
      ).toBe(false),
    );
    assertSharedIconActions(homeEmpty.container, {
      attachName: "Attach files",
      submitName: "Send",
      expectModel: true,
    });
    homeEmpty.unmount();

    const pmStart = renderWithClient(
      <RoleChat kind="pm" projectId="p-storefront" empty={() => null} />,
      freshInstall(),
      { withRouter: true },
    );
    await screen.findByText("Storefront · Chat");
    const pmStartModel = pmStart.container.querySelector(
      'button[data-composer-picker="model"]',
    ) as HTMLButtonElement;
    await waitFor(() => expect(pmStartModel.disabled).toBe(false));
    assertSharedIconActions(pmStart.container, {
      attachName: "Attach files",
      submitName: "Send",
      expectModel: true,
    });
    fireEvent.click(pmStartModel);
    const pmStartPicker = await screen.findByTestId("model-picker");
    expect(within(pmStartPicker).getByRole("button", { name: "Settings" })).toBeTruthy();
    pmStart.unmount();

    const pmFocused = renderWithClient(
      <RoleChat kind="pm" projectId="p-storefront" focusedStart empty={() => null} />,
      freshInstall(),
      { withRouter: true },
    );
    const pmFocusedModel = (await waitFor(() => {
      const btn = pmFocused.container.querySelector(
        'button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(btn).toBeTruthy();
      expect(btn?.disabled).toBe(false);
      return btn;
    })) as HTMLButtonElement;
    assertSharedIconActions(pmFocused.container, {
      attachName: "Attach files",
      submitName: "Send",
      expectModel: true,
    });
    fireEvent.click(pmFocusedModel);
    const pmFocusedPicker = await screen.findByTestId("model-picker");
    expect(within(pmFocusedPicker).getByRole("button", { name: "Settings" })).toBeTruthy();
    fireEvent.keyDown(pmFocusedPicker, { key: "Escape" });
    const focusedSubmit = pmFocused.container.querySelector(
      "button[data-composer-submit]",
    ) as HTMLButtonElement;
    expect(focusedSubmit.disabled).toBe(true);
    act(() => {
      useComposerStore
        .getState()
        .setText(roleDraftKey("pm", "p-storefront"), "Check release scope");
    });
    expect(focusedSubmit.disabled).toBe(false);
    pmFocused.unmount();

    const baseClient = createMockClient();
    const homeOngoing = renderWithClient(
      <RoleChat kind="orchestrator" projectId={null} empty={() => null} />,
      baseClient,
      { withRouter: true },
    );
    const homeOngoingModel = await waitFor(() => {
      expect(homeOngoing.container.querySelector('[data-composer-surface="home"]')).toBeTruthy();
      const btn = homeOngoing.container.querySelector(
        'button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(btn).toBeTruthy();
      expect(btn?.disabled).toBe(false);
      return btn as HTMLButtonElement;
    });
    assertSharedIconActions(homeOngoing.container, {
      attachName: "Attach files",
      submitName: "Send",
      expectModel: true,
    });
    expect(homeOngoingModel.getAttribute("title")).toContain("Claude Code Opus");
    fireEvent.click(homeOngoingModel);
    const homeOngoingPicker = await screen.findByTestId("model-picker");
    expect(homeOngoingPicker.querySelector('[data-composer-picker="context"]')).toBeNull();
    expect(within(homeOngoingPicker).getByRole("heading", { name: "Context window" })).toBeTruthy();
    const homeReading = within(homeOngoingPicker).getByTestId("context-window-reading");
    expect(homeReading.textContent).toBe("—");
    expect(homeReading.getAttribute("title")).toBe("Not reported by the provider yet");
    const homeCost = await within(homeOngoingPicker).findByTestId("details-cost");
    expect(homeCost.textContent).toContain("$1.84");
    expect(homeCost.getAttribute("title")).toContain("API-equivalent cost");
    const homeTotals = await within(homeOngoingPicker).findByTestId("details-total-tokens");
    expect(homeTotals.textContent).toContain("754k tok");
    expect(homeTotals.getAttribute("title")).toContain("input");
    expect(within(homeOngoingPicker).getByTestId("compact-now")).toBeTruthy();
    expect(within(homeOngoingPicker).getByRole("button", { name: "Change provider" })).toBeTruthy();
    homeOngoing.unmount();

    const pmOngoing = renderWithClient(
      <RoleChat kind="pm" projectId="p-storefront" empty={() => null} />,
      baseClient,
      { withRouter: true },
    );
    const pmOngoingModel = await waitFor(() => {
      expect(pmOngoing.container.querySelector('[data-composer-surface="session"]')).toBeTruthy();
      const btn = pmOngoing.container.querySelector(
        'button[data-composer-picker="model"]',
      ) as HTMLButtonElement | null;
      expect(btn).toBeTruthy();
      expect(btn?.disabled).toBe(false);
      return btn as HTMLButtonElement;
    });
    assertSharedIconActions(pmOngoing.container, {
      attachName: "Attach files",
      submitName: "Send",
      expectModel: true,
    });
    expect(pmOngoingModel.getAttribute("title")).toContain("Claude Code Opus");
    fireEvent.click(pmOngoingModel);
    const pmOngoingPicker = await screen.findByTestId("model-picker");
    expect(pmOngoingPicker.querySelector('[data-composer-picker="context"]')).toBeNull();
    expect(within(pmOngoingPicker).getByRole("heading", { name: "Context window" })).toBeTruthy();
    const pmReading = within(pmOngoingPicker).getByTestId("context-window-reading");
    expect(pmReading.textContent).toBe("—");
    expect(pmReading.getAttribute("title")).toBe("Not reported by the provider yet");
    const pmCost = await within(pmOngoingPicker).findByTestId("details-cost");
    expect(pmCost.textContent).toContain("$1.84");
    expect(pmCost.getAttribute("title")).toContain("API-equivalent cost");
    const pmTotals = await within(pmOngoingPicker).findByTestId("details-total-tokens");
    expect(pmTotals.textContent).toContain("754k tok");
    expect(pmTotals.getAttribute("title")).toContain("input");
    expect(within(pmOngoingPicker).getByTestId("compact-now")).toBeTruthy();
    expect(within(pmOngoingPicker).getByRole("button", { name: "Change provider" })).toBeTruthy();
    pmOngoing.unmount();

    const steerable = renderWithClient(
      <Composer
        draftKey="steer-overflow-test"
        source={{ kind: "project", projectId: "p-storefront", provider: null }}
        placeholder="Message"
        options={null}
        running
        canSteer
        sending={false}
        onSend={vi.fn()}
      />,
      freshInstall(),
    );
    act(() => {
      useComposerStore.getState().setText("steer-overflow-test", "follow-up");
    });
    assertSharedIconActions(steerable.container, {
      attachName: "Attach files",
      submitName: "Queue message",
    });
    steerable.unmount();

    const think = renderWithClient(<ThinkPage />, freshInstall(), { withRouter: true });
    const thinkSubmit = (await screen.findByTestId("everyday-start-button")) as HTMLButtonElement;
    expect(thinkSubmit.hasAttribute("data-composer-submit")).toBe(true);
    expect(thinkSubmit.textContent).toBe("");
    expect(thinkSubmit.querySelector("svg")).toBeTruthy();
    expect(thinkSubmit.getAttribute("aria-label")).toBeTruthy();
    expect(thinkSubmit.disabled).toBe(true);
    fireEvent.change(screen.getByTestId("everyday-prompt-input"), {
      target: { value: "Outline the product plan" },
    });
    expect(thinkSubmit.disabled).toBe(false);
    think.unmount();
  });
});
