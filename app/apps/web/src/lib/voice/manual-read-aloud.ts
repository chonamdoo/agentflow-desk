import type { Settings } from "@codeden/contracts";
import { create } from "zustand";
import type { CodeDenClient } from "@/lib/api";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { tts } from "./engines";
import {
  connectionHostKey,
  describeReadAloudPlan,
  type ReadAloudPlan,
  readAloudConsentKey,
  readAloudText,
} from "./read-aloud";
import {
  cancelSpeech,
  isAbortLikeError,
  ReadAloudError,
  type ReadAloudErrorCode,
  speak,
  speechQueue,
} from "./speak";
import { withSpeaker } from "./speaker";

export type ManualReadAloudStatus = "idle" | "preparing" | "playing" | "stopped" | "failed";

type SpeechAccessFailure = "server_read_only" | "server_unavailable";
type Interruption = "user" | "conversation_switch" | SpeechAccessFailure;
export type ManualReadAloudFailureCode = ReadAloudErrorCode | SpeechAccessFailure;

export interface ManualReadAloudState {
  status: ManualReadAloudStatus;
  activeSessionId: string | null;
  activeMessageId: string | null;
  activeEngine: Settings["voice"]["readAloud"]["engine"] | null;
  errorCode: ManualReadAloudFailureCode | null;
  errorMessage: string | null;
  lastPlan: ReadAloudPlan | null;
}

const INITIAL_STATE: ManualReadAloudState = {
  status: "idle",
  activeSessionId: null,
  activeMessageId: null,
  activeEngine: null,
  errorCode: null,
  errorMessage: null,
  lastPlan: null,
};

export const useManualReadAloudStore = create<ManualReadAloudState>()(() => INITIAL_STATE);

let generation = 0;
let activeDone: (() => void) | null = null;
let unsubscribeLayout: (() => void) | null = null;
let unsubscribeConnection: (() => void) | null = null;
let unsubscribeSettings: (() => void) | null = null;

function detachWatchers(): void {
  unsubscribeLayout?.();
  unsubscribeLayout = null;
  unsubscribeConnection?.();
  unsubscribeConnection = null;
  unsubscribeSettings?.();
  unsubscribeSettings = null;
}

function settleActiveDone(): void {
  const done = activeDone;
  activeDone = null;
  done?.();
}

function finishInterrupted(token: number, reason: Interruption): void {
  if (token !== generation) return;
  generation += 1;
  detachWatchers();
  settleActiveDone();
  setInterruptedState(reason);
}

function setInterruptedState(reason: Interruption | "reset"): void {
  if (reason === "server_read_only" || reason === "server_unavailable") {
    useManualReadAloudStore.setState({ status: "failed", errorCode: reason, errorMessage: null });
    return;
  }
  const prev = useManualReadAloudStore.getState();
  if (reason === "user") {
    useManualReadAloudStore.setState({
      status: "stopped",
      activeSessionId: null,
      activeMessageId: null,
      activeEngine: null,
      errorCode: null,
      errorMessage: null,
      lastPlan: prev.lastPlan,
    });
    return;
  }
  useManualReadAloudStore.setState(INITIAL_STATE);
}

function attachWatchers(
  sessionId: string,
  interruption: () => Interruption | null,
  subscribeSettings?: (onChange: () => void) => () => void,
): void {
  detachWatchers();
  const initial = useLayoutStore.getState();
  const startedInSideChat = initial.sideChat?.sessionId === sessionId;
  const startedActiveSessionId = initial.activeRightSessionId;
  const startedSideChatOnScreen = initial.sideChatOnScreen;
  const startedInSideChatTab = initial.rightTab === "side-chat";
  const startedRightVisible = initial.rightOpen || initial.rightSheetOpen;
  unsubscribeLayout = useLayoutStore.subscribe((next, prev) => {
    if (startedInSideChat) {
      if (
        next.sideChat?.sessionId !== sessionId ||
        next.activeRightSessionId !== startedActiveSessionId ||
        (startedSideChatOnScreen && !next.sideChatOnScreen) ||
        (startedInSideChatTab && next.rightTab !== "side-chat") ||
        (startedRightVisible && !next.rightOpen && !next.rightSheetOpen)
      ) {
        stopManualReadAloud("conversation_switch");
      }
      return;
    }
    if (
      next.activeRightSessionId !== prev.activeRightSessionId &&
      next.activeRightSessionId !== sessionId &&
      (startedActiveSessionId === sessionId || next.activeRightSessionId !== null)
    ) {
      stopManualReadAloud("conversation_switch");
    }
  });
  const recheck = () => {
    const reason = interruption();
    if (reason) stopManualReadAloud(reason);
  };
  unsubscribeConnection = useConnectionStore.subscribe(recheck);
  unsubscribeSettings = subscribeSettings?.(recheck) ?? null;
}

function classifyFailure(
  error: unknown,
  engine: Settings["voice"]["readAloud"]["engine"],
): { code: ManualReadAloudFailureCode; message: string } {
  if (error instanceof ReadAloudError) {
    return { code: error.code, message: error.message };
  }
  return {
    code: engine === "elevenlabs" ? "synthesis_failed" : "playback_failed",
    message: error instanceof Error ? error.message : String(error),
  };
}

export function stopManualReadAloud(
  reason: Interruption | "reset" = "user",
): void {
  generation += 1;
  detachWatchers();
  if (reason === "conversation_switch") {
    speechQueue.recheck();
  } else {
    speechQueue.clear();
    cancelSpeech();
  }
  settleActiveDone();
  setInterruptedState(reason);
}

export function resetManualReadAloudForTests(): void {
  stopManualReadAloud("reset");
}

