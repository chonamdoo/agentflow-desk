import type { Settings } from "@codeden/contracts";
import type { CodeDenClient } from "@/lib/api";
import { tts } from "./engines";
import { SpeechQueue } from "./speech-queue";

export type ReadAloudErrorCode =
  | "unsupported"
  | "summary_failed"
  | "synthesis_failed"
  | "playback_failed";

export class ReadAloudError extends Error {
  constructor(
    readonly code: ReadAloudErrorCode,
    message: string,
  ) {
    super(message);
    this.name = "ReadAloudError";
  }
}

export function isAbortLikeError(error: unknown, signal?: AbortSignal): boolean {
  if (signal?.aborted) return true;
  return error instanceof Error && error.name === "AbortError";
}

function createAbortError(): Error {
  const err = new Error("Read-aloud aborted");
  err.name = "AbortError";
  return err;
}

export function raceAbort<T>(promise: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return promise;
  if (signal.aborted) {
    void promise.catch(() => undefined);
    return Promise.reject(createAbortError());
  }
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => {
      signal.removeEventListener("abort", onAbort);
      reject(createAbortError());
    };
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        if (signal.aborted) reject(createAbortError());
        else resolve(value);
      },
      (error) => {
        signal.removeEventListener("abort", onAbort);
        if (signal.aborted) reject(createAbortError());
        else reject(error);
      },
    );
  });
}

let current: HTMLAudioElement | null = null;
let currentUrl: string | null = null;
let activeToken = 0;
let active: { token: number; resolve: () => void; reject: (error: unknown) => void } | null = null;

function stopAudio(): void {
  current?.pause();
  current = null;
  if (currentUrl) URL.revokeObjectURL(currentUrl);
  currentUrl = null;
}

function settleActive(token?: number): void {
  if (!active) return;
  if (token !== undefined && active.token !== token) return;
  const done = active;
  active = null;
  done.resolve();
}

function failActive(token: number, error: unknown): void {
  if (!active || active.token !== token) return;
  const done = active;
  active = null;
  done.reject(error);
}

export function cancelSpeech(): void {
  activeToken += 1;
  stopAudio();
  tts.cancel();
  settleActive();
}

export const speechQueue = new SpeechQueue({
  stopAudio: () => {
    if (active || current) cancelSpeech();
  },
});

export async function speak(
  client: { voice: Pick<CodeDenClient["voice"], "tts"> },
  settings: Settings,
  text: string,
  opts: {
    voice?: string | null;
    signal?: AbortSignal;
    onStart?: () => void;
    canStart?: () => boolean;
  } = {},
): Promise<void> {
  if (opts.signal?.aborted) return;
  const ra = settings.voice.readAloud;
  const voice = opts.voice === undefined ? ra.voice : opts.voice;
  cancelSpeech();
  const token = ++activeToken;
  const onAbort = () => {
    if (activeToken === token) {
      activeToken += 1;
      stopAudio();
      tts.cancel();
      settleActive(token);
    }
  };
  opts.signal?.addEventListener("abort", onAbort, { once: true });

  const done = new Promise<void>((resolve, reject) => {
    active = { token, resolve, reject };
  });
  void done.catch(() => undefined);

  try {
    if (ra.engine !== "elevenlabs") {
      if (opts.canStart && !opts.canStart()) {
        settleActive(token);
        return;
      }
      if (!tts.supported) {
        const err = new ReadAloudError("unsupported", "Browser speech synthesis is unavailable.");
        failActive(token, err);
        return await done;
      }
      opts.onStart?.();
      tts.speak(text, {
        voice,
        onEnd: () => settleActive(token),
        onError: (reason) => {
          const code: ReadAloudErrorCode =
            reason === "unsupported" || reason === "voice-unavailable"
              ? "unsupported"
              : "playback_failed";
          failActive(token, new ReadAloudError(code, reason));
        },
      });
      return await done;
    }

    let audio: Blob;
    try {
      audio = await raceAbort(
        client.voice.tts({ text: text.slice(0, 5_000), voiceId: voice ?? undefined }, opts.signal),
        opts.signal,
      );
    } catch (error) {
      if (isAbortLikeError(error, opts.signal) || activeToken !== token) {
        settleActive(token);
        return;
      }
      const err = new ReadAloudError(
        "synthesis_failed",
        error instanceof Error ? error.message : String(error),
      );
      failActive(token, err);
      return await done;
    }

    if (opts.signal?.aborted || activeToken !== token || (opts.canStart && !opts.canStart())) {
      settleActive(token);
      return;
    }

    const url = URL.createObjectURL(audio);
    const el = new Audio(url);
    current = el;
    currentUrl = url;
    el.onended = () => {
      if (current === el) stopAudio();
      settleActive(token);
    };
    el.onerror = () => {
      if (current === el) stopAudio();
      failActive(token, new ReadAloudError("playback_failed", "Audio playback failed."));
    };
    opts.onStart?.();
    if (opts.signal?.aborted || activeToken !== token || (opts.canStart && !opts.canStart())) {
      if (current === el) stopAudio();
      settleActive(token);
      return;
    }
    try {
      await raceAbort(el.play(), opts.signal);
    } catch (error) {
      if (current === el) stopAudio();
      if (isAbortLikeError(error, opts.signal) || activeToken !== token) {
        el.pause();
        settleActive(token);
        return;
      }
      const err = new ReadAloudError(
        "playback_failed",
        error instanceof Error ? error.message : String(error),
      );
      failActive(token, err);
      return await done;
    }
    if (opts.signal?.aborted || activeToken !== token) {
      el.pause();
      if (current === el) stopAudio();
      settleActive(token);
      return;
    }
    return await done;
  } finally {
    opts.signal?.removeEventListener("abort", onAbort);
  }
}
