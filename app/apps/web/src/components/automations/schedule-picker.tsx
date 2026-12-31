import type { AutomationTrigger } from "@codeden/contracts";
import { CalendarClock } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  canonicalizeTimezoneAlias,
  describeCron,
  formatAt,
  timezones,
  zoneObservesDst,
} from "@/lib/cron";
import { useI18n } from "@/lib/i18n";
import {
  DAY_NAMES,
  fromCron,
  HOUR_STEPS,
  MINUTE_STEPS,
  SCHEDULE_KINDS,
  type ScheduleChoice,
  type ScheduleKind,
  schedulePreview,
  switchKind,
  toCron,
} from "@/lib/schedule";
import {
  buildLocalPreviewRequest,
  dstTransitionNote,
  type SchedulePreviewBuildResult,
  schedulePreviewStatusNotice,
  timezoneRuleOptions,
  useSchedulePreview,
} from "@/lib/schedule-preview";
import { cn } from "@/lib/utils";
import { Field } from "./form-bits";

type CronTrigger = Extract<AutomationTrigger, { type: "cron" }>;

/** A small labelled select of numbers or names. */
function Pick<T extends string | number>({
  label,
  value,
  options,
  onChange,
  disabled,
  className,
}: {
  label: string;
  value: T;
  options: { value: T; label: string }[];
  onChange: (v: T) => void;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <Select
      value={String(value)}
      disabled={disabled}
      onValueChange={(v) => {
        const found = options.find((o) => String(o.value) === v);
        if (found) onChange(found.value);
      }}
    >
      <SelectTrigger className={cn("h-8 w-auto min-w-24 t-ui", className)} aria-label={label}>
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {options.map((o) => (
          <SelectItem key={String(o.value)} value={String(o.value)}>
            {o.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function TimeInput({
  value,
  onChange,
  disabled,
}: {
  value: string;
  onChange: (v: string) => void;
  disabled?: boolean;
}) {
  const { t } = useI18n();
  return (
    <Input
      type="time"
      aria-label={t("automations.schedule.time")}
      value={value}
      disabled={disabled}
      onChange={(e) => e.target.value && onChange(e.target.value)}
      className="h-8 w-28 t-ui"
    />
  );
}

const ordinal = (n: number) =>
  `${n}${n % 10 === 1 && n !== 11 ? "st" : n % 10 === 2 && n !== 12 ? "nd" : n % 10 === 3 && n !== 13 ? "rd" : "th"}`;

/** The fields of one schedule choice, in a sentence: "every [15] minutes", "on [Monday] at [09:00]". */
function ChoiceFields({
  choice,
  onChange,
  disabled,
}: {
  choice: ScheduleChoice;
  onChange: (c: ScheduleChoice) => void;
  disabled?: boolean;
}) {
  const { lang, t } = useI18n();
  const ko = lang === "ko";
  const word = (en: string, korean: string) => {
    const label = ko ? korean : en;
    return label && <span className="text-xs text-muted-foreground">{label}</span>;
  };
  switch (choice.kind) {
    case "minutes":
      return (
        <>
          {word("every", "")}
          <Pick
            label={t("automations.schedule.minutes")}
            value={choice.every}
            disabled={disabled}
            options={MINUTE_STEPS.map((n) => ({
              value: n,
              label: ko ? `${n}분마다` : `${n} minutes`,
            }))}
            onChange={(every) => onChange({ ...choice, every })}
          />
        </>
      );
    case "hours":
      return (
        <>
          {word("every", "")}
          <Pick
            label={t("automations.schedule.hours")}
            value={choice.every}
            disabled={disabled}
            options={HOUR_STEPS.map((n) => ({
              value: n,
              label: ko ? `${n}시간마다` : n === 1 ? "hour" : `${n} hours`,
            }))}
            onChange={(every) => onChange({ ...choice, every })}
          />
          {word("at minute", choice.every === 1 ? "매시" : "")}
          <Pick
            label={t("automations.schedule.minuteOfHour")}
            value={choice.minute}
            disabled={disabled}
            options={[0, 5, 10, 15, 20, 30, 45].map((n) => ({
              value: n,
              label: ko ? `${n}분` : `:${String(n).padStart(2, "0")}`,
            }))}
            onChange={(minute) => onChange({ ...choice, minute })}
          />
        </>
      );
    case "daily":
    case "weekdays":
      return (
        <>
          {word("at", "")}
          <TimeInput
            value={choice.time}
            disabled={disabled}
            onChange={(time) => onChange({ ...choice, time })}
          />
        </>
      );
    case "weekly":
      return (
        <>
          {word("on", "")}
          <Pick
            label={t("automations.schedule.day")}
            value={choice.day}
            disabled={disabled}
            options={[1, 2, 3, 4, 5, 6, 0].map((d) => ({
              value: d,
              label: DAY_NAMES[lang][d] ?? "",
            }))}
            onChange={(day) => onChange({ ...choice, day })}
          />
          {word("at", "")}
          <TimeInput
            value={choice.time}
            disabled={disabled}
            onChange={(time) => onChange({ ...choice, time })}
          />
        </>
      );
    case "monthly":
      return (
        <>
          {word("on the", "")}
          <Pick
            label={t("automations.schedule.monthDay")}
            value={choice.day}
            disabled={disabled}
            options={Array.from({ length: 28 }, (_, i) => ({
              value: i + 1,
              label: ko ? `${i + 1}일` : ordinal(i + 1),
            }))}
            onChange={(day) => onChange({ ...choice, day })}
          />
          {word("at", "")}
          <TimeInput
            value={choice.time}
            disabled={disabled}
            onChange={(time) => onChange({ ...choice, time })}
          />
        </>
      );
    case "custom":
      return (
        <Input
          aria-label={t("automations.schedule.cron")}
          value={choice.expression}
          disabled={disabled}
          spellCheck={false}
          placeholder="0 9 * * 1-5"
          onChange={(e) => onChange({ kind: "custom", expression: e.target.value })}
          className="h-8 w-56 max-w-full font-mono t-ui"
        />
      );
  }
}

/**
 * The schedule of a cron trigger as human choices (every N minutes or hours, daily, weekdays,
 * weekly, monthly) with "Custom (cron)" last, a timezone, a plain-English summary and the next
 * three runs in that timezone. Stores the cron expression.
 */
export function SchedulePicker({
  trigger,
  onChange,
  disabled,
  projectTimezone,
  projectTimezoneUnset = false,
  showTimezoneRule = false,
  previewTargetKey,
}: {
  trigger: CronTrigger;
  onChange: (t: CronTrigger) => void;
  disabled?: boolean;
  projectTimezone: string;
  projectTimezoneUnset?: boolean;
  showTimezoneRule?: boolean;
  previewTargetKey?: string;
}) {
  const { lang, t } = useI18n();
  const ko = lang === "ko";
  const id = useId();
  // Custom stays custom while editing, even when the cron happens to match a human choice.
  const [custom, setCustom] = useState(() => fromCron(trigger.expression).kind === "custom");
  const choice: ScheduleChoice = custom
    ? { kind: "custom", expression: trigger.expression }
    : fromCron(trigger.expression);
  const set = (next: ScheduleChoice) => {
    setCustom(next.kind === "custom");
    onChange({ ...trigger, expression: next.kind === "custom" ? next.expression : toCron(next) });
  };
  const tz = trigger.timezone || projectTimezone;
  const canonicalTz = canonicalizeTimezoneAlias(tz);
  const isLocal = trigger.timezoneRule === "local";
  const localPreviewRequest = useMemo<SchedulePreviewBuildResult>(
    () =>
      isLocal
        ? buildLocalPreviewRequest(
            { scheduleMode: "custom", timezone: tz, cron: trigger.expression },
            lang,
          )
        : { ok: false, message: "" },
    [isLocal, lang, trigger.expression, tz],
  );
  const serverPreview = useSchedulePreview({
    enabled: isLocal,
    request: localPreviewRequest,
    targetKey: previewTargetKey ?? "automation-schedule",
  });
  const legacyPreview = useMemo(
    () => (isLocal ? null : schedulePreview(trigger.expression, tz, 3, undefined, lang, "legacy")),
    [isLocal, lang, trigger.expression, tz],
  );
  const localSummary = useMemo(
    () => (isLocal ? describeCron(trigger.expression, lang) : ""),
    [isLocal, lang, trigger.expression],
  );
  const localNotice =
    isLocal && serverPreview.status !== "ready"
      ? schedulePreviewStatusNotice(serverPreview, lang)
      : null;
  const localIsError = localNotice?.tone === "error";
  const localIsWarn = localNotice?.tone === "warn";
  const localNextText =
    isLocal && serverPreview.status === "ready"
      ? serverPreview.response.nextRunsMs.length > 0
        ? t("automations.schedule.next", {
            runs: serverPreview.response.nextRunsMs
              .map((ms) => formatAt(new Date(ms), lang, canonicalTz))
              .join("  ·  "),
          })
        : ko
          ? "다음 실행: 예정된 실행 시각 없음"
          : "Next: no upcoming runs"
      : localNotice?.text;
  const previewIsError = isLocal ? localIsError : Boolean(legacyPreview?.error);
  const showDstNote = isLocal && localPreviewRequest.ok && zoneObservesDst(canonicalTz);
  return (
    <div className="space-y-3" data-testid="schedule-picker">
      <div className="flex flex-wrap items-center gap-2">
        <Pick<ScheduleKind>
          label={t("automations.schedule.howOften")}
          value={choice.kind}
          disabled={disabled}
          className="min-w-[min(10rem,100%)]"
          options={SCHEDULE_KINDS.map((kind) => ({
            value: kind,
            label: t(`automations.schedule.kind.${kind}`),
          }))}
          onChange={(kind) => kind !== choice.kind && set(switchKind(kind, choice))}
        />
        <ChoiceFields choice={choice} onChange={set} disabled={disabled} />
      </div>
      <Field
        label={t("automations.schedule.timezone")}
        htmlFor={`${id}-tz`}
        help={t("automations.schedule.timezoneHelp", { tz: projectTimezone })}
        className="max-w-xs"
      >
        <Input
          id={`${id}-tz`}
          list={`${id}-tzs`}
          value={trigger.timezone ?? ""}
          placeholder={projectTimezone}
          disabled={disabled}
          onChange={(e) =>
            onChange({
              ...trigger,
              timezone: canonicalizeTimezoneAlias(e.target.value) || undefined,
            })
          }
          className="h-8 t-ui"
        />
        <datalist id={`${id}-tzs`}>
          {timezones().map((z) => (
            <option key={z} value={z} />
          ))}
        </datalist>
      </Field>
      {showDstNote ? <p className="t-2xs ink3">{dstTransitionNote(lang)}</p> : null}
      {isLocal && !trigger.timezone?.trim() && projectTimezoneUnset ? (
        <p className="t-2xs ink3" data-testid="schedule-timezone-fallback-note">
          {lang === "en"
            ? `No project timezone set. Preview uses browser timezone (${canonicalTz}); saving stores this timezone (unsaved runs follow the server timezone).`
            : `프로젝트 시간대가 없습니다. 미리보기는 브라우저 시간대(${canonicalTz}) 기준이며, 저장 시 이 시간대가 함께 저장됩니다(저장 전 기존 실행은 서버 시간대 기준).`}
        </p>
      ) : null}
      {showTimezoneRule && trigger.timezoneRule !== "local" ? (
        <p className="t-2xs ink3">
          {lang === "en"
            ? "Legacy rule active. Actual runs follow the previous server rule until switched."
            : "기존 규칙 유지 중. 전환 전까지 실제 실행은 이전 서버 규칙을 따릅니다."}
        </p>
      ) : null}
      {showTimezoneRule ? (
        <Field
          label={lang === "en" ? "Timezone rule" : "시간대 계산 규칙"}
          help={
            lang === "en"
              ? "Switching resets the execution cursor without replaying missed runs."
              : "바꾸면 실행 기준 시각이 새로 잡혀 놓친 실행은 다시 돌지 않습니다."
          }
          className="max-w-xs"
        >
          <Pick<"legacy" | "local">
            label={lang === "en" ? "Timezone rule" : "시간대 계산 규칙"}
            value={trigger.timezoneRule ?? "legacy"}
            disabled={disabled}
            className="w-full"
            options={timezoneRuleOptions(lang)}
            onChange={(timezoneRule) => onChange({ ...trigger, timezoneRule })}
          />
        </Field>
      ) : null}
      <div
        className={cn(
          "well flex items-start gap-2.5 px-3 py-2 t-2xs",
          previewIsError &&
            "shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_38%,transparent)]",
        )}
        data-testid="cron-preview"
        role={previewIsError ? "alert" : isLocal ? "status" : undefined}
      >
        <CalendarClock
          className={cn(
            "mt-px size-3.5 shrink-0",
            previewIsError
              ? "text-[var(--failed)]"
              : localIsWarn
                ? "text-[var(--needs,var(--status-waiting))]"
                : "text-[var(--ember)]",
          )}
        />
        {isLocal ? (
          localIsError || localIsWarn ? (
            <span
              className={
                localIsError ? "text-[var(--failed)]" : "text-[var(--needs,var(--status-waiting))]"
              }
            >
              {serverPreview.status === "invalid"
                ? t("automations.schedule.invalid", { error: localNotice?.text ?? "" })
                : localNotice?.text}
            </span>
          ) : (
            <span className="min-w-0">
              <span className="font-medium text-fg" data-testid="schedule-summary">
                {localSummary}
              </span>
              <span className="ink3"> · {canonicalTz}</span>
              {choice.kind === "custom" && (
                <code className="ml-1.5 font-mono ink3">{trigger.expression}</code>
              )}
              <span className="mt-1 block ink3">{localNextText}</span>
            </span>
          )
        ) : legacyPreview?.error ? (
          <span className="text-[var(--failed)]">
            {t("automations.schedule.invalid", { error: legacyPreview.error })}
          </span>
        ) : (
          <span className="min-w-0">
            <span className="font-medium text-fg" data-testid="schedule-summary">
              {legacyPreview?.summary}
            </span>
            <span className="ink3"> · {tz}</span>
            {choice.kind === "custom" && (
              <code className="ml-1.5 font-mono ink3">{trigger.expression}</code>
            )}
            <span className="mt-1 block ink3">
              {t("automations.schedule.next", {
                runs: (legacyPreview?.next ?? []).map((d) => formatAt(d, lang, tz)).join("  ·  "),
              })}
            </span>
          </span>
        )}
      </div>
    </div>
  );
}
