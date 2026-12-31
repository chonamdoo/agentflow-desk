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

export type ManualReadAloudFailureCode = ReadAloudErrorCode;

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
let activeController: AbortController | null = null;
let unsubscribeLayout: (() => void) | null = null;
let unsubscribeConnection: (() => void) | null = null;

function detachWatchers(): void {
  unsubscribeLayout?.();
  unsubscribeLayout = null;
  unsubscribeConnection?.();
  unsubscribeConnection = null;
}

function attachWatchers(sessionId: string, initialHost: string): void {
  detachWatchers();
  const initial = useLayoutStore.getState();
  const startedInSideChat = initial.sideChat?.sessionId === sessionId;
  const startedActiveSessionId = initial.activeRightSessionId;
  unsubscribeLayout = useLayoutStore.subscribe((next, prev) => {
    if (startedInSideChat) {
      if (next.sideChat?.sessionId !== sessionId && next.activeRightSessionId !== sessionId) {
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
  unsubscribeConnection = useConnectionStore.subscribe(() => {
    if (connectionHostKey() !== initialHost) {
      stopManualReadAloud("conversation_switch");
    }
  });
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
  reason: "user" | "conversation_switch" | "reset" = "user",
): void {
  generation += 1;
  detachWatchers();
  const controller = activeController;
  activeController = null;
  controller?.abort();
  speechQueue.clear();
  cancelSpeech();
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

export function resetManualReadAloudForTests(): void {
  stopManualReadAloud("reset");
}

export async function playMessageOnce({
  client,
  settings,
  getCurrentSettings,
  sessionId,
  messageId,
  markdown,
  speaker,
}: {
  client: Pick<CodeDenClient, "speechSummary"> & { voice: Pick<CodeDenClient["voice"], "tts"> };
  settings: Settings;
  getCurrentSettings?: () => Settings | undefined;
  sessionId: string;
  messageId: string;
  markdown: string;
  speaker?: string | null;
}): Promise<void> {
  const plan = describeReadAloudPlan(settings, markdown);
  const engine = settings.voice.readAloud.engine;
  const initialConsent = readAloudConsentKey(settings);
  const initialHost = connectionHostKey();
  const consentStillCurrent = () => {
    if (connectionHostKey() !== initialHost) return false;
    const latest = getCurrentSettings?.();
    return latest === undefined || readAloudConsentKey(latest) === initialConsent;
  };

  generation += 1;
  const token = generation;
  detachWatchers();
  activeController?.abort();
  activeController = null;
  speechQueue.clear();
  cancelSpeech();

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

  if (!consentStillCurrent()) {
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

  const controller = new AbortController();
  activeController = controller;
  attachWatchers(sessionId, initialHost);
  useManualReadAloudStore.setState({
    status: "preparing",
    activeSessionId: sessionId,
    activeMessageId: messageId,
    activeEngine: engine,
    errorCode: null,
    errorMessage: null,
    lastPlan: plan,
  });

  try {
    const words = await readAloudText(client, settings, markdown, { signal: controller.signal });
    if (token !== generation || controller.signal.aborted) return;
    if (!consentStillCurrent()) {
      stopManualReadAloud("user");
      return;
    }
    if (!words) {
      detachWatchers();
      if (activeController === controller) activeController = null;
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
      signal: controller.signal,
      onStart: () => {
        if (token !== generation || controller.signal.aborted) return;
        useManualReadAloudStore.setState({ status: "playing" });
      },
    });
    if (token !== generation || controller.signal.aborted) return;
    detachWatchers();
    if (activeController === controller) activeController = null;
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
    if (token !== generation || isAbortLikeError(error, controller.signal)) return;
    generation += 1;
    detachWatchers();
    if (activeController === controller) activeController = null;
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
  }
}
