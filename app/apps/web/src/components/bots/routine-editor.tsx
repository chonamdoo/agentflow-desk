import type { RoutineSafeDryRunResult } from "@codeden/contracts";
import { useMemo, useRef, useState } from "react";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { localTimezone, nextRuns } from "@/lib/cron";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import {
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
  readonly precheckStatus: "ok" | "quiet" | "failed" | "paused";
  readonly lastTickResult: string;
  readonly promptMd?: string;
  readonly scheduleMode?: RoutineScheduleMode;
  readonly timezone?: string;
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
  readonly onToggleRoutine?: (routineId: string, paused: boolean) => void;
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
  "America/Los_Angeles",
  "America/New_York",
  "Europe/London",
  "Asia/Tokyo",
] as const;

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
    const val = Math.max(1, Math.trunc(opts.intervalValue || 1));
    return opts.intervalUnit === "minutes"
      ? `*/${Math.min(59, val)} * * * *`
      : `0 */${Math.min(23, val)} * * *`;
  }
  const m = /^(\d{1,2}):(\d{2})$/.exec(opts.timeOfDay.trim());
  const hour = m ? Math.min(23, Math.max(0, Number.parseInt(m[1] ?? "9", 10))) : 9;
  const minute = m ? Math.min(59, Math.max(0, Number.parseInt(m[2] ?? "0", 10))) : 0;
  if (opts.scheduleMode === "daily") return `${minute} ${hour} * * *`;
  if (opts.scheduleMode === "monthly") {
    const dom = Math.min(31, Math.max(1, Math.trunc(opts.dayOfMonth || 1)));
    return `${minute} ${hour} ${dom} * *`;
  }
  const dows = opts.daysOfWeek.map((d) => WEEKDAY_TO_CRON[d]).filter(Boolean);
  return `${minute} ${hour} * * ${dows.length > 0 ? dows.join(",") : "1-5"}`;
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

