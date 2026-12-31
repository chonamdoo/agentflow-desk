/**
 * Voice engines (§11.3) sit behind small interfaces so cloud or local engines can be swapped in.
 * The browser implementations are the defaults.
 */

/** One dictation update: the running transcript, split into settled text and text in progress. */
export interface DictationText {
  /** Settled text, in order. It goes into the composer's draft. */
  final: string;
  /**
   * Text still in progress, shown muted after the draft: interim words that may still change,
   * or segments that came back ahead of one still being transcribed.
   */
  draft: string;
}

export interface SpeechToText {
  readonly supported: boolean;
  /**
   * How text arrives while the user speaks: `interim` word by word (revised as it goes), or
   * `segments` phrase by phrase, after each short pause.
   */
  readonly live: "interim" | "segments";
  /** True when the last text can arrive after `stop()` (segments still being transcribed). */
  readonly finishesAfterStop: boolean;
  /**
   * Start listening. `onText` receives the running transcript of this dictation. `onEnd` runs
   * once, after the last text; `onError` may come before it.
   */
  start(opts: {
    language?: string | null;
    onText: (text: DictationText) => void;
    /** The microphone's input level (RMS, 0..1), from engines that can measure it. */
    onLevel?: (level: number) => void;
    /** How many segments are being transcribed. */
    onPending?: (count: number) => void;
    onEnd: (unconfirmed?: string) => void;
    onError: (message: string) => void;
  }): void;
  stop(): void;
  cancel?(): void;
}

export interface TextToSpeech {
  readonly supported: boolean;
  /** `onEnd` runs once when the utterance finishes, fails or is cancelled. */
  speak(
    text: string,
    opts?: {
      voice?: string | null;
      rate?: number;
      onEnd?: () => void;
      onError?: (reason: string) => void;
    },
  ): void;
  cancel(): void;
  voices(): { id: string; label: string; lang: string; localService?: boolean }[];
}

export type BrowserVoiceLocality = "local" | "remote" | "unknown";

