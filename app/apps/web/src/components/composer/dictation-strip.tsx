import { ArrowUp, Square, X } from "lucide-react";
import { useSyncExternalStore } from "react";
import { useI18n } from "@/lib/i18n";
import type { Dictation, LevelStore } from "./use-dictation";

/** An RMS level as 0..1 for the meter: about -55 dBFS (a quiet room) to -10 dBFS (loud speech). */
export function meterLevel(rms: number): number {
  const db = 20 * Math.log10(Math.max(rms, 1e-6));
  return Math.min(1, Math.max(0, (db + 55) / 45));
}

const BARS = Array.from({ length: 170 }, (_, i) => ({
  id: i,
  peak: 20 * Math.abs(Math.sin(i * 0.45) * Math.cos(i * 0.17)),
}));

function LevelMeter({ store, interim }: { store: LevelStore; interim: boolean }) {
  const level = useSyncExternalStore(store.subscribe, store.get);
  return (
    <span
      aria-hidden
      data-testid={level === null ? undefined : "dictation-level"}
      className="mx-2 flex min-w-0 flex-1 items-center gap-[calc(var(--s1_5u)/2)] overflow-hidden text-muted-foreground"
      style={{
        maskImage:
          "linear-gradient(to right, transparent, currentColor 10%, currentColor 90%, transparent)",
        transform: level === null ? undefined : `scaleY(${Math.max(0.15, meterLevel(level))})`,
      }}
    >
      {BARS.map(({ id, peak }) => (
        <span
          key={id}
          className="w-0.5 shrink-0 rounded-full bg-current"
          style={{ height: level === null && !interim ? 3 : 3 + peak }}
        />
      ))}
    </span>
  );
}

const control =
  "inline-flex size-11 shrink-0 items-center justify-center rounded-full border border-border text-foreground hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50";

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
      data-testid="dictation-toolbar"
      className="flex h-[var(--composer-control)] min-w-0 items-center gap-1.5"
    >
      <button
        type="button"
        className={control}
        aria-label={t("composer.voice.cancel")}
        onClick={dictation.cancel}
      >
        <X aria-hidden size={20} />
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
          <LevelMeter store={level} interim={Boolean(draft)} />
          <button
            type="button"
            aria-pressed="true"
            className={control}
            aria-label={t("composer.voice.stop")}
            onClick={() => dictation.stop()}
          >
            <Square aria-hidden size={13} fill="currentColor" />
          </button>
        </>
      )}
      {busy ? (
        <button
          key="stop-work"
          type="button"
          disabled={!stopWork || stopping}
          onClick={stopWork}
          className="h-11 shrink-0 rounded-full border border-border px-3 text-sm hover:bg-muted disabled:opacity-50"
        >
          {t("composer.voice.stopWork")}
        </button>
      ) : (
        listening && (
          <button
            key="send-dictation"
            type="button"
            disabled={!send}
            aria-label={t("composer.voice.send")}
            onClick={send}
            className="inline-flex size-11 shrink-0 items-center justify-center rounded-full bg-primary text-primary-foreground hover:bg-primary/90 disabled:opacity-50"
          >
            <ArrowUp aria-hidden size={20} />
          </button>
        )
      )}
    </div>
  );
}
