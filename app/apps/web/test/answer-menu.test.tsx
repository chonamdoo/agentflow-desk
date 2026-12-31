import { defaultSettings, type Session, type Settings } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { VoiceSettings } from "@/components/settings/sections-voice";
import { quoteAnswer } from "@/components/thread/answer-menu";
import { AssistantMessage } from "@/components/thread/messages";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { resetManualReadAloudForTests } from "@/lib/voice/manual-read-aloud";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { useTranscriptsStore } from "@/stores/transcripts";
import { renderWithClient } from "./utils";

const transcript = (sessionId: string, turnIds: string[]): TranscriptState => ({
  sessionId,
  seq: 1,
  rootThreadId: "root",
  threads: {
    root: {
      id: "root",
      parentThreadId: null,
      parentItemId: null,
      title: null,
      agentType: null,
      turnIds,
      itemIds: [],
    },
  },
  turns: Object.fromEntries(
    turnIds.map((id) => [
      id,
      {
        id,
        threadId: "root",
        status: "completed",
        startedAt: "2026-12-23T00:00:00.000Z",
        completedAt: "2026-12-23T00:00:05.000Z",
        error: null,
      },
    ]),
  ),
  items: {},
  usage: null,
  title: null,
  model: null,
  earlierTurns: 0,
  hasMoreTurns: false,
});

async function setup(readOnly = true) {
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const session = snapshot.sessions.find(
    (s) => s.role === "agent" && s.projectId && !s.archivedAt && !s.forkedFrom,
  ) as Session;
  const client: CodeDenClient = {
    ...base,
    getSnapshot: async () => {
      const next = await base.getSnapshot();
      return {
        ...next,
        runner: {
          ...next.runner,
          providers: next.runner.providers.map((p) => ({
            ...p,
            capabilities: { ...p.capabilities, readOnly },
          })),
        },
      };
    },
  };
  useLayoutStore.setState({ activeRightSessionId: session.id });
  useTranscriptsStore.setState({ byId: { [session.id]: transcript(session.id, ["turn-1"]) } });
  return { client, session };
}

const answer = (session: Session, menuTurnId?: string) => (
  <AssistantMessage
    item={{ id: "a1", kind: "assistant_message", status: "completed", text: "첫 줄\n둘째 줄" }}
    streaming={false}
    sessionId={session.id}
    menuTurnId={menuTurnId}
  />
);
const openMenu = async (name: string) =>
  fireEvent.keyDown(await screen.findByRole("button", { name }), { key: "Enter" });
const item = (name: string | RegExp) => screen.findByRole("menuitem", { name });

beforeEach(() => {
  act(() => useLocaleStore.getState().setLanguage("ko"));
  useComposerStore.setState({ drafts: {}, pendingFocus: null });
  useConnectionStore.setState({ viewOnly: false });
  useLayoutStore.setState({ sideChat: null, rightTab: "diff", rightOpen: false });
});
afterEach(() => {
  resetManualReadAloudForTests();
  useConnectionStore.setState({ viewOnly: false });
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("answer menu", () => {
  it("quotes the answer above what is already written, without sending it", async () => {
    const { client, session } = await setup();
    const send = vi.spyOn(client, "sendMessage");
    useComposerStore.getState().setText(session.id, "그럼 언제 끝나?");
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("이 답변으로 이어 묻기"));
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe(
      "> 첫 줄\n> 둘째 줄\n\n그럼 언제 끝나?",
    );
    expect(send).not.toHaveBeenCalled();
    expect(quoteAnswer("가".repeat(5_000), "").length).toBeLessThan(2_010);
  });

  it("opens the side chat that has no question yet instead of making another", async () => {
    const { client, session } = await setup();
    const { sessionId: unused } = await client.startSideChat(session.id, { turnId: "turn-1" });
    const start = vi.spyOn(client, "startSideChat");
    useTranscriptsStore.setState((state) => ({
      byId: { ...state.byId, [unused]: transcript(unused, []) },
    }));
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(useLayoutStore.getState().sideChat?.sessionId).toBe(unused));
    expect(start).not.toHaveBeenCalled();
  });
});

const slowSideChat = (client: CodeDenClient) => {
  const gate = Promise.withResolvers<void>();
  const create = client.startSideChat.bind(client);
  const start = vi.spyOn(client, "startSideChat").mockImplementation(async (id, input) => {
    await gate.promise;
    return create(id, input);
  });
  return { start, answer: () => gate.resolve() };
};

describe("answer menu while things are slow or old", () => {
  it("leaves the chat on screen alone when the side chat arrives late", async () => {
    const { client, session } = await setup();
    const { start, answer: arrive } = slowSideChat(client);
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    act(() => useLayoutStore.getState().setActiveRightSessionId("another"));
    await act(async () => {
      arrive();
      await start.mock.results[0]?.value;
    });
    expect(useLayoutStore.getState().activeRightSessionId).toBe("another");
    expect(useLayoutStore.getState().sideChat).toBeNull();
  });

  it("keeps both doors shut until the first request answers", async () => {
    const { client, session } = await setup();
    const { start, answer: arrive } = slowSideChat(client);
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item("하던 일은 두고 잠깐 물어보기"));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    await openMenu("답변 더 보기");
    expect((await item("하던 일은 두고 잠깐 물어보기")).getAttribute("aria-disabled")).toBe("true");
    await act(async () => arrive());
  });

  it("hides write actions with a reason while keeping copy actions in view-only mode", async () => {
    const { client, session } = await setup();
    useConnectionStore.setState({ viewOnly: true });
    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    expect(await item("이 답변")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain(
      "보기 전용 연결이라 이 작업을 할 수 없어요.",
    );
    expect(screen.queryByRole("menuitem", { name: "이 답변으로 이어 묻기" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "하던 일은 두고 잠깐 물어보기" })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: "새 작업으로 맡기기" })).toBeNull();
  });
});

