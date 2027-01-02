import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { Fragment, useState } from "react";
import { toast } from "sonner";
import { NaraNote, NaraThreadScheduleRowSlot } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useConnectionStore } from "@/stores/connection";
import {
  cancelSessionScheduleDraft,
  confirmSessionScheduleDraft,
  createSessionScheduleDraft,
  deleteSessionSchedule,
  listSessionSchedules,
  pauseSessionSchedule,
  resumeSessionSchedule,
  runSessionScheduleNow,
  type SessionScheduleDraft,
  type SessionScheduleEditPreview,
  type SessionScheduleItem,
  sessionSchedulesKey,
  updateSessionSchedule,
} from "./session-schedules-api";

function formatAutonomyLabel(autonomy: string | null | undefined, isKo: boolean): string {
  const value = autonomy?.trim();
  if (!value) return isKo ? "권한 미확인" : "Unknown autonomy";
  switch (value) {
    case "auto":
      return isKo ? "자동 실행 (auto)" : "Auto (auto)";
    case "full":
      return isKo ? "전체 자동 실행 (full)" : "Full autonomy (full)";
    case "supervised":
      return isKo ? "승인 후 실행 (supervised)" : "Supervised (supervised)";
    case "read_only":
    case "readonly":
      return isKo ? "읽기 전용 (read_only)" : "Read-only (read_only)";
    default:
      return value;
  }
}

function formatQuestionReason(reason: string, isKo: boolean): string {
  switch (reason.trim()) {
    case "missing_time":
      return isKo
        ? "실행할 시각을 함께 적어 주세요 (예: 오전 9시)."
        : "Specify a time of day (e.g. 9:00 AM).";
    case "missing_cycle":
      return isKo
        ? "반복 주기를 함께 적어 주세요 (예: 매일, 매주 월요일)."
        : "Specify a repeating cycle (e.g. daily, every Monday).";
    case "one_time":
      return isKo
        ? "일회성 일정이 아니라 반복되는 주기를 적어 주세요."
        : "Enter a repeating schedule rather than a one-time date.";
    case "missing_weekday":
      return isKo
        ? "반복할 요일을 함께 적어 주세요 (예: 매주 월요일)."
        : "Specify which weekday to repeat on (e.g. every Monday).";
    case "missing_day":
      return isKo
        ? "매달 실행할 날짜를 함께 적어 주세요 (예: 매달 1일)."
        : "Specify the day of the month to repeat on (e.g. the 1st of each month).";
    case "unsupported_cycle":
      return isKo
        ? "지원하는 반복 주기(매일·평일·매주·매달·시간 간격)로 다시 적어 주세요."
        : "Use a supported repeating cycle (daily, weekdays, weekly, monthly, or interval).";
    default:
      return reason;
  }
}

function formatRunRejectionReason(reason: string | null | undefined, isKo: boolean): string {
  switch (reason) {
    case "turn_running":
      return isKo
        ? "이 대화에서 다른 작업이 실행 중이라 지금은 시작할 수 없어요."
        : "Another turn is already running in this conversation.";
    case "waiting_for_user":
      return isKo
        ? "사용자 응답이나 승인을 기다리는 중이라 지금은 시작할 수 없어요."
        : "Waiting for your reply or approval in this conversation.";
    case "messages_waiting":
      return isKo
        ? "대기 중인 메시지가 있어 먼저 처리된 뒤 실행할 수 있어요."
        : "Queued messages are waiting in this conversation.";
    case "workspace_busy":
      return isKo
        ? "같은 작업 폴더에서 다른 작업이 실행 중이라 잠시 보류됐어요."
        : "The workspace is currently busy with another run.";
    case "limit_resume_waiting":
      return isKo
        ? "한도 해제 후 이어가기 대기 중이라 지금은 시작할 수 없어요."
        : "This conversation is waiting for a usage-limit resume.";
    case "automations_paused":
    case "global_paused":
      return isKo
        ? "전체 자동화가 꺼져 있어 지금은 실행할 수 없어요."
        : "Global automations are turned off.";
    case "session_archived":
    case "project_archived":
      return isKo
        ? "보관된 대화라 실행할 수 없어요."
        : "Archived conversations cannot run schedules.";
    case "unavailable":
      return isKo
        ? "지금은 실행 환경을 사용할 수 없어 보류됐어요."
        : "Execution environment is currently unavailable.";
    default:
      return reason?.trim()
        ? isKo
          ? `실행이 보류됐어요 (${reason.trim()})`
          : `Run held (${reason.trim()})`
        : isKo
          ? "지금은 예약 작업을 실행할 수 없어요."
          : "Couldn't run the schedule right now.";
  }
}

