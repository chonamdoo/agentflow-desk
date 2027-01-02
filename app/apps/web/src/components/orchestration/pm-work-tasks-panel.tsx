import {
  sumSkillEvidenceFailureCounts,
  type WorkTaskSkillDeliveryChannel,
  type WorkTaskSkillDeliveryStatus,
  type WorkTaskSkillEvidence,
  type WorkTaskSkillEvidenceEntry,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, ListChecks, Pause, Play, RotateCcw, X } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { listQueryFailed, QueryErrorAlert } from "@/components/common/query-error-alert";
import { NaraNote, type NaraNoteTone, NaraSheet } from "@/components/nara";
import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetDescription, SheetTitle } from "@/components/ui/sheet";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  createOfflineApiError,
  isClientDisconnected,
  useClientDisconnected,
} from "@/lib/offline-guard";
import {
  fetchPmWorkTaskDetail,
  fetchPmWorkTasks,
  formatTeamTokensKo,
  formatWorkTaskElapsedKo,
  hasUnobservedField,
  hasVisibleTeamState,
  isTeamLimitStopped,
  matchesWorkTaskFilter,
  pausePmWorkTask,
  pmWorkTasksKeys,
  recordPmAnswerCountSeen,
  resolveScopedSkillEvidence,
  resumePmWorkTask,
  type SessionTeamSummary,
  summarizeTeamChildrenParts,
  summarizeWorkTasks,
  type TeamChildItem,
  type TeamChildrenCounts,
  teamMemberStatusMeta,
  teamStateMeta,
  teamStopReasonLabelKo,
  type WorkTaskFilter,
  type WorkTaskItem,
  type WorkTaskResult,
  type WorkTaskTone,
  workTaskErrorMessageKo,
  workTaskReadErrorMessageKo,
  workTaskStatusMeta,
} from "@/lib/pm-work-tasks";
import { snapshotKey, useSession } from "@/lib/queries";
import { redactSecrets } from "@/lib/redact";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { cn } from "@/lib/utils";
import { useResponsiveSnapshot, useVirtualViewport } from "@/lib/viewport";
import { useComposerStore } from "@/stores/composer";
import { draftsLocked, type SocketState, useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { UnblockLink } from "./unblock-link";

type ResultBucket = "succeeded" | "failed" | "deferred" | "missing";
type PanelWorkTaskFilter = WorkTaskFilter | ResultBucket;

const RESULT_BUCKET_META: Readonly<
  Record<ResultBucket, { readonly labelKo: string; readonly tone: WorkTaskTone }>
> = {
  succeeded: { labelKo: "성공", tone: "done" },
  failed: { labelKo: "실패", tone: "failed" },
  deferred: { labelKo: "보류", tone: "needs" },
  missing: { labelKo: "누락", tone: "needs" },
};

const SKILL_STATUS_LABEL: Readonly<Record<WorkTaskSkillDeliveryStatus, string>> = {
  delivered: "전달 확인",
  listed: "목록만 제공",
  failed: "전달 실패",
  unobservable: "미확인",
};

const SKILL_CHANNEL_LABEL: Readonly<Record<WorkTaskSkillDeliveryChannel, string>> = {
  mcp: "MCP",
  inline_body: "본문",
  staged_path: "경로",
};

const SKILL_SOURCE_LABEL: Readonly<Record<string, string>> = {
  embedded_reviewed: "내장",
  local_project: "프로젝트",
  local_user: "사용자",
  local_shared_project: "프로젝트 공유",
  local_data_dir: "앱 저장소",
  local_cross_provider_project: "프로젝트 공용",
  project_approved: "프로젝트 승인",
};

const SKILL_UNOBSERVABLE_NOTE: Readonly<Record<string, string>> = {
  skill_mcp_unattended_restricted: "이 작업은 자동 실행 중에 스킬 목록을 열 수 없어요.",
  skill_mcp_unattended_rejected: "이 작업은 자동 실행 중에 스킬 목록을 열 수 없어요.",
  skill_transport_unsupported: "이 실행 환경은 선택형 스킬을 지원하지 않아요.",
  skill_mcp_v2_unsupported: "이 실행 환경은 선택형 스킬을 지원하지 않아요.",
  skill_mcp_disabled: "선택형 스킬 조회가 꺼져 있어요.",
  auto_skills_disabled: "선택형 스킬 조회가 꺼져 있어요.",
  skill_mcp_no_tools: "도구를 쓰지 않는 작업이라 스킬 목록을 열지 않았어요.",
  skill_mcp_permission_missing: "권한을 확인하지 못해 스킬 목록을 열지 않았어요.",
  skill_mcp_v2_prepare_failed: "스킬 목록을 준비하지 못했어요.",
  catalog_unavailable: "스킬 목록을 준비하지 못했어요.",
  catalog_not_attached: "이 시도에는 스킬 목록을 연결하지 않았어요.",
  turn_cancelled: "전달을 확인하기 전에 작업이 멈췄어요.",
};

const KNOWN_COMPLETIONS = new Set(["checks", "human_choice", "human_approval"]);

interface WorkTaskEvidenceSummary {
  readonly bucket: ResultBucket;
  readonly workKindLabel: string;
  readonly completionRule: string;
  readonly completionState: string;
  readonly submitSupport: string;
  readonly submitTone: WorkTaskTone;
  readonly runRecordLabel: string | null;
  readonly nextAction: string;
  readonly reuseNote: string | null;
}

interface SkillEvidenceViewModel {
  readonly label: string;
  readonly tone: WorkTaskTone;
  readonly note: string | null;
  readonly countsText: string | null;
  readonly skills: readonly WorkTaskSkillEvidenceEntry[];
}

function sanitizeEvidenceText(raw: string): string {
  return redactSecrets(raw)
    .replace(/file:\/\/[^\s"'`)\]|,;:]+/gi, "[경로 숨김]")
    .replace(
      /(^|[^\w./-])\/(?:Users|home|tmp|var|etc|opt|private|Volumes|root|usr|srv|mnt|workspaces?|Applications|Library)\/[^\s"'`)\]|,;:]+/g,
      "$1[경로 숨김]",
    )
    .replace(/(^|[^\w./-])~\/[^\s"'`)\]|,;:]+/g, "$1[경로 숨김]")
    .replace(/(^|[^\w])[A-Za-z]:\\[^\s"'`)\]|,;:]+/g, "$1[경로 숨김]")
    .replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, "[계정 숨김]");
}

function formatSafeRequestSummary(content: Record<string, unknown>): string | null {
  for (const key of ["summary", "context"] as const) {
    const value = content[key];
    if (typeof value === "string" && value.trim().length > 0) {
      return sanitizeEvidenceText(value.trim());
    }
  }
  const hasRaw =
    (typeof content.body === "string" && content.body.trim().length > 0) ||
    (typeof content.content === "string" && content.content.trim().length > 0);
  return hasRaw ? "원문 숨김 · 대화에서 확인" : null;
}

function formatBytes(value: number | null): string | null {
  if (value === null || !Number.isFinite(value) || value < 0) return null;
  return `${Math.floor(value).toLocaleString("ko-KR")} B`;
}

function resolveResultBucket(task: WorkTaskItem): ResultBucket {
  const meta = workTaskStatusMeta(task.status, task.reason);
  if (meta.tone === "failed" || task.status === "failed") return "failed";
  if (
    task.reason === "no_result" ||
    task.reason === "provider_mcp_unsupported" ||
    task.reason === "start_unknown"
  ) {
    return "missing";
  }
  if (meta.tone === "done") {
    if (!KNOWN_COMPLETIONS.has(task.completion)) return "deferred";
    if (task.completion === "checks" && !task.runId) return "missing";
    return "succeeded";
  }
  return "deferred";
}

function resolveWorkTaskEvidence(
  task: WorkTaskItem,
  resultMissing = false,
): WorkTaskEvidenceSummary {
  const meta = workTaskStatusMeta(task.status, task.reason);
  const doneWithoutResult = resultMissing && meta.tone === "done" && task.completion !== "checks";
  const bucket = doneWithoutResult ? "missing" : resolveResultBucket(task);
  const isChecks = task.completion === "checks";
  const isChoice = task.completion === "human_choice";
  const isApproval = task.completion === "human_approval";
  const isSend = task.reason === "send" || task.reason === "send_check";

  const workKindLabel = isChecks ? "코드 작업" : isChoice || isApproval ? "비개발 작업" : "미확인";
  const completionRule = isChecks
    ? "run.done 필요"
    : isChoice
      ? "사람 선택 필요"
      : isApproval
        ? isSend
          ? "발송 별도 승인 필요"
          : "사람 승인 필요"
        : "완료 기준 미확인";

  let completionState = "확인 대기";
  if (isChecks) {
    if (meta.tone === "done") completionState = task.runId ? "run.done 충족" : "실행 기록 미수신";
    else if (bucket === "failed") completionState = "미충족";
    else if (task.reason === "start_unknown") completionState = "관측 불가";
  } else if (isChoice || isApproval) {
    if (doneWithoutResult) completionState = "결과 없음";
    else if (meta.tone === "done") completionState = isChoice ? "선택 완료" : "승인 완료";
    else if (task.reason === "provider_mcp_unsupported") completionState = "제출 불가";
    else if (task.reason === "no_result") completionState = "결과 없음";
    else if (task.reason === "result") completionState = isChoice ? "선택 대기" : "승인 대기";
    else if (isSend) completionState = "별도 승인 대기";
    else if (bucket === "failed") completionState = "미충족";
  } else {
    completionState = "미확인";
  }

  let submitSupport = "미확인";
  let submitTone: WorkTaskTone = "idle";
  if (task.reason === "provider_mcp_unsupported") {
    submitSupport = "결과 제출 불가";
    submitTone = "failed";
  } else if (task.reason === "unsupported_af_coding_provider") {
    submitSupport = "실행기 미지원";
    submitTone = "failed";
  } else if (
    task.reason === "provider_disabled" ||
    task.reason === "unknown_provider" ||
    task.reason === "provider_not_selected"
  ) {
    submitSupport = "실행기 확인 필요";
    submitTone = "needs";
  } else if (
    (isChoice || isApproval) &&
    (task.reason === "result" || (meta.tone === "done" && !doneWithoutResult))
  ) {
    submitSupport = "지원함";
    submitTone = "done";
  }

  let nextAction = "상태 확인 필요";
  if (doneWithoutResult) {
    nextAction = "결과 없음 · 직접 확인 필요";
  } else if (bucket === "failed") {
    nextAction = task.canResume ? "실패한 작업만 다시 시도" : "재시도 불가 · 사유 확인 필요";
  } else if (task.reason === "provider_mcp_unsupported") {
    nextAction = "결과 제출 불가 · 지원 실행기 필요";
  } else if (task.reason === "unsupported_af_coding_provider") {
    nextAction = "실행기 미지원 · 지원 실행기 필요";
  } else if (task.reason === "no_result") {
    nextAction = task.canResume ? "결과 없음 · 다시 시도 가능" : "결과 없음 · 직접 확인 필요";
  } else if (task.reason === "start_unknown") {
    nextAction = "시작 여부 미확인 · 중복 실행 주의";
  } else if (isSend) {
    nextAction = "발송 전 별도 승인 확인";
  } else if (task.reason === "result") {
    nextAction = isChoice ? "사람 선택 대기" : "사람 승인 대기";
  } else if (task.reason === "question") {
    nextAction = "질문 답변 대기";
  } else if (task.reason === "dependency") {
    nextAction = "선행 작업 완료 대기";
  } else if (task.reason === "estop") {
    nextAction = "비상 정지 해제 대기";
  } else if (task.reason === "host_hold" || task.reason === "slot") {
    nextAction = "실행 대기";
  } else if (task.reason === "plan_not_approved") {
    nextAction = "계획 승인 대기";
  } else if (task.reason === "run_needs_you" || task.reason === "run_blocked") {
    nextAction = "직접 확인 필요";
  } else if (task.reason === "worker_permission") {
    nextAction = "권한 확인 필요 · 고치면 이어서 시작";
  } else if (task.reason === "worker_not_attached") {
    nextAction = "작업자가 붙지 못한 이유 확인 필요";
  } else if (bucket === "succeeded") {
    nextAction = "완료 기준 충족 · 실제 사용 여부는 별도 확인";
  } else if (meta.tone === "running") {
    nextAction = "진행 중 · 완료 기준 대기";
  } else if (task.status === "paused") {
    nextAction = task.canResume ? "멈춤 · 이어 가기 가능" : "멈춤 · 상태 확인 필요";
  }

  return {
    bucket,
    workKindLabel,
    completionRule,
    completionState,
    submitSupport,
    submitTone,
    runRecordLabel: isChecks ? (task.runId ? "실행 기록 있음" : "실행 기록 미수신") : null,
    nextAction,
    reuseNote:
      bucket === "failed" || task.attempt > 1
        ? `시도 ${task.attempt} 기준 · 이전 시도의 성공은 재사용하지 않습니다.`
        : bucket === "missing"
          ? "결과 없는 작업과 미검증 요약은 완료로 세지 않습니다."
          : null,
  };
}

function toSkillEvidenceViewModel(
  evidence: WorkTaskSkillEvidence | null,
  options: {
    readonly isChecks: boolean;
    readonly connectionStale: boolean;
    readonly readError?: boolean;
  },
): SkillEvidenceViewModel {
  if (!evidence) {
    return {
      label: "미확인",
      tone: "idle",
      note: options.readError
        ? "최신 기록을 불러오지 못했어요."
        : options.connectionStale
          ? "최신 기록을 확인하고 있어요."
          : options.isChecks
            ? "코드 작업은 실행 기록에서 확인하세요."
            : "이 시도의 전달 기록이 없어요.",
      countsText: null,
      skills: [],
    };
  }

  const failureCount = sumSkillEvidenceFailureCounts(evidence.counts);
  let label = "미확인";
  let tone: WorkTaskTone = "idle";
  let note: string | null = null;

  if (evidence.status === "delivered") {
    label = "전달 확인";
    tone = "done";
    note = "작업자에게 본문을 보냈어요.";
  } else if (evidence.status === "listed") {
    label = "목록만 제공";
    tone = "needs";
    note = "스킬 목록을 보냈어요.";
  } else if (evidence.status === "failed") {
    label = "전달 실패";
    tone = "failed";
    note = "요청이 거절되었거나 전달 중 오류가 발생했어요.";
  } else if (evidence.revokedWithPendingReads) {
    note = "전달을 확인하기 전에 연결이 끝났어요.";
  } else {
    note =
      (evidence.reason ? SKILL_UNOBSERVABLE_NOTE[evidence.reason] : undefined) ??
      "스킬 전달 여부를 확인할 수 없어요.";
  }

  const countParts: string[] = [];
  if (evidence.counts.listAllowedCount > 0)
    countParts.push(`목록 ${evidence.counts.listAllowedCount}`);
  if (evidence.counts.bodyDeliveredAllowedCount > 0) {
    countParts.push(`본문 ${evidence.counts.bodyDeliveredAllowedCount}`);
  }
  if (evidence.counts.refDeliveredAllowedCount > 0) {
    countParts.push(`참고 ${evidence.counts.refDeliveredAllowedCount}`);
  }
  if (failureCount > 0) countParts.push(`거절·미일치 ${failureCount}`);
  if (evidence.counts.pendingReadCount > 0)
    countParts.push(`대기 ${evidence.counts.pendingReadCount}`);
  if (evidence.eventsTruncated) countParts.push("기록 일부 생략");

  return {
    label,
    tone,
    note,
    countsText: countParts.length > 0 ? countParts.join(" · ") : null,
    skills: evidence.skills,
  };
}

function SkillEvidenceSection({
  evidence,
  isChecks,
  connectionStale,
  readError = false,
  testId,
  compact = false,
}: {
  evidence: WorkTaskSkillEvidence | null;
  isChecks: boolean;
  connectionStale: boolean;
  readError?: boolean;
  testId: string;
  compact?: boolean;
}) {
  const model = toSkillEvidenceViewModel(evidence, { isChecks, connectionStale, readError });
  const selectiveUnsupported = Boolean(
    evidence &&
      (evidence.reason === "skill_transport_unsupported" ||
        evidence.reason === "skill_mcp_v2_unsupported"),
  );

  return (
    <div data-testid={testId} className="space-y-1 text-[length:var(--t-3xs)]">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="text-[var(--fg3,var(--muted-foreground))]">스킬 근거</span>
        <span className={cn("font-medium", statusTextToneClass(model.tone))}>{model.label}</span>
        {selectiveUnsupported ? (
          <span
            data-testid="pm-skill-selective-unsupported"
            className="rounded-[var(--r-pill)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-1.5 py-0.5 text-[var(--fg2,var(--muted-foreground))]"
          >
            선택형 미지원
          </span>
        ) : null}
        <span className="text-[var(--fg3,var(--muted-foreground))]">읽음 미확인</span>
      </div>
      {model.note ? (
        <p className="break-words text-[var(--fg3,var(--muted-foreground))]">{model.note}</p>
      ) : null}
      {model.countsText ? (
        <p className="break-words tabular-nums text-[var(--fg2,var(--muted-foreground))]">
          {model.countsText}
        </p>
      ) : null}
      {!compact && model.skills.length > 0 ? (
        <ul className="space-y-1 pt-0.5">
          {model.skills.map((skill) => {
            const bodyDelivered = skill.bodyStatus === "delivered";
            const refDelivered = skill.referenceStatus === "delivered";
            const sentInline =
              skill.deliveryChannel === "inline_body" && skill.bodyDeliveredToWorker;
            const bodyBytes = bodyDelivered ? formatBytes(skill.bodyBytes) : null;
            const refBytes = refDelivered ? formatBytes(skill.referenceBytes) : null;
            const metaParts = [
              skill.missing ? "누락" : SKILL_STATUS_LABEL[skill.status],
              ...(skill.deliveryChannel ? [SKILL_CHANNEL_LABEL[skill.deliveryChannel]] : []),
              ...(sentInline ? ["본문 직접 전달"] : []),
              ...((bodyDelivered || sentInline) && skill.source
                ? [SKILL_SOURCE_LABEL[skill.source] ?? skill.source]
                : []),
              ...((bodyDelivered || sentInline) && skill.version ? [skill.version] : []),
              ...(bodyDelivered && skill.approvalVersion ? [`승인 v${skill.approvalVersion}`] : []),
              ...(bodyBytes ? [bodyBytes] : []),
              ...(refBytes ? [`참고 ${refBytes}`] : []),
              ...(skill.truncated ? ["일부 생략"] : []),
              ...((skill.missing || skill.status === "failed") && skill.reason
                ? [`사유 ${skill.reason}`]
                : []),
            ];
            return (
              <li
                key={`${skill.skillId}-${skill.deliveryChannel ?? "unknown"}-${skill.status}`}
                className="flex flex-wrap items-baseline gap-x-1.5 gap-y-0.5 rounded-[var(--r-sm)] bg-[var(--s2,var(--muted))] px-1.5 py-1"
              >
                <span className="font-medium text-[var(--fg,var(--foreground))]">
                  {skill.skillId}
                </span>
                <span className="break-words text-[var(--fg2,var(--muted-foreground))]">
                  {metaParts.join(" · ")}
                </span>
              </li>
            );
          })}
        </ul>
      ) : null}
    </div>
  );
}

function summarizeResultBuckets(tasks: readonly WorkTaskItem[]) {
  const counts = {
    required: tasks.length,
    succeeded: 0,
    failed: 0,
    deferred: 0,
    missing: 0,
    sum: 0,
    allComplete: false,
  };
  for (const task of tasks) {
    counts[resolveResultBucket(task)] += 1;
  }
  counts.sum = counts.succeeded + counts.failed + counts.deferred + counts.missing;
  counts.allComplete =
    counts.required > 0 &&
    counts.sum === counts.required &&
    counts.succeeded === counts.required &&
    counts.failed === 0 &&
    counts.deferred === 0 &&
    counts.missing === 0;
  return counts;
}

function splitApprovedPlans(tasks: readonly WorkTaskItem[]) {
  const approved = tasks.filter((task) => task.reason !== "plan_not_approved");
  const currentBatchId = approved.at(-1)?.batchId;
  return {
    current: approved.filter((task) => task.batchId === currentBatchId),
    earlier: approved.filter((task) => task.batchId !== currentBatchId),
  };
}

function matchesPanelFilter(task: WorkTaskItem, filter: PanelWorkTaskFilter): boolean {
  if (filter === "all" || filter === "needs_review" || filter === "running") {
    return matchesWorkTaskFilter(task, filter);
  }
  return resolveResultBucket(task) === filter;
}

function resolveConnectionNotice(input: {
  offline: boolean;
  socket: SocketState;
  hostOriginExpired: boolean;
  connectionPeriod: number;
  lastHealthyAt: number | null;
}): { tone: NaraNoteTone; title: string; reason: string } | null {
  if (input.hostOriginExpired) {
    return {
      tone: "failed",
      title: "다시 인증이 필요해요",
      reason: "연결이 만료되어 최신 작업 상태를 갱신할 수 없어요.",
    };
  }
  if (
    input.offline ||
    (input.socket === "closed" && (input.connectionPeriod > 0 || input.lastHealthyAt !== null))
  ) {
    return {
      tone: "offline",
      title: "연결이 끊겼어요",
      reason: "마지막 기록을 보여 주고 있어요. 다시 연결되면 최신 상태로 갱신돼요.",
    };
  }
  if (input.socket === "connecting" && input.connectionPeriod > 0) {
    return {
      tone: "info",
      title: "다시 연결하는 중이에요",
      reason: "재연결 뒤 최신 작업 결과와 시도를 다시 확인해요.",
    };
  }
  return null;
}

function statusToneClass(tone: WorkTaskTone): string {
  if (tone === "needs") {
    return "border-[var(--needs,var(--status-waiting))]/40 bg-[var(--needs,var(--status-waiting))]/10 text-[var(--needs,var(--status-waiting))]";
  }
  if (tone === "running") {
    return "border-[var(--running,var(--status-running))]/40 bg-[var(--running,var(--status-running))]/10 text-[var(--running,var(--status-running))]";
  }
  if (tone === "done") {
    return "border-[var(--done,var(--status-done))]/40 bg-[var(--done,var(--status-done))]/10 text-[var(--done,var(--status-done))]";
  }
  if (tone === "failed") {
    return "border-[var(--failed,var(--status-failed))]/40 bg-[var(--failed,var(--status-failed))]/10 text-[var(--failed,var(--status-failed))]";
  }
  return "border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--fg2,var(--muted-foreground))]";
}

function statusTextToneClass(tone: WorkTaskTone): string {
  if (tone === "needs") return "text-[var(--needs,var(--status-waiting))]";
  if (tone === "running") return "text-[var(--running,var(--status-running))]";
  if (tone === "done") return "text-[var(--done,var(--status-done))]";
  if (tone === "failed") return "text-[var(--failed,var(--status-failed))]";
  return "text-[var(--fg2,var(--muted-foreground))]";
}

function PmTeamSummaryCard({
  sessionId,
  team,
  childrenCounts,
  unobserved,
  locked,
}: {
  sessionId: string;
  team: SessionTeamSummary | null | undefined;
  childrenCounts: TeamChildrenCounts | null | undefined;
  unobserved: readonly string[] | undefined;
  locked: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const [continuing, setContinuing] = useState(false);
  const [continueError, setContinueError] = useState<string | null>(null);
  const activeSessionRef = useRef<string | null>(sessionId);
  activeSessionRef.current = sessionId;
  const bindCardRef = useCallback(
    (node: HTMLDivElement | null) => {
      activeSessionRef.current = node ? sessionId : null;
      return () => {
        activeSessionRef.current = null;
      };
    },
    [sessionId],
  );
  const visible = hasVisibleTeamState({ team, children: childrenCounts, unobserved });
  if (!visible) return null;

  const stateMeta = team
    ? teamStateMeta(team.state)
    : { labelKo: "확인할 수 없음", tone: "needs" as const };
  const stopLabel = team ? teamStopReasonLabelKo(team.stopReason) : null;
  const memberParts = summarizeTeamChildrenParts(childrenCounts, unobserved);
  const limitStopped = isTeamLimitStopped(team);

  const handleContinue = async () => {
    if (locked || continuing) return;
    const targetSessionId = sessionId;
    setContinueError(null);
    if (client.restartResume) {
      setContinuing(true);
      try {
        await client.restartResume.resume(targetSessionId);
        if (activeSessionRef.current !== targetSessionId) return;
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.list(targetSessionId) }),
          queryClient.invalidateQueries({ queryKey: snapshotKey }),
          queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] }),
        ]);
        return;
      } catch (err) {
        if (activeSessionRef.current !== targetSessionId) return;
        setContinueError(err instanceof Error ? err.message : "이어 하기에 실패했어요.");
        return;
      } finally {
        if (activeSessionRef.current === targetSessionId) {
          setContinuing(false);
        }
      }
    }
    if (activeSessionRef.current !== targetSessionId) return;
    useComposerStore.getState().focus();
  };

  return (
    <div
      ref={bindCardRef}
      data-testid="pm-team-summary-card"
      className="mb-2 space-y-1.5 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] p-2.5"
    >
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <span className="text-[length:var(--t-2xs)] font-semibold text-[var(--fg,var(--foreground))]">
          팀 현황
        </span>
        <div className="flex flex-wrap items-center gap-1">
          <span
            data-testid="pm-team-state-badge"
            className={cn(
              "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 text-[length:var(--t-3xs)] font-medium",
              statusToneClass(stateMeta.tone),
            )}
          >
            {stateMeta.labelKo}
          </span>
          {stopLabel ? (
            <span
              data-testid="pm-team-stop-reason"
              className="inline-flex shrink-0 items-center rounded-[var(--r-pill)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] px-2 py-0.5 text-[length:var(--t-3xs)] text-[var(--fg2,var(--muted-foreground))]"
            >
              {stopLabel}
            </span>
          ) : null}
        </div>
      </div>
      {memberParts.length > 0 ? (
        <p
          data-testid="pm-team-children-counts"
          className="break-words text-[length:var(--t-3xs)] tabular-nums text-[var(--fg2,var(--muted-foreground))]"
        >
          팀원 · {memberParts.join(" · ")}
        </p>
      ) : null}
      {team ? (
        <p
          data-testid="pm-team-usage"
          className="break-words text-[length:var(--t-3xs)] tabular-nums text-[var(--fg3,var(--muted-foreground))]"
        >
          {formatTeamTokensKo(team)}
        </p>
      ) : null}
      {limitStopped ? (
        <div className="pt-1">
          <Button
            type="button"
            size="xs"
            variant="default"
            data-testid="pm-team-continue-btn"
            disabled={locked || continuing}
            onClick={() => void handleContinue()}
            className="min-h-8 pointer-coarse:min-h-11"
          >
            <Play className="size-3" aria-hidden="true" />
            {continuing ? "이어 하는 중…" : "이어 하기"}
          </Button>
        </div>
      ) : null}
      {continueError ? (
        <p role="alert" className="text-[length:var(--t-3xs)] text-[var(--failed)]">
          {continueError}
        </p>
      ) : null}
    </div>
  );
}

function TeamMembersDetailSection({
  taskId,
  team,
  childrenCounts,
  unobserved,
  childItems,
}: {
  taskId: string;
  team: SessionTeamSummary | null | undefined;
  childrenCounts: TeamChildrenCounts | null | undefined;
  unobserved: readonly string[] | undefined;
  childItems: readonly TeamChildItem[] | undefined;
}) {
  const members = childItems ?? [];
  const hasTeam = hasVisibleTeamState({ team, children: childrenCounts, unobserved });
  if (!hasTeam && members.length === 0) return null;

  const stateMeta = team ? teamStateMeta(team.state) : null;
  const stopLabel = team ? teamStopReasonLabelKo(team.stopReason) : null;
  const countParts = summarizeTeamChildrenParts(childrenCounts, unobserved);

  return (
    <div
      data-testid={`pm-work-task-team-members-${taskId}`}
      className="space-y-1.5 border-t border-[var(--line,var(--border))] pt-2"
    >
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <p className="font-medium text-[var(--fg,var(--foreground))]">팀원</p>
        <div className="flex flex-wrap items-center gap-1">
          {stateMeta ? (
            <span
              className={cn(
                "inline-flex items-center rounded-[var(--r-pill)] border px-1.5 py-0.5 text-[length:var(--t-3xs)] font-medium",
                statusToneClass(stateMeta.tone),
              )}
            >
              {stateMeta.labelKo}
            </span>
          ) : null}
          {stopLabel ? (
            <span className="text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
              {stopLabel}
            </span>
          ) : null}
        </div>
      </div>
      {countParts.length > 0 ? (
        <p className="break-words text-[length:var(--t-3xs)] tabular-nums text-[var(--fg2,var(--muted-foreground))]">
          {countParts.join(" · ")}
        </p>
      ) : null}
      {team ? (
        <p className="break-words text-[length:var(--t-3xs)] tabular-nums text-[var(--fg3,var(--muted-foreground))]">
          {formatTeamTokensKo(team)}
        </p>
      ) : null}
      {members.length > 0 ? (
        <ul className="space-y-1">
          {members.map((member) => {
            const mMeta = teamMemberStatusMeta(member);
            const title = sanitizeEvidenceText(member.title || member.role || member.id);
            const summary = member.summary ? sanitizeEvidenceText(member.summary) : null;
            return (
              <li
                key={member.id}
                data-testid={`pm-team-member-${member.id}`}
                data-unconfirmed={member.unconfirmed ? "true" : "false"}
                className={cn(
                  "space-y-0.5 rounded-[var(--r-sm)] bg-[var(--s2,var(--muted))] px-2 py-1.5 text-[length:var(--t-3xs)]",
                  member.parentId && "ml-3",
                )}
              >
                <div className="flex flex-wrap items-center justify-between gap-1.5">
                  <span className="min-w-0 flex-1 break-words font-medium text-[var(--fg,var(--foreground))]">
                    {title}
                    {member.role && member.title ? ` · ${sanitizeEvidenceText(member.role)}` : ""}
                  </span>
                  <span
                    className={cn(
                      "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-1.5 py-0.5 font-medium",
                      statusToneClass(mMeta.tone),
                    )}
                  >
                    {mMeta.labelKo}
                  </span>
                </div>
                {summary ? (
                  <p className="break-words text-[var(--fg2,var(--muted-foreground))]">{summary}</p>
                ) : null}
                {member.model || member.totalTokens !== null ? (
                  <p className="break-words tabular-nums text-[var(--fg3,var(--muted-foreground))]">
                    {[
                      ...(member.model ? [sanitizeEvidenceText(member.model)] : []),
                      ...(member.totalTokens !== null
                        ? [`${member.totalTokens.toLocaleString("ko-KR")} 토큰`]
                        : []),
                    ].join(" · ")}
                  </p>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
    </div>
  );
}

function ResultsSummaryCard({ tasks }: { tasks: readonly WorkTaskItem[] }) {
  const { current, earlier } = splitApprovedPlans(tasks);
  const counts = summarizeResultBuckets(current);
  const earlierCounts = summarizeResultBuckets(earlier);
  const hasEarlier = earlier.length > 0;
  const gateLabel = hasEarlier ? "최근 계획 완료" : "전체 완료";
  const cells: readonly {
    readonly key: "required" | ResultBucket;
    readonly label: string;
    readonly value: number;
    readonly tone: WorkTaskTone;
  }[] = [
    { key: "required", label: "필수", value: counts.required, tone: "idle" },
    { key: "succeeded", label: "성공", value: counts.succeeded, tone: "done" },
    {
      key: "failed",
      label: "실패",
      value: counts.failed,
      tone: counts.failed > 0 ? "failed" : "idle",
    },
    {
      key: "deferred",
      label: "보류",
      value: counts.deferred,
      tone: counts.deferred > 0 ? "needs" : "idle",
    },
    {
      key: "missing",
      label: "누락",
      value: counts.missing,
      tone: counts.missing > 0 ? "needs" : "idle",
    },
  ];
  const sumNote =
    counts.sum === counts.required
      ? `합계 ${counts.sum} / 필수 ${counts.required} · 코드 작업은 run.done, 비개발 작업은 사람 선택·승인으로 구분합니다.`
      : `합계 불일치 (${counts.sum} / 필수 ${counts.required})`;

  if (current.length === 0) return null;

  return (
    <div
      data-testid="pm-results-summary-card"
      className="mb-2 space-y-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] p-2.5"
    >
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <span className="text-[length:var(--t-2xs)] font-semibold text-[var(--fg,var(--foreground))]">
          작업 결과와 근거
        </span>
        <span
          data-testid="pm-results-overall-gate"
          className={cn(
            "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 text-[length:var(--t-3xs)] font-medium",
            statusToneClass(counts.allComplete ? "done" : "needs"),
          )}
        >
          {counts.allComplete ? gateLabel : `${gateLabel} 아님`}
        </span>
      </div>
      <div
        data-testid="pm-results-totals"
        className="grid grid-cols-[repeat(auto-fit,minmax(46px,1fr))] gap-1"
      >
        {cells.map((cell) => (
          <div
            key={cell.key}
            data-testid={`pm-results-total-${cell.key}`}
            className="flex min-w-0 flex-col gap-0.5 rounded-[var(--r-sm)] bg-[var(--s2,var(--muted))] px-1.5 py-1"
          >
            <span className="truncate text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
              {cell.label}
            </span>
            <strong
              className={cn(
                "text-[length:var(--t-ui)] font-semibold tabular-nums",
                statusTextToneClass(cell.tone),
              )}
            >
              {cell.value}
            </strong>
          </div>
        ))}
      </div>
      <p className="break-words text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
        {sumNote} 결과 없는 작업과 미검증 요약은 완료로 세지 않습니다.
      </p>
      {hasEarlier ? (
        <p
          data-testid="pm-results-earlier-plans"
          className="break-words text-[length:var(--t-3xs)] text-[var(--fg2,var(--muted-foreground))]"
        >
          이전 계획은 따로 셌어요. 성공 {earlierCounts.succeeded} · 실패 {earlierCounts.failed} ·
          보류 {earlierCounts.deferred} · 누락 {earlierCounts.missing}
        </p>
      ) : null}
    </div>
  );
}

export function WorkTaskEvidenceCard({
  task,
  result,
  scopeMatches,
  connectionStale,
  readError = false,
}: {
  task: WorkTaskItem;
  result: WorkTaskResult | null;
  scopeMatches: boolean;
  connectionStale: boolean;
  readError?: boolean;
}) {
  const detailUnverified = !scopeMatches || readError;
  const resultMissing =
    !detailUnverified &&
    (!result || (task.completion === "human_choice" && result.type === "result" && !result.choice));
  const evidence = resolveWorkTaskEvidence(task, resultMissing);
  const bucketMeta = RESULT_BUCKET_META[evidence.bucket];
  const isChecks = task.completion === "checks";
  const effectiveStale = connectionStale || readError;
  const scopedSkillEvidence = resolveScopedSkillEvidence({
    evidence: task.skillEvidence,
    expectedAttempt: task.attempt,
    expectedSessionId: task.sessionId,
    completion: task.completion,
    scopeMatches,
    connectionStale: effectiveStale,
  });
  const sourceParts = [
    task.provider,
    ...(task.model ? [sanitizeEvidenceText(task.model)] : []),
    `시도 ${task.attempt}`,
  ];
  const completionStateLabel = detailUnverified ? "미확인" : evidence.completionState;
  const resultLabel = detailUnverified ? "미확인" : bucketMeta.labelKo;
  const resultTone = detailUnverified ? "idle" : bucketMeta.tone;
  const nextActionLabel = detailUnverified
    ? readError
      ? "최신 기록을 불러오지 못했어요."
      : "최신 결과를 확인해 주세요."
    : evidence.nextAction;

  return (
    <div data-testid={`pm-result-evidence-${task.id}`} className="space-y-1.5">
      <p className="font-medium text-[var(--fg,var(--foreground))]">확인 근거</p>
      <dl className="grid grid-cols-[minmax(60px,auto)_minmax(0,1fr)] gap-x-2 gap-y-0.5 text-[length:var(--t-3xs)]">
        <dt className="text-[var(--fg3,var(--muted-foreground))]">완료 기준</dt>
        <dd className="break-words text-[var(--fg,var(--foreground))]">
          {evidence.completionRule} · {completionStateLabel}
        </dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">제출 지원</dt>
        <dd className={cn("break-words font-medium", statusTextToneClass(evidence.submitTone))}>
          {evidence.submitSupport}
        </dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">실행 결과</dt>
        <dd className={cn("break-words font-medium", statusTextToneClass(resultTone))}>
          {resultLabel}
          {!detailUnverified && evidence.runRecordLabel ? ` · ${evidence.runRecordLabel}` : ""}
        </dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">출처</dt>
        <dd className="break-words text-[var(--fg2,var(--muted-foreground))]">
          {sourceParts.join(" · ")}
        </dd>
        <dt className="text-[var(--fg3,var(--muted-foreground))]">다음 조치</dt>
        <dd className="break-words text-[var(--fg,var(--foreground))]">{nextActionLabel}</dd>
      </dl>
      <SkillEvidenceSection
        evidence={scopedSkillEvidence}
        isChecks={isChecks}
        connectionStale={effectiveStale}
        readError={readError}
        testId={`pm-result-skill-evidence-${task.id}`}
      />
      {evidence.reuseNote ? (
        <p className="break-words text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
          {evidence.reuseNote}
        </p>
      ) : null}
    </div>
  );
}

function WorkTaskDetailBody({
  sessionId,
  expectedTask,
  scopeMatches,
  connectionStale,
  onOpenTask,
}: {
  sessionId: string;
  expectedTask: WorkTaskItem;
  scopeMatches: boolean;
  connectionStale: boolean;
  onOpenTask: () => void;
}) {
  const detailQuery = useQuery({
    queryKey: pmWorkTasksKeys.detail(sessionId, expectedTask.id),
    queryFn: ({ signal }) => fetchPmWorkTaskDetail(sessionId, expectedTask.id, signal),
    retry: false,
  });

  if (detailQuery.isLoading) {
    return (
      <p className="text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]">
        자세히 불러오는 중이에요…
      </p>
    );
  }
  if (!detailQuery.data) {
    return (
      <div
        data-testid={`pm-work-task-detail-${expectedTask.id}`}
        className="space-y-2 rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] p-2.5 text-[length:var(--t-2xs)] text-[var(--fg2,var(--muted-foreground))]"
      >
        <p role="alert" className="text-[var(--failed,var(--status-failed))]">
          {workTaskReadErrorMessageKo(detailQuery.error)}
        </p>
        <SkillEvidenceSection
          evidence={null}
          isChecks={expectedTask.completion === "checks"}
          connectionStale={connectionStale || detailQuery.isFetching || detailQuery.isError}
          readError={detailQuery.isError}
          testId={`pm-result-skill-evidence-${expectedTask.id}`}
        />
      </div>
    );
  }

  const { task: detailTask, request, result, attempts, childItems } = detailQuery.data;
  const requestSummary = request ? formatSafeRequestSummary(request.content) : null;
  const resultSummary = result ? formatSafeRequestSummary(result.content) : null;
  const isChecks = detailTask.completion === "checks";
  const detailScopeMatches =
    scopeMatches &&
    detailTask.id === expectedTask.id &&
    detailTask.batchId === expectedTask.batchId &&
    detailTask.attempt === expectedTask.attempt &&
    detailTask.sessionId === expectedTask.sessionId;
  if (!detailScopeMatches) {
    return (
      <p role="status" className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
        작업이 바뀌었어요. 최신 결과를 확인해 주세요.
      </p>
    );
  }
  const effectiveStale = connectionStale || detailQuery.isFetching || detailQuery.isError;

  return (
    <div
      data-testid={`pm-work-task-detail-${expectedTask.id}`}
      className="space-y-2 rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-[var(--paper,var(--background))] p-2.5 text-[length:var(--t-2xs)] text-[var(--fg2,var(--muted-foreground))]"
    >
      {detailQuery.isError ? (
        <p role="alert" className="text-[var(--failed,var(--status-failed))]">
          {workTaskReadErrorMessageKo(detailQuery.error)}
        </p>
      ) : null}
      <WorkTaskEvidenceCard
        task={detailTask}
        result={result ?? null}
        scopeMatches={detailScopeMatches}
        connectionStale={effectiveStale}
        readError={detailQuery.isError}
      />

      <TeamMembersDetailSection
        taskId={expectedTask.id}
        team={detailTask.team}
        childrenCounts={detailTask.children}
        unobserved={detailTask.unobserved}
        childItems={childItems}
      />

      {request ? (
        <div className="space-y-0.5 border-t border-[var(--line,var(--border))] pt-2">
          <p className="font-medium text-[var(--fg,var(--foreground))]">
            {sanitizeEvidenceText(request.title)}
          </p>
          {requestSummary ? <p className="break-words">{requestSummary}</p> : null}
        </div>
      ) : null}
      {result ? (
        <div className="space-y-0.5 border-t border-[var(--line,var(--border))] pt-2">
          <p className="font-medium text-[var(--fg,var(--foreground))]">
            {result.choice
              ? `고른 항목: ${sanitizeEvidenceText(result.choice.title)}`
              : sanitizeEvidenceText(result.title)}
          </p>
          {resultSummary ? <p className="break-words">{resultSummary}</p> : null}
        </div>
      ) : null}
      {attempts && attempts.length > 0 ? (
        <div
          data-testid={`pm-work-task-attempts-${expectedTask.id}`}
          className="space-y-1 border-t border-[var(--line,var(--border))] pt-2"
        >
          <p className="font-medium text-[var(--fg,var(--foreground))]">지난 시도</p>
          <ul className="space-y-1.5">
            {attempts.map((attempt) => {
              const meta = workTaskStatusMeta(attempt.status, attempt.reason);
              const attemptEvidence = resolveScopedSkillEvidence({
                evidence: attempt.skillEvidence,
                expectedAttempt: attempt.attempt,
                expectedSessionId: attempt.sessionId,
                completion: detailTask.completion,
                scopeMatches: detailScopeMatches,
                connectionStale: effectiveStale,
              });
              return (
                <li
                  key={`${attempt.attempt}-${attempt.sessionId ?? "none"}`}
                  className="space-y-0.5"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <span className="tabular-nums">
                      {attempt.attempt}번째 · {meta.labelKo}
                    </span>
                    {attempt.sessionId ? (
                      <Link
                        to="/sessions/$sessionId"
                        params={{ sessionId: attempt.sessionId }}
                        onClick={onOpenTask}
                        className="text-[var(--fg,var(--foreground))] underline underline-offset-2"
                      >
                        대화 보기
                      </Link>
                    ) : null}
                  </div>
                  <SkillEvidenceSection
                    evidence={attemptEvidence}
                    isChecks={isChecks}
                    connectionStale={effectiveStale}
                    readError={detailQuery.isError}
                    testId={`pm-work-task-attempt-evidence-${expectedTask.id}-${attempt.attempt}`}
                    compact
                  />
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}
    </div>
  );
}

function WorkTaskRow({
  sessionId,
  projectId,
  task,
  active,
  compact,
  locked,
  scopeMatches,
  connectionStale,
  busyTaskId,
  expanded,
  onOpenTask,
  onToggleDetail,
  onPause,
  onResume,
}: {
  sessionId: string;
  projectId: string;
  task: WorkTaskItem;
  active: boolean;
  compact: boolean;
  locked: boolean;
  scopeMatches: boolean;
  connectionStale: boolean;
  busyTaskId: string | null;
  expanded: boolean;
  onOpenTask: () => void;
  onToggleDetail: () => void;
  onPause: () => void;
  onResume: () => void;
}) {
  const meta = workTaskStatusMeta(task.status, task.reason);
  const evidence = resolveWorkTaskEvidence(task);
  const bucketMeta = RESULT_BUCKET_META[evidence.bucket];
  const elapsed = formatWorkTaskElapsedKo(task.elapsedMs);
  const busy = busyTaskId === task.id;
  const disabled = locked || busyTaskId !== null;
  const isRetryFailed = meta.tone === "failed";
  const limitStopped = isTeamLimitStopped(task.team);
  const teamState = task.team ? teamStateMeta(task.team.state) : null;
  const teamStopLabel = task.team ? teamStopReasonLabelKo(task.team.stopReason) : null;
  const teamMemberParts = summarizeTeamChildrenParts(task.children, task.unobserved);
  const unobservedTodo = hasUnobservedField(task.unobserved, "todo");
  const unobservedFiles = hasUnobservedField(task.unobserved, "changedFiles");
  const safeTitle = sanitizeEvidenceText(task.title);
  const safeActivity = task.activity ? sanitizeEvidenceText(task.activity) : null;

  return (
    <li
      data-testid={`pm-work-task-row-${task.id}`}
      data-active={active ? "true" : "false"}
      className={cn(
        "min-w-0 space-y-2 border-b border-[var(--line,var(--border))] last:border-b-0",
        compact
          ? "rounded-[var(--r-md)] px-2 py-2.5 transition-colors hover:bg-[var(--hov)]"
          : "rounded-[var(--r-md)] border bg-[var(--paper,var(--background))] p-2.5",
        active && "bg-[var(--sel)]",
      )}
    >
      <div
        className={cn(
          "flex min-w-0 flex-col gap-1.5",
          !compact && "sm:flex-row sm:items-start sm:justify-between",
        )}
      >
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex min-w-0 items-center justify-between gap-2">
            {task.sessionId ? (
              <Link
                to="/sessions/$sessionId"
                params={{ sessionId: task.sessionId }}
                data-testid={`pm-work-task-open-${task.id}`}
                aria-current={active ? "page" : undefined}
                onClick={onOpenTask}
                className="nara-focus-inset min-w-0 flex-1 truncate rounded-[var(--r-sm)] text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))] hover:underline"
              >
                {safeTitle}
              </Link>
            ) : (
              <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg,var(--foreground))]">
                {safeTitle}
              </span>
            )}
            <span
              data-testid={`pm-work-task-status-${task.id}`}
              className={cn(
                "inline-flex shrink-0 items-center rounded-[var(--r-pill)] border px-2 py-0.5 text-[length:var(--t-3xs)] font-medium",
                statusToneClass(meta.tone),
              )}
            >
              {meta.labelKo}
            </span>
          </div>
          {safeActivity ? (
            <p className="line-clamp-2 break-words text-[length:var(--t-2xs)] text-[var(--fg2,var(--muted-foreground))]">
              {safeActivity}
            </p>
          ) : null}
          <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]">
            <span data-testid={`pm-work-task-provider-${task.id}`}>{task.provider}</span>
            <span>{evidence.workKindLabel}</span>
            <span className="tabular-nums">시도 {task.attempt}</span>
            <span
              data-testid={`pm-result-outcome-${task.id}`}
              className={cn("font-medium", statusTextToneClass(bucketMeta.tone))}
            >
              결과 {bucketMeta.labelKo}
            </span>
            {evidence.submitTone !== "idle" ? (
              <span className={cn("font-medium", statusTextToneClass(evidence.submitTone))}>
                {evidence.submitSupport}
              </span>
            ) : null}
            {task.todo ? (
              <span className="tabular-nums">
                할 일 {task.todo.done}/{task.todo.total}
              </span>
            ) : unobservedTodo ? (
              <span data-testid={`pm-work-task-unobserved-todo-${task.id}`}>
                할 일 확인할 수 없음
              </span>
            ) : null}
            {elapsed ? <span className="tabular-nums">{elapsed}</span> : null}
            {task.changedFiles !== null ? (
              <span className="tabular-nums">바뀐 파일 {task.changedFiles}</span>
            ) : unobservedFiles ? (
              <span data-testid={`pm-work-task-unobserved-files-${task.id}`}>
                바뀐 파일 확인할 수 없음
              </span>
            ) : null}
            {teamState || teamMemberParts.length > 0 ? (
              <span
                data-testid={`pm-work-task-team-${task.id}`}
                className={cn(
                  "break-words font-medium",
                  teamState ? statusTextToneClass(teamState.tone) : "text-[var(--needs)]",
                )}
              >
                {[
                  ...(teamState ? [teamState.labelKo] : ["팀원"]),
                  ...(teamStopLabel ? [teamStopLabel] : []),
                  ...teamMemberParts,
                ].join(" · ")}
              </span>
            ) : null}
            {task.waitingFor.length > 0 ? (
              <span className="break-words">
                기다림: {task.waitingFor.map((item) => sanitizeEvidenceText(item.title)).join(", ")}
              </span>
            ) : null}
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-1">
          {limitStopped ? (
            (() => {
              const continueBlockedReason = !task.canResume
                ? task.status === "needs_review"
                  ? "먼저 확인 요청에 답해야 이어 할 수 있어요"
                  : task.waitingFor.length > 0
                    ? "선행 작업이 끝난 뒤 이어 할 수 있어요"
                    : "지금은 이어 할 수 없는 상태예요"
                : null;
              return (
                <>
                  <Button
                    type="button"
                    variant="default"
                    size="xs"
                    className="min-h-8 pointer-coarse:min-h-11"
                    data-testid={`pm-work-task-continue-${task.id}`}
                    disabled={disabled || !task.canResume}
                    title={continueBlockedReason ?? undefined}
                    onClick={onResume}
                  >
                    <Play className="size-3" aria-hidden="true" />
                    {busy ? "이어 하는 중…" : "이어 하기"}
                  </Button>
                  {continueBlockedReason ? (
                    <span
                      data-testid={`pm-work-task-continue-reason-${task.id}`}
                      className="text-[length:var(--t-3xs)] text-[var(--fg3,var(--muted-foreground))]"
                    >
                      {continueBlockedReason}
                    </span>
                  ) : null}
                </>
              );
            })()
          ) : (
            <>
              <UnblockLink unblock={task.unblock} projectId={projectId} />
              {task.canPause ? (
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  className="min-h-8 pointer-coarse:min-h-11"
                  data-testid={`pm-work-task-pause-${task.id}`}
                  disabled={disabled}
                  onClick={onPause}
                >
                  <Pause className="size-3" aria-hidden="true" />
                  {busy ? "멈추는 중…" : "멈추기"}
                </Button>
              ) : null}
              {task.canResume ? (
                <Button
                  type="button"
                  variant="outline"
                  size="xs"
                  className="min-h-8 pointer-coarse:min-h-11"
                  data-testid={`pm-work-task-resume-${task.id}`}
                  disabled={disabled}
                  onClick={onResume}
                >
                  {isRetryFailed ? (
                    <RotateCcw className="size-3" aria-hidden="true" />
                  ) : (
                    <Play className="size-3" aria-hidden="true" />
                  )}
                  {busy
                    ? isRetryFailed
                      ? "다시 시도 중…"
                      : "이어 가는 중…"
                    : isRetryFailed
                      ? "다시 시도"
                      : "이어 가기"}
                </Button>
              ) : null}
            </>
          )}
          <Button
            type="button"
            variant="ghost"
            size="xs"
            className="min-h-8 pointer-coarse:min-h-11"
            data-testid={`pm-work-task-detail-toggle-${task.id}`}
            aria-expanded={expanded}
            onClick={onToggleDetail}
          >
            {expanded ? "접기" : "자세히"}
          </Button>
        </div>
      </div>

      {expanded ? (
        <WorkTaskDetailBody
          sessionId={sessionId}
          expectedTask={task}
          scopeMatches={scopeMatches}
          connectionStale={connectionStale}
          onOpenTask={onOpenTask}
        />
      ) : null}
    </li>
  );
}

export function PmWorkTasksPanel({
  sessionId,
  activeTaskSessionId,
  variant = "inline",
  hideHeading = false,
  onTaskOpened,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
  variant?: "inline" | "rail" | "sheet";
  hideHeading?: boolean;
  onTaskOpened?: () => void;
}) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const session = useSession(sessionId);
  if (!enabled || (session && (session.role !== "pm" || !session.projectId))) return null;
  return (
    <PmWorkTasksPanelEnabled
      sessionId={sessionId}
      activeTaskSessionId={activeTaskSessionId}
      variant={variant}
      hideHeading={hideHeading}
      onTaskOpened={onTaskOpened}
    />
  );
}

function PmWorkTasksPanelEnabled({
  sessionId,
  activeTaskSessionId,
  variant,
  hideHeading,
  onTaskOpened,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
  variant: "inline" | "rail" | "sheet";
  hideHeading: boolean;
  onTaskOpened?: () => void;
}) {
  const queryClient = useQueryClient();
  const session = useSession(sessionId);
  const offline = useClientDisconnected();
  const socket = useConnectionStore((s) => s.socket);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const lastHealthyAt = useConnectionStore((s) => s.lastHealthyAt);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const isDraftLocked = useConnectionStore((s) => draftsLocked(s));
  const locked = offline || viewOnly || hostMode !== "normal" || isDraftLocked;
  const [open, setOpen] = useState(true);
  const [filter, setFilter] = useState<PanelWorkTaskFilter>("all");
  const [expandedTaskId, setExpandedTaskId] = useState<string | null>(null);
  const [handledFocusSeq, setHandledFocusSeq] = useState(0);
  const focusedWorkTask = useLayoutStore((s) => s.focusedWorkTask);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyTaskId, setBusyTaskId] = useState<string | null>(null);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);
  const activeSessionRef = useRef(sessionId);
  activeSessionRef.current = sessionId;

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    setFilter("all");
    setExpandedTaskId(null);
    setActionError(null);
    setBusyTaskId(null);
  }
  if (
    focusedWorkTask &&
    focusedWorkTask.sessionId === sessionId &&
    focusedWorkTask.seq !== handledFocusSeq
  ) {
    setHandledFocusSeq(focusedWorkTask.seq);
    setFilter("all");
    setExpandedTaskId(focusedWorkTask.taskId);
  }

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  const data = listQuery.data;
  const targetMismatch = Boolean(
    data &&
      (data.sessionId !== sessionId ||
        (session?.projectId && data.projectId !== session.projectId)),
  );

  const answerCount = data?.pm.answerCount;
  const markPmVisible = useCallback(
    (node: HTMLElement | null) => {
      if (!node || activeTaskSessionId || targetMismatch || answerCount === undefined) return;
      recordPmAnswerCountSeen(sessionId, answerCount);
    },
    [activeTaskSessionId, answerCount, sessionId, targetMismatch],
  );

  const actionMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      taskId,
      mode,
      targetSessionId,
      guard,
    }: {
      taskId: string;
      mode: "pause" | "resume";
      targetSessionId: string;
      guard: ReturnType<typeof captureConnectionResponseGuard>;
    }) => {
      const conn = useConnectionStore.getState();
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError("ko"));
      }
      if (conn.viewOnly || conn.hostMode !== "normal" || draftsLocked(conn)) {
        return Promise.reject(new Error("지금 상태에서는 작업 상태를 바꿀 수 없어요."));
      }
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        activeSessionRef.current !== targetSessionId
      ) {
        return Promise.reject(new DOMException("Target session changed", "AbortError"));
      }
      return mode === "pause"
        ? pausePmWorkTask(targetSessionId, taskId)
        : resumePmWorkTask(targetSessionId, taskId);
    },
    onMutate: ({ taskId }) => {
      setActionError(null);
      setBusyTaskId(taskId);
    },
    onSuccess: async (_data, { taskId, targetSessionId, guard }) => {
      if (!isConnectionResponseGuardCurrent(guard)) return;
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: pmWorkTasksKeys.list(targetSessionId) }),
        queryClient.invalidateQueries({
          queryKey: pmWorkTasksKeys.detail(targetSessionId, taskId),
        }),
      ]);
    },
    onError: (error, { targetSessionId, guard }) => {
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        activeSessionRef.current !== targetSessionId
      ) {
        return;
      }
      if (error instanceof DOMException && error.name === "AbortError") return;
      setActionError(workTaskErrorMessageKo(error));
    },
    onSettled: (_data, _error, { targetSessionId }) => {
      if (activeSessionRef.current === targetSessionId) {
        setBusyTaskId(null);
      }
    },
  });

  const failed = listQueryFailed(listQuery);
  const showPmTeam = Boolean(data && hasVisibleTeamState(data.pm));
  if (!data || (data.tasks.length === 0 && !showPmTeam)) {
    if (!failed) return null;
    return (
      <section
        aria-label="작업 목록"
        className={cn(
          "shrink-0",
          variant === "inline" &&
            "border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2 sm:px-4",
          variant === "rail" && "p-2",
        )}
      >
        <QueryErrorAlert
          testId="pm-work-tasks-error"
          title={workTaskReadErrorMessageKo(listQuery.error)}
          hint="아래 버튼으로 목록을 다시 확인할 수 있어요."
          retryLabel="작업 목록 다시 불러오기"
          retrying={listQuery.isFetching}
          onRetry={() => void listQuery.refetch()}
        />
      </section>
    );
  }

  const { tasks, pm } = data;
  const summary = summarizeWorkTasks(tasks);
  const buckets = summarizeResultBuckets(tasks);
  const filteredTasks = tasks.filter((task) => matchesPanelFilter(task, filter));
  const visibleError =
    actionError ?? (listQuery.isError ? workTaskReadErrorMessageKo(listQuery.error) : null);
  const connectionNotice = resolveConnectionNotice({
    offline,
    socket,
    hostOriginExpired,
    connectionPeriod,
    lastHealthyAt,
  });
  const isCompact = variant !== "inline";
  const filters: readonly { readonly id: PanelWorkTaskFilter; readonly label: string }[] = [
    { id: "all", label: `전체 ${summary.total}` },
    { id: "needs_review", label: `확인 필요 ${summary.needsReviewCount}` },
    { id: "running", label: `진행 중 ${summary.activeCount}` },
    { id: "succeeded", label: `성공 ${buckets.succeeded}` },
    { id: "failed", label: `실패 ${buckets.failed}` },
    { id: "deferred", label: `보류 ${buckets.deferred}` },
    { id: "missing", label: `누락 ${buckets.missing}` },
  ];

  const triggerAction = (taskId: string, mode: "pause" | "resume") => {
    if (locked || targetMismatch || busyTaskId !== null) return;
    actionMutation.mutate({
      taskId,
      mode,
      targetSessionId: sessionId,
      guard: captureConnectionResponseGuard(),
    });
  };

  return (
    <section
      ref={markPmVisible}
      data-testid="pm-work-tasks-panel"
      data-variant={variant}
      aria-label="작업 목록"
      className={cn(
        "flex min-w-0 flex-col",
        variant === "inline" &&
          "shrink-0 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3 py-2 sm:px-4",
        variant === "rail" && "gap-2 px-1 py-1",
        variant === "sheet" && "gap-2 pb-2",
      )}
    >
      {!hideHeading &&
        (variant === "inline" ? (
          <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
            <button
              type="button"
              data-testid="pm-work-tasks-toggle"
              aria-expanded={open}
              onClick={() => setOpen((prev) => !prev)}
              className="flex min-h-9 min-w-0 flex-1 items-center gap-1.5 text-left text-[length:var(--t-ui)] font-medium text-[var(--fg,var(--foreground))] pointer-coarse:min-h-11"
            >
              {open ? (
                <ChevronDown className="size-4 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
              ) : (
                <ChevronRight className="size-4 shrink-0 text-[var(--fg3,var(--muted-foreground))]" />
              )}
              <span className="truncate">작업 목록</span>
              <span className="shrink-0 tabular-nums text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]">
                {summary.total}
              </span>
            </button>
          </div>
        ) : (
          <div className="flex min-w-0 items-center justify-between gap-2 px-1">
            <h2 className="truncate text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
              작업 목록
            </h2>
            <span className="shrink-0 tabular-nums text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {summary.total}
            </span>
          </div>
        ))}

      {connectionNotice ? (
        <NaraNote
          testId="pm-work-tasks-connection-note"
          tone={connectionNotice.tone}
          title={connectionNotice.title}
          reason={connectionNotice.reason}
          className="p-2.5"
        />
      ) : null}

      {visibleError ? (
        <p
          role="alert"
          data-testid="pm-work-tasks-error"
          className="text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
        >
          {visibleError}
        </p>
      ) : null}

      {(variant !== "inline" || open) && (
        <>
          <PmTeamSummaryCard
            key={sessionId}
            sessionId={sessionId}
            team={pm.team}
            childrenCounts={pm.children}
            unobserved={pm.unobserved}
            locked={locked || targetMismatch}
          />
          <ResultsSummaryCard tasks={tasks} />

          {tasks.length > 0 ? (
            <>
              <fieldset
                aria-label="작업 상태 필터"
                data-testid="pm-work-tasks-filters"
                className="flex min-w-0 flex-wrap gap-1 border-b border-[var(--line,var(--border))] pb-2"
              >
                {filters.map((entry) => (
                  <button
                    key={entry.id}
                    type="button"
                    data-pm-filter={entry.id}
                    data-testid={`pm-work-tasks-filter-${entry.id}`}
                    aria-pressed={filter === entry.id}
                    onClick={() => setFilter(entry.id)}
                    className={cn(
                      "nara-focus-inset min-h-7 rounded-[var(--r-pill)] px-2 text-[length:var(--t-2xs)] font-medium whitespace-nowrap transition-colors pointer-coarse:min-h-11",
                      filter === entry.id
                        ? "bg-[var(--sel)] font-semibold text-[var(--fg)]"
                        : "bg-transparent text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                    )}
                  >
                    {entry.label}
                  </button>
                ))}
              </fieldset>

              {filteredTasks.length === 0 ? (
                <p className="px-1 py-3 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  선택한 상태의 작업이 없어요.
                </p>
              ) : (
                <ul
                  className={cn(
                    "min-w-0",
                    variant === "inline" && "mt-2 max-h-64 space-y-2 overflow-y-auto pr-0.5",
                    variant === "rail" && "flex flex-col",
                    variant === "sheet" && "flex flex-col",
                  )}
                >
                  {filteredTasks.map((task) => (
                    <WorkTaskRow
                      key={task.id}
                      sessionId={sessionId}
                      projectId={data.projectId}
                      task={task}
                      active={Boolean(
                        activeTaskSessionId && task.sessionId === activeTaskSessionId,
                      )}
                      compact={isCompact}
                      locked={locked || targetMismatch}
                      scopeMatches={!targetMismatch}
                      connectionStale={
                        Boolean(connectionNotice) || listQuery.isFetching || listQuery.isError
                      }
                      busyTaskId={busyTaskId}
                      expanded={expandedTaskId === task.id}
                      onOpenTask={() => {
                        recordPmAnswerCountSeen(sessionId, pm.answerCount);
                        onTaskOpened?.();
                      }}
                      onToggleDetail={() =>
                        setExpandedTaskId((prev) => (prev === task.id ? null : task.id))
                      }
                      onPause={() => triggerAction(task.id, "pause")}
                      onResume={() => triggerAction(task.id, "resume")}
                    />
                  ))}
                </ul>
              )}
            </>
          ) : null}
        </>
      )}
    </section>
  );
}

export function PmWorkTasksNarrowToggle({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const responsive = useResponsiveSnapshot();
  const session = useSession(sessionId);
  const showNarrow = !responsive.isPhone && !responsive.showRightOverview;
  if (!enabled || !showNarrow || (session && (session.role !== "pm" || !session.projectId))) {
    return null;
  }
  return (
    <PmWorkTasksNarrowToggleEnabled
      sessionId={sessionId}
      activeTaskSessionId={activeTaskSessionId}
    />
  );
}

function PmWorkTasksNarrowToggleEnabled({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);
  const triggerRef = useRef<HTMLButtonElement | null>(null);

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    if (drawerOpen) setDrawerOpen(false);
  }

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  const data = listQuery.data;
  const failed = listQueryFailed(listQuery);
  const showPmTeam = Boolean(data && hasVisibleTeamState(data.pm));
  if ((!data || (data.tasks.length === 0 && !showPmTeam)) && !failed) return null;

  const summary = data ? summarizeWorkTasks(data.tasks) : null;
  const toggleLabel = !data
    ? "작업 확인"
    : data.tasks.length > 0
      ? `작업 ${data.tasks.length}`
      : "팀 현황";

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        data-testid="pm-work-tasks-toggle"
        aria-haspopup="dialog"
        aria-expanded={drawerOpen}
        onClick={() => setDrawerOpen((prev) => !prev)}
        className="nara-focus-inset inline-flex min-h-8 shrink-0 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s2)] px-2.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] transition-colors hover:bg-[var(--hov)] pointer-coarse:min-h-11"
      >
        <ListChecks className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span className="tabular-nums">{toggleLabel}</span>
        {summary && summary.needsReviewCount > 0 ? (
          <span
            aria-hidden="true"
            className="size-1.5 shrink-0 rounded-full bg-[var(--needs,var(--status-waiting))]"
          />
        ) : null}
      </button>
      <Sheet
        open={drawerOpen}
        onOpenChange={(next) => {
          setDrawerOpen(next);
          if (!next) {
            requestAnimationFrame(() => triggerRef.current?.focus({ preventScroll: true }));
          }
        }}
      >
        <SheetContent
          side="right"
          showCloseButton={false}
          data-testid="pm-work-tasks-drawer"
          className="gap-0 p-0 data-[side=right]:w-[min(400px,85vw)] data-[side=right]:sm:max-w-none"
        >
          <SheetTitle className="sr-only">작업 목록</SheetTitle>
          <SheetDescription className="sr-only">PM 작업 세션 목록</SheetDescription>
          <div className="flex h-full min-h-0 flex-col bg-[var(--card)]">
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line)] px-4 py-3">
              <h2 className="text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
                작업 목록
              </h2>
              <button
                type="button"
                aria-label="닫기"
                onClick={() => setDrawerOpen(false)}
                className="nara-focus-inset grid size-8 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] pointer-coarse:size-11"
              >
                <X className="size-4" aria-hidden="true" />
              </button>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto p-3 scroll-thin">
              <PmWorkTasksPanel
                sessionId={sessionId}
                activeTaskSessionId={activeTaskSessionId}
                variant="sheet"
                hideHeading
                onTaskOpened={() => setDrawerOpen(false)}
              />
            </div>
          </div>
        </SheetContent>
      </Sheet>
    </>
  );
}

