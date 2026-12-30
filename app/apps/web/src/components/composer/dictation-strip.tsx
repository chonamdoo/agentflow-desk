import { useSyncExternalStore } from "react";
import { useI18n } from "@/lib/i18n";
import type { Dictation, LevelStore } from "./use-dictation";

/** An RMS level as 0..1 for the meter: about -55 dBFS (a quiet room) to -10 dBFS (loud speech). */
export function meterLevel(rms: number): number {
  const db = 20 * Math.log10(Math.max(rms, 1e-6));
  return Math.min(1, Math.max(0, (db + 55) / 45));
}

const BARS = Array.from({ length: 170 }, (_, index) => {
  const peak = Math.floor(20 * Math.abs(Math.sin(index * 0.45) * Math.cos(index * 0.17)));
  const animationDelay = `-${(index * 37) % 1000}ms`;
  return (
    <span
      key={animationDelay}
      className="voice-wave-bar"
      style={{ height: 3 + peak, animationDelay }}
    />
  );
});

function LevelMeter({ store }: { store: LevelStore }) {
  const level = useSyncExternalStore(store.subscribe, store.get);
  return (
    <span
      aria-hidden
      data-testid={level === null ? undefined : "dictation-level"}
      className="voice-wave"
      data-activity={level === null ? "pending" : "meter"}
      style={{
        transform: level === null ? undefined : `scaleY(${Math.max(0.15, meterLevel(level))})`,
      }}
    >
      {BARS}
    </span>
  );
}

const control =
  "nara-focus-inset inline-flex size-11 shrink-0 items-center justify-center rounded-full bg-[var(--s2)] text-[var(--fg)] hover:bg-[var(--hov)] disabled:opacity-50";

function keepToolbarVisible(toolbar: HTMLDivElement | null) {
  const shell = toolbar?.closest('[data-e810-shell="true"]');
  if (!toolbar || !shell) return;
  const observer = new ResizeObserver(() => {
    if (shell.getAttribute("data-phone-landscape") === "true") {
      toolbar.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "instant" });
    }
  });
  observer.observe(shell);
  observer.observe(toolbar.parentElement ?? toolbar);
  return () => observer.disconnect();
}

export function DictationToolbar({
  dictation,
  busy,
  stopWork,
  stopping,
  send,
}: {
  dictation: Dictation;
  busy?: boolean;
  stopWork?: () => void;
  stopping?: boolean;
  send?: () => void;
}) {
  const { t } = useI18n();
  const { phase, draft, pending, level } = dictation;
  if (phase === "idle") return null;
  const listening = phase === "listening";
  return (
    <div
      ref={keepToolbarVisible}
      data-testid="dictation-toolbar"
      className="voice-toolbar flex h-[var(--composer-control)] min-w-0 items-center gap-1.5"
    >
      <button
        type="button"
        className={control}
        aria-label={t("composer.voice.cancel")}
        onClick={dictation.cancel}
      >
        <svg
          aria-hidden="true"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.9"
          strokeLinecap="round"
          strokeLinejoin="round"
          className="size-5 shrink-0"
        >
          <path d="M6 6l12 12M6 18 18 6" />
        </svg>
      </button>
      <span
        role="status"
        className={
          listening ? "sr-only" : "min-w-0 flex-1 text-center text-sm text-muted-foreground"
        }
      >
        {!listening || pending ? (
          t("composer.voice.transcribing")
        ) : draft ? (
          <span data-testid="dictation-draft">{draft}</span>
        ) : (
          t("composer.voice.listening")
        )}
      </span>
      {listening && (
        <>
          <LevelMeter store={level} />
          <button
            type="button"
            aria-pressed="true"
            className={control}
            aria-label={t("composer.voice.stop")}
            onClick={() => dictation.stop()}
          >
            <svg
              aria-hidden="true"
              viewBox="0 0 24 24"
              className="voice-stop-icon size-3.5 shrink-0"
            >
              <rect x="3" y="3" width="18" height="18" rx="3" fill="currentColor" />
            </svg>
          </button>
        </>
      )}
      {busy ? (
        <button
          key="stop-work"
          data-voice-task=""
          type="button"
          disabled={!stopWork || stopping}
          onClick={stopWork}
          className="h-11 shrink-0 rounded-full bg-[var(--s2)] px-3 text-sm hover:bg-[var(--s3)] disabled:opacity-50"
        >
          {t("composer.voice.stopWork")}
        </button>
      ) : (
        listening && (
          <button
            key="send-dictation"
            data-voice-send=""
            type="button"
            disabled={!send}
            aria-label={t("composer.voice.send")}
            onClick={send}
            className="inline-flex size-11 shrink-0 items-center justify-center rounded-full bg-primary text-primary-foreground disabled:opacity-50"
          >
            <svg
              aria-hidden="true"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.9"
              strokeLinecap="round"
              strokeLinejoin="round"
              className="size-5 shrink-0"
            >
              <path d="M5 11l7-7 7 7M12 4v16" />
            </svg>
          </button>
        )
      )}
    </div>
  );
}
