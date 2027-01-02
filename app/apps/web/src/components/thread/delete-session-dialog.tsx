import type { Session } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { type ConfirmModalItem, NaraConfirmModalSlot } from "@/components/nara";
import {
  listSessionSchedules,
  sessionSchedulesKey,
} from "@/components/workbench/session-schedules-api";
import { useI18n } from "@/lib/i18n";
import type { useSessionActions } from "@/lib/session-actions";

const SCHEDULE_CASCADE_PREFIXES = [
  "session_has_active_schedules:",
  "schedule_revision_conflict:",
] as const;

function stripScheduleCascadePrefix(failure: string): string | null {
  for (const prefix of SCHEDULE_CASCADE_PREFIXES) {
    if (failure.startsWith(prefix)) return failure.slice(prefix.length);
  }
  return null;
}

interface DeleteScheduleSummary {
  readonly id: string;
  readonly title: string;
  readonly state: "active" | "paused";
}

function buildScheduleNotice(
  schedules: readonly DeleteScheduleSummary[],
  cascadeActive: boolean,
  isKo: boolean,
): {
  readonly heading: string;
  readonly items: readonly ConfirmModalItem[];
  readonly tone: "warning" | "info";
} | null {
  if (schedules.length === 0) return null;
  const activeCount = schedules.filter((item) => item.state === "active").length;
  const pausedCount = schedules.length - activeCount;
  const items: ConfirmModalItem[] = schedules.map((item) => ({
    id: item.id,
    label: item.title,
    stateLabel: item.state === "active" ? (isKo ? "켜짐" : "Active") : isKo ? "꺼짐" : "Paused",
  }));
  const countSummary = isKo
    ? activeCount > 0 && pausedCount > 0
      ? `켜진 예약 ${activeCount}개 · 꺼진 예약 ${pausedCount}개`
      : activeCount > 0
        ? `켜진 예약 ${activeCount}개`
        : `꺼진 예약 ${pausedCount}개`
    : activeCount > 0 && pausedCount > 0
      ? `${activeCount} active · ${pausedCount} paused`
      : activeCount > 0
        ? `${activeCount} active`
        : `${pausedCount} paused`;
  const heading = isKo
    ? cascadeActive
      ? `이 대화에 연결된 스레드 자동화(${countSummary})가 함께 삭제됩니다.`
      : `연결된 스레드 자동화(${countSummary})도 함께 정리됩니다.`
    : cascadeActive
      ? `Attached thread schedules (${countSummary}) will be permanently deleted with this thread.`
      : `Attached thread schedules (${countSummary}) will be removed with this thread.`;
  return {
    heading,
    items,
    tone: activeCount > 0 ? "warning" : "info",
  };
}

export function DeleteSessionDialog({
  session,
  title,
  actions,
  onClose,
}: {
  session: Session;
  title: string;
  actions: Pick<
    ReturnType<typeof useSessionActions>,
    "deleting" | "deleteBlocked" | "deleteSession"
  >;
  onClose: () => void;
}) {
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const [error, setError] = useState<string | null>(null);
  const [cascadeInfo, setCascadeInfo] = useState<{
    readonly revision: string;
    readonly schedules: readonly DeleteScheduleSummary[];
  } | null>(null);

  const schedulesQuery = useQuery({
    queryKey: sessionSchedulesKey(session.id),
    queryFn: ({ signal }) => listSessionSchedules(session.id, undefined, signal),
    staleTime: 10_000,
    retry: false,
  });

  const liveSchedules: readonly DeleteScheduleSummary[] =
    cascadeInfo?.schedules ??
    (schedulesQuery.data?.schedules ?? []).map((item) => ({
      id: item.id,
      title: item.title,
      state: item.state,
    }));

  const scheduleNotice = buildScheduleNotice(liveSchedules, cascadeInfo !== null, isKo);
  const retainedNote = isKo
    ? "이미 내보낸 결과물과 외부 PR·커밋 기록은 그대로 남아요."
    : "Previously exported artifacts, commits, and pull requests remain intact.";

  return (
    <NaraConfirmModalSlot
      open
      testId={`permanent-delete-dialog-${session.id}`}
      noticeTestId={
        cascadeInfo
          ? "delete-session-cascade-schedules-warning"
          : "delete-session-schedules-summary"
      }
      confirmTestId="confirm-permanent-delete-btn"
      title={t("sessionMenu.deleteTitle")}
      subject={title}
      description={t("sessionMenu.deleteBody")}
      noticeTone={scheduleNotice?.tone ?? "warning"}
      noticeHeading={scheduleNotice?.heading ?? null}
      noticeItems={scheduleNotice?.items}
      retainedNote={retainedNote}
      errorMessage={error}
      statusMessage={
        !error && actions.deleteBlocked && !actions.deleting ? actions.deleteBlocked : null
      }
      cancelLabel={t("ambient.cancel")}
      confirmLabel={
        actions.deleting
          ? t("sessionMenu.deleting")
          : cascadeInfo
            ? isKo
              ? "예약까지 함께 삭제"
              : "Delete with schedules"
            : t("sessionMenu.deleteConfirm")
      }
      cancelDisabled={actions.deleting}
      confirmDisabled={actions.deleteBlocked !== null}
      onCancel={() => {
        if (!actions.deleting) onClose();
      }}
      onConfirm={() => {
        const req = cascadeInfo
          ? { cascadeSchedules: true, expectedSchedulesRevision: cascadeInfo.revision }
          : undefined;
        void actions.deleteSession(req).then(async (failure) => {
          if (!failure) {
            onClose();
            return;
          }
          const cascadeDetail = stripScheduleCascadePrefix(failure);
          if (cascadeDetail !== null) {
            const latest = await listSessionSchedules(session.id).catch(() => null);
            if (latest?.schedulesRevision) {
              const schedules: DeleteScheduleSummary[] = latest.schedules.map((item) => ({
                id: item.id,
                title: item.title,
                state: item.state,
              }));
              setCascadeInfo({
                revision: latest.schedulesRevision,
                schedules,
              });
              setError(
                failure.startsWith("schedule_revision_conflict:")
                  ? isKo
                    ? "예약 목록이 방금 바뀌어 최신 목록으로 다시 불러왔어요. 확인 후 한 번 더 눌러 주세요."
                    : "Schedules changed; refreshed the latest list. Review and confirm again."
                  : null,
              );
              return;
            }
            setError(cascadeDetail);
            return;
          }
          setError(failure);
        });
      }}
    />
  );
}
