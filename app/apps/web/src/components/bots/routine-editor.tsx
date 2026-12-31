import type { RoutineSafeDryRunResult } from "@codeden/contracts";
import { QueryClientContext } from "@tanstack/react-query";
import { type ReactNode, useContext, useMemo, useRef, useState } from "react";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { isCapabilityAvailable } from "@/lib/capabilities";
import {
  canonicalizeTimezoneAlias,
  cronError,
  localTimezone,
  nextRuns,
  timezoneOffsetMinutes,
  toIntlTimeZone,
  zoneObservesDst,
} from "@/lib/cron";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import { useOptionalSnapshotData } from "@/lib/queries";
import { scheduleCalendarKey } from "@/lib/schedule-calendar";
import {
  buildLocalPreviewRequest,
  dstTransitionNote,
  isValidLocalIanaTimezone,
  LOCAL_MAX_INTERVAL_HOURS,
  LOCAL_MAX_INTERVAL_MINUTES,
  type LocalPreviewDraftInput,
  parseStrictTimeOfDay,
  type SchedulePreviewBuildResult,
  type SchedulePreviewNotice,
  type SchedulePreviewState,
  schedulePreviewStatusNotice,
  scheduleValidationMessage,
  timezoneRuleOptions,
  useSchedulePreview,
} from "@/lib/schedule-preview";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import {
  type BotRoutineMutationInput,
  createBotRoutine,
  deleteBotRoutine,
  patchBotRoutineMetadata,
  type RoutineScheduleMode,
  runBotRoutineSafeDryRun,
} from "./bot-templates-api";
import { type RoutineSayDraft, RoutineSayField } from "./routine-say-field";

export interface RoutineEditorItem {
  readonly routineId: string;
  readonly name: string;
  readonly triggerKind: string;
  readonly paused: boolean;
  readonly promptMd?: string;
  readonly scheduleMode?: RoutineScheduleMode;
  readonly timezone?: string;
  readonly timezoneRule?: "legacy" | "local";
  readonly timeOfDay?: string;
  readonly daysOfWeek?: readonly string[];
  readonly dayOfMonth?: number;
  readonly intervalMinutes?: number;
  readonly intervalHours?: number;
  readonly missedPolicy?: "skip" | "run_once_on_wake" | "catch_up";
  readonly maxCatchUp?: number;
  readonly overlapPolicy?: "skip" | "queue" | "run_anyway";
  readonly quietHours?: {
    readonly start: string;
    readonly end: string;
    readonly timezone?: string;
  } | null;
  readonly critical?: boolean;
  readonly workflowId?: string | null;
  readonly nextRunAtMs?: number | null;
  readonly cron?: string | null;
}

export interface RoutineEditorProps {
  readonly botId: string;
  readonly routines: readonly RoutineEditorItem[];
  readonly estopActive?: boolean;
  readonly bootHold?: boolean;
  readonly workflowOptions?: ReadonlyArray<{ readonly workflowId: string; readonly name: string }>;
  readonly onToggleRoutine?: (
    routineId: string,
    paused: boolean,
  ) => void | Promise<string | null | undefined>;
  readonly onDryRunComplete?: (result: RoutineSafeDryRunResult) => void;
  readonly onRoutineSaved?: () => void;
}

const WEEKDAY_CHOICES: ReadonlyArray<{ readonly key: string; readonly label: string }> = [
  { key: "mon", label: "월" },
  { key: "tue", label: "화" },
  { key: "wed", label: "수" },
  { key: "thu", label: "목" },
  { key: "fri", label: "금" },
  { key: "sat", label: "토" },
  { key: "sun", label: "일" },
];

const WEEKDAY_TO_CRON: Record<string, string> = {
  sun: "0",
  mon: "1",
  tue: "2",
  wed: "3",
  thu: "4",
  fri: "5",
  sat: "6",
};

const COMMON_TIMEZONES = [
  "Asia/Seoul",
  "UTC",
  "America/New_York",
  "Europe/London",
  "Asia/Kolkata",
  "America/Los_Angeles",
  "Asia/Tokyo",
] as const;

function timezoneDisplayLabel(tz: string, lang: "ko" | "en"): string {
  if (lang === "en") {
    switch (tz) {
      case "Asia/Seoul":
        return "Korea Time (Seoul)";
      case "America/New_York":
        return "US Eastern (New York)";
      case "Europe/London":
        return "UK (London)";
      case "Asia/Kolkata":
        return "India (Kolkata)";
      default:
        return tz;
    }
  }
  switch (tz) {
    case "Asia/Seoul":
      return "한국 시간(서울)";
    case "America/New_York":
      return "미국 동부(뉴욕)";
    case "Europe/London":
      return "영국(런던)";
    case "Asia/Kolkata":
      return "인도(콜카타)";
    default:
      return tz;
  }
}

const UTC_OFFSET_RE = /^UTC([+-])(\d{2}):(\d{2})$/i;
const MAX_INTERVAL_MINUTES = 365 * 24 * 60;
const MAX_INTERVAL_HOURS = 365 * 24;

function isValidTimezone(tz: string): boolean {
  return toIntlTimeZone(tz) !== null;
}

export function normalizeRoutineTimezone(
  raw: string | null | undefined,
  fallback: string = localTimezone(),
): string {
  const trimmed = canonicalizeTimezoneAlias(raw ?? "");
  if (trimmed && isValidTimezone(trimmed)) return trimmed;
  const normFallback = canonicalizeTimezoneAlias(fallback);
  return isValidTimezone(normFallback) ? normFallback : "UTC";
}

function nextIntervalRuns(
  stepMinutes: number,
  timezone: string,
  count: number,
  after: Date = new Date(),
  useFixedAnchor = false,
): Date[] {
  const stepMs = Math.max(1, Math.trunc(stepMinutes)) * 60_000;
  const intlTz = toIntlTimeZone(timezone) ?? "UTC";
  const offsetAnchor = useFixedAnchor ? new Date(0) : after;
  const offsetMs = timezoneOffsetMinutes(intlTz, offsetAnchor) * 60_000;
  const startMs = after.getTime() + 1;
  const shiftedStart = startMs + offsetMs;
  const rem = ((shiftedStart % stepMs) + stepMs) % stepMs;
  const firstShifted = rem === 0 ? shiftedStart : shiftedStart + (stepMs - rem);
  const firstMs = firstShifted - offsetMs;
  return Array.from({ length: count }, (_, idx) => new Date(firstMs + idx * stepMs));
}

function parseCronFixedTime(cron: string | null | undefined): string | null {
  if (!cron) return null;
  const fields = cron.trim().split(/\s+/);
  if (fields.length !== 5) return null;
  const m = Number.parseInt(fields[0] ?? "", 10);
  const h = Number.parseInt(fields[1] ?? "", 10);
  if (!/^\d+$/.test(fields[0] ?? "") || !/^\d+$/.test(fields[1] ?? "")) return null;
  if (h < 0 || h > 23 || m < 0 || m > 59) return null;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
}