interface RecognitionResultList {
  length: number;
  [index: number]: { isFinal: boolean; 0: { transcript: string } };
}
interface Recognition {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: { resultIndex: number; results: RecognitionResultList }) => void) | null;
  onerror: ((e: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort?(): void;
}
type RecognitionCtor = new () => Recognition;

function recognitionCtor(): RecognitionCtor | null {
  if (typeof window === "undefined") return null;
  const w = window as unknown as {
    SpeechRecognition?: RecognitionCtor;
    webkitSpeechRecognition?: RecognitionCtor;
  };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition ?? null;
}

const UNAVAILABLE_KEY = "codeden.voice.browserSttUnavailable";
/**
 * Recognition errors that mean the speech service itself is missing here (some browsers and
 * embedded runtimes ship the API without a service behind it), not a one-off problem.
 */
const SERVICE_ERRORS = new Set(["network", "service-not-allowed"]);

/**
 * Whether browser speech recognition works here, by capability: `unsupported` when the API
 * is missing, `failed` once its service has failed (remembered per browser), else
 * `available`.
 */
export function browserSttAvailability(): "available" | "unsupported" | "failed" {
  if (!recognitionCtor()) return "unsupported";
  try {
    return window.localStorage.getItem(UNAVAILABLE_KEY) === "1" ? "failed" : "available";
  } catch {
    return "available";
  }
}

function storeBrowserSttFailure(failed: boolean): boolean {
  try {
    if (failed) window.localStorage.setItem(UNAVAILABLE_KEY, "1");
    else window.localStorage.removeItem(UNAVAILABLE_KEY);
    return true;
  } catch {
    return false;
  }
}

export function resetBrowserSttAvailability(): boolean {
  return storeBrowserSttFailure(false);
}

export const BROWSER_STT_UNAVAILABLE =
  "Browser speech recognition isn't available here. Choose a cloud engine in Settings > Voice, or set up Local (Whisper) there.";

export function createBrowserStt(): SpeechToText {
  const Ctor = recognitionCtor();
  let rec: Recognition | null = null;
  return {
    get supported() {
      return browserSttAvailability() === "available";
    },
    live: "interim",
    finishesAfterStop: true,
    start({ language, onText, onEnd, onError }) {
      if (!Ctor) {
        onError(BROWSER_STT_UNAVAILABLE);
        onEnd();
        return;
      }
      const current = new Ctor();
      rec = current;
      rec.lang = language ?? navigator.language;
      rec.continuous = true;
      rec.interimResults = true;
      let finalText = "";
      let interim = "";
      rec.onresult = (e) => {
        interim = "";
        for (let i = e.resultIndex; i < e.results.length; i++) {
          const r = e.results[i];
          if (!r) continue;
          if (r.isFinal) finalText += r[0].transcript;
          else interim += r[0].transcript;
        }
        onText({ final: finalText.trim(), draft: interim.trim() });
      };
      rec.onerror = (e) => {
        if (SERVICE_ERRORS.has(e.error)) {
          storeBrowserSttFailure(true);
          onError(BROWSER_STT_UNAVAILABLE);
          return;
        }
        onError(e.error === "not-allowed" ? "Microphone access was blocked." : e.error);
      };
      rec.onend = () => {
        if (rec === current) rec = null;
        if (interim.trim()) onEnd((finalText + interim).trim());
        else onEnd();
      };
      rec.start();
    },
    cancel() {
      const current = rec;
      rec = null;
      if (!current) return;
      current.onresult = null;
      current.onend = null;
      current.onerror = null;
      if (current.abort) current.abort();
      else current.stop();
    },
    stop() {
      rec?.stop();
    },
  };
}

function browserSpeechSynthesis(): SpeechSynthesis | undefined {
  if (typeof window === "undefined") return undefined;
  return window.speechSynthesis;
}

export function browserVoiceLocality(voiceId?: string | null): BrowserVoiceLocality {
  const synth = browserSpeechSynthesis();
  if (!synth) return "unknown";
  const list = synth.getVoices();
  if (list.length === 0) return "unknown";
  const target = voiceId
    ? list.find((v) => v.voiceURI === voiceId)
    : (list.find((v) => v.default) ?? list[0]);
  if (!target) return "unknown";
  if (target.localService === true) return "local";
  if (target.localService === false) return "remote";
  return "unknown";
}

export function createBrowserTts(): TextToSpeech {
  return {
    get supported() {
      return Boolean(browserSpeechSynthesis()) && typeof SpeechSynthesisUtterance === "function";
    },
    speak(text, opts) {
      const synth = browserSpeechSynthesis();
      if (!text) {
        opts?.onEnd?.();
        return;
      }
      if (!synth || typeof SpeechSynthesisUtterance !== "function") {
        if (opts?.onError) opts.onError("unsupported");
        else opts?.onEnd?.();
        return;
      }
      synth.cancel();
      const u = new SpeechSynthesisUtterance(text);
      let ended = false;
      u.onend = () => {
        if (ended) return;
        ended = true;
        opts?.onEnd?.();
      };
      u.onerror = (event) => {
        if (ended) return;
        ended = true;
        const reason = event?.error ?? "failed";
        if (reason === "canceled" || reason === "interrupted" || !opts?.onError) {
          opts?.onEnd?.();
          return;
        }
        opts.onError(reason);
      };
      const voice = synth.getVoices().find((v) => v.voiceURI === opts?.voice);
      if (voice) u.voice = voice;
      u.rate = opts?.rate ?? 1.05;
      synth.speak(u);
    },
    cancel() {
      browserSpeechSynthesis()?.cancel();
    },
    voices() {
      return (browserSpeechSynthesis()?.getVoices() ?? []).map((v) => ({
        id: v.voiceURI,
        label: v.name,
        lang: v.lang,
        localService: typeof v.localService === "boolean" ? v.localService : undefined,
      }));
    },
  };
}

export const stt: SpeechToText = createBrowserStt();
export const tts: TextToSpeech = createBrowserTts();