export function PmWorkTasksMobileTrigger({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const enabled = isCapabilityAvailable(useCapabilities(), "sessions.pm_work_tasks");
  const responsive = useResponsiveSnapshot();
  const session = useSession(sessionId);
  if (
    !enabled ||
    !responsive.isPhone ||
    (session && (session.role !== "pm" || !session.projectId))
  ) {
    return null;
  }
  return (
    <PmWorkTasksMobileTriggerEnabled
      sessionId={sessionId}
      activeTaskSessionId={activeTaskSessionId}
    />
  );
}

function PmWorkTasksMobileTriggerEnabled({
  sessionId,
  activeTaskSessionId,
}: {
  sessionId: string;
  activeTaskSessionId?: string | null;
}) {
  const { keyboardOpen } = useVirtualViewport();
  const [sheetOpen, setSheetOpen] = useState(false);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    if (sheetOpen) setSheetOpen(false);
  }

  const listQuery = useQuery({
    queryKey: pmWorkTasksKeys.list(sessionId),
    queryFn: ({ signal }) => fetchPmWorkTasks(sessionId, signal),
    retry: false,
  });

  if (keyboardOpen) return null;

  const data = listQuery.data;
  const failed = listQueryFailed(listQuery);
  const showPmTeam = Boolean(data && hasVisibleTeamState(data.pm));
  if (!data || (data.tasks.length === 0 && !showPmTeam)) {
    if (!failed) return null;
    return (
      <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-3 pb-2">
        <QueryErrorAlert
          testId="pm-work-tasks-error"
          title={workTaskReadErrorMessageKo(listQuery.error)}
          hint="아래 버튼으로 목록을 다시 확인할 수 있어요."
          retryLabel="작업 목록 다시 불러오기"
          retrying={listQuery.isFetching}
          onRetry={() => void listQuery.refetch()}
        />
      </div>
    );
  }

  const summary = summarizeWorkTasks(data.tasks);

  return (
    <>
      <div
        data-testid="pm-work-tasks-mobile-line"
        className="mx-auto flex w-full max-w-[var(--sz-composer-max-width)] items-center justify-center px-3 pb-2"
      >
        <button
          type="button"
          data-testid="pm-work-tasks-mobile-trigger"
          aria-haspopup="dialog"
          aria-expanded={sheetOpen}
          onClick={() => setSheetOpen(true)}
          className="nara-focus-inset inline-flex min-h-11 items-center gap-2 rounded-[var(--r-pill)] bg-[var(--lift)] px-4 text-[length:var(--t-ui)] font-medium text-[var(--fg)] shadow-[var(--lift-1)] transition-colors hover:bg-[var(--hov)]"
        >
          <ListChecks className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          <span className="tabular-nums">
            {data.tasks.length > 0 ? `작업 ${data.tasks.length}` : "팀 현황"}
          </span>
          {summary.needsReviewCount > 0 ? (
            <span className="tabular-nums text-[length:var(--t-2xs)] font-semibold text-[var(--needs,var(--status-waiting))]">
              확인 {summary.needsReviewCount}
            </span>
          ) : null}
        </button>
      </div>
      {sheetOpen && typeof document !== "undefined"
        ? createPortal(
            <NaraSheet open title="작업 목록" closeLabel="닫기" onClose={() => setSheetOpen(false)}>
              <PmWorkTasksPanel
                sessionId={sessionId}
                activeTaskSessionId={activeTaskSessionId}
                variant="sheet"
                hideHeading
                onTaskOpened={() => setSheetOpen(false)}
              />
            </NaraSheet>,
            document.body,
          )
        : null}
    </>
  );
}