export function formatRoutineNextRun(
  timestampMs: number | null | undefined,
  timezone?: string | null,
  lang?: "ko" | "en",
): string | null {
  if (typeof timestampMs !== "number" || !Number.isFinite(timestampMs)) return null;
  const tz = toIntlTimeZone(normalizeRoutineTimezone(timezone)) ?? "UTC";
  const locale = (lang ?? useLocaleStore.getState().language) === "en" ? "en-US" : "ko-KR";
  return new Intl.DateTimeFormat(locale, {
    timeZone: tz,
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).format(new Date(timestampMs));
}

function computePreviewCron(opts: {
  scheduleMode: RoutineScheduleMode;
  timeOfDay: string;
  daysOfWeek: readonly string[];
  dayOfMonth: number;
  intervalUnit: "minutes" | "hours";
  intervalValue: number;
  customCron: string;
}): string | null {
  if (opts.scheduleMode === "off" || opts.scheduleMode === "first_chat") return null;
  if (opts.scheduleMode === "custom") return opts.customCron.trim() || null;
  if (opts.scheduleMode === "interval") {
    const val = Math.trunc(opts.intervalValue);
    const max = opts.intervalUnit === "minutes" ? MAX_INTERVAL_MINUTES : MAX_INTERVAL_HOURS;
    if (!Number.isFinite(val) || val < 1 || val > max) return null;
    if (opts.intervalUnit === "minutes") {
      return val <= 59 ? `*/${val} * * * *` : null;
    }
    return val <= 23 ? `0 */${val} * * *` : null;
  }
  const parsed = parseStrictTimeOfDay(opts.timeOfDay);
  if (!parsed) return null;
  if (opts.scheduleMode === "daily") return `${parsed.minute} ${parsed.hour} * * *`;
  if (opts.scheduleMode === "monthly") {
    const dom = Math.trunc(opts.dayOfMonth);
    if (!Number.isFinite(dom) || dom < 1 || dom > 31) return null;
    return `${parsed.minute} ${parsed.hour} ${dom} * *`;
  }
  const dows = opts.daysOfWeek.map((d) => WEEKDAY_TO_CRON[d]).filter(Boolean);
  if (dows.length === 0) return null;
  return `${parsed.minute} ${parsed.hour} * * ${dows.join(",")}`;
}

function toLocalPreviewInput(opts: {
  scheduleMode: RoutineScheduleMode;
  timezone: string;
  timeOfDay: string;
  daysOfWeek: readonly string[];
  dayOfMonth: number;
  intervalUnit: "minutes" | "hours";
  intervalValue: number;
  customCron: string;
}): LocalPreviewDraftInput {
  switch (opts.scheduleMode) {
    case "off":
      return { scheduleMode: "off" };
    case "first_chat":
      return { scheduleMode: "first_chat" };
    case "daily":
      return { scheduleMode: "daily", timezone: opts.timezone, timeOfDay: opts.timeOfDay };
    case "weekly":
      return {
        scheduleMode: "weekly",
        timezone: opts.timezone,
        timeOfDay: opts.timeOfDay,
        daysOfWeek: opts.daysOfWeek,
      };
    case "monthly":
      return {
        scheduleMode: "monthly",
        timezone: opts.timezone,
        timeOfDay: opts.timeOfDay,
        dayOfMonth: opts.dayOfMonth,
      };
    case "interval":
      return {
        scheduleMode: "interval",
        timezone: opts.timezone,
        intervalUnit: opts.intervalUnit,
        intervalValue: opts.intervalValue,
      };
    case "custom":
      return { scheduleMode: "custom", timezone: opts.timezone, cron: opts.customCron };
  }
}

function renderLocalPreviewText(
  state: SchedulePreviewState,
  timezone: string,
  lang: "ko" | "en",
): SchedulePreviewNotice {
  const ko = lang === "ko";
  if (state.status !== "ready") {
    return schedulePreviewStatusNotice(
      state,
      lang,
      ko ? "다음 3회: 서버에서 계산 중..." : "Next 3 runs: calculating on server...",
    );
  }
  if (state.response.nextRunsMs.length === 0) {
    return {
      text: ko ? "다음 3회: 예정된 실행 시각 없음" : "Next 3 runs: no upcoming runs",
      tone: "muted",
    };
  }
  const formatted = state.response.nextRunsMs
    .map((ms) => formatRoutineNextRun(ms, timezone, lang))
    .filter(Boolean)
    .join(" · ");
  return {
    text: ko ? `다음 3회: ${formatted}` : `Next 3 runs: ${formatted}`,
    tone: "muted",
  };
}

export interface RoutineDraftFormProps {
  readonly mode: "create" | "edit";
  readonly initialRoutine?: RoutineEditorItem | null;
  readonly previewTargetKey?: string;
  readonly workflowOptions?: ReadonlyArray<{ readonly workflowId: string; readonly name: string }>;
  readonly headerSlot?: ReactNode;
  readonly submitLabel: string;
  readonly busy?: boolean;
  readonly externalError?: string | null;
  readonly onCancel: () => void;
  readonly onSubmit: (
    payload: BotRoutineMutationInput & { readonly deepDrill?: boolean },
  ) => void | Promise<void>;
}

export function RoutineDraftForm({
  mode,
  initialRoutine = null,
  previewTargetKey,
  workflowOptions = [],
  headerSlot,
  submitLabel,
  busy = false,
  externalError = null,
  onCancel,
  onSubmit,
}: RoutineDraftFormProps) {
  const defaultTz = useMemo(() => localTimezone(), []);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const lang = useLocaleStore((s) => s.language);
  const writeLocked = viewOnly || disconnected;
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const runOnceOnWakeAvailable = isCapabilityAvailable(
    capabilities,
    "bots.routine_run_once_on_wake",
  );
  const defaultMissedPolicy: "skip" | "run_once_on_wake" = runOnceOnWakeAvailable
    ? "run_once_on_wake"
    : "skip";

  const [baseline] = useState(() => {
    const rawMode = initialRoutine?.scheduleMode as string | undefined;
    const isWeekdays = rawMode === "weekdays";
    const resolvedMode: RoutineScheduleMode = initialRoutine
      ? isWeekdays
        ? "weekly"
        : (initialRoutine.scheduleMode ?? (initialRoutine.cron ? "custom" : "daily"))
      : "daily";
    const resolvedMissed: "skip" | "run_once_on_wake" | "catch_up" =
      mode === "edit"
        ? (initialRoutine?.missedPolicy ?? "skip")
        : initialRoutine?.missedPolicy || defaultMissedPolicy;
    const rawTimezone = initialRoutine?.timezone?.trim() ?? "";
    const baselineTimezone =
      mode === "edit" && rawTimezone !== "" && !isValidTimezone(rawTimezone)
        ? rawTimezone
        : normalizeRoutineTimezone(initialRoutine?.timezone, defaultTz);
    return {
      title: initialRoutine?.name ?? "",
      promptMd: initialRoutine?.promptMd ?? "",
      mode: resolvedMode,
      timezone: baselineTimezone,
      rawTimezone,
      timezoneRule: (initialRoutine?.timezoneRule ?? (mode === "create" ? "local" : "legacy")) as
        | "legacy"
        | "local",
      timeOfDay: initialRoutine?.timeOfDay ?? parseCronFixedTime(initialRoutine?.cron) ?? "09:00",
      daysOfWeek:
        initialRoutine?.daysOfWeek && initialRoutine.daysOfWeek.length > 0
          ? [...initialRoutine.daysOfWeek]
          : ["mon", "tue", "wed", "thu", "fri"],
      dayOfMonth: initialRoutine?.dayOfMonth ?? 1,
      intervalUnit: (initialRoutine?.intervalHours ? "hours" : "minutes") as "minutes" | "hours",
      intervalValue: initialRoutine?.intervalHours ?? initialRoutine?.intervalMinutes ?? 15,
      cron: initialRoutine?.cron ?? "0 9 * * 1-5",
      missedPolicy: resolvedMissed,
      overlapPolicy: (initialRoutine?.overlapPolicy ?? "skip") as "skip" | "queue" | "run_anyway",
      quietEnabled: Boolean(initialRoutine?.quietHours),
      quietStart: initialRoutine?.quietHours?.start ?? "22:00",
      quietEnd: initialRoutine?.quietHours?.end ?? "07:00",
      quietHadExisting: Boolean(initialRoutine?.quietHours),
      quietTimezone: initialRoutine?.quietHours?.timezone,
      workflowId: initialRoutine?.workflowId ?? "",
    };
  });

  const [titleDraft, setTitleDraft] = useState(baseline.title);
  const [promptDraft, setPromptDraft] = useState(baseline.promptMd);
  const [scheduleMode, setScheduleMode] = useState<RoutineScheduleMode>(baseline.mode);
  const [timezoneDraft, setTimezoneDraft] = useState(baseline.timezone);
  const [timezoneRuleDraft, setTimezoneRuleDraft] = useState<"legacy" | "local">(
    baseline.timezoneRule,
  );
  const [timeDraft, setTimeDraft] = useState(baseline.timeOfDay);
  const [daysOfWeek, setDaysOfWeek] = useState<string[]>(baseline.daysOfWeek);
  const [dayOfMonth, setDayOfMonth] = useState(baseline.dayOfMonth);
  const [intervalUnit, setIntervalUnit] = useState<"minutes" | "hours">(baseline.intervalUnit);
  const [intervalValue, setIntervalValue] = useState(baseline.intervalValue);
  const [customCron, setCustomCron] = useState(baseline.cron);
  const [missedPolicy, setMissedPolicy] = useState<"skip" | "run_once_on_wake" | "catch_up">(
    baseline.missedPolicy,
  );
  const effectiveMissedPolicy: "skip" | "run_once_on_wake" | "catch_up" =
    !runOnceOnWakeAvailable && mode === "create" && missedPolicy === "run_once_on_wake"
      ? "skip"
      : missedPolicy;
  const [overlapPolicy, setOverlapPolicy] = useState<"skip" | "queue" | "run_anyway">(
    baseline.overlapPolicy,
  );
  const [quietEnabled, setQuietEnabled] = useState(baseline.quietEnabled);
  const [quietStart, setQuietStart] = useState(baseline.quietStart);
  const [quietEnd, setQuietEnd] = useState(baseline.quietEnd);
  const [workflowId, setWorkflowId] = useState(baseline.workflowId);
  const [deepDrill, setDeepDrill] = useState(false);
  const lastSaidRef = useRef({ title: "", promptMd: "" });
  const [localError, setLocalError] = useState<string | null>(null);
  const intlTimeZone = toIntlTimeZone(timezoneDraft);
  const sameDays =
    daysOfWeek.length === baseline.daysOfWeek.length &&
    daysOfWeek.every((d) => baseline.daysOfWeek.includes(d));
  const scheduleChanged =
    mode === "create" ||
    scheduleMode !== baseline.mode ||
    timezoneDraft !== baseline.timezone ||
    timeDraft.trim() !== baseline.timeOfDay.trim() ||
    !sameDays ||
    dayOfMonth !== baseline.dayOfMonth ||
    intervalUnit !== baseline.intervalUnit ||
    intervalValue !== baseline.intervalValue ||
    customCron.trim() !== baseline.cron.trim();
  const quietChanged =
    mode === "create" ||
    quietEnabled !== baseline.quietEnabled ||
    (quietEnabled && (quietStart !== baseline.quietStart || quietEnd !== baseline.quietEnd));
  const titleChanged = mode === "create" || titleDraft.trim() !== baseline.title.trim();
  const promptChanged =
    mode === "create"
      ? Boolean(promptDraft.trim())
      : promptDraft.trim() !== baseline.promptMd.trim();
  const missedPolicyChanged = mode === "create" || effectiveMissedPolicy !== baseline.missedPolicy;
  const timezoneRuleChanged = mode === "create" || timezoneRuleDraft !== baseline.timezoneRule;
  const overlapPolicyChanged = mode === "create" || overlapPolicy !== baseline.overlapPolicy;
  const workflowChanged =
    mode === "create" || (workflowId.trim() || null) !== (baseline.workflowId.trim() || null);

  const previewCron = computePreviewCron({
    scheduleMode,
    timeOfDay: timeDraft,
    daysOfWeek,
    dayOfMonth,
    intervalUnit,
    intervalValue,
    customCron,
  });

  const timezoneChanged = mode === "create" || timezoneDraft !== baseline.timezone;
  const rawTimezonePreserved =
    mode === "edit" &&
    !timezoneChanged &&
    baseline.rawTimezone !== "" &&
    !isValidTimezone(baseline.rawTimezone);
  const omitTimezone =
    mode === "edit" &&
    !timezoneChanged &&
    !timezoneRuleChanged &&
    (timezoneRuleDraft === "local" || rawTimezonePreserved);
  const needsPreview = scheduleMode !== "off" && scheduleMode !== "first_chat";
  const isLocalPreview = needsPreview && timezoneRuleDraft === "local";
  const needsLocalValidation = isLocalPreview && (scheduleChanged || timezoneRuleChanged);
  const needsLocalTzValidation = isLocalPreview && (timezoneChanged || timezoneRuleChanged);
  const localTzValid = isValidLocalIanaTimezone(timezoneDraft);
  const tzValid = needsLocalTzValidation
    ? localTzValid
    : rawTimezonePreserved
      ? true
      : intlTimeZone !== null;
  const intervalMinutesTotal =
    scheduleMode === "interval"
      ? intervalUnit === "minutes"
        ? Math.trunc(intervalValue)
        : Math.trunc(intervalValue) * 60
      : 0;
  const intervalMax = isLocalPreview
    ? intervalUnit === "minutes"
      ? LOCAL_MAX_INTERVAL_MINUTES
      : LOCAL_MAX_INTERVAL_HOURS
    : intervalUnit === "minutes"
      ? MAX_INTERVAL_MINUTES
      : MAX_INTERVAL_HOURS;
  const intervalValid =
    scheduleMode === "interval" &&
    Number.isInteger(intervalValue) &&
    intervalValue >= 1 &&
    intervalValue <= intervalMax;
  const localPreviewRequest = useMemo<SchedulePreviewBuildResult>(
    () =>
      isLocalPreview
        ? buildLocalPreviewRequest(
            toLocalPreviewInput({
              scheduleMode,
              timezone: timezoneDraft,
              timeOfDay: timeDraft,
              daysOfWeek,
              dayOfMonth,
              intervalUnit,
              intervalValue,
              customCron,
            }),
            lang,
          )
        : { ok: false, message: "" },
    [
      customCron,
      dayOfMonth,
      daysOfWeek,
      intervalUnit,
      intervalValue,
      isLocalPreview,
      lang,
      scheduleMode,
      timeDraft,
      timezoneDraft,
    ],
  );
  const serverPreview = useSchedulePreview({
    enabled: isLocalPreview,
    request: localPreviewRequest,
    targetKey: previewTargetKey ?? `${mode}:${initialRoutine?.routineId ?? "new"}`,
  });
  const legacyPreviewRuns = useMemo(() => {
    if (isLocalPreview || !needsPreview || !intlTimeZone) return [];
    if (scheduleMode === "interval") {
      if (!intervalValid) return [];
      return nextIntervalRuns(intervalMinutesTotal, intlTimeZone, 3, undefined, false);
    }
    if (!previewCron) return [];
    return nextRuns(previewCron, intlTimeZone, 3);
  }, [
    intervalMinutesTotal,
    intervalValid,
    intlTimeZone,
    isLocalPreview,
    needsPreview,
    previewCron,
    scheduleMode,
  ]);

  const tzChoices = useMemo(() => {
    const canonicalDefault = canonicalizeTimezoneAlias(defaultTz);
    const set = new Set<string>([canonicalDefault, ...COMMON_TIMEZONES]);
    if (timezoneDraft) set.add(timezoneDraft);
    return [...set];
  }, [defaultTz, timezoneDraft]);

  const fillFromSaid = (draft: RoutineSayDraft) => {
    const last = lastSaidRef.current;
    lastSaidRef.current = { title: draft.title, promptMd: draft.promptMd };
    setTitleDraft((cur) => (cur.trim() && cur !== last.title ? cur : draft.title));
    setPromptDraft((cur) => (cur.trim() && cur !== last.promptMd ? cur : draft.promptMd));
    setScheduleMode(draft.scheduleMode);
    setDeepDrill(draft.deepDrill);
    if (draft.timeOfDay) setTimeDraft(draft.timeOfDay);
    if (draft.daysOfWeek.length > 0) setDaysOfWeek(draft.daysOfWeek);
    if (draft.dayOfMonth) setDayOfMonth(draft.dayOfMonth);
    if (draft.scheduleMode === "custom") setCustomCron(draft.cron);
    setLocalError(null);
  };

  const toggleWeekday = (dayKey: string) => {
    setDaysOfWeek((prev) =>
      prev.includes(dayKey) ? prev.filter((d) => d !== dayKey) : [...prev, dayKey],
    );
  };

  const validateAndBuild = ():
    | { readonly error: string }
    | {
        readonly payload: BotRoutineMutationInput & {
          readonly deepDrill?: boolean;
        };
      } => {
    const cleanTitle = titleDraft.trim();
    if (!cleanTitle) {
      return { error: "스케줄 이름을 입력해 주세요." as const };
    }
    if (!tzValid) {
      return { error: scheduleValidationMessage("timezone", "ko") };
    }
    if (
      scheduleMode === "interval" &&
      (needsLocalValidation || scheduleChanged) &&
      !intervalValid
    ) {
      return { error: scheduleValidationMessage("interval", "ko", intervalMax) };
    }
    if (scheduleChanged) {
      if (scheduleMode === "daily" || scheduleMode === "weekly" || scheduleMode === "monthly") {
        if (!parseStrictTimeOfDay(timeDraft)) {
          return { error: scheduleValidationMessage("timeOfDay", "ko") };
        }
      }
      if (scheduleMode === "weekly" && daysOfWeek.length === 0) {
        return { error: scheduleValidationMessage("daysOfWeek", "ko") };
      }
      if (scheduleMode === "monthly" && (dayOfMonth < 1 || dayOfMonth > 31)) {
        return { error: scheduleValidationMessage("dayOfMonth", "ko") };
      }
      if (scheduleMode === "custom") {
        const cronCheckTz = rawTimezonePreserved ? "UTC" : intlTimeZone;
        if (
          !customCron.trim() ||
          !cronCheckTz ||
          cronError(customCron.trim(), cronCheckTz) !== null
        ) {
          return { error: "Cron 표현식을 확인해 주세요." as const };
        }
      }
    }
    const quietTz = baseline.quietHadExisting
      ? baseline.quietTimezone
      : !UTC_OFFSET_RE.test(timezoneDraft.trim())
        ? timezoneDraft
        : undefined;
    const payload: BotRoutineMutationInput & {
      readonly deepDrill?: boolean;
    } = {
      ...(titleChanged ? { title: cleanTitle } : {}),
      ...(promptChanged ? { promptMd: promptDraft.trim() } : {}),
      ...(scheduleChanged
        ? {
            scheduleMode,
            ...(omitTimezone ? {} : { timezone: timezoneDraft }),
            ...(scheduleMode === "daily" || scheduleMode === "weekly" || scheduleMode === "monthly"
              ? { timeOfDay: timeDraft.trim() }
              : {}),
            ...(scheduleMode === "weekly" ? { daysOfWeek } : {}),
            ...(scheduleMode === "monthly" ? { dayOfMonth } : {}),
            ...(scheduleMode === "interval"
              ? intervalUnit === "minutes"
                ? { intervalMinutes: intervalValue, intervalHours: 0 }
                : { intervalHours: intervalValue, intervalMinutes: 0 }
              : {}),
            ...(scheduleMode === "custom" ? { cron: customCron.trim() } : {}),
          }
        : {}),
      ...(missedPolicyChanged ? { missedPolicy: effectiveMissedPolicy } : {}),
      ...(timezoneRuleChanged
        ? {
            timezoneRule: timezoneRuleDraft,
            ...(timezoneRuleDraft === "local" && !scheduleChanged
              ? { timezone: timezoneDraft }
              : {}),
          }
        : {}),
      ...(overlapPolicyChanged ? { overlapPolicy } : {}),
      ...(quietChanged
        ? {
            quietHours: quietEnabled
              ? {
                  start: quietStart,
                  end: quietEnd,
                  ...(quietTz ? { timezone: quietTz } : {}),
                }
              : null,
          }
        : {}),
      ...(workflowChanged ? { workflowId: workflowId.trim() || null } : {}),
      ...(mode === "create" && deepDrill ? { deepDrill } : {}),
    };
    return { payload };
  };

  const handleSubmit = () => {
    if (disconnected) {
      setLocalError(offlineActionErrorMessage(lang));
      return;
    }
    const result = validateAndBuild();
    if ("error" in result) {
      setLocalError(result.error);
      return;
    }
    setLocalError(null);
    void onSubmit(result.payload);
  };

  const shownError = localError ?? externalError;
  const localPreviewView = isLocalPreview
    ? renderLocalPreviewText(serverPreview, timezoneDraft, lang)
    : null;

  return (
    <>
      {shownError ? (
        <div
          role="alert"
          style={toneSurfaceStyle()}
          className="mb-2 rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {shownError}
        </div>
      ) : null}
      <fieldset
        disabled={writeLocked || busy}
        className="mt-1 flex min-w-0 flex-col gap-2 border-t border-[var(--line,var(--border))] pt-2"
      >
        {headerSlot}
        {mode === "create" ? (
          <RoutineSayField timezone={timezoneDraft} onFill={fillFromSaid} />
        ) : null}
        <label className="flex flex-col gap-1">
          <span className="font-semibold text-muted-foreground">스케줄 이름</span>
          <input
            type="text"
            data-testid="routine-title-input"
            value={titleDraft}
            onChange={(e) => setTitleDraft(e.target.value)}
            placeholder="예: 매일 오전 PR 요약"
            className={AF_INPUT_CLASS}
          />
        </label>
        <div className="grid grid-cols-2 gap-2">
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">반복 방식</span>
            <select
              data-testid="routine-mode-select"
              value={scheduleMode}
              onChange={(e) => setScheduleMode(e.target.value as RoutineScheduleMode)}
              className={AF_INPUT_CLASS}
            >
              <option value="interval">매 N분/시간</option>
              <option value="daily">매일</option>
              <option value="weekly">매주 요일</option>
              <option value="monthly">매월</option>
              <option value="custom">직접 입력(Cron)</option>
              <option value="first_chat">첫 대화 시</option>
              <option value="off">끔</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">시간대</span>
            <select
              data-testid="routine-timezone-select"
              value={timezoneDraft}
              onChange={(e) => setTimezoneDraft(e.target.value)}
              className={AF_INPUT_CLASS}
            >
              {tzChoices.map((tz) => (
                <option key={tz} value={tz}>
                  {timezoneDisplayLabel(tz, lang)}
                </option>
              ))}
            </select>
          </label>
        </div>

        {mode === "edit" && needsPreview ? (
          <div className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">시간대 계산 규칙</span>
            <Select
              value={timezoneRuleDraft}
              disabled={writeLocked || busy}
              onValueChange={(value) => setTimezoneRuleDraft(value as "legacy" | "local")}
            >
              <SelectTrigger
                data-testid="routine-timezone-rule-select"
                aria-label="시간대 계산 규칙"
                className="h-8 w-full text-[length:var(--t-2xs)]"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {timezoneRuleOptions("ko").map((opt) => (
                  <SelectItem key={opt.value} value={opt.value}>
                    {opt.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <span className="text-[length:var(--t-2xs)] text-muted-foreground">
              바꾸면 실행 기준 시각이 새로 잡혀 놓친 실행은 다시 돌지 않습니다.
            </span>
          </div>
        ) : null}

        {needsPreview &&
        timezoneRuleDraft === "local" &&
        intlTimeZone &&
        zoneObservesDst(intlTimeZone) ? (
          <div
            data-testid="routine-dst-note"
            className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-[length:var(--t-2xs)] text-muted-foreground"
          >
            {dstTransitionNote(lang)}
          </div>
        ) : null}

        {needsPreview && mode === "edit" && timezoneRuleDraft === "legacy" ? (
          <div className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-[length:var(--t-2xs)] text-muted-foreground">
            {lang === "en"
              ? `Legacy rule active (stored timezone: ${baseline.rawTimezone || "unset"}). Actual runs follow the server legacy offset until switched.`
              : `기존 규칙 유지 중(저장 시간대: ${baseline.rawTimezone || "미지정"}). 전환 전까지 실제 실행은 서버 기존 시차를 따릅니다.`}
          </div>
        ) : null}

        {scheduleMode === "interval" ? (
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span className="font-semibold text-muted-foreground">간격</span>
              <input
                type="number"
                min={1}
                max={intervalMax}
                data-testid="routine-interval-value"
                value={intervalValue}
                onChange={(e) => setIntervalValue(Math.max(1, Number(e.target.value) || 1))}
                className={AF_INPUT_CLASS}
              />
            </label>
            <label className="flex flex-col gap-1">
              <span className="font-semibold text-muted-foreground">단위</span>
              <select
                data-testid="routine-interval-unit"
                value={intervalUnit}
                onChange={(e) => setIntervalUnit(e.target.value as "minutes" | "hours")}
                className={AF_INPUT_CLASS}
              >
                <option value="minutes">분마다</option>
                <option value="hours">시간마다</option>
              </select>
            </label>
          </div>
        ) : null}

        {scheduleMode === "daily" || scheduleMode === "weekly" || scheduleMode === "monthly" ? (
          <div className="grid grid-cols-2 gap-2">
            <label className="flex flex-col gap-1">
              <span className="font-semibold text-muted-foreground">시간</span>
              <input
                type="text"
                data-testid="routine-time-input"
                value={timeDraft}
                onChange={(e) => setTimeDraft(e.target.value)}
                placeholder="09:00"
                className={AF_INPUT_CLASS}
              />
            </label>
            {scheduleMode === "monthly" ? (
              <label className="flex flex-col gap-1">
                <span className="font-semibold text-muted-foreground">매월 일자</span>
                <input
                  type="number"
                  min={1}
                  max={31}
                  data-testid="routine-day-of-month-input"
                  value={dayOfMonth}
                  onChange={(e) =>
                    setDayOfMonth(Math.min(31, Math.max(1, Number(e.target.value) || 1)))
                  }
                  className={AF_INPUT_CLASS}
                />
              </label>
            ) : (
              <div />
            )}
          </div>
        ) : null}

        {scheduleMode === "weekly" ? (
          <div className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">실행 요일</span>
            <div className="flex flex-wrap gap-1">
              {WEEKDAY_CHOICES.map((day) => {
                const selected = daysOfWeek.includes(day.key);
                return (
                  <button
                    key={day.key}
                    type="button"
                    data-testid={`routine-weekday-${day.key}`}
                    aria-pressed={selected}
                    onClick={() => toggleWeekday(day.key)}
                    className={`${selected ? AF_BTN_ACTION : AF_BTN_SECONDARY} px-2 py-0.5 text-[length:var(--t-2xs)]`}
                  >
                    {day.label}
                  </button>
                );
              })}
            </div>
          </div>
        ) : null}

        {scheduleMode === "custom" ? (
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">Cron 표현식</span>
            <input
              type="text"
              data-testid="routine-custom-cron-input"
              value={customCron}
              onChange={(e) => setCustomCron(e.target.value)}
              placeholder="*/15 * * * *"
              className={`${AF_INPUT_CLASS} font-mono`}
            />
          </label>
        ) : null}

        {needsPreview ? (
          <div
            data-testid="routine-next-runs-preview"
            role={localPreviewView?.tone === "error" ? "alert" : "status"}
            className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-[length:var(--t-2xs)] text-muted-foreground"
          >
            <div className="font-mono text-[length:var(--t-2xs)] text-foreground">
              {scheduleMode === "interval" && !previewCron && intervalValid
                ? `${intervalValue}${intervalUnit === "minutes" ? "분" : "시간"}마다`
                : `Cron: ${previewCron ?? "-"}`}
            </div>
            {localPreviewView ? (
              <div
                className={
                  localPreviewView.tone === "error"
                    ? "text-[var(--failed,var(--status-failed))]"
                    : localPreviewView.tone === "warn"
                      ? "text-[var(--needs,var(--status-waiting))]"
                      : undefined
                }
              >
                {localPreviewView.text}
              </div>
            ) : (
              <div>
                다음 3회:{" "}
                {legacyPreviewRuns.length > 0
                  ? legacyPreviewRuns
                      .map((d) => formatRoutineNextRun(d.getTime(), timezoneDraft, lang))
                      .filter(Boolean)
                      .join(" · ")
                  : "표현식을 확인해 주세요"}
              </div>
            )}
          </div>
        ) : null}

        <div className="grid grid-cols-2 gap-2">
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">누락 실행 정책</span>
            <select
              data-testid="routine-missed-policy-select"
              value={effectiveMissedPolicy}
              onChange={(e) =>
                setMissedPolicy(e.target.value as "skip" | "run_once_on_wake" | "catch_up")
              }
              className={AF_INPUT_CLASS}
            >
              <option value="skip">건너뛰기</option>
              {runOnceOnWakeAvailable ||
              (mode === "edit" &&
                (missedPolicy === "run_once_on_wake" ||
                  initialRoutine?.missedPolicy === "run_once_on_wake")) ? (
                <option value="run_once_on_wake">깨어날 때 1회</option>
              ) : null}
              <option value="catch_up">누락 실행</option>
            </select>
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">중복 실행 정책</span>
            <select
              value={overlapPolicy}
              onChange={(e) => setOverlapPolicy(e.target.value as "skip" | "queue" | "run_anyway")}
              className={AF_INPUT_CLASS}
            >
              <option value="skip">실행 중이면 건너뛰기</option>
              <option value="queue">대기열에 넣기</option>
              <option value="run_anyway">동시 실행</option>
            </select>
          </label>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <label className="inline-flex items-center gap-1.5 text-[length:var(--t-2xs)] text-muted-foreground">
            <input
              type="checkbox"
              checked={quietEnabled}
              onChange={(e) => setQuietEnabled(e.target.checked)}
            />
            <span>방해 금지 시간</span>
          </label>
          {quietEnabled ? (
            <div className="flex items-center gap-1.5">
              <input
                type="text"
                value={quietStart}
                onChange={(e) => setQuietStart(e.target.value)}
                className={`${AF_INPUT_CLASS} w-17 text-center font-mono`}
              />
              <span>–</span>
              <input
                type="text"
                value={quietEnd}
                onChange={(e) => setQuietEnd(e.target.value)}
                className={`${AF_INPUT_CLASS} w-17 text-center font-mono`}
              />
            </div>
          ) : null}
        </div>

        {workflowOptions.length > 0 ? (
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">연결할 워크플로우 (선택)</span>
            <select
              value={workflowId}
              onChange={(e) => setWorkflowId(e.target.value)}
              className={AF_INPUT_CLASS}
            >
              <option value="">일반 루틴 지침 사용</option>
              {workflowOptions.map((wf) => (
                <option key={wf.workflowId} value={wf.workflowId}>
                  {wf.name}
                </option>
              ))}
            </select>
          </label>
        ) : null}

        <label className="flex flex-col gap-1">
          <span className="font-semibold text-muted-foreground">실행 지침</span>
          <textarea
            rows={3}
            data-testid="routine-prompt-input"
            value={promptDraft}
            onChange={(e) => setPromptDraft(e.target.value)}
            className={`${AF_INPUT_CLASS} block min-h-21 w-full resize-y leading-relaxed`}
          />
        </label>
      </fieldset>
      <div className="mt-2 flex justify-end gap-2">
        <button
          type="button"
          onClick={onCancel}
          className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
        >
          취소
        </button>
        <button
          type="button"
          data-testid="routine-save-btn"
          disabled={writeLocked || busy}
          onClick={handleSubmit}
          className={`${AF_BTN_ACTION} px-2.5 py-1 text-[length:var(--t-2xs)]`}
        >
          {submitLabel}
        </button>
      </div>
    </>
  );
}

const DRY_RUN_CODE_LABELS: Record<string, string> = {
  estop_active: "긴급 정지 활성",
  bot_archived: "보관된 봇",
  routine_paused: "스케줄 일시정지 상태",
  routine_run_active: "진행 중인 실행 있음",
  missing_days_of_week: "실행 요일 미지정(평일 기준)",
  unrecognized_timezone: "인식할 수 없는 시간대",
  manual_schedule_only: "수동 실행 전용 스케줄",
  next_slot_in_quiet_hours: "다음 예정 시각이 방해 금지 시간대",
  invalid_schedule_mode: "잘못된 반복 방식",
  invalid_time_of_day: "잘못된 실행 시각",
  invalid_day_of_month: "잘못된 매월 일자",
  invalid_cron: "잘못된 Cron 표현식",
  missing_cron: "Cron 표현식 누락",
  invalid_interval: "잘못된 반복 간격",
  invalid_days_of_week: "잘못된 실행 요일",
  invalid_missed_policy: "잘못된 누락 실행 정책",
  invalid_overlap_policy: "잘못된 중복 실행 정책",
  invalid_max_catch_up: "잘못된 최대 따라잡기 횟수",
  invalid_quiet_hours: "잘못된 방해 금지 시간",
  invalid_schedule_dates: "잘못된 스케줄 날짜 범위",
  no_upcoming_occurrence: "예정된 실행 시각 없음",
};

function formatDryRunCodeLabel(code: string): string {
  return DRY_RUN_CODE_LABELS[code] ?? "확인 필요 항목";
}

function dryRunHeading(state: RoutineSafeDryRunResult["state"]): string {
  switch (state) {
    case "DONE":
    case "NEEDS_YOU":
      return "안전 테스트 완료";
    case "FAILED":
      return "안전 테스트 실패";
    case "ESTOPPED":
      return "실행 차단됨";
  }
}

export function RoutineEditor({
  botId,
  routines,
  estopActive = false,
  bootHold = false,
  workflowOptions = [],
  onToggleRoutine,
  onDryRunComplete,
  onRoutineSaved,
}: RoutineEditorProps) {
  const queryClient = useContext(QueryClientContext);
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [creatorSeq, setCreatorSeq] = useState(0);
  const [busyKeys, setBusyKeys] = useState<ReadonlySet<string>>(() => new Set());
  const inFlightKeysRef = useRef<Set<string>>(new Set());
  const dryRunSeqRef = useRef<Record<string, number>>({});
  const [dryRunResultById, setDryRunResultById] = useState<Record<string, RoutineSafeDryRunResult>>(
    {},
  );
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const invalidateCalendar = () => {
    if (queryClient) {
      void queryClient.invalidateQueries({ queryKey: scheduleCalendarKey() });
    }
  };

  const beginBusyKey = (key: string): boolean => {
    if (inFlightKeysRef.current.has(key)) return false;
    inFlightKeysRef.current.add(key);
    setBusyKeys((prev) => {
      const next = new Set(prev);
      next.add(key);
      return next;
    });
    return true;
  };

  const endBusyKey = (key: string) => {
    inFlightKeysRef.current.delete(key);
    setBusyKeys((prev) => {
      if (!prev.has(key)) return prev;
      const next = new Set(prev);
      next.delete(key);
      return next;
    });
  };

  const blockedByGuard = estopActive || bootHold;
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const writeLocked = viewOnly || disconnected;

  const openCreator = () => {
    setEditingId(null);
    setConfirmDeleteId(null);
    setCreating(true);
    setCreatorSeq((seq) => seq + 1);
    setErrorMsg(null);
  };

  const openEditor = (routine: RoutineEditorItem) => {
    setCreating(false);
    setConfirmDeleteId(null);
    setEditingId(routine.routineId);
    setErrorMsg(null);
  };

  const handleCreate = async (
    payload: BotRoutineMutationInput & { readonly deepDrill?: boolean },
  ) => {
    const busyKey = "__create__";
    if (!beginBusyKey(busyKey)) return;
    setErrorMsg(null);
    try {
      await createBotRoutine(botId, {
        ...payload,
        title: payload.title ?? "",
        paused: true,
      });
      setCreating(false);
      invalidateCalendar();
      onRoutineSaved?.();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "스케줄 생성에 실패했습니다.");
    } finally {
      endBusyKey(busyKey);
    }
  };

  const handleSave = async (routineId: string, payload: BotRoutineMutationInput) => {
    const busyKey = `save:${routineId}`;
    if (!beginBusyKey(busyKey)) return;
    setErrorMsg(null);
    try {
      await patchBotRoutineMetadata(botId, routineId, payload);
      setEditingId(null);
      invalidateCalendar();
      onRoutineSaved?.();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "루틴 저장에 실패했습니다.");
    } finally {
      endBusyKey(busyKey);
    }
  };

  const handleDelete = async (routineId: string) => {
    const busyKey = `delete:${routineId}`;
    if (!beginBusyKey(busyKey)) return;
    setErrorMsg(null);
    try {
      await deleteBotRoutine(botId, routineId);
      setConfirmDeleteId(null);
      setEditingId(null);
      invalidateCalendar();
      onRoutineSaved?.();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "스케줄 삭제에 실패했습니다.");
    } finally {
      endBusyKey(busyKey);
    }
  };

  const handleToggle = async (routineId: string, nextPaused: boolean) => {
    if (!onToggleRoutine) return;
    const busyKey = `toggle:${routineId}`;
    if (!beginBusyKey(busyKey)) return;
    setErrorMsg(null);
    try {
      const maybeError = await onToggleRoutine(routineId, nextPaused);
      if (typeof maybeError === "string" && maybeError.trim()) {
        setErrorMsg(maybeError);
        return;
      }
      invalidateCalendar();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "스케줄 상태 변경에 실패했습니다.");
    } finally {
      endBusyKey(busyKey);
    }
  };

  const handleSafeDryRun = async (routineId: string) => {
    const busyKey = `dry:${routineId}`;
    if (!beginBusyKey(busyKey)) return;
    const seq = (dryRunSeqRef.current[routineId] ?? 0) + 1;
    dryRunSeqRef.current[routineId] = seq;
    setErrorMsg(null);
    try {
      const result = await runBotRoutineSafeDryRun(botId, routineId);
      if (dryRunSeqRef.current[routineId] !== seq) return;
      setDryRunResultById((prev) => ({ ...prev, [routineId]: result }));
      onDryRunComplete?.(result);
    } catch (err) {
      if (dryRunSeqRef.current[routineId] !== seq) return;
      setDryRunResultById((prev) => {
        if (!(routineId in prev)) return prev;
        const next = { ...prev };
        delete next[routineId];
        return next;
      });
      setErrorMsg(err instanceof Error ? err.message : "안전 테스트 실행에 실패했습니다.");
    } finally {
      endBusyKey(busyKey);
    }
  };

  return (
    <div className="flex flex-col gap-2.5 text-xs">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
          예약 스케줄 ({routines.length})
        </span>
        <button
          type="button"
          data-testid="routine-create-btn"
          disabled={writeLocked}
          onClick={openCreator}
          className={`${AF_BTN_ACTION} px-2.5 py-1 text-[length:var(--t-2xs)]`}
        >
          + 새 스케줄 만들기
        </button>
      </div>

      {disconnected ? (
        <div
          data-testid="routine-offline-banner"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
        >
          {offlineActionErrorMessage()}
        </div>
      ) : null}

      {bootHold ? (
        <div
          data-testid="routine-boothold-banner"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
        >
          재개 대기(boot-hold) 상태이므로 스케줄 실행과 안전 테스트가 잠시 잠겨 있습니다.
        </div>
      ) : estopActive ? (
        <div
          data-testid="routine-estop-banner"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--refusal)]"
        >
          전체 봇 멈춤이 켜져 있어 예약 실행을 새로 켤 수 없습니다.
        </div>
      ) : null}

      {errorMsg && !creating && editingId === null ? (
        <div
          role="alert"
          style={toneSurfaceStyle()}
          className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}

      {creating ? (
        <div
          data-testid="routine-creator-panel"
          className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
        >
          <div className="mb-1 font-semibold text-foreground">새 스케줄 만들기 (기본 멈춤)</div>
          <RoutineDraftForm
            key={`create:${creatorSeq}`}
            mode="create"
            previewTargetKey={`create:${botId}:${creatorSeq}`}
            workflowOptions={workflowOptions}
            submitLabel="스케줄 추가"
            busy={busyKeys.has("__create__")}
            externalError={errorMsg}
            onCancel={() => {
              setCreating(false);
              setErrorMsg(null);
            }}
            onSubmit={handleCreate}
          />
        </div>
      ) : null}

      {routines.length === 0 && !creating ? (
        <div className="rounded-[var(--r-md)] border border-dashed border-[var(--line,var(--border))] px-3 py-4 text-center text-xs text-muted-foreground">
          등록된 자동 실행 루틴이 없습니다.
        </div>
      ) : null}

      {routines.map((routine) => {
        const isPaused = routine.paused;
        const isEditing = editingId === routine.routineId;
        const dryRun = dryRunResultById[routine.routineId];
        const isDryRunning = busyKeys.has(`dry:${routine.routineId}`);
        const isDeleting = busyKeys.has(`delete:${routine.routineId}`);
        const isToggling = busyKeys.has(`toggle:${routine.routineId}`);
        const nextRunLabel = isPaused
          ? null
          : formatRoutineNextRun(routine.nextRunAtMs, routine.timezone);
        return (
          <div
            key={routine.routineId}
            data-testid={`routine-card-${routine.routineId}`}
            className="flex flex-col gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="min-w-40 flex-1">
                <div className="flex items-center gap-2">
                  <span className="truncate font-semibold text-foreground">{routine.name}</span>
                  <ToneBadge
                    tone={isPaused ? "refusal" : "done"}
                    glyph={isPaused ? "paused" : "done"}
                  >
                    {isPaused ? "멈춤" : "활성"}
                  </ToneBadge>
                  {routine.scheduleMode !== "off" && routine.scheduleMode !== "first_chat" ? (
                    <span
                      data-testid={`routine-detail-timezone-rule-${routine.routineId}`}
                      className="text-[length:var(--t-2xs)] text-muted-foreground"
                    >
                      {routine.timezoneRule === "local" ? "지역 시간대" : "기존 규칙"}
                    </span>
                  ) : null}
                </div>
                {routine.cron ? (
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    {routine.cron}
                    {nextRunLabel ? ` · 다음 실행: ${nextRunLabel}` : ""}
                  </p>
                ) : nextRunLabel ? (
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    다음 실행: {nextRunLabel}
                  </p>
                ) : null}
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  data-testid={`routine-test-run-${routine.routineId}`}
                  disabled={writeLocked || isDryRunning || blockedByGuard}
                  onClick={() => {
                    void handleSafeDryRun(routine.routineId);
                  }}
                  className={`${AF_BTN_ACTION} px-2.5 py-1 text-[length:var(--t-2xs)]`}
                >
                  {isDryRunning ? "테스트 중..." : "안전 테스트 실행"}
                </button>
                <button
                  type="button"
                  data-testid={`routine-edit-btn-${routine.routineId}`}
                  disabled={writeLocked && !isEditing}
                  onClick={() => (isEditing ? setEditingId(null) : openEditor(routine))}
                  className={`${AF_BTN_SECONDARY} px-2 py-1 text-[length:var(--t-2xs)]`}
                >
                  {isEditing ? "닫기" : "편집"}
                </button>
                {onToggleRoutine ? (
                  <button
                    type="button"
                    data-testid={`routine-toggle-${routine.routineId}`}
                    aria-label={isPaused ? `Enable ${routine.name}` : `Pause ${routine.name}`}
                    disabled={writeLocked || isToggling || (blockedByGuard && isPaused)}
                    onClick={() => {
                      void handleToggle(routine.routineId, !isPaused);
                    }}
                    className={`${AF_BTN_SECONDARY} px-2 py-1 text-[length:var(--t-2xs)]`}
                  >
                    {isPaused ? "다시 켜기" : "멈춤"}
                  </button>
                ) : null}
                <button
                  type="button"
                  data-testid={`routine-delete-btn-${routine.routineId}`}
                  disabled={writeLocked && confirmDeleteId !== routine.routineId}
                  onClick={() =>
                    setConfirmDeleteId(
                      confirmDeleteId === routine.routineId ? null : routine.routineId,
                    )
                  }
                  className={`${AF_BTN_DANGER} px-2 py-1 text-[length:var(--t-2xs)]`}
                >
                  삭제
                </button>
              </div>
            </div>

            {confirmDeleteId === routine.routineId ? (
              <div className="flex items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-2 text-[length:var(--t-2xs)]">
                <span>이 스케줄을 삭제할까요?</span>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    onClick={() => setConfirmDeleteId(null)}
                    className={`${AF_BTN_SECONDARY} px-2 py-0.5 text-[length:var(--t-2xs)]`}
                  >
                    취소
                  </button>
                  <button
                    type="button"
                    data-testid={`routine-confirm-delete-${routine.routineId}`}
                    disabled={writeLocked || isDeleting}
                    onClick={() => void handleDelete(routine.routineId)}
                    className={`${AF_BTN_ACTION} px-2 py-0.5 text-[length:var(--t-2xs)]`}
                  >
                    삭제 확인
                  </button>
                </div>
              </div>
            ) : null}

            {dryRun ? (
              <div
                data-testid={`routine-dry-run-result-${routine.routineId}`}
                style={toneSurfaceStyle()}
                className="rounded-[var(--r-md)] px-2.5 py-2 text-[length:var(--t-2xs)]"
              >
                <div className="font-semibold text-foreground">
                  {dryRunHeading(dryRun.state)} · 외부 쓰기 {dryRun.externalWritesAttempted}건 ·
                  스케줄 유지(
                  {dryRun.routineRemainedPaused ? "멈춤 유지" : "활성 유지"})
                </div>
                <p className="mt-0.5 text-muted-foreground">{dryRun.summary}</p>
                {dryRun.dryRun.nextRunLabel ? (
                  <div className="mt-1 text-[length:var(--t-2xs)] text-muted-foreground">
                    다음 예정: {dryRun.dryRun.nextRunLabel}
                  </div>
                ) : null}
                {dryRun.dryRun.warnings.length > 0 ? (
                  <div
                    className="mt-1 text-[length:var(--t-2xs)] text-muted-foreground"
                    title={dryRun.dryRun.warnings.join(", ")}
                  >
                    경고: {dryRun.dryRun.warnings.map(formatDryRunCodeLabel).join(", ")}
                  </div>
                ) : null}
                {dryRun.dryRun.errors.length > 0 ? (
                  <div
                    className="mt-1 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
                    title={dryRun.dryRun.errors.join(", ")}
                  >
                    오류: {dryRun.dryRun.errors.map(formatDryRunCodeLabel).join(", ")}
                  </div>
                ) : null}
              </div>
            ) : null}

            {isEditing ? (
              <RoutineDraftForm
                key={`edit:${routine.routineId}`}
                mode="edit"
                previewTargetKey={`edit:${botId}:${routine.routineId}`}
                initialRoutine={routine}
                workflowOptions={workflowOptions}
                submitLabel="저장"
                busy={busyKeys.has(`save:${routine.routineId}`)}
                externalError={errorMsg}
                onCancel={() => {
                  setEditingId(null);
                  setErrorMsg(null);
                }}
                onSubmit={(payload) => handleSave(routine.routineId, payload)}
              />
            ) : null}
          </div>
        );
      })}
    </div>
  );
}
