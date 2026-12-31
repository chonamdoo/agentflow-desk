import type { RoutineSafeDryRunResult } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertCircle, ArrowLeft, Bot, Calendar, ChevronRight, Plus, RefreshCw } from "lucide-react";
import { useRef, useState } from "react";
import { AF_INPUT_CLASS, ToneBadge, toneSurfaceStyle } from "@/components/bots/bot-design-tokens";
import {
  type BotRoutineMutationInput,
  createBotRoutine,
  deleteBotRoutine,
  patchBotRoutineMetadata,
  type RoutineScheduleMode,
  runBotRoutineSafeDryRun,
} from "@/components/bots/bot-templates-api";
import { fetchBotRoutines, fetchBotsListResult, patchBotRoutine } from "@/components/bots/bots-api";
import {
  formatRoutineNextRun,
  normalizeRoutineTimezone,
  RoutineDraftForm,
  type RoutineEditorItem,
} from "@/components/bots/routine-editor";
import { SettingsSection } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { EmptyView, RowSkeleton } from "@/components/ui/design-system";
import { serverOrigin } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { offlineActionErrorMessage, useClientDisconnected } from "@/lib/offline-guard";
import {
  fetchScheduleCalendar,
  type ScheduleCalendarRoutine,
  scheduleCalendarKey,
} from "@/lib/schedule-calendar";
import { botFetch, explainDeviceRefusal, VIEW_ONLY_CHANGE_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

export interface SchedulesSettingsProps {
  readonly initialBotId?: string;
  readonly initialRoutineId?: string;
  readonly onClearSelection?: () => void;
}

const SETTINGS_BOTS_KEY = ["settings", "schedules", "bots"] as const;
const SETTINGS_BOT_STATUS_KEY = ["settings", "schedules", "status"] as const;

function settingsBotRoutinesKey(botId: string) {
  return ["settings", "schedules", "bot-routines", botId] as const;
}

const SCHEDULE_MODES: readonly RoutineScheduleMode[] = [
  "daily",
  "weekly",
  "interval",
  "monthly",
  "custom",
  "off",
  "first_chat",
];

function asScheduleMode(raw: string | null | undefined): RoutineScheduleMode | undefined {
  if (!raw) return undefined;
  if (raw === "weekdays") return "weekly";
  return SCHEDULE_MODES.includes(raw as RoutineScheduleMode)
    ? (raw as RoutineScheduleMode)
    : undefined;
}

function calendarRoutineToEditorItem(routine: ScheduleCalendarRoutine): RoutineEditorItem {
  const mode = asScheduleMode(routine.scheduleMode);
  return {
    routineId: routine.routineId,
    name: routine.title,
    triggerKind: "cron",
    paused: routine.paused,
    ...(routine.promptMd ? { promptMd: routine.promptMd } : {}),
    ...(mode ? { scheduleMode: mode } : {}),
    ...(routine.timezone ? { timezone: routine.timezone } : {}),
    ...(routine.timezoneRule ? { timezoneRule: routine.timezoneRule } : {}),
    ...(routine.timeOfDay ? { timeOfDay: routine.timeOfDay } : {}),
    ...(Array.isArray(routine.daysOfWeek) ? { daysOfWeek: routine.daysOfWeek } : {}),
    ...(typeof routine.dayOfMonth === "number" ? { dayOfMonth: routine.dayOfMonth } : {}),
    ...(routine.cron ? { cron: routine.cron } : {}),
    nextRunAtMs: routine.nextRunAtMs,
  };
}

async function fetchBotsForSettings(signal?: AbortSignal) {
  const result = await fetchBotsListResult(signal);
  if (result.error) throw new Error(result.error);
  return result.bots ?? [];
}

async function fetchEstopActive(signal?: AbortSignal): Promise<boolean> {
  const res = await botFetch(`${serverOrigin}/api/bots/status`, {
    credentials: "include",
    signal,
  });
  if (!res.ok) {
    const body = (await res.json().catch(() => null)) as {
      error?: { code?: string; message?: string } | string;
    } | null;
    const errObj = body?.error && typeof body.error === "object" ? body.error : undefined;
    const errStr = typeof body?.error === "string" && body.error.trim() ? body.error : undefined;
    const refusal = explainDeviceRefusal(res, errObj?.code, errObj?.message);
    throw new Error(
      refusal ?? errObj?.message ?? errStr ?? `봇 상태를 확인하지 못했습니다 (${res.status})`,
    );
  }
  const payload = (await res.json().catch(() => null)) as { estop?: boolean } | null;
  return payload?.estop === true;
}

export function SchedulesSettings({
  initialBotId,
  initialRoutineId,
  onClearSelection,
}: SchedulesSettingsProps) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const queryClient = useQueryClient();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const disconnected = useClientDisconnected();
  const writeLocked = viewOnly || disconnected;
  const bootHold = useConnectionStore((s) => s.hostMode === "boot-hold");

  const [creating, setCreating] = useState(false);
  const [createSeq, setCreateSeq] = useState(0);
  const [selectedBotId, setSelectedBotId] = useState(initialBotId?.trim() ?? "");
  const [selectedRef, setSelectedRef] = useState<{
    readonly botId: string;
    readonly routineId: string;
  } | null>(
    initialBotId?.trim() && initialRoutineId?.trim()
      ? { botId: initialBotId.trim(), routineId: initialRoutineId.trim() }
      : null,
  );
  const [editing, setEditing] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [createError, setCreateError] = useState<string | null>(null);
  const [editError, setEditError] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [dryRunResult, setDryRunResult] = useState<RoutineSafeDryRunResult | null>(null);
  const inFlightRef = useRef(false);

  const calendarQuery = useQuery({
    queryKey: scheduleCalendarKey(),
    queryFn: ({ signal }) => fetchScheduleCalendar(signal, 20),
    staleTime: 10_000,
    retry: false,
  });

  const botsQuery = useQuery({
    queryKey: SETTINGS_BOTS_KEY,
    queryFn: ({ signal }) => fetchBotsForSettings(signal),
    staleTime: 15_000,
    retry: false,
  });

  const statusQuery = useQuery({
    queryKey: SETTINGS_BOT_STATUS_KEY,
    queryFn: ({ signal }) => fetchEstopActive(signal),
    staleTime: 15_000,
    retry: false,
  });

  const botRoutinesQuery = useQuery({
    queryKey: settingsBotRoutinesKey(selectedRef?.botId ?? ""),
    queryFn: ({ signal }) => fetchBotRoutines(selectedRef?.botId ?? "", signal),
    enabled: selectedRef !== null,
    staleTime: 10_000,
    retry: false,
  });

  const estopActive = statusQuery.data === true;
  const statusError = statusQuery.isError;
  const statusUnavailable = statusQuery.isPending || statusQuery.isError;
  const blockedByGuard = estopActive || bootHold;
  const bots = botsQuery.data ?? [];
  const routines = calendarQuery.data?.routines ?? [];
  const selectedBotMissing =
    selectedBotId !== "" &&
    botsQuery.data !== undefined &&
    !bots.some((b) => b.botId === selectedBotId);
  const effectiveSelectedBotId =
    selectedBotId && bots.some((b) => b.botId === selectedBotId)
      ? selectedBotId
      : selectedBotMissing
        ? ""
        : (bots[0]?.botId ?? "");

  const calendarItem = selectedRef
    ? (routines.find(
        (r) => r.botId === selectedRef.botId && r.routineId === selectedRef.routineId,
      ) ?? null)
    : null;
  const freshRoutine = selectedRef
    ? (botRoutinesQuery.data?.find((r) => r.routineId === selectedRef.routineId) ?? null)
    : null;
  const canEditDetail =
    !writeLocked &&
    freshRoutine !== null &&
    !botRoutinesQuery.isLoading &&
    !botRoutinesQuery.isError;
  const detailItem: RoutineEditorItem | null = freshRoutine
    ? {
        ...freshRoutine,
        nextRunAtMs: freshRoutine.nextRunAtMs ?? calendarItem?.nextRunAtMs ?? null,
      }
    : calendarItem
      ? calendarRoutineToEditorItem(calendarItem)
      : null;
  const detailBotName = selectedRef
    ? (calendarItem?.botName ??
      bots.find((b) => b.botId === selectedRef.botId)?.displayName ??
      selectedRef.botId)
    : "";
  const detailSummary = calendarItem?.scheduleSummary ?? detailItem?.cron ?? "";

  const refreshSchedules = async (botId?: string) => {
    await Promise.allSettled([
      queryClient.refetchQueries({ queryKey: scheduleCalendarKey() }),
      ...(botId ? [queryClient.refetchQueries({ queryKey: settingsBotRoutinesKey(botId) })] : []),
    ]);
  };

  const openList = () => {
    setCreating(false);
    setSelectedRef(null);
    setEditing(false);
    setConfirmDelete(false);
    setActionError(null);
    setCreateError(null);
    setEditError(null);
    setDryRunResult(null);
    onClearSelection?.();
  };

  const openCreate = () => {
    setSelectedRef(null);
    setEditing(false);
    setConfirmDelete(false);
    setActionError(null);
    setCreateError(null);
    setEditError(null);
    setDryRunResult(null);
    setSelectedBotId((prev) => prev || bots[0]?.botId || "");
    setCreateSeq((seq) => seq + 1);
    setCreating(true);
  };

  const openDetail = (routine: ScheduleCalendarRoutine) => {
    setCreating(false);
    setEditing(false);
    setConfirmDelete(false);
    setActionError(null);
    setCreateError(null);
    setEditError(null);
    setDryRunResult(null);
    setSelectedRef({ botId: routine.botId, routineId: routine.routineId });
  };

  const runExclusive = async (key: string, fn: () => Promise<void>) => {
    if (inFlightRef.current) return;
    inFlightRef.current = true;
    setBusyAction(key);
    try {
      await fn();
    } finally {
      inFlightRef.current = false;
      setBusyAction(null);
    }
  };

  const handleCreate = async (
    payload: BotRoutineMutationInput & { readonly deepDrill?: boolean },
  ) => {
    if (!effectiveSelectedBotId) {
      setCreateError(isKo ? "담당 봇을 선택해 주세요." : "Select an assigned bot.");
      return;
    }
    setCreateError(null);
    await runExclusive("create", async () => {
      try {
        await createBotRoutine(effectiveSelectedBotId, {
          ...payload,
          title: payload.title ?? "",
          paused: true,
        });
        await refreshSchedules(effectiveSelectedBotId);
        openList();
      } catch (err) {
        setCreateError(
          err instanceof Error
            ? err.message
            : isKo
              ? "일정을 등록하지 못했습니다."
              : "Failed to create schedule.",
        );
      }
    });
  };

  const handleToggleDetail = async () => {
    if (!selectedRef || !detailItem) return;
    setActionError(null);
    await runExclusive("toggle", async () => {
      const nextPaused = !detailItem.paused;
      const result = await patchBotRoutine(selectedRef.botId, selectedRef.routineId, nextPaused);
      if (!result.ok) {
        setActionError(result.error);
        return;
      }
      await refreshSchedules(selectedRef.botId);
    });
  };

  const handleSaveDetail = async (payload: BotRoutineMutationInput) => {
    if (!selectedRef || !freshRoutine) return;
    setEditError(null);
    await runExclusive("save", async () => {
      try {
        await patchBotRoutineMetadata(selectedRef.botId, selectedRef.routineId, payload);
        await refreshSchedules(selectedRef.botId);
        setEditing(false);
      } catch (err) {
        setEditError(
          err instanceof Error
            ? err.message
            : isKo
              ? "일정을 저장하지 못했습니다."
              : "Failed to save schedule.",
        );
      }
    });
  };

  const handleDeleteDetail = async () => {
    if (!selectedRef) return;
    setActionError(null);
    await runExclusive("delete", async () => {
      try {
        await deleteBotRoutine(selectedRef.botId, selectedRef.routineId);
        await refreshSchedules(selectedRef.botId);
        openList();
      } catch (err) {
        setActionError(
          err instanceof Error
            ? err.message
            : isKo
              ? "일정을 삭제하지 못했습니다."
              : "Failed to delete schedule.",
        );
      }
    });
  };

  const handleDryRunDetail = async () => {
    if (!selectedRef) return;
    setActionError(null);
    await runExclusive("dry", async () => {
      try {
        const result = await runBotRoutineSafeDryRun(selectedRef.botId, selectedRef.routineId);
        setDryRunResult(result);
      } catch (err) {
        setDryRunResult(null);
        setActionError(
          err instanceof Error
            ? err.message
            : isKo
              ? "안전 테스트를 실행하지 못했습니다."
              : "Failed to run safe test.",
        );
      }
    });
  };

  const description = isKo
    ? "새 일정은 일시정지로 등록되며, 각 일정의 상세 화면에서만 켜기·일시정지·다시 켜기를 제어합니다."
    : "New schedules start paused. Enable, pause, or resume only from each schedule's detail view.";

  return (
    <SettingsSection
      title={isKo ? "예약 일정" : "Scheduled work"}
      description={description}
      testId="settings-schedules"
    >
      <div className="flex flex-col gap-3 p-4">
        {viewOnly ? (
          <p
            data-testid="settings-schedules-view-only"
            style={toneSurfaceStyle()}
            className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)]"
          >
            {VIEW_ONLY_CHANGE_REASON}
          </p>
        ) : null}

        {disconnected ? (
          <p
            data-testid="settings-schedules-offline"
            style={toneSurfaceStyle()}
            className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
          >
            {offlineActionErrorMessage(lang)}
          </p>
        ) : null}

        {statusError ? (
          <div
            data-part="note"
            data-tone="failed"
            role="alert"
            data-testid="settings-schedules-status-error"
            className="flex flex-wrap items-center gap-3 rounded-[var(--r-lg)] bg-[var(--card)] p-3 pl-4 shadow-[var(--lift-1)]"
          >
            <span className="grid size-5 shrink-0 place-items-center text-[var(--failed)]">
              <AlertCircle className="size-4" aria-hidden="true" />
            </span>
            <div className="min-w-0 flex-1">
              <b className="block truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
                {isKo
                  ? "전체 봇 멈춤 상태를 확인하지 못했습니다."
                  : "Failed to check global stop status."}
              </b>
              {statusQuery.error instanceof Error && statusQuery.error.message ? (
                <p className="truncate text-[length:var(--t-ui)] text-[var(--fg3)]">
                  {statusQuery.error.message}
                </p>
              ) : null}
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              data-testid="settings-schedules-status-retry"
              disabled={statusQuery.isFetching}
              onClick={() => void statusQuery.refetch()}
              className="shrink-0 pointer-coarse:min-h-[var(--sz-control-lg)]"
            >
              <RefreshCw className="mr-1 size-3.5" aria-hidden="true" />
              {isKo ? "다시 시도" : "Retry"}
            </Button>
          </div>
        ) : null}

        {bootHold ? (
          <p
            data-testid="settings-schedules-boothold"
            style={toneSurfaceStyle()}
            className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--needs,var(--status-waiting))]"
          >
            {isKo
              ? "재개 대기(boot-hold) 상태이므로 일정을 새로 켤 수 없습니다."
              : "Cannot enable schedules while boot-hold is active."}
          </p>
        ) : estopActive ? (
          <p
            data-testid="settings-schedules-estop"
            style={toneSurfaceStyle()}
            className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--refusal)]"
          >
            {isKo
              ? "전체 봇 멈춤이 켜져 있어 일정을 새로 켤 수 없습니다."
              : "Cannot enable schedules while emergency stop is active."}
          </p>
        ) : null}

        {creating ? (
          <div
            data-testid="settings-schedule-creator"
            className="flex flex-col gap-3 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  data-testid="settings-schedule-back-btn"
                  onClick={openList}
                  className="pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  <ArrowLeft className="mr-1 size-3.5" aria-hidden="true" />
                  {isKo ? "목록으로" : "Back"}
                </Button>
                <span className="text-[length:var(--t-body)] font-semibold text-foreground">
                  {isKo ? "새 일정 (기본 일시정지)" : "New schedule (starts paused)"}
                </span>
              </div>
            </div>
            <RoutineDraftForm
              key={`settings-create:${createSeq}`}
              mode="create"
              previewTargetKey={`settings-create:${effectiveSelectedBotId}:${createSeq}`}
              submitLabel={isKo ? "일시정지로 등록" : "Register paused"}
              busy={busyAction === "create"}
              externalError={createError}
              onCancel={openList}
              onSubmit={handleCreate}
              headerSlot={
                <label className="flex flex-col gap-1">
                  <span className="font-semibold text-muted-foreground">
                    {isKo ? "담당 봇" : "Assigned bot"}
                  </span>
                  <select
                    data-testid="settings-schedule-bot-select"
                    value={effectiveSelectedBotId}
                    onChange={(e) => setSelectedBotId(e.target.value)}
                    className={AF_INPUT_CLASS}
                  >
                    {bots.length === 0 ? (
                      <option value="">{isKo ? "선택 가능한 봇 없음" : "No bots available"}</option>
                    ) : (
                      <>
                        {selectedBotMissing ? (
                          <option value="">
                            {isKo ? "선택한 봇을 다시 골라 주세요" : "Select an available bot"}
                          </option>
                        ) : null}
                        {bots.map((bot) => (
                          <option key={bot.botId} value={bot.botId}>
                            {bot.displayName}
                          </option>
                        ))}
                      </>
                    )}
                  </select>
                  {selectedBotMissing ? (
                    <span
                      data-testid="settings-schedule-bot-missing"
                      className="text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
                    >
                      {isKo
                        ? "이전 담당 봇이 목록에서 사라졌습니다. 다시 선택해 주세요."
                        : "The previously selected bot is no longer available. Please choose another."}
                    </span>
                  ) : null}
                </label>
              }
            />
          </div>
        ) : selectedRef ? (
          <div
            data-testid="settings-schedule-detail"
            className="flex flex-col gap-3 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                data-testid="settings-schedule-back-btn"
                onClick={openList}
                className="pointer-coarse:min-h-[var(--sz-control-lg)]"
              >
                <ArrowLeft className="mr-1 size-3.5" aria-hidden="true" />
                {isKo ? "목록으로" : "Back"}
              </Button>
              <Link
                to="/bots/$botId"
                params={{ botId: selectedRef.botId }}
                className="nara-focus-inset inline-flex min-h-8 items-center gap-1 rounded-[var(--r-md)] px-2 text-[length:var(--t-2xs)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
              >
                <Bot className="size-3.5" aria-hidden="true" />
                {detailBotName}
              </Link>
            </div>

            {actionError ? (
              <div
                role="alert"
                data-testid="settings-schedule-detail-error"
                style={toneSurfaceStyle()}
                className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
              >
                {actionError}
              </div>
            ) : null}

            {botRoutinesQuery.isError ? (
              <div
                role="alert"
                data-testid="settings-schedule-detail-load-error"
                className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--card)] px-3 py-2 text-[length:var(--t-2xs)]"
              >
                <span className="text-[var(--failed,var(--status-failed))]">
                  {isKo
                    ? "일정 상세 정보를 불러오지 못했습니다."
                    : "Failed to load schedule details."}
                </span>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={botRoutinesQuery.isFetching}
                  onClick={() => void botRoutinesQuery.refetch()}
                >
                  {isKo ? "다시 시도" : "Retry"}
                </Button>
              </div>
            ) : null}

            {(calendarQuery.isLoading || botRoutinesQuery.isLoading) && !detailItem ? (
              <RowSkeleton count={2} />
            ) : !detailItem ? (
              <EmptyView
                title={isKo ? "일정을 찾을 수 없어요" : "Schedule not found"}
                description={
                  isKo
                    ? "삭제되었거나 다른 봇으로 이동한 일정일 수 있습니다."
                    : "This schedule may have been deleted."
                }
              />
            ) : editing && freshRoutine ? (
              <RoutineDraftForm
                key={`settings-edit:${selectedRef.botId}:${freshRoutine.routineId}`}
                mode="edit"
                previewTargetKey={`settings-edit:${selectedRef.botId}:${freshRoutine.routineId}`}
                initialRoutine={freshRoutine}
                submitLabel={isKo ? "저장" : "Save"}
                busy={busyAction === "save"}
                externalError={editError}
                onCancel={() => {
                  setEditing(false);
                  setEditError(null);
                }}
                onSubmit={handleSaveDetail}
              />
            ) : (
              <>
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <h3 className="break-words text-[length:var(--t-body)] font-semibold text-foreground">
                        {detailItem.name}
                      </h3>
                      <ToneBadge
                        tone={detailItem.paused ? "refusal" : "done"}
                        glyph={detailItem.paused ? "paused" : "done"}
                      >
                        {detailItem.paused
                          ? isKo
                            ? "일시정지"
                            : "Paused"
                          : isKo
                            ? "활성"
                            : "Active"}
                      </ToneBadge>
                    </div>
                    <p className="mt-1 text-[length:var(--t-2xs)] text-muted-foreground">
                      {isKo ? "담당 봇" : "Bot"}: {detailBotName} ({selectedRef.botId})
                    </p>
                  </div>
                </div>

                <dl className="grid gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3 text-[length:var(--t-2xs)] sm:grid-cols-2">
                  <div>
                    <dt className="text-muted-foreground">{isKo ? "반복" : "Schedule"}</dt>
                    <dd className="mt-0.5 font-medium text-foreground">{detailSummary || "-"}</dd>
                  </div>
                  <div>
                    <dt className="text-muted-foreground">{isKo ? "시간대" : "Timezone"}</dt>
                    <dd className="mt-0.5 font-medium text-foreground">
                      {detailItem.timezone ?? "-"}
                    </dd>
                  </div>
                  {detailItem.scheduleMode !== "off" && detailItem.scheduleMode !== "first_chat" ? (
                    <div>
                      <dt className="text-muted-foreground">
                        {isKo ? "시간대 계산 규칙" : "Timezone rule"}
                      </dt>
                      <dd
                        data-testid="settings-schedule-detail-timezone-rule"
                        className="mt-0.5 font-medium text-foreground"
                      >
                        {detailItem.timezoneRule === "local"
                          ? isKo
                            ? "지역 시간대"
                            : "Local timezone"
                          : isKo
                            ? "기존 규칙"
                            : "Legacy rule"}
                      </dd>
                    </div>
                  ) : null}
                  <div>
                    <dt className="text-muted-foreground">{isKo ? "다음 실행" : "Next run"}</dt>
                    <dd className="mt-0.5 font-medium text-foreground">
                      {detailItem.paused
                        ? isKo
                          ? "일시정지 중 · 다음 실행 없음"
                          : "Paused · no next run"
                        : (formatRoutineNextRun(
                            detailItem.nextRunAtMs,
                            detailItem.timezone,
                            lang,
                          ) ?? (isKo ? "예정 없음" : "None scheduled"))}
                    </dd>
                  </div>
                  <div>
                    <dt className="text-muted-foreground">{isKo ? "영향 범위" : "Scope"}</dt>
                    <dd className="mt-0.5 text-muted-foreground">
                      {isKo
                        ? "이미 시작한 실행과 다른 봇·일정의 상태는 바뀌지 않습니다."
                        : "Running jobs and other bots or schedules are not affected."}
                    </dd>
                  </div>
                </dl>

                {detailItem.promptMd ? (
                  <div className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3">
                    <div className="mb-1 text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
                      {isKo ? "실행 지침" : "Instructions"}
                    </div>
                    <p className="whitespace-pre-wrap break-words text-[length:var(--t-ui)] text-foreground">
                      {detailItem.promptMd}
                    </p>
                  </div>
                ) : null}

                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    type="button"
                    size="sm"
                    data-testid="settings-schedule-detail-toggle"
                    disabled={
                      writeLocked ||
                      busyAction === "toggle" ||
                      ((blockedByGuard || statusUnavailable) && detailItem.paused)
                    }
                    onClick={() => void handleToggleDetail()}
                    className="pointer-coarse:min-h-[var(--sz-control-lg)]"
                  >
                    {busyAction === "toggle"
                      ? isKo
                        ? "처리 중…"
                        : "Updating…"
                      : detailItem.paused
                        ? isKo
                          ? "일정 켜기"
                          : "Enable schedule"
                        : isKo
                          ? "일시정지"
                          : "Pause schedule"}
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="settings-schedule-detail-edit"
                    disabled={!canEditDetail || busyAction !== null}
                    onClick={() => {
                      if (!freshRoutine) return;
                      setEditError(null);
                      setEditing(true);
                    }}
                    className="pointer-coarse:min-h-[var(--sz-control-lg)]"
                  >
                    {isKo ? "편집" : "Edit"}
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="settings-schedule-detail-dry-run"
                    disabled={
                      writeLocked || busyAction !== null || blockedByGuard || statusUnavailable
                    }
                    onClick={() => void handleDryRunDetail()}
                    className="pointer-coarse:min-h-[var(--sz-control-lg)]"
                  >
                    {busyAction === "dry"
                      ? isKo
                        ? "테스트 중…"
                        : "Testing…"
                      : isKo
                        ? "안전 테스트"
                        : "Safe test"}
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="settings-schedule-detail-delete"
                    disabled={writeLocked || busyAction !== null}
                    onClick={() => setConfirmDelete((prev) => !prev)}
                    className="text-[var(--failed,var(--status-failed))] pointer-coarse:min-h-[var(--sz-control-lg)]"
                  >
                    {isKo ? "삭제" : "Delete"}
                  </Button>
                </div>

                {botRoutinesQuery.isLoading && !freshRoutine ? (
                  <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                    {isKo
                      ? "상세 설정을 불러오는 중입니다. 불러오기가 끝나면 편집할 수 있습니다."
                      : "Loading full schedule details before editing."}
                  </p>
                ) : null}

                {confirmDelete ? (
                  <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-[length:var(--t-2xs)]">
                    <span>{isKo ? "이 일정을 삭제할까요?" : "Delete this schedule?"}</span>
                    <div className="flex gap-2">
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        onClick={() => setConfirmDelete(false)}
                      >
                        {isKo ? "취소" : "Cancel"}
                      </Button>
                      <Button
                        type="button"
                        size="sm"
                        data-testid="settings-schedule-detail-confirm-delete"
                        disabled={writeLocked || busyAction === "delete"}
                        onClick={() => void handleDeleteDetail()}
                      >
                        {isKo ? "삭제 확인" : "Confirm delete"}
                      </Button>
                    </div>
                  </div>
                ) : null}

                {dryRunResult ? (
                  <div
                    data-testid="settings-schedule-detail-dry-run-result"
                    style={toneSurfaceStyle()}
                    className="rounded-[var(--r-md)] px-3 py-2 text-[length:var(--t-2xs)]"
                  >
                    <p className="font-semibold text-foreground">{dryRunResult.summary}</p>
                    {dryRunResult.dryRun.nextRunLabel ? (
                      <p className="mt-0.5 text-muted-foreground">
                        {isKo ? "다음 예정" : "Next slot"}: {dryRunResult.dryRun.nextRunLabel}
                      </p>
                    ) : null}
                  </div>
                ) : null}
              </>
            )}
          </div>
        ) : (
          <div data-testid="settings-schedules-list" className="flex flex-col gap-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  type="button"
                  size="sm"
                  data-testid="settings-schedules-create-btn"
                  disabled={
                    writeLocked || botsQuery.isLoading || botsQuery.isError || bots.length === 0
                  }
                  onClick={openCreate}
                  className="pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  <Plus className="mr-1 size-3.5" aria-hidden="true" />
                  {isKo ? "새 일정" : "New schedule"}
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={calendarQuery.isFetching || botsQuery.isFetching}
                  onClick={() => {
                    void calendarQuery.refetch();
                    void botsQuery.refetch();
                  }}
                  className="pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  <RefreshCw className="mr-1 size-3.5" aria-hidden="true" />
                  {isKo ? "새로고침" : "Refresh"}
                </Button>
              </div>
              <Link
                to="/schedules"
                data-testid="settings-schedules-calendar-link"
                className="nara-focus-inset inline-flex min-h-8 items-center gap-1 rounded-[var(--r-md)] px-2 text-[length:var(--t-2xs)] text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
              >
                <Calendar className="size-3.5" aria-hidden="true" />
                {isKo ? "일정 달력 보기" : "View calendar"}
              </Link>
            </div>

            {!botsQuery.isLoading && !botsQuery.isError && bots.length === 0 ? (
              <p
                data-testid="settings-schedules-no-bots"
                className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                {isKo
                  ? "담당 봇을 먼저 추가하면 새 일정을 등록할 수 있습니다."
                  : "Add a bot first to register a new schedule."}
              </p>
            ) : null}

            {calendarQuery.isError ? (
              <div
                data-part="note"
                data-tone="failed"
                role="alert"
                data-testid="settings-schedules-error"
                className="flex flex-wrap items-center gap-3 rounded-[var(--r-lg)] bg-[var(--card)] p-3 pl-4 shadow-[var(--lift-1)]"
              >
                <span className="grid size-5 shrink-0 place-items-center text-[var(--failed)]">
                  <AlertCircle className="size-4" aria-hidden="true" />
                </span>
                <div className="min-w-0 flex-1">
                  <b className="block truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
                    {isKo ? "예약 목록을 불러오지 못했습니다." : "Failed to load schedules."}
                  </b>
                  {calendarQuery.error instanceof Error && calendarQuery.error.message ? (
                    <p className="truncate text-[length:var(--t-ui)] text-[var(--fg3)]">
                      {calendarQuery.error.message}
                    </p>
                  ) : null}
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="settings-schedules-retry"
                  disabled={calendarQuery.isFetching}
                  onClick={() => void calendarQuery.refetch()}
                  className="shrink-0 pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  <RefreshCw className="mr-1 size-3.5" aria-hidden="true" />
                  {isKo ? "다시 시도" : "Retry"}
                </Button>
              </div>
            ) : null}

            {botsQuery.isError ? (
              <div
                data-part="note"
                data-tone="failed"
                role="alert"
                data-testid="settings-schedules-bots-error"
                className="flex flex-wrap items-center gap-3 rounded-[var(--r-lg)] bg-[var(--card)] p-3 pl-4 shadow-[var(--lift-1)]"
              >
                <span className="grid size-5 shrink-0 place-items-center text-[var(--failed)]">
                  <AlertCircle className="size-4" aria-hidden="true" />
                </span>
                <div className="min-w-0 flex-1">
                  <b className="block truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
                    {isKo ? "담당 봇 목록을 불러오지 못했습니다." : "Failed to load bots."}
                  </b>
                  {botsQuery.error instanceof Error && botsQuery.error.message ? (
                    <p className="truncate text-[length:var(--t-ui)] text-[var(--fg3)]">
                      {botsQuery.error.message}
                    </p>
                  ) : null}
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="settings-schedules-bots-retry"
                  disabled={botsQuery.isFetching}
                  onClick={() => void botsQuery.refetch()}
                  className="shrink-0 pointer-coarse:min-h-[var(--sz-control-lg)]"
                >
                  <RefreshCw className="mr-1 size-3.5" aria-hidden="true" />
                  {isKo ? "다시 시도" : "Retry"}
                </Button>
              </div>
            ) : null}

            {calendarQuery.isLoading ? (
              <RowSkeleton count={3} />
            ) : routines.length === 0 ? (
              !calendarQuery.isError ? (
                <div data-testid="settings-schedules-empty">
                  <EmptyView
                    title={isKo ? "등록된 예약 일정이 없어요" : "No scheduled work yet"}
                    description={
                      isKo
                        ? "새 일정을 등록하면 일시정지 상태로 목록에 추가됩니다."
                        : "New schedules are added paused so you can review them before enabling."
                    }
                  />
                </div>
              ) : null
            ) : (
              <ul className="flex flex-col gap-2">
                {routines.map((routine) => {
                  const nextRunLabel = routine.paused
                    ? null
                    : formatRoutineNextRun(routine.nextRunAtMs, routine.timezone, lang);
                  return (
                    <li key={`${routine.botId}:${routine.routineId}`}>
                      <button
                        type="button"
                        data-testid={`settings-schedule-row-${routine.routineId}`}
                        onClick={() => openDetail(routine)}
                        className="nara-focus-inset flex min-h-[var(--sz-control-lg)] w-full items-center gap-3 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--card)] px-3.5 py-2.5 text-left transition-colors hover:bg-[var(--hov)]"
                      >
                        <Bot className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-2">
                            <span className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                              {routine.title}
                            </span>
                            <ToneBadge
                              tone={routine.paused ? "refusal" : "done"}
                              glyph={routine.paused ? "paused" : "done"}
                            >
                              {routine.paused
                                ? isKo
                                  ? "일시정지"
                                  : "Paused"
                                : isKo
                                  ? "활성"
                                  : "Active"}
                            </ToneBadge>
                          </div>
                          <p className="mt-0.5 truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                            {routine.botName}
                            {routine.scheduleSummary ? ` · ${routine.scheduleSummary}` : ""}
                            {routine.timezone ? ` · ${routine.timezone}` : ""}
                            {nextRunLabel
                              ? ` · ${isKo ? "다음 실행" : "Next"}: ${nextRunLabel}`
                              : ""}
                          </p>
                        </div>
                        <ChevronRight
                          className="size-4 shrink-0 text-[var(--fg3)]"
                          aria-hidden="true"
                        />
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        )}
      </div>
    </SettingsSection>
  );
}