function dryRunTone(
  state: RoutineSafeDryRunResult["state"],
): "done" | "needs" | "failed" | "refusal" {
  switch (state) {
    case "DONE":
      return "done";
    case "FAILED":
      return "failed";
    case "ESTOPPED":
      return "refusal";
    case "NEEDS_YOU":
      return "needs";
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
  const defaultTz = useMemo(() => localTimezone(), []);
  const [creating, setCreating] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [titleDraft, setTitleDraft] = useState("");
  const [promptDraft, setPromptDraft] = useState("");
  const [scheduleMode, setScheduleMode] = useState<RoutineScheduleMode>("daily");
  const [timezoneDraft, setTimezoneDraft] = useState(defaultTz);
  const [timeDraft, setTimeDraft] = useState("09:00");
  const [daysOfWeek, setDaysOfWeek] = useState<string[]>(["mon", "wed", "fri"]);
  const [dayOfMonth, setDayOfMonth] = useState(1);
  const [intervalUnit, setIntervalUnit] = useState<"minutes" | "hours">("minutes");
  const [intervalValue, setIntervalValue] = useState(15);
  const [customCron, setCustomCron] = useState("0 9 * * 1-5");
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const runOnceOnWakeAvailable = isCapabilityAvailable(
    capabilities,
    "bots.routine_run_once_on_wake",
  );
  const defaultMissedPolicy: "skip" | "run_once_on_wake" = runOnceOnWakeAvailable
    ? "run_once_on_wake"
    : "skip";
  const [missedPolicy, setMissedPolicy] = useState<"skip" | "run_once_on_wake" | "catch_up">(
    defaultMissedPolicy,
  );
  const effectiveMissedPolicy: "skip" | "run_once_on_wake" | "catch_up" =
    !runOnceOnWakeAvailable && editingId === null && missedPolicy === "run_once_on_wake"
      ? "skip"
      : missedPolicy;
  const [overlapPolicy, setOverlapPolicy] = useState<"skip" | "queue" | "run_anyway">("skip");
  const [quietEnabled, setQuietEnabled] = useState(false);
  const [quietStart, setQuietStart] = useState("22:00");
  const [quietEnd, setQuietEnd] = useState("07:00");
  const [workflowId, setWorkflowId] = useState("");
  const [deepDrill, setDeepDrill] = useState(false);
  const [creatorSeq, setCreatorSeq] = useState(0);
  const lastSaidRef = useRef({ title: "", promptMd: "" });
  const [busyKeys, setBusyKeys] = useState<ReadonlySet<string>>(() => new Set());
  const inFlightKeysRef = useRef<Set<string>>(new Set());
  const dryRunSeqRef = useRef<Record<string, number>>({});
  const [dryRunResultById, setDryRunResultById] = useState<Record<string, RoutineSafeDryRunResult>>(
    {},
  );
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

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

  const previewCron = computePreviewCron({
    scheduleMode,
    timeOfDay: timeDraft,
    daysOfWeek,
    dayOfMonth,
    intervalUnit,
    intervalValue,
    customCron,
  });

  const nextPreviewRuns = useMemo(() => {
    if (!previewCron) return [];
    return nextRuns(previewCron, timezoneDraft, 3);
  }, [previewCron, timezoneDraft]);

  const openCreator = () => {
    setEditingId(null);
    setConfirmDeleteId(null);
    setCreating(true);
    setTitleDraft("");
    setPromptDraft("");
    setScheduleMode("daily");
    setTimezoneDraft(defaultTz);
    setTimeDraft("09:00");
    setDaysOfWeek(["mon", "tue", "wed", "thu", "fri"]);
    setDayOfMonth(1);
    setIntervalUnit("minutes");
    setIntervalValue(15);
    setCustomCron("0 9 * * 1-5");
    setMissedPolicy(defaultMissedPolicy);
    setOverlapPolicy("skip");
    setQuietEnabled(false);
    setQuietStart("22:00");
    setQuietEnd("07:00");
    setWorkflowId("");
    setDeepDrill(false);
    setCreatorSeq((seq) => seq + 1);
    lastSaidRef.current = { title: "", promptMd: "" };
    setErrorMsg(null);
  };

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
    setErrorMsg(null);
  };

  const openEditor = (routine: RoutineEditorItem) => {
    setCreating(false);
    setConfirmDeleteId(null);
    setEditingId(routine.routineId);
    setTitleDraft(routine.name);
    setPromptDraft(routine.promptMd ?? "");
    setScheduleMode(routine.scheduleMode ?? (routine.cron ? "custom" : "daily"));
    setTimezoneDraft(routine.timezone ?? defaultTz);
    setTimeDraft(routine.timeOfDay ?? "09:00");
    setDaysOfWeek(
      routine.daysOfWeek && routine.daysOfWeek.length > 0
        ? [...routine.daysOfWeek]
        : ["mon", "wed", "fri"],
    );
    setDayOfMonth(routine.dayOfMonth ?? 1);
    if (routine.intervalHours) {
      setIntervalUnit("hours");
      setIntervalValue(routine.intervalHours);
    } else {
      setIntervalUnit("minutes");
      setIntervalValue(routine.intervalMinutes ?? 15);
    }
    setCustomCron(routine.cron ?? "0 9 * * 1-5");
    setMissedPolicy(routine.missedPolicy || defaultMissedPolicy);
    setOverlapPolicy(routine.overlapPolicy ?? "skip");
    setQuietEnabled(Boolean(routine.quietHours));
    setQuietStart(routine.quietHours?.start ?? "22:00");
    setQuietEnd(routine.quietHours?.end ?? "07:00");
    setWorkflowId(routine.workflowId ?? "");
    setErrorMsg(null);
  };

  const toggleWeekday = (dayKey: string) => {
    setDaysOfWeek((prev) =>
      prev.includes(dayKey) ? prev.filter((d) => d !== dayKey) : [...prev, dayKey],
    );
  };

  const buildPayload = () => ({
    ...(titleDraft.trim() ? { title: titleDraft.trim() } : {}),
    ...(promptDraft.trim() ? { promptMd: promptDraft.trim() } : {}),
    scheduleMode,
    timezone: timezoneDraft,
    ...(scheduleMode === "daily" || scheduleMode === "weekly" || scheduleMode === "monthly"
      ? { timeOfDay: timeDraft.trim() || "09:00" }
      : {}),
    ...(scheduleMode === "weekly" ? { daysOfWeek } : {}),
    ...(scheduleMode === "monthly" ? { dayOfMonth } : {}),
    ...(scheduleMode === "interval"
      ? intervalUnit === "minutes"
        ? { intervalMinutes: intervalValue }
        : { intervalHours: intervalValue }
      : {}),
    ...(scheduleMode === "custom" ? { cron: customCron.trim() } : {}),
    missedPolicy: effectiveMissedPolicy,
    overlapPolicy,
    quietHours: quietEnabled ? { start: quietStart, end: quietEnd, timezone: timezoneDraft } : null,
    workflowId: workflowId.trim() || null,
  });

  const handleCreate = async () => {
    if (!titleDraft.trim()) {
      setErrorMsg("스케줄 이름을 입력해 주세요.");
      return;
    }
    const busyKey = "__create__";
    if (!beginBusyKey(busyKey)) return;
    setErrorMsg(null);
    try {
      await createBotRoutine(botId, {
        ...buildPayload(),
        title: titleDraft.trim(),
        paused: true,
        ...(deepDrill ? { deepDrill } : {}),
      });
      setCreating(false);
      onRoutineSaved?.();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "스케줄 생성에 실패했습니다.");
    } finally {
      endBusyKey(busyKey);
    }
  };

  const handleSave = async (routineId: string) => {
    const busyKey = `save:${routineId}`;
    if (!beginBusyKey(busyKey)) return;
    setErrorMsg(null);
    try {
      await patchBotRoutineMetadata(botId, routineId, buildPayload());
      setEditingId(null);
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
      onRoutineSaved?.();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "스케줄 삭제에 실패했습니다.");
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

  const tzChoices = useMemo(() => {
    const set = new Set<string>([defaultTz, ...COMMON_TIMEZONES]);
    if (timezoneDraft) set.add(timezoneDraft);
    return [...set];
  }, [defaultTz, timezoneDraft]);

  const scheduleFields = (
    <fieldset
      disabled={viewOnly}
      className="mt-1 flex min-w-0 flex-col gap-2 border-t border-[var(--line,var(--border))] pt-2"
    >
      {creating ? (
        <RoutineSayField key={creatorSeq} timezone={timezoneDraft} onFill={fillFromSaid} />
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
                {tz}
              </option>
            ))}
          </select>
        </label>
      </div>

      {scheduleMode === "interval" ? (
        <div className="grid grid-cols-2 gap-2">
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">간격</span>
            <input
              type="number"
              min={1}
              max={intervalUnit === "minutes" ? 59 : 23}
              data-testid="routine-interval-value"
              value={intervalValue}
              onChange={(e) => setIntervalValue(Math.max(1, Number(e.target.value) || 1))}
              className={AF_INPUT_CLASS}
            />
          </label>
          <label className="flex flex-col gap-1">
            <span className="font-semibold text-muted-foreground">단위</span>
            <select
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
                  className={`${selected ? AF_BTN_ACTION : AF_BTN_SECONDARY} px-2 py-0.5 text-[11px]`}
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

      {previewCron ? (
        <div
          data-testid="routine-next-runs-preview"
          className="rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-1.5 text-[11px] text-muted-foreground"
        >
          <div className="font-mono text-[10.5px] text-foreground">Cron: {previewCron}</div>
          <div>
            다음 3회:{" "}
            {nextPreviewRuns.length > 0
              ? nextPreviewRuns
                  .map((d) =>
                    new Intl.DateTimeFormat("ko-KR", {
                      timeZone: timezoneDraft,
                      month: "numeric",
                      day: "numeric",
                      hour: "2-digit",
                      minute: "2-digit",
                      hourCycle: "h23",
                    }).format(d),
                  )
                  .join(" · ")
              : "표현식을 확인해 주세요"}
          </div>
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
            (editingId !== null &&
              (missedPolicy === "run_once_on_wake" ||
                routines.find((r) => r.routineId === editingId)?.missedPolicy ===
                  "run_once_on_wake")) ? (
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
        <label className="inline-flex items-center gap-1.5 text-[11px] text-muted-foreground">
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
              className={`${AF_INPUT_CLASS} w-[68px] text-center font-mono`}
            />
            <span>–</span>
            <input
              type="text"
              value={quietEnd}
              onChange={(e) => setQuietEnd(e.target.value)}
              className={`${AF_INPUT_CLASS} w-[68px] text-center font-mono`}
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
          className={`${AF_INPUT_CLASS} block min-h-[84px] w-full resize-y leading-relaxed`}
        />
      </label>
    </fieldset>
  );
  const renderScheduleForm = (onSubmit: () => void, submitLabel: string, busyKey: string) => (
    <>
      {scheduleFields}
      <div className="mt-2 flex justify-end gap-2">
        <button
          type="button"
          onClick={() => {
            setCreating(false);
            setEditingId(null);
          }}
          className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px]`}
        >
          취소
        </button>
        <button
          type="button"
          data-testid="routine-save-btn"
          disabled={viewOnly || busyKeys.has(busyKey)}
          onClick={onSubmit}
          className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
        >
          {submitLabel}
        </button>
      </div>
    </>
  );

  return (
    <div className="flex flex-col gap-2.5 text-xs">
      <div className="flex items-center justify-between gap-2">
        <span className="text-[11px] font-semibold text-muted-foreground">
          예약 스케줄 ({routines.length})
        </span>
        <button
          type="button"
          data-testid="routine-create-btn"
          disabled={viewOnly}
          onClick={openCreator}
          className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
        >
          + 새 스케줄 만들기
        </button>
      </div>

      {bootHold ? (
        <div
          data-testid="routine-boothold-banner"
          style={toneSurfaceStyle("needs")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--needs,var(--status-waiting))]"
        >
          재개 대기(boot-hold) 상태이므로 스케줄 실행과 안전 테스트가 잠시 잠겨 있습니다.
        </div>
      ) : estopActive ? (
        <div
          data-testid="routine-estop-banner"
          style={toneSurfaceStyle("refusal")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--refusal)]"
        >
          전체 봇 멈춤이 켜져 있어 예약 실행을 새로 켤 수 없습니다.
        </div>
      ) : null}

      {errorMsg ? (
        <div
          role="alert"
          style={toneSurfaceStyle("failed")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}

      {creating ? (
        <div
          data-testid="routine-creator-panel"
          className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
        >
          <div className="mb-1 font-semibold text-foreground">새 스케줄 만들기 (기본 멈춤)</div>
          {renderScheduleForm(() => void handleCreate(), "스케줄 추가", "__create__")}
        </div>
      ) : null}

      {routines.length === 0 && !creating ? (
        <div className="rounded-[12px] border border-dashed border-[var(--line,var(--border))] px-3 py-4 text-center text-xs text-muted-foreground">
          등록된 자동 실행 루틴이 없습니다.
        </div>
      ) : null}

      {routines.map((routine) => {
        const isPaused = routine.precheckStatus === "paused";
        const isEditing = editingId === routine.routineId;
        const dryRun = dryRunResultById[routine.routineId];
        const isDryRunning = busyKeys.has(`dry:${routine.routineId}`);
        const isDeleting = busyKeys.has(`delete:${routine.routineId}`);
        return (
          <div
            key={routine.routineId}
            data-testid={`routine-card-${routine.routineId}`}
            className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="truncate font-semibold text-foreground">{routine.name}</span>
                  <ToneBadge
                    tone={isPaused ? "refusal" : "done"}
                    glyph={isPaused ? "paused" : "done"}
                  >
                    {isPaused ? "멈춤" : "활성"}
                  </ToneBadge>
                </div>
                <p className="mt-0.5 text-[11px] text-muted-foreground">
                  {routine.triggerKind} · {routine.lastTickResult}
                  {routine.cron ? ` · ${routine.cron}` : ""}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  data-testid={`routine-test-run-${routine.routineId}`}
                  disabled={viewOnly || isDryRunning || blockedByGuard}
                  onClick={() => {
                    void handleSafeDryRun(routine.routineId);
                  }}
                  className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
                >
                  {isDryRunning ? "테스트 중..." : "안전 테스트 실행"}
                </button>
                <button
                  type="button"
                  data-testid={`routine-edit-btn-${routine.routineId}`}
                  disabled={viewOnly && !isEditing}
                  onClick={() => (isEditing ? setEditingId(null) : openEditor(routine))}
                  className={`${AF_BTN_SECONDARY} px-2 py-1 text-[11px]`}
                >
                  {isEditing ? "닫기" : "편집"}
                </button>
                {onToggleRoutine ? (
                  <button
                    type="button"
                    data-testid={`routine-toggle-${routine.routineId}`}
                    aria-label={isPaused ? `Enable ${routine.name}` : `Pause ${routine.name}`}
                    disabled={viewOnly || (blockedByGuard && isPaused)}
                    onClick={() => onToggleRoutine(routine.routineId, !isPaused)}
                    className={`${AF_BTN_SECONDARY} px-2 py-1 text-[11px]`}
                  >
                    {isPaused ? "다시 켜기" : "멈춤"}
                  </button>
                ) : null}
                <button
                  type="button"
                  data-testid={`routine-delete-btn-${routine.routineId}`}
                  disabled={viewOnly && confirmDeleteId !== routine.routineId}
                  onClick={() =>
                    setConfirmDeleteId(
                      confirmDeleteId === routine.routineId ? null : routine.routineId,
                    )
                  }
                  className={`${AF_BTN_DANGER} px-2 py-1 text-[11px]`}
                >
                  삭제
                </button>
              </div>
            </div>

            {confirmDeleteId === routine.routineId ? (
              <div className="flex items-center justify-between gap-2 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-2.5 py-2 text-[11px]">
                <span>이 스케줄을 삭제할까요?</span>
                <div className="flex gap-1.5">
                  <button
                    type="button"
                    onClick={() => setConfirmDeleteId(null)}
                    className={`${AF_BTN_SECONDARY} px-2 py-0.5 text-[11px]`}
                  >
                    취소
                  </button>
                  <button
                    type="button"
                    data-testid={`routine-confirm-delete-${routine.routineId}`}
                    disabled={viewOnly || isDeleting}
                    onClick={() => void handleDelete(routine.routineId)}
                    className={`${AF_BTN_DANGER} px-2 py-0.5 text-[11px]`}
                  >
                    삭제 확인
                  </button>
                </div>
              </div>
            ) : null}

            {dryRun ? (
              <div
                data-testid={`routine-dry-run-result-${routine.routineId}`}
                style={toneSurfaceStyle(dryRunTone(dryRun.state))}
                className="rounded-[9px] px-2.5 py-2 text-[11px]"
              >
                <div className="font-semibold text-foreground">
                  {dryRunHeading(dryRun.state)} · 외부 쓰기 {dryRun.externalWritesAttempted}건 ·
                  스케줄 유지(
                  {dryRun.routineRemainedPaused ? "멈춤 유지" : "활성 유지"})
                </div>
                <p className="mt-0.5 text-muted-foreground">{dryRun.summary}</p>
                {dryRun.dryRun.nextRunLabel ? (
                  <div className="mt-1 text-[10.5px] text-muted-foreground">
                    다음 예정: {dryRun.dryRun.nextRunLabel}
                  </div>
                ) : null}
                {dryRun.dryRun.warnings.length > 0 ? (
                  <div
                    className="mt-1 text-[10.5px] text-muted-foreground"
                    title={dryRun.dryRun.warnings.join(", ")}
                  >
                    경고: {dryRun.dryRun.warnings.map(formatDryRunCodeLabel).join(", ")}
                  </div>
                ) : null}
                {dryRun.dryRun.errors.length > 0 ? (
                  <div
                    className="mt-1 text-[10.5px] text-[var(--failed,var(--status-failed))]"
                    title={dryRun.dryRun.errors.join(", ")}
                  >
                    오류: {dryRun.dryRun.errors.map(formatDryRunCodeLabel).join(", ")}
                  </div>
                ) : null}
              </div>
            ) : null}

            {isEditing
              ? renderScheduleForm(
                  () => void handleSave(routine.routineId),
                  "저장",
                  `save:${routine.routineId}`,
                )
              : null}
          </div>
        );
      })}
    </div>
  );
}
