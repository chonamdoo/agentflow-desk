import {
  CAPABILITIES_SCHEMA,
  defaultSettings,
  type EventEnvelope,
  READ_ALOUD_FULL_MAX_CHARS,
  READ_ALOUD_SUMMARY_MAX_CHARS,
  Settings,
  type Snapshot,
  type SpeechSummaryResponse,
} from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import * as realtime from "@/lib/realtime";
import { browserVoiceLocality } from "@/lib/voice/engines";
import {
  playMessageOnce,
  resetManualReadAloudForTests,
  stopManualReadAloud,
  useManualReadAloudStore,
} from "@/lib/voice/manual-read-aloud";
import { describeReadAloudPlan, readAloudText, startReadAloud } from "@/lib/voice/read-aloud";
import { speak, speechQueue } from "@/lib/voice/speak";
import { SpeechQueue } from "@/lib/voice/speech-queue";
import { shouldReadAloud } from "@/lib/voice/speech-text";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";

const REPORT = [
  "## Summary",
  "",
  ...Array.from({ length: 20 }, (_, i) => `- Changed \`file${i}.ts\` and verified it works.`),
  "",
  "```ts",
  "const secret = 1;",
  "```",
].join("\n");

const settings = (
  content: "summary" | "full",
  over: Partial<Settings["voice"]["readAloud"]> = {},
) => Settings.parse({ voice: { readAloud: { enabled: true, content, ...over } } });

function client(
  reply: SpeechSummaryResponse | Error | (() => Promise<SpeechSummaryResponse>),
  ttsImpl?: () => Promise<Blob>,
) {
  const speechSummary = vi.fn(async (_text: string, _signal?: AbortSignal) => {
    if (typeof reply === "function") return reply();
    if (reply instanceof Error) throw reply;
    return reply;
  });
  const tts = vi.fn(async (_req: { text: string; voiceId?: string }, _signal?: AbortSignal) => {
    if (ttsImpl) return ttsImpl();
    return new Blob(["ok"], { type: "audio/mpeg" });
  });
  return { speechSummary, voice: { tts } };
}

function stubBrowserSpeech() {
  const spoken: string[] = [];
  const utterances: Array<{
    text: string;
    onend: (() => void) | null;
    onerror: ((e: { error: string }) => void) | null;
  }> = [];
  const cancel = vi.fn();
  const speak = vi.fn(
    (u: {
      text: string;
      onend: (() => void) | null;
      onerror: ((e: { error: string }) => void) | null;
    }) => {
      spoken.push(u.text);
      utterances.push(u);
    },
  );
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
  return {
    spoken,
    speak,
    cancel,
    finishLast: () => utterances.at(-1)?.onend?.(),
    failLast: (error: string) => utterances.at(-1)?.onerror?.({ error }),
  };
}

function stubHtmlAudio() {
  const createdUrls: string[] = [];
  const revokedUrls: string[] = [];
  const played: number[] = [];
  const paused: number[] = [];
  vi.spyOn(URL, "createObjectURL").mockImplementation(() => {
    const url = `blob:mock-${createdUrls.length + 1}`;
    createdUrls.push(url);
    return url;
  });
  vi.spyOn(URL, "revokeObjectURL").mockImplementation((url) => {
    revokedUrls.push(url);
  });
  let seq = 0;
  const instances: Array<{
    id: number;
    onended: (() => void) | null;
    onerror: (() => void) | null;
  }> = [];
  class FakeAudio {
    id = ++seq;
    onended: (() => void) | null = null;
    onerror: (() => void) | null = null;
    play = vi.fn(async () => {
      played.push(this.id);
    });
    pause = vi.fn(() => {
      paused.push(this.id);
    });
    constructor(_url: string) {
      instances.push(this);
    }
  }
  vi.stubGlobal("Audio", FakeAudio);
  return {
    createdUrls,
    revokedUrls,
    played,
    paused,
    finishLast: () => instances.at(-1)?.onended?.(),
  };
}

