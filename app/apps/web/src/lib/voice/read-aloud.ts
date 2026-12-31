import {
  READ_ALOUD_FULL_MAX_CHARS,
  READ_ALOUD_SUMMARY_MAX_CHARS,
  type Session,
  type SessionStatus,
  type Settings,
  type Snapshot,
  speechExcerpt,
} from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import type { CodeDenClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { platform } from "@/lib/platform";
import { snapshotKey } from "@/lib/queries";
import { onLiveEvent } from "@/lib/realtime";
import { type TranscriptState, transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { finalAssistantText } from "@/lib/transcript/timeline";
import { useConnectionStore } from "@/stores/connection";
import { useVoiceStore } from "@/stores/voice";
import { isAbortLikeError, ReadAloudError, raceAbort, speak, speechQueue } from "./speak";
import { speakerName, withSpeaker } from "./speaker";
import type { SpeechQueue } from "./speech-queue";
import { shouldReadAloud, stripForSpeech } from "./speech-text";

export interface ReadAloudPlan {
  plain: string;
  isLong: boolean;
  usesServerExcerpt: boolean;
  usesExternalSynthesis: boolean;
  synthesisPreviewText: string;
  serverExcerptSourceText: string | null;
}

export function describeReadAloudPlan(
  settings: Settings,
  markdown: string,
  opts: { allowServerSpeech?: boolean } = {},
): ReadAloudPlan {
  const plain = stripForSpeech(markdown);
  const isLong = plain.length > READ_ALOUD_SUMMARY_MAX_CHARS;
  const allowServerSpeech = opts.allowServerSpeech ?? true;
  const usesServerExcerpt =
    settings.voice.readAloud.content === "summary" && isLong && allowServerSpeech;
  const usesExternalSynthesis = settings.voice.readAloud.engine === "elevenlabs";
  const synthesisPreviewText =
    settings.voice.readAloud.content === "full"
      ? speechExcerpt(plain, READ_ALOUD_FULL_MAX_CHARS)
      : isLong
        ? speechExcerpt(plain, READ_ALOUD_SUMMARY_MAX_CHARS, 2)
        : plain;
  return {
    plain,
    isLong,
    usesServerExcerpt,
    usesExternalSynthesis,
    synthesisPreviewText,
    serverExcerptSourceText: usesServerExcerpt ? markdown : null,
  };
}

export function readAloudConsentKey(settings: Settings): string {
  const ra = settings.voice.readAloud;
  return JSON.stringify([
    ra.enabled,
    ra.engine,
    ra.content,
    ra.voice,
    ra.announceSpeaker,
    ra.onlyWhenUnfocused,
    ra.quietHours?.start ?? null,
    ra.quietHours?.end ?? null,
  ]);
}

export function connectionHostKey(): string {
  const c = useConnectionStore.getState();
  return JSON.stringify([
    c.disconnected,
    c.hostOriginExpired,
    c.hostInstanceId,
    c.connectionPeriod,
    c.accountScope,
    c.draftScope?.origin ?? null,
    c.draftScope?.hostEnvironmentId ?? null,
  ]);
}

export function turnJustFinished(prev: SessionStatus | undefined, next: SessionStatus): boolean {
  return (prev === "running" || prev === "waiting") && (next === "idle" || next === "completed");
}

export function latestCompletedRootTurn(state: TranscriptState): string | null {
  const turns = Object.values(state.turns)
    .filter((t) => t.threadId === state.rootThreadId)
    .sort((a, b) => (a.startedAt < b.startedAt ? -1 : a.startedAt > b.startedAt ? 1 : 0));
  const last = turns.at(-1);
  return last && last.status === "completed" ? last.id : null;
}

export async function readAloudText(
  client: Pick<CodeDenClient, "speechSummary">,
  settings: Settings,
  markdown: string,
  opts: { signal?: AbortSignal; allowServerExcerpt?: boolean } = {},
): Promise<string> {
  if (opts.signal?.aborted) return "";
  const plain = stripForSpeech(markdown);
  if (settings.voice.readAloud.content === "full") {
    return speechExcerpt(plain, READ_ALOUD_FULL_MAX_CHARS);
  }
  if (plain.length <= READ_ALOUD_SUMMARY_MAX_CHARS) return plain;
  const short = (text: string) => speechExcerpt(text, READ_ALOUD_SUMMARY_MAX_CHARS, 2);
  if (opts.allowServerExcerpt === false) {
    if (settings.voice.readAloud.engine === "elevenlabs") {
      throw new ReadAloudError("summary_failed", "Server speech is unavailable.");
    }
    return short(plain);
  }
  try {
    const summary = (
      await raceAbort(client.speechSummary(markdown, opts.signal), opts.signal)
    ).text.trim();
    if (opts.signal?.aborted) return "";
    if (!summary) throw new ReadAloudError("summary_failed", "Empty speech summary.");
    return short(summary);
  } catch (error) {
    if (isAbortLikeError(error, opts.signal)) return "";
    if (error instanceof ReadAloudError) throw error;
    throw new ReadAloudError(
      "summary_failed",
      error instanceof Error ? error.message : String(error),
    );
  }
}

export function startReadAloud(
  client: CodeDenClient,
  queryClient: QueryClient,
  queue: SpeechQueue = speechQueue,
): () => void {
  const statuses = new Map<string, SessionStatus>();
  const seed = queryClient.getQueryData<Snapshot>(snapshotKey);
  for (const s of seed?.sessions ?? []) statuses.set(s.id, s.status);

  const settings = () => queryClient.getQueryData<Snapshot>(snapshotKey)?.settings;
  const canUseServerSpeech = () =>
    !useConnectionStore.getState().viewOnly &&
    isCapabilityAvailable(
      queryClient.getQueryData<Snapshot>(snapshotKey)?.capabilities,
      "voice.speech",
    );
  const projectName = (projectId: string | null) =>
    projectId
      ? (queryClient.getQueryData<Snapshot>(snapshotKey)?.projects.find((p) => p.id === projectId)
          ?.name ?? null)
      : null;
  const allowed = (sessionId: string, expectedConsent?: string, expectedHost?: string) => {
    const s = settings();
    if (!s) return false;
    if (expectedConsent !== undefined && readAloudConsentKey(s) !== expectedConsent) {
      return false;
    }
    if (expectedHost !== undefined && connectionHostKey() !== expectedHost) {
      return false;
    }
    if (s.voice.readAloud.engine === "elevenlabs" && !canUseServerSpeech()) {
      return false;
    }
    return shouldReadAloud(s, {
      now: new Date(),
      focused: platform.isFocused(),
      sessionMuted: Boolean(useVoiceStore.getState().muted[sessionId]),
    });
  };

  const readFinished = async (session: Session) => {
    const sessionId = session.id;
    const initialSettings = settings();
    if (!initialSettings) return;
    const initialConsent = readAloudConsentKey(initialSettings);
    const initialHost = connectionHostKey();
    if (!allowed(sessionId, initialConsent, initialHost)) return;
    const useServer = canUseServerSpeech();
    const state = transcriptFromSnapshot(
      await client.getSessionSnapshot(sessionId, { turns: 3, countEarlier: false }),
    );
    const turnId = latestCompletedRootTurn(state);
    const text = turnId ? finalAssistantText(state, turnId) : null;
    if (!turnId || !text || queue.has(turnId)) return;
    const requiresServer = describeReadAloudPlan(initialSettings, text, {
      allowServerSpeech: useServer,
    }).usesServerExcerpt;
    const stillAllowed = () =>
      allowed(sessionId, initialConsent, initialHost) && (!requiresServer || canUseServerSpeech());
    if (!stillAllowed()) return;
    queue.enqueue({
      key: turnId,
      allowed: stillAllowed,
      play: async (signal) => {
        const nowBefore = settings();
        if (!nowBefore || !stillAllowed() || signal.aborted) {
          return;
        }
        let words: string;
        try {
          words = await readAloudText(client, nowBefore, text, {
            signal,
            allowServerExcerpt: useServer,
          });
        } catch {
          return;
        }
        const nowAfter = settings();
        if (
          !words ||
          !nowAfter ||
          !stillAllowed() ||
          signal.aborted
        ) {
          return;
        }
        const speaker =
          nowAfter.voice.readAloud.engine !== "elevenlabs" &&
          nowAfter.voice.readAloud.announceSpeaker
            ? speakerName(session, projectName(session.projectId))
            : null;
        const spoken = speaker ? withSpeaker(speaker, words) : words;
        await speak(client, nowAfter, spoken, {
          signal,
          canStart: () => !signal.aborted && stillAllowed(),
        });
      },
    });
  };

  const stopMuted = useVoiceStore.subscribe(() => queue.recheck());
  const stopConnection = useConnectionStore.subscribe(() => queue.recheck());
  const stopSnapshot = queryClient.getQueryCache().subscribe((event) => {
    if (event.query.queryKey[0] === snapshotKey[0]) queue.recheck();
  });
  const stopEvents = onLiveEvent((env) => {
    if (env.type !== "session.created" && env.type !== "session.updated") return;
    const session = env.payload.session;
    const prev = statuses.get(session.id);
    statuses.set(session.id, session.status);
    if (env.type === "session.updated" && turnJustFinished(prev, session.status)) {
      void readFinished(session).catch(() => undefined);
    }
  });
  return () => {
    stopEvents();
    stopSnapshot();
    stopConnection();
    stopMuted();
    queue.clear();
  };
}
