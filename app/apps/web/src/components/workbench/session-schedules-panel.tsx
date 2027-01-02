import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarClock, Pause, Play, Plus, Trash2, Zap } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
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
  type SessionScheduleItem,
  sessionSchedulesKey,
} from "./session-schedules-api";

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
      toast.success(
        item.state === "active"
          ? isKo
            ? "예약을 일시정지했어요"
            : "Schedule paused"
          : isKo
            ? "예약을 다시 켰어요"
            : "Schedule resumed",
      );
    },
    onError: (err) => {
      invalidate();
      toast.error(isKo ? "예약 상태를 바꾸지 못했어요" : "Couldn't update schedule", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const runNow = useMutation({
    mutationFn: (item: SessionScheduleItem) =>
      runSessionScheduleNow(sessionId, item.id, item.revision),
    onSuccess: () => {
      invalidate();
      toast.success(isKo ? "예약 작업을 지금 실행했어요" : "Triggered schedule run");
    },
    onError: (err) => {
      invalidate();
      toast.error(isKo ? "지금 실행하지 못했어요" : "Couldn't trigger run", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const removeSchedule = useMutation({
    mutationFn: (item: SessionScheduleItem) =>
      deleteSessionSchedule(sessionId, item.id, item.revision),
    onSuccess: () => {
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

  const data = query.data;
  const canManage = Boolean(data?.access.canManage && !offline && !viewOnly);
  const busy =
    createDraft.isPending ||
    confirmDraft.isPending ||
    cancelDraft.isPending ||
    togglePause.isPending ||
    runNow.isPending ||
    removeSchedule.isPending;

  return (
    <div
      data-testid="session-schedules-panel"
      data-panel-scroll="schedules"
      className="flex h-full min-h-0 flex-col gap-3 overflow-y-auto px-3 py-3 scroll-thin"
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <CalendarClock className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <h3 className="truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
            {isKo ? "스레드 자동화" : "Thread schedules"}
          </h3>
        </div>
        {canManage && (
          <Button
            type="button"
            size="sm"
            variant="outline"
            data-testid="session-schedule-new-btn"
            onClick={() => setComposerOpen((prev) => !prev)}
          >
            <Plus className="mr-1 size-3.5" aria-hidden="true" />
            {isKo ? "새 예약" : "New schedule"}
          </Button>
        )}
      </div>

      {data && !data.automationsEnabled && (
        <p
          role="status"
          data-testid="session-schedules-global-paused"
          className="rounded-[var(--r-md)] bg-[var(--hov)] px-3 py-2 text-[length:var(--t-2xs)] text-[var(--needs)]"
        >
          {isKo
            ? "전체 자동화가 멈춰 있어 정기 회차는 잠시 보류됩니다."
            : "Global automations are paused; recurring slots are held."}
        </p>
      )}

      {composerOpen && canManage && (
        <form
          data-testid="session-schedule-draft-form"
          className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3 text-xs"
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
            className="h-8 rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)] outline-none"
          />
          <input
            type="text"
            value={scheduleText}
            onChange={(e) => setScheduleText(e.target.value)}
            placeholder={isKo ? "반복 주기 (예: 매주 월요일 오전 9시, 한 시간마다)" : "Cadence (e.g. every Monday at 9:00)"}
            data-testid="session-schedule-cadence-input"
            required
            className="h-8 rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--bg)] px-2.5 text-xs text-[var(--fg)] outline-none"
          />
          <textarea
            rows={2}
            value={promptMd}
            onChange={(e) => setPromptMd(e.target.value)}
            placeholder={isKo ? "매 회차 이 대화에서 실행할 요청" : "Prompt to run in this conversation"}
            data-testid="session-schedule-prompt-input"
            required
            className="rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--bg)] p-2 text-xs text-[var(--fg)] outline-none"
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
      )}

      {query.isPending ? (
        <p className="py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {isKo ? "예약 목록을 불러오는 중..." : "Loading schedules..."}
        </p>
      ) : query.isError ? (
        <div className="rounded-[var(--r-md)] bg-[var(--hov)] p-3 text-xs text-[var(--failed)]">
          {isKo ? "스레드 자동화를 불러오지 못했어요." : "Couldn't load thread schedules."}
        </div>
      ) : !data ? (
        <p className="py-4 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]">
          {isKo ? "이 서버에서는 대화 예약을 지원하지 않아요." : "Session schedules are unavailable on this server."}
        </p>
      ) : (
        <>
          {data.drafts.length > 0 && (
            <section className="flex flex-col gap-2" data-testid="session-schedule-drafts">
              <h4 className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                {isKo ? `확인 대기 초안 (${data.drafts.length})` : `Drafts awaiting confirmation (${data.drafts.length})`}
              </h4>
              {data.drafts.map((draft) => (
                <div
                  key={draft.id}
                  data-testid={`session-schedule-draft-${draft.id}`}
                  className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3 text-xs"
                >
                  <div className="flex items-start justify-between gap-2">
                    <span className="font-medium text-[var(--fg)]">{draft.title}</span>
                    <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-3xs)] text-[var(--needs)]">
                      {draft.state === "ready"
                        ? isKo
                          ? "확인 대기"
                          : "Ready"
                        : isKo
                          ? "시각 확인 필요"
                          : "Needs input"}
                    </span>
                  </div>
                  <p className="line-clamp-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    {draft.promptMd}
                  </p>
                  {draft.nextRunsMs.length > 0 && (
                    <div className="space-y-0.5 rounded-[var(--r-sm)] bg-[var(--s1)] px-2.5 py-1.5 text-[length:var(--t-2xs)] text-[var(--fg2)] tabular-nums">
                      <div className="font-medium text-[var(--fg3)]">
                        {isKo ? "다음 3회 예정 시각" : "Next 3 runs"}
                      </div>
                      {draft.nextRunsMs.map((ms) => (
                        <div key={ms}>{formatRunInstant(ms, locale)}</div>
                      ))}
                    </div>
                  )}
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
                    {draft.state === "ready" && draft.nextRunsMs.length > 0 && (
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
                    )}
                  </div>
                </div>
              ))}
            </section>
          )}

          {data.schedules.length === 0 && data.drafts.length === 0 ? (
            <p
              data-testid="session-schedules-empty"
              className="rounded-[var(--r-lg)] bg-[var(--card)] px-3 py-5 text-center text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              {isKo
                ? "이 대화에 연결된 반복 예약이 아직 없어요."
                : "No repeating schedules attached to this thread yet."}
            </p>
          ) : (
            <div className="flex flex-col gap-2" data-testid="session-schedules-list">
              {data.schedules.map((item) => {
                const canPause = item.allowedActions.includes("pause");
                const canResume = item.allowedActions.includes("resume");
                const canRun = item.allowedActions.includes("run");
                const canDelete = item.allowedActions.includes("delete");
                const nextMs = item.nextRunsMs[0];
                return (
                  <div
                    key={item.id}
                    data-testid={`session-schedule-item-${item.id}`}
                    className="flex flex-col gap-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3 text-xs"
                  >
                    <div className="flex items-start justify-between gap-2">
                      <span className="min-w-0 flex-1 truncate font-medium text-[var(--fg)]">
                        {item.title}
                      </span>
                      <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-3xs)] text-[var(--fg2)]">
                        {item.state === "active"
                          ? isKo
                            ? "켜짐"
                            : "Active"
                          : isKo
                            ? "일시정지"
                            : "Paused"}
                      </span>
                    </div>
                    <p className="line-clamp-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {item.promptMd}
                    </p>
                    {nextMs !== undefined && item.state === "active" && (
                      <div className="text-[length:var(--t-2xs)] text-[var(--fg2)] tabular-nums">
                        {isKo ? "다음 실행: " : "Next run: "}
                        {formatRunInstant(nextMs, locale)}
                      </div>
                    )}
                    <div className="flex flex-wrap items-center justify-end gap-1.5">
                      {canRun && (
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          disabled={busy || offline || viewOnly}
                          onClick={() => runNow.mutate(item)}
                        >
                          <Zap className="mr-1 size-3.5" aria-hidden="true" />
                          {isKo ? "지금 실행" : "Run now"}
                        </Button>
                      )}
                      {(canPause || canResume) && (
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={busy || offline || viewOnly}
                          onClick={() => togglePause.mutate(item)}
                        >
                          {item.state === "active" ? (
                            <>
                              <Pause className="mr-1 size-3.5" aria-hidden="true" />
                              {isKo ? "일시정지" : "Pause"}
                            </>
                          ) : (
                            <>
                              <Play className="mr-1 size-3.5" aria-hidden="true" />
                              {isKo ? "재개" : "Resume"}
                            </>
                          )}
                        </Button>
                      )}
                      {canDelete && (
                        <Button
                          type="button"
                          size="sm"
                          variant="ghost"
                          disabled={busy || offline || viewOnly}
                          aria-label={isKo ? "예약 삭제" : "Delete schedule"}
                          onClick={() => removeSchedule.mutate(item)}
                        >
                          <Trash2 className="size-3.5 text-[var(--failed)]" aria-hidden="true" />
                        </Button>
                      )}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </>
      )}
    </div>
  );
}