async function setupVoiceClient(over: Partial<Settings["voice"]["readAloud"]> = {}) {
  const { client: base, session } = await setup();
  const baseSettings = defaultSettings();
  const voiceSettings: Settings = {
    ...baseSettings,
    voice: {
      ...baseSettings.voice,
      readAloud: {
        ...baseSettings.voice.readAloud,
        ...over,
      },
    },
  };
  const client: CodeDenClient = {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return { ...snap, settings: voiceSettings };
    },
  };
  return { client, session, voiceSettings };
}

function stubMenuBrowserSpeech() {
  const spoken: string[] = [];
  const utterances: Array<{ onend: (() => void) | null }> = [];
  const cancel = vi.fn();
  const speak = vi.fn((u: { text: string; onend: (() => void) | null }) => {
    spoken.push(u.text);
    utterances.push(u);
  });
  class FakeUtterance {
    text: string;
    voice: unknown = null;
    rate = 1;
    onend: (() => void) | null = null;
    onerror: ((e: { error: string }) => void) | null = null;
    constructor(text: string) {
      this.text = text;
    }
  }
  vi.stubGlobal("SpeechSynthesisUtterance", FakeUtterance);
  Object.defineProperty(window, "speechSynthesis", {
    configurable: true,
    value: { speak, cancel, getVoices: () => [] },
  });
  return { spoken, speak, cancel, finishLast: () => utterances.at(-1)?.onend?.() };
}

describe("answer menu read-aloud and voice scope", () => {
  it("reads once and stops from the answer menu without changing auto read-aloud settings or composer draft", async () => {
    const speech = stubMenuBrowserSpeech();
    const { client, session } = await setupVoiceClient({ enabled: false, engine: "browser" });
    const updateSettings = vi.spyOn(client, "updateSettings");
    const ttsSpy = vi.spyOn(client.voice, "tts");
    useComposerStore.getState().setText(session.id, "작성 중 초안");

    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    expect((await item(/읽기 정지/)).getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(await item(/지금 한 번 읽기/));

    await waitFor(() => expect(speech.speak).toHaveBeenCalledTimes(1));
    expect(speech.spoken[0]).toContain("첫 줄 둘째 줄");
    expect(updateSettings).not.toHaveBeenCalled();
    expect(ttsSpy).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe("작성 중 초안");

    const stopBtn = await screen.findByTestId("answer-read-aloud-stop");
    fireEvent.click(stopBtn);
    expect(speech.cancel).toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByTestId("answer-read-aloud-stop")).toBeNull());
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe("작성 중 초안");
  });

  it("shows an unsupported error without falling back to external tts and preserves composer draft", async () => {
    Object.defineProperty(window, "speechSynthesis", {
      configurable: true,
      value: undefined,
    });
    const { client, session } = await setupVoiceClient({ enabled: false, engine: "browser" });
    const ttsSpy = vi.spyOn(client.voice, "tts");
    useComposerStore.getState().setText(session.id, "유지할 초안");

    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    fireEvent.click(await item(/지금 한 번 읽기/));

    const alert = await screen.findByTestId("answer-read-aloud-error");
    expect(alert.textContent).toContain("외부");
    expect(ttsSpy).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), session.id).text).toBe("유지할 초안");
  });

  it("displays auto-off default, manual exception, and separated summary vs synthesis scope in voice settings", async () => {
    const { client } = await setupVoiceClient({
      enabled: false,
      content: "summary",
      engine: "browser",
    });
    renderWithClient(<VoiceSettings />, client, { withRouter: true });
    const note = await screen.findByTestId("read-aloud-scope-note");
    expect(note.textContent).toContain("0건");
    expect(note.textContent).toContain("외부");
    expect(
      screen.getByRole("switch", { name: /소리 내어 읽기|자동 읽기/ }).getAttribute("aria-checked"),
    ).toBe("false");
  });

  it("blocks external synthesis in view-only mode and labels remote browser voices truthfully", async () => {
    const { client, session } = await setupVoiceClient({ enabled: false, engine: "elevenlabs" });
    const summarySpy = vi.spyOn(client, "speechSummary");
    const ttsSpy = vi.spyOn(client.voice, "tts");
    useConnectionStore.setState({ viewOnly: true });

    renderWithClient(answer(session, "turn-1"), client, { withRouter: true });
    await openMenu("답변 더 보기");
    const playItem = await item(/지금 한 번 읽기/);
    expect(playItem.getAttribute("aria-disabled")).toBe("true");
    expect(playItem.textContent).toContain("외부 전송 불가");
    expect(summarySpy).not.toHaveBeenCalled();
    expect(ttsSpy).not.toHaveBeenCalled();

    cleanup();
    Object.defineProperty(window, "speechSynthesis", {
      configurable: true,
      value: {
        speak: vi.fn(),
        cancel: vi.fn(),
        getVoices: () => [
          {
            voiceURI: "remote-1",
            name: "Remote Voice",
            lang: "ko-KR",
            default: true,
            localService: false,
          },
        ],
      },
    });
    const browser = await setupVoiceClient({
      enabled: false,
      engine: "browser",
      voice: "remote-1",
    });
    useConnectionStore.setState({ viewOnly: false });
    renderWithClient(answer(browser.session, "turn-1"), browser.client, { withRouter: true });
    await openMenu("답변 더 보기");
    const remoteItem = await item(/지금 한 번 읽기/);
    expect(remoteItem.textContent).toContain("브라우저 원격 음성");
    expect(remoteItem.textContent).not.toContain("기기 내");
  });
});