export async function playMessageOnce({
  client,
  settings,
  getCurrentSettings,
  getServerSpeechAccess,
  subscribeSettings,
  allowServerExcerpt = true,
  sessionId,
  messageId,
  markdown,
  speaker,
}: {
  client: Pick<CodeDenClient, "speechSummary"> & { voice: Pick<CodeDenClient["voice"], "tts"> };
  settings: Settings;
  getCurrentSettings?: () => Settings | undefined;
  getServerSpeechAccess?: () => boolean;
  subscribeSettings?: (onChange: () => void) => () => void;
  allowServerExcerpt?: boolean;
  sessionId: string;
  messageId: string;
  markdown: string;
  speaker?: string | null;
}): Promise<void> {
  const plan = describeReadAloudPlan(settings, markdown, {
    allowServerSpeech: allowServerExcerpt,
  });
  const engine = settings.voice.readAloud.engine;
  const initialConsent = readAloudConsentKey(settings);
  const initialHost = connectionHostKey();
  const interruption = (): Interruption | null => {
    if (connectionHostKey() !== initialHost) return "conversation_switch";
    if (plan.usesServerExcerpt || plan.usesExternalSynthesis) {
      if (useConnectionStore.getState().viewOnly) return "server_read_only";
      if (getServerSpeechAccess?.() === false) return "server_unavailable";
    }
    const latest = getCurrentSettings?.();
    return latest && readAloudConsentKey(latest) !== initialConsent ? "user" : null;
  };
  const stopReason = () => interruption() ?? "user";

  generation += 1;
  const token = generation;
  detachWatchers();
  speechQueue.clear();
  cancelSpeech();
  settleActiveDone();

  if (!plan.plain) {
    useManualReadAloudStore.setState({
      status: "idle",
      activeSessionId: null,
      activeMessageId: null,
      activeEngine: null,
      errorCode: null,
      errorMessage: null,
      lastPlan: plan,
    });
    return;
  }

  if (engine === "elevenlabs" && !allowServerExcerpt) {
    useManualReadAloudStore.setState({
      status: "failed",
      activeSessionId: sessionId,
      activeMessageId: messageId,
      activeEngine: engine,
      errorCode: "synthesis_failed",
      errorMessage: "Server speech is unavailable.",
      lastPlan: plan,
    });
    return;
  }

  if (engine !== "elevenlabs" && !tts.supported) {
    useManualReadAloudStore.setState({
      status: "failed",
      activeSessionId: sessionId,
      activeMessageId: messageId,
      activeEngine: engine,
      errorCode: "unsupported",
      errorMessage: "Browser speech synthesis is unavailable.",
      lastPlan: plan,
    });
    return;
  }

  if (interruption()) {
    useManualReadAloudStore.setState({
      status: "stopped",
      activeSessionId: null,
      activeMessageId: null,
      activeEngine: null,
      errorCode: null,
      errorMessage: null,
      lastPlan: plan,
    });
    return;
  }

  const { promise: done, resolve: resolveDone } = Promise.withResolvers<void>();
  activeDone = resolveDone;
  attachWatchers(sessionId, interruption, subscribeSettings);
  useManualReadAloudStore.setState({
    status: "preparing",
    activeSessionId: sessionId,
    activeMessageId: messageId,
    activeEngine: engine,
    errorCode: null,
    errorMessage: null,
    lastPlan: plan,
  });

  speechQueue.playNow({
    key: `manual:${sessionId}:${messageId}:${token}`,
    allowed: () => {
      if (token !== generation) return false;
      if (interruption()) {
        finishInterrupted(token, stopReason());
        return false;
      }
      return true;
    },
    play: async (signal) => {
      try {
        if (token !== generation) return;
        if (signal.aborted) {
          finishInterrupted(token, stopReason());
          return;
        }
        const words = await readAloudText(client, settings, markdown, {
          signal,
          allowServerExcerpt,
        });
        if (token !== generation) return;
        if (signal.aborted) {
          finishInterrupted(token, stopReason());
          return;
        }
        if (interruption()) {
          stopManualReadAloud(stopReason());
          return;
        }
        if (!words) {
          detachWatchers();
          useManualReadAloudStore.setState({
            status: "idle",
            activeSessionId: null,
            activeMessageId: null,
            activeEngine: null,
            errorCode: null,
            errorMessage: null,
            lastPlan: plan,
          });
          return;
        }
        const spoken =
          engine !== "elevenlabs" && settings.voice.readAloud.announceSpeaker && speaker
            ? withSpeaker(speaker, words)
            : words;
        await speak(client, settings, spoken, {
          signal,
          canStart: () => token === generation && !signal.aborted && !interruption(),
          onStart: () => {
            if (token !== generation || signal.aborted) return;
            useManualReadAloudStore.setState({ status: "playing" });
          },
        });
        if (token !== generation) return;
        if (signal.aborted) {
          finishInterrupted(token, stopReason());
          return;
        }
        if (interruption()) {
          stopManualReadAloud(stopReason());
          return;
        }
        detachWatchers();
        useManualReadAloudStore.setState({
          status: "idle",
          activeSessionId: null,
          activeMessageId: null,
          activeEngine: null,
          errorCode: null,
          errorMessage: null,
          lastPlan: plan,
        });
      } catch (error) {
        if (token !== generation) return;
        if (isAbortLikeError(error, signal)) {
          finishInterrupted(token, stopReason());
          return;
        }
        generation += 1;
        detachWatchers();
        const failure = classifyFailure(error, engine);
        useManualReadAloudStore.setState({
          status: "failed",
          activeSessionId: sessionId,
          activeMessageId: messageId,
          activeEngine: engine,
          errorCode: failure.code,
          errorMessage: failure.message,
          lastPlan: plan,
        });
      } finally {
        if (activeDone === resolveDone) {
          settleActiveDone();
        }
      }
    },
  });

  await done;
}