afterEach(() => {
  resetManualReadAloudForTests();
  useLayoutStore.setState({
    activeRightSessionId: null,
    sideChat: null,
    sideChatOnScreen: false,
    rightTab: "diff",
    rightOpen: false,
    rightSheetOpen: false,
  });
  useConnectionStore.setState({
    viewOnly: false,
    disconnected: false,
    hostOriginExpired: false,
    hostInstanceId: null,
    connectionPeriod: 0,
    accountScope: null,
    draftScope: null,
  });
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("readAloudText", () => {
  it("reads the whole stripped message in full mode, without a summary call", async () => {
    const c = client(new Error("unused"));
    const text = await readAloudText(c, settings("full"), REPORT);
    expect(text).toContain("Changed file19.ts and verified it works.");
    expect(text).not.toContain("secret");
    expect(text).not.toContain("#");
    expect(c.speechSummary).not.toHaveBeenCalled();
    const huge = await readAloudText(c, settings("full"), "A sentence here. ".repeat(1_000));
    expect(huge.length).toBeLessThanOrEqual(READ_ALOUD_FULL_MAX_CHARS);
  });

  it("separates server summary source from synthesis target and keeps short messages local", async () => {
    const s = settings("summary", { enabled: false, engine: "browser" });
    const shortPlan = describeReadAloudPlan(s, "짧은 완료 안내입니다.");
    expect(shortPlan.isLong).toBe(false);
    expect(shortPlan.usesServerExcerpt).toBe(false);
    expect(shortPlan.usesExternalSynthesis).toBe(false);
    expect(shortPlan.serverExcerptSourceText).toBeNull();

    const longPlan = describeReadAloudPlan(s, REPORT);
    expect(longPlan.isLong).toBe(true);
    expect(longPlan.usesServerExcerpt).toBe(true);
    expect(longPlan.usesExternalSynthesis).toBe(false);
    expect(longPlan.serverExcerptSourceText).toBe(REPORT);
    expect(longPlan.synthesisPreviewText.length).toBeLessThanOrEqual(READ_ALOUD_SUMMARY_MAX_CHARS);

    const c = client({ text: "핵심 두 문장 요약입니다.", source: "plain" });
    expect(await readAloudText(c, s, REPORT)).toBe("핵심 두 문장 요약입니다.");
    expect(c.speechSummary).toHaveBeenCalledWith(REPORT, undefined);
  });

  it("defaults auto read-aloud to off and preserves quiet hours and focus gating", () => {
    const d = defaultSettings();
    const noon = new Date(2026, 10, 7, 12, 0);
    expect(d.voice.readAloud.enabled).toBe(false);
    expect(shouldReadAloud(d, { now: noon, focused: false })).toBe(false);
    const quietAndFocused = settings("summary", {
      enabled: true,
      onlyWhenUnfocused: true,
      quietHours: { start: "11:00", end: "13:00" },
    });
    expect(shouldReadAloud(quietAndFocused, { now: noon, focused: true })).toBe(false);
    expect(shouldReadAloud(quietAndFocused, { now: noon, focused: false })).toBe(false);
  });
});

describe("manual per-message read-aloud", () => {
  it("plays once even when auto-read is off, quiet hours are active, and window is focused without mutating settings", async () => {
    const browser = stubBrowserSpeech();
    const c = client({ text: "요약된 한 문장입니다.", source: "plain" });
    const s = settings("summary", {
      enabled: false,
      engine: "browser",
      onlyWhenUnfocused: true,
      quietHours: { start: "00:00", end: "23:59" },
    });
    useLayoutStore.setState({ activeRightSessionId: "s-1" });

    const run = playMessageOnce({
      client: c,
      settings: s,
      sessionId: "s-1",
      messageId: "m-1",
      markdown: REPORT,
    });
    await vi.waitFor(() => expect(browser.speak).toHaveBeenCalledTimes(1));
    expect(browser.spoken).toEqual(["요약된 한 문장입니다."]);
    expect(c.speechSummary).toHaveBeenCalledTimes(1);
    expect(c.voice.tts).not.toHaveBeenCalled();
    expect(s.voice.readAloud.enabled).toBe(false);
    expect(useManualReadAloudStore.getState().status).toBe("playing");

    browser.finishLast();
    await run;
    expect(useManualReadAloudStore.getState().status).toBe("idle");
    expect(s.voice.readAloud.enabled).toBe(false);
  });

  it("blocks late synthesis audio after stop, conversation switch, replacement, and failure", async () => {
    const audio = stubHtmlAudio();
    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    const ext = settings("summary", { enabled: false, engine: "elevenlabs" });

    const gateStop = Promise.withResolvers<Blob>();
    const cStop = client(new Error("unused"), () => gateStop.promise);
    const runStop = playMessageOnce({
      client: cStop,
      settings: ext,
      sessionId: "s-1",
      messageId: "m-stop",
      markdown: "짧은 답변입니다.",
    });
    await vi.waitFor(() => expect(cStop.voice.tts).toHaveBeenCalledTimes(1));
    stopManualReadAloud("user");
    gateStop.resolve(new Blob(["late"], { type: "audio/mpeg" }));
    await runStop;
    expect(audio.createdUrls).toHaveLength(0);
    expect(audio.played).toHaveLength(0);
    expect(useManualReadAloudStore.getState().status).toBe("stopped");

    const gateSwitch = Promise.withResolvers<Blob>();
    const cSwitch = client(new Error("unused"), () => gateSwitch.promise);
    const runSwitch = playMessageOnce({
      client: cSwitch,
      settings: ext,
      sessionId: "s-1",
      messageId: "m-switch",
      markdown: "짧은 답변입니다.",
    });
    await vi.waitFor(() => expect(cSwitch.voice.tts).toHaveBeenCalledTimes(1));
    useLayoutStore.getState().setActiveRightSessionId("s-2");
    gateSwitch.resolve(new Blob(["late"], { type: "audio/mpeg" }));
    await runSwitch;
    expect(audio.createdUrls).toHaveLength(0);
    expect(audio.played).toHaveLength(0);
    expect(useManualReadAloudStore.getState().status).toBe("idle");

    useLayoutStore.setState({ activeRightSessionId: "s-2" });
    const gateA = Promise.withResolvers<Blob>();
    const gateB = Promise.withResolvers<Blob>();
    const cReplace = client(new Error("unused"), () =>
      cReplace.voice.tts.mock.calls.length === 1 ? gateA.promise : gateB.promise,
    );
    const runA = playMessageOnce({
      client: cReplace,
      settings: ext,
      sessionId: "s-2",
      messageId: "m-a",
      markdown: "첫 번째 답변.",
    });
    await vi.waitFor(() => expect(cReplace.voice.tts).toHaveBeenCalledTimes(1));
    const runB = playMessageOnce({
      client: cReplace,
      settings: ext,
      sessionId: "s-2",
      messageId: "m-b",
      markdown: "두 번째 답변.",
    });
    await vi.waitFor(() => expect(cReplace.voice.tts).toHaveBeenCalledTimes(2));
    gateA.resolve(new Blob(["late-a"], { type: "audio/mpeg" }));
    await runA;
    expect(audio.played).toHaveLength(0);
    gateB.resolve(new Blob(["ok-b"], { type: "audio/mpeg" }));
    await vi.waitFor(() => expect(audio.played).toHaveLength(1));
    audio.finishLast();
    await runB;
    expect(audio.played).toEqual([1]);

    const gateFailLate = Promise.withResolvers<SpeechSummaryResponse>();
    const cFail = client(() => gateFailLate.promise);
    const runLateSummary = playMessageOnce({
      client: cFail,
      settings: ext,
      sessionId: "s-2",
      messageId: "m-fail-1",
      markdown: REPORT,
    });
    await vi.waitFor(() => expect(cFail.speechSummary).toHaveBeenCalledTimes(1));
    const cFailNow = client(new Error("summary down"));
    await playMessageOnce({
      client: cFailNow,
      settings: ext,
      sessionId: "s-2",
      messageId: "m-fail-2",
      markdown: REPORT,
    });
    expect(useManualReadAloudStore.getState().status).toBe("failed");
    gateFailLate.resolve({ text: "늦은 요약", source: "plain" });
    await runLateSummary;
    expect(cFail.voice.tts).not.toHaveBeenCalled();
    expect(audio.played).toEqual([1]);
  });

  it("never falls back to external synthesis when browser speech is unsupported or summary fails", async () => {
    Object.defineProperty(window, "speechSynthesis", {
      configurable: true,
      value: undefined,
    });
    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    const cUnsupported = client({ text: "요약", source: "plain" });
    await playMessageOnce({
      client: cUnsupported,
      settings: settings("summary", { enabled: false, engine: "browser" }),
      sessionId: "s-1",
      messageId: "m-unsup",
      markdown: REPORT,
    });
    expect(useManualReadAloudStore.getState().status).toBe("failed");
    expect(useManualReadAloudStore.getState().errorCode).toBe("unsupported");
    expect(cUnsupported.speechSummary).not.toHaveBeenCalled();
    expect(cUnsupported.voice.tts).not.toHaveBeenCalled();

    const browser = stubBrowserSpeech();
    for (const engine of ["browser", "elevenlabs"] as const) {
      const cSummaryFail = client(new Error("summary unavailable"));
      await playMessageOnce({
        client: cSummaryFail,
        settings: settings("summary", { enabled: false, engine }),
        sessionId: "s-1",
        messageId: "m-sum-fail",
        markdown: REPORT,
      });
      expect(useManualReadAloudStore.getState().status).toBe("failed");
      expect(useManualReadAloudStore.getState().errorCode).toBe("summary_failed");
      expect(cSummaryFail.voice.tts).not.toHaveBeenCalled();
      expect(browser.speak).not.toHaveBeenCalled();
    }
  });

  it("excludes speaker metadata and rejects empty summaries on external synthesis", async () => {
    const audio = stubHtmlAudio();
    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    const cMeta = client({ text: "핵심 두 문장입니다.", source: "plain" });
    const reading = playMessageOnce({
      client: cMeta,
      settings: settings("summary", {
        enabled: false,
        engine: "elevenlabs",
        announceSpeaker: true,
      }),
      sessionId: "s-1",
      messageId: "m-meta",
      markdown: REPORT,
      speaker: "합성 프로젝트, 합성 세션",
    });
    await vi.waitFor(() => expect(audio.played).toHaveLength(1));
    expect(cMeta.voice.tts).toHaveBeenCalledTimes(1);
    const sent = cMeta.voice.tts.mock.calls[0]?.[0]?.text ?? "";
    expect(sent).toBe("핵심 두 문장입니다.");
    expect(sent).not.toContain("합성 프로젝트");
    expect(sent).not.toContain("합성 세션");
    audio.finishLast();
    await reading;

    const cEmpty = client({ text: "   ", source: "plain" });
    await playMessageOnce({
      client: cEmpty,
      settings: settings("summary", {
        enabled: false,
        engine: "elevenlabs",
        announceSpeaker: true,
      }),
      sessionId: "s-1",
      messageId: "m-empty",
      markdown: REPORT,
      speaker: "합성 프로젝트, 합성 세션",
    });
    expect(useManualReadAloudStore.getState().status).toBe("failed");
    expect(useManualReadAloudStore.getState().errorCode).toBe("summary_failed");
    expect(cEmpty.voice.tts).not.toHaveBeenCalled();
  });

  it("aborts auto and manual playback without external fallback when engine or host changes mid-summary", async () => {
    const browser = stubBrowserSpeech();
    stubHtmlAudio();
    vi.spyOn(platform, "isFocused").mockReturnValue(false);
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const baseSession = baseSnap.sessions[0];
    if (!baseSession) throw new Error("missing fixture session");

    const ts = "2026-12-31T00:00:00.000Z";
    const rootThreadId = baseSession.rootThreadId ?? "th-auto-1";
    const summaryGate = Promise.withResolvers<SpeechSummaryResponse>();
    const ttsSpy = vi.fn(async () => new Blob(["ok"], { type: "audio/mpeg" }));
    const autoClient = {
      ...baseClient,
      speechSummary: vi.fn(() => summaryGate.promise),
      voice: { ...baseClient.voice, tts: ttsSpy },
      getSessionSnapshot: vi.fn(async () => ({
        session: { ...baseSession, rootThreadId, status: "idle" as const },
        seq: 1,
        threads: [
          {
            id: rootThreadId,
            sessionId: baseSession.id,
            parentThreadId: null,
            parentItemId: null,
            title: null,
            agentType: null,
            createdAt: ts,
          },
        ],
        turns: [
          {
            id: "turn-auto-1",
            threadId: rootThreadId,
            sessionId: baseSession.id,
            status: "completed" as const,
            kind: "work" as const,
            startedAt: ts,
            completedAt: ts,
            error: null,
          },
        ],
        items: [
          {
            sessionId: baseSession.id,
            threadId: rootThreadId,
            turnId: "turn-auto-1",
            position: 0,
            createdAt: ts,
            updatedAt: ts,
            item: {
              id: "msg-auto-1",
              kind: "assistant_message" as const,
              status: "completed" as const,
              text: REPORT,
            },
          },
        ],
        earlierTurns: 0,
        hasMoreTurns: false,
      })),
    };

    let listener: Parameters<typeof realtime.onLiveEvent>[0] | undefined;
    vi.spyOn(realtime, "onLiveEvent").mockImplementation((cb) => {
      listener = cb;
      return () => {
        listener = undefined;
      };
    });

    const queryClient = new QueryClient();
    queryClient.setQueryData<Snapshot>(snapshotKey, {
      ...baseSnap,
      settings: settings("summary", { enabled: true, engine: "browser" }),
    });
    const queue = new SpeechQueue({ stopAudio: () => undefined });
    const stop = startReadAloud(autoClient, queryClient, queue);
    const emit = (seq: number, status: "running" | "idle") => {
      listener?.({
        seq,
        sessionId: null,
        ts,
        type: "session.updated",
        payload: { session: { ...baseSession, status } },
      } as EventEnvelope);
    };
    emit(1, "running");
    emit(2, "idle");
    await vi.waitFor(() => expect(autoClient.speechSummary).toHaveBeenCalledTimes(1));

    queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
      prev
        ? {
            ...prev,
            settings: settings("summary", { enabled: true, engine: "elevenlabs" }),
          }
        : prev,
    );
    summaryGate.reject(new Error("HTTP 502"));
    await vi.waitFor(() => expect(queue.playing).toBeNull());
    expect(ttsSpy).not.toHaveBeenCalled();
    expect(browser.speak).not.toHaveBeenCalled();
    stop();

    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    let currentSettings = settings("summary", { enabled: false, engine: "elevenlabs" });
    const manualGate = Promise.withResolvers<SpeechSummaryResponse>();
    const cManual = client(() => manualGate.promise);
    const runManual = playMessageOnce({
      client: cManual,
      settings: currentSettings,
      getCurrentSettings: () => currentSettings,
      sessionId: "s-1",
      messageId: "m-switch-engine",
      markdown: REPORT,
    });
    await vi.waitFor(() => expect(cManual.speechSummary).toHaveBeenCalledTimes(1));
    currentSettings = settings("summary", { enabled: false, engine: "browser" });
    manualGate.resolve({ text: "늦은 요약", source: "plain" });
    await runManual;
    expect(cManual.voice.tts).not.toHaveBeenCalled();

    const permissionGate = Promise.withResolvers<SpeechSummaryResponse>();
    const remote = client(() => permissionGate.promise);
    let permitted = true;
    const pending = playMessageOnce({
      client: remote,
      settings: settings("summary", { enabled: false, engine: "elevenlabs" }),
      getServerSpeechAccess: () => permitted,
      sessionId: "s-1",
      messageId: "m-lost-permission",
      markdown: REPORT,
    });
    await vi.waitFor(() => expect(remote.speechSummary).toHaveBeenCalledTimes(1));
    permitted = false;
    permissionGate.resolve({ text: "늦은 요약", source: "plain" });
    await pending;
    expect(remote.voice.tts).not.toHaveBeenCalled();
    expect(useManualReadAloudStore.getState()).toMatchObject({
      status: "failed",
      errorCode: "server_unavailable",
    });

    const hostGate = Promise.withResolvers<SpeechSummaryResponse>();
    const cHost = client(() => hostGate.promise);
    const ext = settings("summary", { enabled: false, engine: "elevenlabs" });
    const runHost = playMessageOnce({
      client: cHost,
      settings: ext,
      getCurrentSettings: () => ext,
      sessionId: "s-1",
      messageId: "m-switch-host",
      markdown: REPORT,
    });
    await vi.waitFor(() => expect(cHost.speechSummary).toHaveBeenCalledTimes(1));
    useConnectionStore.setState({ hostInstanceId: "host-other" });
    hostGate.resolve({ text: "늦은 요약", source: "plain" });
    await runHost;
    expect(cHost.voice.tts).not.toHaveBeenCalled();
  });

  it("stops manual side-chat playback on parent switch, panel close, and tab switch", async () => {
    const audio = stubHtmlAudio();
    const ext = settings("summary", { enabled: false, engine: "elevenlabs" });

    useLayoutStore.setState({
      activeRightSessionId: "parent-a",
      sideChat: { parentSessionId: "parent-a", sessionId: "sc-1" },
      sideChatOnScreen: true,
      rightTab: "side-chat",
      rightOpen: true,
      rightSheetOpen: true,
    });
    const gateParent = Promise.withResolvers<Blob>();
    const cParent = client(new Error("unused"), () => gateParent.promise);
    const runParent = playMessageOnce({
      client: cParent,
      settings: ext,
      sessionId: "sc-1",
      messageId: "m-sc-parent",
      markdown: "짧은 답변.",
    });
    await vi.waitFor(() => expect(cParent.voice.tts).toHaveBeenCalledTimes(1));
    useLayoutStore.getState().setActiveRightSessionId("parent-b");
    gateParent.resolve(new Blob(["late"], { type: "audio/mpeg" }));
    await runParent;
    expect(audio.createdUrls).toHaveLength(0);
    expect(audio.played).toHaveLength(0);

    useLayoutStore.setState({
      activeRightSessionId: "parent-a",
      sideChat: { parentSessionId: "parent-a", sessionId: "sc-1" },
      sideChatOnScreen: true,
      rightTab: "side-chat",
      rightOpen: true,
      rightSheetOpen: true,
    });
    const gateClose = Promise.withResolvers<Blob>();
    const cClose = client(new Error("unused"), () => gateClose.promise);
    const runClose = playMessageOnce({
      client: cClose,
      settings: ext,
      sessionId: "sc-1",
      messageId: "m-sc-close",
      markdown: "짧은 답변.",
    });
    await vi.waitFor(() => expect(cClose.voice.tts).toHaveBeenCalledTimes(1));
    useLayoutStore.setState({ sideChatOnScreen: false });
    gateClose.resolve(new Blob(["late"], { type: "audio/mpeg" }));
    await runClose;
    expect(audio.createdUrls).toHaveLength(0);
    expect(audio.played).toHaveLength(0);

    useLayoutStore.setState({
      activeRightSessionId: "parent-a",
      sideChat: { parentSessionId: "parent-a", sessionId: "sc-1" },
      sideChatOnScreen: true,
      rightTab: "side-chat",
      rightOpen: true,
      rightSheetOpen: true,
    });
    const gateTab = Promise.withResolvers<Blob>();
    const cTab = client(new Error("unused"), () => gateTab.promise);
    const runTab = playMessageOnce({
      client: cTab,
      settings: ext,
      sessionId: "sc-1",
      messageId: "m-sc-tab",
      markdown: "짧은 답변.",
    });
    await vi.waitFor(() => expect(cTab.voice.tts).toHaveBeenCalledTimes(1));
    useLayoutStore.getState().openRightTab("diff");
    gateTab.resolve(new Blob(["late"], { type: "audio/mpeg" }));
    await runTab;
    expect(audio.createdUrls).toHaveLength(0);
    expect(audio.played).toHaveLength(0);
  });

  it("keeps manual read-aloud playing when an auto item is enqueued onto the shared queue", async () => {
    const browser = stubBrowserSpeech();
    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    const c = client(new Error("unused"));
    const s = settings("summary", { enabled: true, engine: "browser" });

    const manualRun = playMessageOnce({
      client: c,
      settings: s,
      sessionId: "s-1",
      messageId: "m-manual",
      markdown: "수동 답변입니다.",
    });
    await vi.waitFor(() => expect(browser.speak).toHaveBeenCalledTimes(1));

    const autoPlay = vi.fn(async () => undefined);
    speechQueue.enqueue({ key: "auto-turn-1", play: autoPlay });
    await Promise.resolve();
    expect(autoPlay).not.toHaveBeenCalled();
    expect(useManualReadAloudStore.getState().status).toBe("playing");

    browser.finishLast();
    await manualRun;
    await vi.waitFor(() => expect(autoPlay).toHaveBeenCalledTimes(1));
  });

  it("blocks late external audio when settings change mid-tts and handles onerror/abort race", async () => {
    const audio = stubHtmlAudio();
    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    let currentSettings = settings("summary", { enabled: false, engine: "elevenlabs" });
    const ttsGate = Promise.withResolvers<Blob>();
    const c = client(new Error("unused"), () => ttsGate.promise);
    const run = playMessageOnce({
      client: c,
      settings: currentSettings,
      getCurrentSettings: () => currentSettings,
      sessionId: "s-1",
      messageId: "m-mid-tts",
      markdown: "짧은 답변.",
    });
    await vi.waitFor(() => expect(c.voice.tts).toHaveBeenCalledTimes(1));
    currentSettings = settings("summary", { enabled: false, engine: "browser" });
    ttsGate.resolve(new Blob(["late"], { type: "audio/mpeg" }));
    await run;
    expect(audio.createdUrls).toHaveLength(0);
    expect(audio.played).toHaveLength(0);

    const raceUrls: string[] = [];
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => {
      const url = `blob:race-${raceUrls.length + 1}`;
      raceUrls.push(url);
      return url;
    });
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
    const controller = new AbortController();
    const playGate = Promise.withResolvers<void>();
    let lastInstance: RaceAudio | undefined;
    class RaceAudio {
      onended: (() => void) | null = null;
      onerror: (() => void) | null = null;
      play = vi.fn(() => playGate.promise);
      pause = vi.fn();
      constructor() {
        lastInstance = this;
      }
    }
    vi.stubGlobal("Audio", RaceAudio);
    const cRace = client(new Error("unused"));
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => unhandled.push(reason);
    process.on("unhandledRejection", onUnhandled);
    try {
      const speakPromise = speak(cRace, settings("summary", { engine: "elevenlabs" }), "hello", {
        signal: controller.signal,
      });
      await vi.waitFor(() => expect(lastInstance).toBeDefined());
      lastInstance?.onerror?.();
      controller.abort();
      playGate.reject(new Error("play failed"));
      await speakPromise;
      await Promise.resolve();
      expect(unhandled).toHaveLength(0);
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
  });

  it("reports browser voice locality and skips server summary when disabled", async () => {
    Object.defineProperty(window, "speechSynthesis", {
      configurable: true,
      value: {
        speak: vi.fn(),
        cancel: vi.fn(),
        getVoices: () => [
          { voiceURI: "local-v", name: "Local", lang: "ko-KR", default: true, localService: true },
          {
            voiceURI: "remote-v",
            name: "Remote",
            lang: "ko-KR",
            default: false,
            localService: false,
          },
        ],
      },
    });
    expect(browserVoiceLocality("local-v")).toBe("local");
    expect(browserVoiceLocality("remote-v")).toBe("remote");
    expect(browserVoiceLocality("missing-v")).toBe("unknown");
    expect(browserVoiceLocality(null)).toBe("unknown");

    const c = client(new Error("should not call"));
    const s = settings("summary", { enabled: false, engine: "browser" });
    const plan = describeReadAloudPlan(s, REPORT, { allowServerSpeech: false });
    expect(plan.usesServerExcerpt).toBe(false);
    const excerpt = await readAloudText(c, s, REPORT, { allowServerExcerpt: false });
    expect(excerpt.length).toBeGreaterThan(0);
    expect(c.speechSummary).not.toHaveBeenCalled();

    const ext = settings("summary", { enabled: false, engine: "elevenlabs" });
    await playMessageOnce({
      client: c,
      settings: ext,
      allowServerExcerpt: false,
      sessionId: "s-1",
      messageId: "m-blocked",
      markdown: REPORT,
    });
    expect(useManualReadAloudStore.getState().status).toBe("failed");
    expect(c.speechSummary).not.toHaveBeenCalled();
    expect(c.voice.tts).not.toHaveBeenCalled();
  });

  it("keeps auto playback and queue on conversation switch and stops manual", async () => {
    const browser = stubBrowserSpeech();
    useLayoutStore.setState({ activeRightSessionId: "s-1" });
    const c = client(new Error("unused"));
    const s = settings("summary", { enabled: true, engine: "browser" });

    const autoGate = Promise.withResolvers<void>();
    const autoAborted: boolean[] = [];
    const autoFirstPlay = vi.fn((signal: AbortSignal) => {
      signal.addEventListener("abort", () => autoAborted.push(true), { once: true });
      return autoGate.promise;
    });
    const autoSecondPlay = vi.fn(async () => undefined);
    speechQueue.enqueue({ key: "auto-switch-1", allowed: () => true, play: autoFirstPlay });
    speechQueue.enqueue({ key: "auto-switch-2", allowed: () => true, play: autoSecondPlay });
    await vi.waitFor(() => expect(autoFirstPlay).toHaveBeenCalledTimes(1));

    stopManualReadAloud("conversation_switch");
    expect(autoAborted).toHaveLength(0);
    expect(browser.cancel).not.toHaveBeenCalled();
    expect(speechQueue.waiting()).toEqual(["auto-switch-2"]);
    autoGate.resolve();
    await vi.waitFor(() => expect(autoSecondPlay).toHaveBeenCalledTimes(1));

    const manualRun = playMessageOnce({
      client: c,
      settings: s,
      sessionId: "s-1",
      messageId: "m-switch-preserve",
      markdown: "수동 답변입니다.",
    });
    await vi.waitFor(() => expect(browser.speak).toHaveBeenCalledTimes(1));
    browser.cancel.mockClear();

    const autoAfterManual = vi.fn(async () => undefined);
    speechQueue.enqueue({
      key: "auto-after-manual-switch",
      allowed: () => true,
      play: autoAfterManual,
    });
    expect(autoAfterManual).not.toHaveBeenCalled();
    expect(useManualReadAloudStore.getState().status).toBe("playing");

    stopManualReadAloud("conversation_switch");
    await manualRun;
    expect(browser.cancel).toHaveBeenCalledTimes(1);
    expect(useManualReadAloudStore.getState().status).toBe("idle");
    await vi.waitFor(() => expect(autoAfterManual).toHaveBeenCalledTimes(1));
  });

  it("blocks auto server posts without access while keeping local speech", async () => {
    const browser = stubBrowserSpeech();
    stubHtmlAudio();
    vi.spyOn(platform, "isFocused").mockReturnValue(false);
    const baseClient = createMockClient();
    const baseSnap = await baseClient.getSnapshot();
    const baseSession = baseSnap.sessions[0];
    if (!baseSession) throw new Error("missing fixture session");

    const ts = "2026-12-31T00:00:00.000Z";
    const rootThreadId = baseSession.rootThreadId ?? "th-auto-access";
    const makeAutoClient = (turnId: string, summaryImpl?: () => Promise<SpeechSummaryResponse>) => {
      const ttsSpy = vi.fn(async () => new Blob(["ok"], { type: "audio/mpeg" }));
      const autoClient = {
        ...baseClient,
        speechSummary: vi.fn(
          summaryImpl ?? (async () => ({ text: "요약", source: "plain" as const })),
        ),
        voice: { ...baseClient.voice, tts: ttsSpy },
        getSessionSnapshot: vi.fn(async () => ({
          session: { ...baseSession, rootThreadId, status: "idle" as const },
          seq: 1,
          threads: [
            {
              id: rootThreadId,
              sessionId: baseSession.id,
              parentThreadId: null,
              parentItemId: null,
              title: null,
              agentType: null,
              createdAt: ts,
            },
          ],
          turns: [
            {
              id: turnId,
              threadId: rootThreadId,
              sessionId: baseSession.id,
              status: "completed" as const,
              kind: "work" as const,
              startedAt: ts,
              completedAt: ts,
              error: null,
            },
          ],
          items: [
            {
              sessionId: baseSession.id,
              threadId: rootThreadId,
              turnId,
              position: 0,
              createdAt: ts,
              updatedAt: ts,
              item: {
                id: `msg-${turnId}`,
                kind: "assistant_message" as const,
                status: "completed" as const,
                text: REPORT,
              },
            },
          ],
          earlierTurns: 0,
          hasMoreTurns: false,
        })),
      };
      return { autoClient, ttsSpy };
    };

    let listener: Parameters<typeof realtime.onLiveEvent>[0] | undefined;
    vi.spyOn(realtime, "onLiveEvent").mockImplementation((cb) => {
      listener = cb;
      return () => {
        listener = undefined;
      };
    });
    const emitFinish = () => {
      for (const [seq, status] of [
        [1, "running"],
        [2, "idle"],
      ] as const) {
        listener?.({
          seq,
          sessionId: null,
          ts,
          type: "session.updated",
          payload: { session: { ...baseSession, status } },
        } as EventEnvelope);
      }
    };
    const unavailableCaps = {
      schema: CAPABILITIES_SCHEMA,
      items: {
        ...baseSnap.capabilities?.items,
        "voice.speech": { state: "unavailable" as const, reason: "disabled" as const },
      },
    };

    for (const [turnId, engine, viewOnly, capabilities] of [
      ["turn-ro-ext", "elevenlabs", true, baseSnap.capabilities],
      ["turn-cap-ext", "elevenlabs", false, unavailableCaps],
      ["turn-ro-local", "browser", true, baseSnap.capabilities],
      ["turn-cap-local", "browser", false, unavailableCaps],
    ] as const) {
      browser.speak.mockClear();
      browser.spoken.length = 0;
      useConnectionStore.setState({ viewOnly });
      const { autoClient, ttsSpy } = makeAutoClient(turnId);
      const queryClient = new QueryClient();
      queryClient.setQueryData<Snapshot>(snapshotKey, {
        ...baseSnap,
        capabilities,
        settings: settings("summary", { enabled: true, engine }),
      });
      const queue = new SpeechQueue({ stopAudio: () => undefined });
      const stop = startReadAloud(autoClient, queryClient, queue);
      emitFinish();
      if (engine === "elevenlabs") {
        await new Promise((r) => setTimeout(r, 0));
        expect(autoClient.getSessionSnapshot).not.toHaveBeenCalled();
        expect(autoClient.speechSummary).not.toHaveBeenCalled();
        expect(ttsSpy).not.toHaveBeenCalled();
        expect(browser.speak).not.toHaveBeenCalled();
      } else {
        await vi.waitFor(() => expect(browser.speak).toHaveBeenCalledTimes(1));
        expect(autoClient.speechSummary).not.toHaveBeenCalled();
        expect(ttsSpy).not.toHaveBeenCalled();
        expect(browser.spoken[0]?.length).toBeGreaterThan(0);
      }
      stop();
    }

    for (const engine of ["browser", "elevenlabs"] as const) {
      browser.speak.mockClear();
      useConnectionStore.setState({ viewOnly: false });
      const midGate = Promise.withResolvers<SpeechSummaryResponse>();
      const { autoClient: midClient, ttsSpy: midTts } = makeAutoClient(
        `turn-mid-ro-${engine}`,
        () => midGate.promise,
      );
      const midQuery = new QueryClient();
      midQuery.setQueryData<Snapshot>(snapshotKey, {
        ...baseSnap,
        settings: settings("summary", { enabled: true, engine }),
      });
      const midQueue = new SpeechQueue({ stopAudio: () => undefined });
      const stopMid = startReadAloud(midClient, midQuery, midQueue);
      emitFinish();
      await vi.waitFor(() => expect(midClient.speechSummary).toHaveBeenCalledTimes(1));
      useConnectionStore.setState({ viewOnly: true });
      midGate.resolve({ text: "늦은 요약", source: "plain" });
      await vi.waitFor(() => expect(midQueue.playing).toBeNull());
      expect(midTts).not.toHaveBeenCalled();
      expect(browser.speak).not.toHaveBeenCalled();
      stopMid();
    }
  });
});
