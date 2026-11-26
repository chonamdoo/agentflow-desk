import type { RoutineSafeDryRunResult } from "@codeden/contracts";
import { useState } from "react";
import {
  AF_BTN_ACTION,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  ToneBadge,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import { patchBotRoutineMetadata, runBotRoutineSafeDryRun } from "./bot-templates-api";

export interface RoutineEditorItem {
  readonly routineId: string;
  readonly name: string;
  readonly triggerKind: string;
  readonly precheckStatus: "ok" | "quiet" | "failed" | "paused";
  readonly lastTickResult: string;
  readonly promptMd?: string;
  readonly scheduleMode?: "daily" | "weekly" | "interval" | "off" | "first_chat";
  readonly timeOfDay?: string;
  readonly daysOfWeek?: readonly string[];
  readonly cron?: string | null;
}

export interface RoutineEditorProps {
  readonly botId: string;
  readonly routines: readonly RoutineEditorItem[];
  readonly estopActive?: boolean;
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

export function RoutineEditor({
  botId,
  routines,
  estopActive = false,
  onToggleRoutine,
  onDryRunComplete,
  onRoutineSaved,
}: RoutineEditorProps) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [titleDraft, setTitleDraft] = useState("");
  const [promptDraft, setPromptDraft] = useState("");
  const [scheduleMode, setScheduleMode] = useState<
    "daily" | "weekly" | "interval" | "off" | "first_chat"
  >("daily");
  const [timeDraft, setTimeDraft] = useState("09:00");
  const [daysOfWeek, setDaysOfWeek] = useState<string[]>(["mon", "wed", "fri"]);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [dryRunResultById, setDryRunResultById] = useState<Record<string, RoutineSafeDryRunResult>>(
    {},
  );
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const openEditor = (routine: RoutineEditorItem) => {
    setEditingId(routine.routineId);
    setTitleDraft(routine.name);
    setPromptDraft(routine.promptMd ?? "");
    setScheduleMode(routine.scheduleMode ?? "daily");
    setTimeDraft(routine.timeOfDay ?? "09:00");
    setDaysOfWeek(
      routine.daysOfWeek && routine.daysOfWeek.length > 0
        ? [...routine.daysOfWeek]
        : ["mon", "wed", "fri"],
    );
    setErrorMsg(null);
  };

  const toggleWeekday = (dayKey: string) => {
    setDaysOfWeek((prev) =>
      prev.includes(dayKey) ? prev.filter((d) => d !== dayKey) : [...prev, dayKey],
    );
  };

  const handleSave = async (routineId: string) => {
    setBusyId(routineId);
    setErrorMsg(null);
    try {
      await patchBotRoutineMetadata(botId, routineId, {
        ...(titleDraft.trim() ? { title: titleDraft.trim() } : {}),
        ...(promptDraft.trim() ? { promptMd: promptDraft.trim() } : {}),
        scheduleMode,
        ...(timeDraft.trim() ? { timeOfDay: timeDraft.trim() } : {}),
        ...(scheduleMode === "weekly" ? { daysOfWeek } : {}),
      });
      setEditingId(null);
      onRoutineSaved?.();
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "루틴 저장에 실패했습니다.");
    } finally {
      setBusyId(null);
    }
  };

  const handleSafeDryRun = async (routineId: string) => {
    setBusyId(routineId);
    setErrorMsg(null);
    try {
      const result = await runBotRoutineSafeDryRun(botId, routineId);
      setDryRunResultById((prev) => ({ ...prev, [routineId]: result }));
      onDryRunComplete?.(result);
    } catch (err) {
      setErrorMsg(err instanceof Error ? err.message : "안전 테스트 실행에 실패했습니다.");
    } finally {
      setBusyId(null);
    }
  };

  if (routines.length === 0) {
    return (
      <div className="rounded-[12px] border border-dashed border-[var(--line,var(--border))] px-3 py-4 text-center text-xs text-muted-foreground">
        등록된 자동 실행 루틴이 없습니다.
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-2.5 text-xs">
      {errorMsg ? (
        <div
          role="alert"
          style={toneSurfaceStyle("failed")}
          className="rounded-[10px] px-3 py-2 text-[11px] text-[var(--failed,var(--status-failed))]"
        >
          {errorMsg}
        </div>
      ) : null}

      {routines.map((routine) => {
        const isPaused = routine.precheckStatus === "paused";
        const isEditing = editingId === routine.routineId;
        const dryRun = dryRunResultById[routine.routineId];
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
                  <ToneBadge tone={isPaused ? "idle" : "done"} glyph={isPaused ? "paused" : "done"}>
                    {isPaused ? "일시 정지" : "활성"}
                  </ToneBadge>
                </div>
                <p className="mt-0.5 text-[11px] text-muted-foreground">
                  {routine.triggerKind} · {routine.lastTickResult}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <button
                  type="button"
                  data-testid={`routine-test-run-${routine.routineId}`}
                  disabled={busyId === routine.routineId}
                  onClick={() => {
                    void handleSafeDryRun(routine.routineId);
                  }}
                  className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
                >
                  {busyId === routine.routineId ? "테스트 중..." : "안전 테스트 실행"}
                </button>
                <button
                  type="button"
                  data-testid={`routine-edit-btn-${routine.routineId}`}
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
                    disabled={estopActive && isPaused}
                    onClick={() => onToggleRoutine(routine.routineId, !isPaused)}
                    className={`${AF_BTN_SECONDARY} px-2 py-1 text-[11px]`}
                  >
                    {isPaused ? "활성화" : "일시정지"}
                  </button>
                ) : null}
              </div>
            </div>

            {dryRun ? (
              <div
                data-testid={`routine-dry-run-result-${routine.routineId}`}
                style={toneSurfaceStyle("needs")}
                className="rounded-[9px] px-2.5 py-2 text-[11px]"
              >
                <div className="font-semibold text-foreground">
                  안전 테스트 완료 · 외부 쓰기 {dryRun.externalWritesAttempted}건 · 스케줄 유지(
                  {dryRun.routineRemainedPaused ? "일시 정지 유지" : "활성 유지"})
                </div>
                <p className="mt-0.5 text-muted-foreground">{dryRun.summary}</p>
              </div>
            ) : null}

            {isEditing ? (
              <div className="mt-1 flex flex-col gap-2 border-t border-[var(--line,var(--border))] pt-2">
                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">루틴 이름</span>
                  <input
                    type="text"
                    value={titleDraft}
                    onChange={(e) => setTitleDraft(e.target.value)}
                    className={AF_INPUT_CLASS}
                  />
                </label>
                <div className="grid grid-cols-2 gap-2">
                  <label className="flex flex-col gap-1">
                    <span className="font-semibold text-muted-foreground">반복 방식</span>
                    <select
                      value={scheduleMode}
                      onChange={(e) =>
                        setScheduleMode(
                          e.target.value as "daily" | "weekly" | "interval" | "off" | "first_chat",
                        )
                      }
                      className={AF_INPUT_CLASS}
                    >
                      <option value="daily">매일</option>
                      <option value="weekly">매주</option>
                      <option value="interval">주기적</option>
                      <option value="first_chat">첫 대화 시</option>
                      <option value="off">끔</option>
                    </select>
                  </label>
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
                </div>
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
                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">실행 지침</span>
                  <textarea
                    rows={3}
                    value={promptDraft}
                    onChange={(e) => setPromptDraft(e.target.value)}
                    className={`${AF_INPUT_CLASS} block min-h-[84px] w-full resize-y leading-relaxed`}
                  />
                </label>
                <div className="flex justify-end gap-2">
                  <button
                    type="button"
                    disabled={busyId === routine.routineId}
                    onClick={() => {
                      void handleSave(routine.routineId);
                    }}
                    className={`${AF_BTN_ACTION} px-2.5 py-1 text-[11px]`}
                  >
                    저장
                  </button>
                </div>
              </div>
            ) : null}
          </div>
        );
      })}
    </div>
  );
}