function formatRunInstant(ms: number, locale: "ko" | "en"): string {
  try {
    return new Intl.DateTimeFormat(locale === "ko" ? "ko-KR" : "en-US", {
      month: "short",
      day: "numeric",
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date(ms));
  } catch {
    return new Date(ms).toLocaleString();
  }
}

export function SessionSchedulesPanel({ sessionId }: { sessionId: string }) {
  const { lang } = useI18n();
  const locale = lang === "ko" ? "ko" : "en";
  const isKo = locale === "ko";
  const queryClient = useQueryClient();
  const offline = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const [composerOpen, setComposerOpen] = useState(false);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [editingItem, setEditingItem] = useState<SessionScheduleItem | null>(null);
  const [editTitle, setEditTitle] = useState("");
  const [editScheduleText, setEditScheduleText] = useState("");
  const [editPromptMd, setEditPromptMd] = useState("");
  const [editPreview, setEditPreview] = useState<SessionScheduleEditPreview | null>(null);
  const [feedbackById, setFeedbackById] = useState<
    Record<string, { readonly tone: "info" | "warning" | "failed"; readonly text: string }>
  >({});
  const [title, setTitle] = useState("");
  const [promptMd, setPromptMd] = useState("");
  const [scheduleText, setScheduleText] = useState("");

  const query = useQuery({
    queryKey: sessionSchedulesKey(sessionId),
    queryFn: ({ signal }) => listSessionSchedules(sessionId, undefined, signal),
    staleTime: 10_000,
    retry: false,
  });

  const invalidate = () =>
    void queryClient.invalidateQueries({ queryKey: sessionSchedulesKey(sessionId) });

  const createDraft = useMutation({
    mutationFn: () =>
      createSessionScheduleDraft(sessionId, {
        title: title || undefined,
        promptMd,
        scheduleText,
      }),
    onSuccess: (draft) => {
      setTitle("");
      setPromptMd("");
      setScheduleText("");
      setComposerOpen(false);
      invalidate();
      toast.success(
        draft.state === "ready"
          ? isKo
            ? "예약 초안을 만들었어요. 다음 3회 시각을 확인한 뒤 켜 주세요."
            : "Schedule draft created. Review the next 3 run times to confirm."
          : isKo
            ? "반복 시각 확인이 필요한 초안이 저장되었어요."
            : "Draft saved; specify a clear repeating schedule.",
      );
    },
    onError: (err) =>
      toast.error(isKo ? "예약 초안을 만들지 못했어요" : "Couldn't create schedule draft", {
        description: err instanceof Error ? err.message : String(err),
      }),
  });

  const confirmDraft = useMutation({
    mutationFn: (draft: SessionScheduleDraft) => confirmSessionScheduleDraft(sessionId, draft),
    onSuccess: () => {
      invalidate();
      toast.success(isKo ? "스레드 자동화를 켰어요" : "Thread schedule enabled");
    },
    onError: (err) => {
      invalidate();
      toast.error(isKo ? "예약을 켜지 못했어요" : "Couldn't confirm schedule", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const cancelDraft = useMutation({
    mutationFn: (draft: SessionScheduleDraft) =>
      cancelSessionScheduleDraft(sessionId, draft.id, draft.revision),
    onSuccess: () => {
      invalidate();
      toast.success(isKo ? "예약 초안을 취소했어요" : "Draft cancelled");
    },
    onError: (err) => {
      invalidate();
      toast.error(isKo ? "초안을 취소하지 못했어요" : "Couldn't cancel draft", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const togglePause = useMutation({
    mutationFn: (item: SessionScheduleItem) =>
      item.state === "active"
        ? pauseSessionSchedule(sessionId, item.id, item.revision)
        : resumeSessionSchedule(sessionId, item.id, item.revision),
    onSuccess: (_data, item) => {
      invalidate();
      const nextMessage =
        item.state === "active"
          ? isKo
            ? "예약을 일시정지했어요."
            : "Schedule paused."
          : isKo
            ? "예약을 다시 켰어요."
            : "Schedule resumed.";
      setFeedbackById((prev) => ({
        ...prev,
        [item.id]: { tone: "info", text: nextMessage },
      }));
      toast.success(nextMessage);
    },
    onError: (err, item) => {
      invalidate();
      const desc = err instanceof Error ? err.message : String(err);
      setFeedbackById((prev) => ({
        ...prev,
        [item.id]: { tone: "failed", text: desc },
      }));
      toast.error(isKo ? "예약 상태를 바꾸지 못했어요" : "Couldn't update schedule", {
        description: desc,
      });
    },
  });

  const runNow = useMutation({
    mutationFn: (item: SessionScheduleItem) =>
      runSessionScheduleNow(sessionId, item.id, item.revision),
    onSuccess: (run, item) => {
      invalidate();
      if (run.decision === "started") {
        const msg = isKo ? "예약 작업을 지금 실행했어요." : "Triggered schedule run.";
        setFeedbackById((prev) => ({ ...prev, [item.id]: { tone: "info", text: msg } }));
        toast.success(msg);
      } else {
        const reason = formatRunRejectionReason(run.reason, isKo);
        setFeedbackById((prev) => ({ ...prev, [item.id]: { tone: "warning", text: reason } }));
        toast.warning(isKo ? "예약 실행이 보류됐어요" : "Schedule run held", {
          description: reason,
        });
      }
    },
    onError: (err, item) => {
      invalidate();
      const desc = err instanceof Error ? err.message : String(err);
      setFeedbackById((prev) => ({ ...prev, [item.id]: { tone: "failed", text: desc } }));
      toast.error(isKo ? "지금 실행하지 못했어요" : "Couldn't trigger run", {
        description: desc,
      });
    },
  });

  const removeSchedule = useMutation({
    mutationFn: (item: SessionScheduleItem) =>
      deleteSessionSchedule(sessionId, item.id, item.revision),
    onSuccess: (_data, item) => {
      setExpandedId((prev) => (prev === item.id ? null : prev));
      invalidate();
      toast.success(isKo ? "스레드 자동화를 삭제했어요" : "Schedule deleted");
    },
    onError: (err) => {
      invalidate();
      toast.error(isKo ? "예약을 삭제하지 못했어요" : "Couldn't delete schedule", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const saveEdit = useMutation({
    mutationFn: (opts: { readonly confirm?: boolean }) => {
      if (!editingItem) {
        return Promise.reject(new Error("No schedule selected"));
      }
      const trimmedTitle = editTitle.trim();
      const trimmedPrompt = editPromptMd.trim();
      const trimmedSchedule = editScheduleText.trim();
      return updateSessionSchedule(sessionId, editingItem.id, {
        expectedRevision: editingItem.revision,
        ...(trimmedTitle ? { title: trimmedTitle } : {}),
        ...(trimmedPrompt !== editingItem.promptMd ? { promptMd: trimmedPrompt } : {}),
        ...(trimmedSchedule
          ? {
              scheduleText: trimmedSchedule,
              timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || undefined,
            }
          : {}),
        ...(opts.confirm && editPreview
          ? {
              confirmedNextRunsMs: editPreview.nextRunsMs,
              confirmedAutonomy: editPreview.autonomy,
            }
          : {}),
      });
    },
    onSuccess: (result) => {
      if (result.kind === "needs_confirmation") {
        setEditPreview(result.preview);
        return;
      }
      const updatedId = result.schedule.id;
      setEditingItem(null);
      setEditPreview(null);
      invalidate();
      const msg = isKo ? "스레드 자동화를 수정했어요." : "Schedule updated.";
      setFeedbackById((prev) => ({ ...prev, [updatedId]: { tone: "info", text: msg } }));
      toast.success(msg);
    },
    onError: (err) => {
      invalidate();
      toast.error(isKo ? "예약을 수정하지 못했어요" : "Couldn't update schedule", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const data = query.data;
  const canManage = Boolean(data?.access.canManage && !offline && !viewOnly);
  const busy =
    createDraft.isPending ||
    confirmDraft.isPending ||
    cancelDraft.isPending ||
    togglePause.isPending ||
    runNow.isPending ||
    removeSchedule.isPending ||
    saveEdit.isPending;

  const openEditComposer = (item: SessionScheduleItem) => {
    setComposerOpen(false);
    setEditingItem(item);
    setEditTitle(item.title);
    setEditPromptMd(item.promptMd);
    setEditScheduleText("");
    setEditPreview(null);
  };

  return (
    <div
      data-testid="session-schedules-panel"
      data-panel-scroll="schedules"
      className="flex h-full min-h-0 flex-col gap-3 overflow-y-auto px-3 py-3 scroll-thin"
    >
      {canManage ? (
        <div className="flex items-center justify-end gap-2">
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="session-schedule-new-btn"
            onClick={() => {
              setEditingItem(null);
              setEditPreview(null);
              setComposerOpen((prev) => !prev);
            }}
          >
            <Plus className="mr-1 size-3.5" aria-hidden="true" />
            {isKo ? "새 예약" : "New schedule"}
          </Button>
        </div>
      ) : null}

      {editingItem && canManage ? (
        <form
          data-testid="session-schedule-edit-form"
          className="flex flex-col gap-2 border-y border-[var(--line)] py-3 text-xs"
          onSubmit={(event) => {
            event.preventDefault();
            if (!editPromptMd.trim() || busy) return;
            saveEdit.mutate({ confirm: Boolean(editPreview) });
          }}
        >
          <div className="font-medium text-[var(--fg)]">{isKo ? "예약 수정" : "Edit schedule"}</div>
          <input
            type="text"
            value={editTitle}
            onChange={(e) => {
              setEditTitle(e.target.value);
              setEditPreview(null);
            }}
            placeholder={isKo ? "예약 이름" : "Title"}
            data-testid="session-schedule-edit-title-input"
            className="nara-focus-inset h-8 rounded-[var(--r-sm)] border border-[var(--line-2)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)]"
          />
          <input
            type="text"
            value={editScheduleText}
            onChange={(e) => {
              setEditScheduleText(e.target.value);
              setEditPreview(null);
            }}
            placeholder={
              isKo
                ? "새 반복 주기 (비우면 기존 주기 유지)"
                : "New cadence (leave empty to keep current)"
            }
            data-testid="session-schedule-edit-cadence-input"
            className="nara-focus-inset h-8 rounded-[var(--r-sm)] border border-[var(--line-2)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)]"
          />
          <textarea
            rows={2}
            value={editPromptMd}
            onChange={(e) => {
              setEditPromptMd(e.target.value);
              setEditPreview(null);
            }}
            placeholder={isKo ? "실행할 요청" : "Prompt"}
            data-testid="session-schedule-edit-prompt-input"
            required
            className="nara-focus-inset rounded-[var(--r-sm)] border border-[var(--line-2)] bg-[var(--bg)] p-2 text-xs text-[var(--fg)]"
          />
          {editPreview ? (
            <div
              data-testid="session-schedule-edit-preview"
              className="space-y-1 border-t border-[var(--line)] pt-2 text-[length:var(--t-2xs)] text-[var(--fg2)]"
            >
              <div>
                {isKo ? "적용 권한: " : "Autonomy: "}
                <strong className="text-[var(--fg)]">
                  {formatAutonomyLabel(editPreview.autonomy, isKo)}
                </strong>
              </div>
              <ol className="space-y-0.5 pl-4 list-decimal tabular-nums text-[var(--fg3)]">
                {editPreview.nextRunsMs.slice(0, 3).map((ms) => (
                  <li key={ms}>{formatRunInstant(ms, locale)}</li>
                ))}
              </ol>
            </div>
          ) : null}
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => {
                setEditingItem(null);
                setEditPreview(null);
              }}
            >
              {isKo ? "취소" : "Cancel"}
            </Button>
            <Button
              type="submit"
              size="sm"
              variant="action"
              disabled={busy || !editPromptMd.trim()}
              data-testid="session-schedule-save-edit-btn"
            >
              {editPreview
                ? isKo
                  ? "변경 확인 및 저장"
                  : "Confirm & save"
                : isKo
                  ? "수정 저장"
                  : "Save changes"}
            </Button>
          </div>
        </form>
      ) : null}

      {data && !data.automationsEnabled ? (
        <NaraNote
          tone="info"
          testId="session-schedules-global-paused"
          title={isKo ? "전체 자동화가 꺼져 있어요" : "Global automations are paused"}
          reason={
            isKo
              ? "정기 회차는 전체 자동화를 다시 켤 때까지 잠시 보류됩니다."
              : "Recurring runs are held until global automations are enabled."
          }
        />
      ) : null}

      {composerOpen && canManage ? (
        <form
          data-testid="session-schedule-draft-form"
          className="flex flex-col gap-2 border-y border-[var(--line)] py-3 text-xs"
          onSubmit={(event) => {
            event.preventDefault();
            if (!promptMd.trim() || !scheduleText.trim() || busy) return;
            createDraft.mutate();
          }}
        >
          <input
            type="text"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder={isKo ? "예약 이름 (선택)" : "Title (optional)"}
            data-testid="session-schedule-title-input"
            className="nara-focus-inset h-8 rounded-[var(--r-sm)] border border-[var(--line-2)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)]"
          />
          <input
            type="text"
            value={scheduleText}
            onChange={(e) => setScheduleText(e.target.value)}
            placeholder={
              isKo
                ? "반복 주기 (예: 매주 월요일 오전 9시, 한 시간마다)"
                : "Cadence (e.g. every Monday at 9:00)"
            }
            data-testid="session-schedule-cadence-input"
            required
            className="nara-focus-inset h-8 rounded-[var(--r-sm)] border border-[var(--line-2)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)]"
          />
          <textarea
            rows={2}
            value={promptMd}
            onChange={(e) => setPromptMd(e.target.value)}
            placeholder={
              isKo ? "매 회차 이 대화에서 실행할 요청" : "Prompt to run in this conversation"
            }
            data-testid="session-schedule-prompt-input"
            required
            className="nara-focus-inset rounded-[var(--r-sm)] border border-[var(--line-2)] bg-[var(--bg)] p-2 text-xs text-[var(--fg)]"
          />
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => setComposerOpen(false)}
            >
              {isKo ? "취소" : "Cancel"}
            </Button>
            <Button
              type="submit"
              size="sm"
              variant="action"
              disabled={busy || !promptMd.trim() || !scheduleText.trim()}
              data-testid="session-schedule-create-draft-btn"
            >
              {isKo ? "초안 만들기" : "Create draft"}
            </Button>
          </div>
        </form>
      ) : null}

      {query.isPending ? (
        <p className="py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {isKo ? "예약 목록을 불러오는 중..." : "Loading schedules..."}
        </p>
      ) : query.isError ? (
        <NaraNote
          tone="failed"
          title={isKo ? "예약을 불러오지 못했어요." : "Couldn't load thread schedules."}
        />
      ) : !data ? (
        <p className="py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {isKo
            ? "이 서버에서는 대화 예약을 지원하지 않아요."
            : "Session schedules are unavailable on this server."}
        </p>
      ) : (
        <>
          {data.drafts.length > 0 ? (
            <section
              className="flex flex-col divide-y divide-[var(--line)] border-b border-[var(--line)] pb-2"
              data-testid="session-schedule-drafts"
            >
              <p className="pb-1.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                {isKo
                  ? `확인 대기 초안 (${data.drafts.length})`
                  : `Drafts awaiting confirmation (${data.drafts.length})`}
              </p>
              {data.drafts.map((draft) => (
                <div
                  key={draft.id}
                  data-testid={`session-schedule-draft-${draft.id}`}
                  className="flex flex-col gap-2 py-2.5 text-xs"
                >
                  <div className="flex items-start justify-between gap-2">
                    <span className="font-medium text-[var(--fg)]">{draft.title}</span>
                    <span className="shrink-0 text-[length:var(--t-2xs)] font-medium text-[var(--needs)]">
                      {draft.state === "ready"
                        ? isKo
                          ? "확인 대기"
                          : "Ready"
                        : isKo
                          ? "시각 확인 필요"
                          : "Needs input"}
                    </span>
                  </div>
                  <p className="whitespace-pre-wrap break-words text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    {draft.promptMd}
                  </p>
                  <div
                    data-testid={`session-schedule-draft-autonomy-${draft.id}`}
                    className="flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg2)]"
                  >
                    <span className="text-[var(--fg3)]">{isKo ? "실행 권한" : "Autonomy"}</span>
                    <span className="font-medium text-[var(--fg)]">
                      {formatAutonomyLabel(draft.autonomy, isKo)}
                    </span>
                  </div>
                  {draft.state === "needs_input" && draft.questions.length > 0 ? (
                    <div
                      data-testid={`session-schedule-draft-questions-${draft.id}`}
                      className="space-y-1 text-[length:var(--t-2xs)] text-[var(--needs)]"
                    >
                      {draft.questions.map((question) => (
                        <div key={`${question.field}-${question.reason}`}>
                          {formatQuestionReason(question.reason, isKo)}
                        </div>
                      ))}
                    </div>
                  ) : null}
                  {draft.nextRunsMs.length > 0 ? (
                    <div className="space-y-0.5 text-[length:var(--t-2xs)] text-[var(--fg2)] tabular-nums">
                      <div className="font-medium text-[var(--fg3)]">
                        {isKo ? "다음 3회 예정 시각" : "Next 3 runs"}
                      </div>
                      {draft.nextRunsMs.map((ms) => (
                        <div key={ms}>{formatRunInstant(ms, locale)}</div>
                      ))}
                    </div>
                  ) : null}
                  <div className="flex flex-wrap items-center justify-end gap-2">
                    <Button
                      type="button"
                      size="sm"
                      variant="ghost"
                      disabled={busy || !canManage}
                      onClick={() => cancelDraft.mutate(draft)}
                    >
                      {isKo ? "초안 취소" : "Cancel"}
                    </Button>
                    {draft.state === "ready" &&
                    draft.nextRunsMs.length === 3 &&
                    draft.autonomy?.trim() ? (
                      <Button
                        type="button"
                        size="sm"
                        variant="action"
                        disabled={busy || !canManage}
                        data-testid={`session-schedule-confirm-${draft.id}`}
                        onClick={() => confirmDraft.mutate(draft)}
                      >
                        {isKo ? "확인하고 켜기" : "Confirm and enable"}
                      </Button>
                    ) : null}
                  </div>
                </div>
              ))}
            </section>
          ) : null}

          {data.schedules.length === 0 && data.drafts.length === 0 ? (
            <p
              data-testid="session-schedules-empty"
              className="py-5 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {isKo
                ? "이 대화에 연결된 반복 예약이 아직 없어요."
                : "No repeating schedules attached to this thread yet."}
            </p>
          ) : (
            <div
              className="flex flex-col divide-y divide-[var(--line)]"
              data-testid="session-schedules-list"
            >
              {data.schedules.map((item) => {
                const canPause = item.allowedActions.includes("pause");
                const canResume = item.allowedActions.includes("resume");
                const canRun = item.allowedActions.includes("run");
                const canDelete = item.allowedActions.includes("delete");
                const nextMs = item.nextRunsMs[0];
                const isExpanded = expandedId === item.id;
                const feedback = feedbackById[item.id];
                const summary =
                  item.state === "active"
                    ? !data.automationsEnabled
                      ? isKo
                        ? "전체 자동화 꺼짐"
                        : "Global paused"
                      : nextMs !== undefined
                        ? `${isKo ? "다음" : "Next"} ${formatRunInstant(nextMs, locale)}`
                        : isKo
                          ? "예정됨"
                          : "Scheduled"
                    : isKo
                      ? "일시정지됨"
                      : "Paused";
                return (
                  <Fragment key={item.id}>
                    <div>
                      <NaraThreadScheduleRowSlot
                        scheduleId={item.id}
                        name={item.title}
                        summary={summary}
                        stateLabel={
                          item.state === "active"
                            ? isKo
                              ? "켜짐"
                              : "Active"
                            : isKo
                              ? "꺼짐"
                              : "Paused"
                        }
                        enabled={item.state === "active"}
                        expanded={isExpanded}
                        canEdit={canManage}
                        canRun={canRun && data.automationsEnabled}
                        canToggle={canPause || canResume}
                        locked={offline || viewOnly}
                        busy={busy}
                        editLabel={isKo ? "편집" : "Edit"}
                        runLabel={isKo ? "지금 실행" : "Run now"}
                        toggleLabel={isKo ? "예약 켜기/끄기" : "Toggle schedule"}
                        statusMessage={feedback?.text ?? null}
                        statusTone={feedback?.tone ?? "info"}
                        onToggleExpand={() =>
                          setExpandedId((prev) => (prev === item.id ? null : item.id))
                        }
                        onEdit={() => openEditComposer(item)}
                        onRunNow={() => runNow.mutate(item)}
                        onToggleEnabled={() => togglePause.mutate(item)}
                      />
                      {isExpanded ? (
                        <div
                          data-testid={`session-schedule-detail-${item.id}`}
                          className="space-y-2 pb-3 pl-1 text-[length:var(--t-2xs)] text-[var(--fg2)]"
                        >
                          <p className="whitespace-pre-wrap break-words text-[var(--fg)]">
                            {item.promptMd}
                          </p>
                          {item.state === "active" &&
                          data.automationsEnabled &&
                          item.nextRunsMs.length > 0 ? (
                            <div className="space-y-0.5 tabular-nums text-[var(--fg3)]">
                              {item.nextRunsMs.slice(0, 3).map((ms) => (
                                <div key={ms}>{formatRunInstant(ms, locale)}</div>
                              ))}
                            </div>
                          ) : null}
                          <div className="flex flex-wrap items-center justify-end gap-1.5 pt-1">
                            {canDelete ? (
                              <Button
                                type="button"
                                size="xs"
                                variant="ghost"
                                disabled={busy || offline || viewOnly}
                                data-testid={`session-schedule-delete-${item.id}`}
                                aria-label={isKo ? "예약 삭제" : "Delete schedule"}
                                onClick={() => removeSchedule.mutate(item)}
                                className="text-[var(--failed)]"
                              >
                                <Trash2 className="mr-1 size-3" aria-hidden="true" />
                                {isKo ? "삭제" : "Delete"}
                              </Button>
                            ) : null}
                            <Button
                              type="button"
                              size="xs"
                              variant="ghost"
                              onClick={() => setExpandedId(null)}
                            >
                              {isKo ? "접기" : "Collapse"}
                            </Button>
                          </div>
                        </div>
                      ) : null}
                    </div>
                  </Fragment>
                );
              })}
            </div>
          )}
        </>
      )}
    </div>
  );
}
