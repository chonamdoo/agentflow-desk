import type { ParsedSchedule } from "@codeden/contracts";
import { useRef, useState } from "react";
import { timezoneOffsetMinutes } from "@/lib/cron";
import { useI18n } from "@/lib/i18n";
import { AF_BTN_SECONDARY, AF_INPUT_CLASS } from "./bot-design-tokens";
import { parseScheduleText, type RoutineScheduleMode } from "./bot-templates-api";

const MAX_TEXT_LENGTH = 1_000;
const WEEKDAY_KEYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

export interface RoutineSayDraft {
  readonly title: string;
  readonly promptMd: string;
  readonly scheduleMode: RoutineScheduleMode;
  readonly timeOfDay: string | null;
  readonly daysOfWeek: string[];
  readonly dayOfMonth: number | null;
  readonly cron: string;
  readonly deepDrill: boolean;
}

function toDraft(parsed: ParsedSchedule): RoutineSayDraft {
  return {
    title: parsed.title,
    promptMd: parsed.promptMd,
    scheduleMode: parsed.scheduleMode === "weekdays" ? "weekly" : parsed.scheduleMode,
    timeOfDay: parsed.timeOfDay,
    daysOfWeek: (parsed.daysOfWeek ?? []).flatMap((day) => WEEKDAY_KEYS[day] ?? []),
    dayOfMonth: parsed.dayOfMonth,
    cron: parsed.cron,
    deepDrill: parsed.deepDrill,
  };
}

export function RoutineSayField({
  timezone,
  onFill,
}: {
  timezone: string;
  onFill: (draft: RoutineSayDraft) => void;
}) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [filled, setFilled] = useState<ParsedSchedule | null>(null);
  const [error, setError] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  const fill = async () => {
    const sentence = text.trim();
    if (!sentence || busy) return;
    setBusy(true);
    setError(null);
    try {
      const parsed = await parseScheduleText(sentence, timezoneOffsetMinutes(timezone));
      if (!inputRef.current) return;
      if (!parsed) {
        setError(t("bots.say.failed"));
        return;
      }
      onFill(toDraft(parsed));
      setFilled(parsed);
    } catch (err) {
      if (!inputRef.current) return;
      const refused = err instanceof Error && !(err instanceof TypeError);
      setError(refused ? err.message : t("bots.say.failed"));
    } finally {
      if (inputRef.current) setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-1">
      <label htmlFor="routine-say-input" className="font-semibold text-muted-foreground">
        {t("bots.say.label")}
      </label>
      <div className="flex flex-wrap gap-2">
        <input
          ref={inputRef}
          id="routine-say-input"
          type="text"
          data-testid="routine-say-input"
          aria-describedby="routine-say-help"
          value={text}
          maxLength={MAX_TEXT_LENGTH}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== "Enter" || e.nativeEvent.isComposing) return;
            e.preventDefault();
            void fill();
          }}
          placeholder={t("bots.say.placeholder")}
          className={`${AF_INPUT_CLASS} min-w-0 grow basis-40`}
        />
        <button
          type="button"
          data-testid="routine-say-fill"
          disabled={busy || !text.trim()}
          onClick={() => void fill()}
          className={`${AF_BTN_SECONDARY} shrink-0 px-2.5 py-1 t-2xs`}
        >
          {busy ? t("bots.say.filling") : t("bots.say.fill")}
        </button>
      </div>
      <p id="routine-say-help" className="t-2xs font-normal text-muted-foreground">
        {t("bots.say.help")}
      </p>
      {error ? (
        <p
          role="alert"
          data-testid="routine-say-error"
          className="t-2xs font-normal text-[var(--failed)]"
        >
          {error}
        </p>
      ) : null}
      {filled ? (
        <div
          role="status"
          data-testid="routine-say-filled"
          className="t-2xs font-normal text-foreground"
        >
          {busy || error ? null : <p>{t("bots.say.filled")}</p>}
          {filled.relativeMinutes !== null ? (
            <p className="text-[var(--needs)]">
              {t("bots.say.repeats", { time: filled.timeOfDay ?? "" })}
            </p>
          ) : null}
          {filled.deepDrill ? <p>{t("bots.say.deep")}</p> : null}
        </div>
      ) : null}
    </div>
  );
}
