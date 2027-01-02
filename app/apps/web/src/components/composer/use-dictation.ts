import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { useSettings } from "@/components/settings/settings-ui";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { isTyping, leavesTypingAlone, matchesCombo, shortcut, shortcutKey } from "@/lib/shortcuts";
import { createCloudStt } from "@/lib/voice/cloud-stt";
import { createBrowserStt, type SpeechToText } from "@/lib/voice/engines";
import { separator } from "@/lib/voice/segment-queue";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";

/** `listening` while the microphone is on; `finishing` while the last text is still coming. */
export type DictationPhase = "idle" | "listening" | "finishing";

/** The microphone level (RMS, 0..1), kept outside React state so only the meter re-renders. */
export interface LevelStore {
  /** `null` when the engine doesn't report a level. */
  get(): number | null;
  set(level: number | null): void;
  subscribe(listener: () => void): () => void;
}

function createLevelStore(): LevelStore {
  let value: number | null = null;
  const listeners = new Set<() => void>();
  return {
    get: () => value,
    set(level) {
      if (level === value) return;
      value = level;
      for (const listener of listeners) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

type DictationRun = {
  draftKey: string;
  text: string;
  original: string;
  failed: boolean;
  ready?: (text: string) => void;
  end(unconfirmed?: string): void;
};

const reviewedTargets = new WeakMap<ReturnType<typeof useClient>, string>();

export interface Dictation {
  confirmation: {
    hold: boolean;
    accept(): void;
    dismiss(): void;
  } | null;
  engine: SpeechToText;
  phase: DictationPhase;
  draft: string;
  /** Segments still being transcribed. */
  pending: number;
  level: LevelStore;
  /** The dictate shortcut and the push-to-talk shortcut (if set). */
  combo: string;
  pushToTalk: string | null;
  start(): void;
  stop(ready?: (text: string) => void): void;
  cancel(): void;
  toggle(): void;
}

/**
 * The dictation engine from Settings: the browser's, or a server engine (cloud or local
 * Whisper) through `/api/stt`.
 */
function useDictationEngine(override?: SpeechToText): SpeechToText {
  const client = useClient();
  const { settings } = useSettings();
  const choice = settings.voice.dictation.engine;
  return useMemo(() => {
    if (override) return override;
    if (choice === "browser") return createBrowserStt();
    return createCloudStt(client, choice);
  }, [override, choice, client]);
}

/**
 * Dictation into the composer (§11.3): starts and stops the engine (button, toggle shortcut or
 * push-to-talk), writes settled text after whatever was typed before dictating, and tracks
 * what the composer shows while it runs: the text in progress, segments being transcribed and
 * the microphone level. What it shows comes from the engine's capabilities, never its id.
 */
export function useDictation({
  baseText,
  draftKey,
  epoch,
  enabled,
  allowStart = true,
  onText,
  language,
  engine: override,
}: {
  baseText: string;
  draftKey: string;
  epoch: number;
  enabled: boolean;
  allowStart?: boolean;
  onText: (text: string, previous: string) => boolean;
  language?: string | null;
  engine?: SpeechToText;
}): Dictation {
  const engine = useDictationEngine(override);
  const client = useClient();
  const { settings } = useSettings();
  const pushToTalk = settings.voice.dictation.pushToTalkShortcut ?? null;
  const combo = shortcut("dictate").combo;
  const target = settings.voice.dictation;
  const consentKey = JSON.stringify([
    epoch,
    target.engine,
    target.engine === "local" ? target.local.model : null,
    language ?? target.language,
  ]);
  const [request, setRequest] = useState<{
    key: string;
    draftKey: string;
    client: typeof client;
    hold: boolean;
  } | null>(null);
  const canStart = enabled && allowStart && engine.supported && !!draftKey;
  if (
    request &&
    (!canStart ||
      request.key !== consentKey ||
      request.client !== client ||
      request.draftKey !== draftKey ||
      epoch !== getComposerDraftAuthEpoch())
  ) {
    setRequest(null);
  }
  const [phase, setPhase] = useState<DictationPhase>("idle");
  const [draft, setDraft] = useState("");
  const [pending, setPending] = useState(0);
  const { t } = useI18n();
  const active = useRef<DictationRun | null>(null);
  const [level] = useState(createLevelStore);
  const phaseRef = useRef<DictationPhase>("idle");
  /** Whether the push-to-talk shortcut started this dictation (so releasing it stops it). */
  const held = useRef(false);
  const move = (next: DictationPhase) => {
    phaseRef.current = next;
    setPhase(next);
  };

  const reset = () => {
    active.current = null;
    held.current = false;
    move("idle");
    setDraft("");
    setPending(0);
    level.set(null);
  };

  const release = (source: SpeechToText) => {
    try {
      if (source.cancel) source.cancel();
      else source.stop();
    } catch (error) {
      toast.error(t("composer.voice.error"), { description: String(error) });
    }
  };

  const start = (hold = false) => {
    if (!canStart || epoch !== getComposerDraftAuthEpoch() || active.current) return;
    if (reviewedTargets.get(client) !== consentKey) {
      if (!request) setRequest({ key: consentKey, draftKey, client, hold });
      return;
    }
    if (hold) held.current = true;
    const update = (final: string) => {
      if (!final.trim() || epoch !== getComposerDraftAuthEpoch()) return;
      const text =
        baseText + (!baseText || /\s$/.test(baseText) ? "" : separator(baseText, final)) + final;
      if (onText(text, run.text)) run.text = text;
      else run.failed = true;
    };
    const run: DictationRun = {
      draftKey,
      original: baseText,
      text: baseText,
      failed: false,
      end(unconfirmed) {
        if (active.current !== run) return;
        if (unconfirmed) update(unconfirmed);
        reset();
        if (!unconfirmed && !run.failed && run.text !== run.original) run.ready?.(run.text);
      },
    };
    active.current = run;
    move("listening");
    const fail = (message: string) => {
      if (active.current !== run) return;
      run.failed = true;
      toast.error(t("composer.voice.error"), { description: message });
      if (engine.finishesAfterStop) move("finishing");
      else run.end();
    };
    try {
      engine.start({
        language,
        onText: ({ final, draft }) => {
          if (active.current !== run) return;
          setDraft(draft);
          update(final);
        },
        onLevel: (value) => {
          if (active.current === run) level.set(value);
        },
        onPending: (count) => {
          if (active.current === run) setPending(count);
        },
        onEnd: run.end,
        onError: fail,
      });
    } catch (error) {
      fail(String(error));
      run.end();
    }
  };

  const stop = (ready?: (text: string) => void) => {
    const run = active.current;
    if (!run || phaseRef.current !== "listening") return;
    run.ready = ready;
    move("finishing");
    try {
      engine.stop();
      if (!engine.finishesAfterStop) run.end();
    } catch (error) {
      run.failed = true;
      run.end();
      toast.error(t("composer.voice.error"), { description: String(error) });
    }
  };

  const cancel = () => {
    const run = active.current;
    if (!run) return;
    reset();
    if (run.original !== run.text) onText(run.original, run.text);
    release(engine);
  };
  const toggle = () => (phaseRef.current === "listening" ? stop() : start());

  const handlers = useRef({ toggle, start, stop, cancel, reset, release });
  handlers.current = { toggle, start, stop, cancel, reset, release };
  useEffect(() => {
    // A push-to-talk key without Ctrl/⌘ or Alt (saved before the recorder required one) would
    // swallow that key in the composer and every other text field; there it types instead.
    const typingWins = (e: KeyboardEvent) =>
      pushToTalk !== null && !leavesTypingAlone(pushToTalk) && isTyping(e.target);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      if (e.key === "Escape" && active.current && !e.isComposing && e.keyCode !== 229) {
        e.preventDefault();
        handlers.current.cancel();
        return;
      }
      if (!enabled || !allowStart || !engine.supported) return;
      if (pushToTalk && matchesCombo(e, pushToTalk) && !typingWins(e)) {
        e.preventDefault();
        if (!e.repeat && phaseRef.current === "idle") {
          handlers.current.start(true);
        }
        return;
      }
      if (matchesCombo(e, combo)) {
        e.preventDefault();
        if (!e.repeat) handlers.current.toggle();
      }
    };
    const onKeyUp = (e: KeyboardEvent) => {
      // Releasing the shortcut's main key ends the dictation it started; one started with the
      // button or the dictate shortcut keeps going while that key is typed.
      if (!pushToTalk || !held.current) return;
      const key = pushToTalk.split("+").at(-1)?.toLowerCase();
      if (
        key &&
        (shortcutKey(e) === key || e.key.toLowerCase() === key || e.code.toLowerCase() === key)
      )
        handlers.current.stop();
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
    };
  }, [combo, pushToTalk, engine.supported, enabled, allowStart]);

  useLayoutEffect(() => {
    if (!enabled || epoch !== getComposerDraftAuthEpoch()) return;
    return () => {
      if (!active.current) return;
      handlers.current.reset();
      handlers.current.release(engine);
    };
  }, [engine, epoch, enabled]);

  useLayoutEffect(() => {
    const run = active.current;
    if (!run || run.draftKey === draftKey) return;
    handlers.current.reset();
    handlers.current.release(engine);
  }, [draftKey, engine]);

  return {
    confirmation: request
      ? {
          hold: request.hold,
          accept: () => {
            setRequest(null);
            if (!canStart || epoch !== getComposerDraftAuthEpoch() || active.current) return;
            reviewedTargets.set(client, consentKey);
            if (!request.hold) start();
          },
          dismiss: () => setRequest(null),
        }
      : null,
    engine,
    phase,
    draft,
    pending,
    cancel,
    level,
    combo,
    pushToTalk,
    start,
    stop,
    toggle,
  };
}
