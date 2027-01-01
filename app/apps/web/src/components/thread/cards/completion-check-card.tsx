import { COMPLETION_CHECK_NOTICE, type ItemOf } from "@codeden/contracts";
import { AlertCircle, CheckCircle2, CircleSlash, Clock } from "lucide-react";
import { z } from "zod";
import { useSessionUsage } from "@/components/usage/api";
import { resolveTotalsTokens } from "@/components/usage/format";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const CompletionCheckFailureSchema = z.object({
  index: z.int().nonnegative(),
  command: z.string(),
  exitCode: z.int().nullable().optional(),
  timedOut: z.boolean().optional(),
  logTailBytes: z.int().nonnegative().optional(),
});

const CompletionCheckDataSchema = z.object({
  chainId: z.string().min(1),
  sessionId: z.string().optional(),
  projectId: z.string().optional(),
  originTurnId: z.string().optional(),
  state: z.string().optional(),
  status: z.string().nullable().optional(),
  reason: z.string().nullable().optional(),
  stoppedBy: z.string().nullable().optional(),
  stopDetail: z.string().nullable().optional(),
  behaviorCheck: z.string().nullable().optional(),
  returnedCount: z.int().nonnegative().default(0),
  maxReturns: z.int().nonnegative().default(3),
  commandsHash: z.string().optional(),
  failures: z.array(CompletionCheckFailureSchema).default([]),
  autoTurnIds: z.array(z.string()).default([]),
  updatedAt: z.string().optional(),
});
export type CompletionCheckData = z.infer<typeof CompletionCheckDataSchema>;

export function completionCheckOf(item: ItemOf<"notice">): CompletionCheckData | null {
  if (item.code !== COMPLETION_CHECK_NOTICE) return null;
  const parsed = CompletionCheckDataSchema.safeParse(item.data);
  return parsed.success ? parsed.data : null;
}

const KNOWN_ACTIVE_STATES = new Set([
  "check_pending",
  "check_running",
  "retry_queued",
  "retry_running",
]);

const REASON_LABELS: Record<string, { ko: string; en: string }> = {
  limit_reached: { ko: "자동 반환 한도에 도달했어요", en: "Auto-return limit reached" },
  no_progress: { ko: "코드와 실패가 같아 일찍 멈췄어요", en: "Stopped early due to no progress" },
  retry_unavailable: { ko: "자동 수정 턴을 열 수 없어요", en: "Auto-retry unavailable" },
  stopped: { ko: "검사가 중단됐어요", en: "Check was stopped" },
  interrupted: { ko: "검사가 끊어졌어요", en: "Check was interrupted" },
  approval_required: { ko: "명령 승인이 필요해요", en: "Command approval required" },
  remote_host: { ko: "원격 호스트에서는 실행하지 않아요", en: "Not run on remote host" },
  check_error: { ko: "검사 실행 중 오류가 발생했어요", en: "Error while running check" },
};

const STOPPED_BY_LABELS: Record<string, { ko: string; en: string }> = {
  user_message: { ko: "사용자 메시지", en: "User message" },
  cancel: { ko: "취소", en: "Cancelled" },
  estop: { ko: "비상 정지", en: "Emergency stop" },
  project_paused: { ko: "프로젝트 일시 정지", en: "Project paused" },
  provider_disabled: { ko: "프로바이더 비활성", en: "Provider disabled" },
  usage_limit: { ko: "사용량 한도", en: "Usage limit" },
  policy_denied: { ko: "정책 거부", en: "Policy denied" },
  approval_changed: { ko: "승인 변경", en: "Approval changed" },
  feature_disabled: { ko: "기능 꺼짐", en: "Feature disabled" },
};

function resolveStateDisplay(
  data: CompletionCheckData,
  isEn: boolean,
): { label: string; tone: "passed" | "failed" | "not_run" | "active" } {
  const notRun = { label: isEn ? "Could not run" : "실행하지 못함", tone: "not_run" as const };
  if (data.reason != null && !Object.hasOwn(REASON_LABELS, data.reason)) {
    return notRun;
  }
  if (data.stoppedBy != null && !Object.hasOwn(STOPPED_BY_LABELS, data.stoppedBy)) {
    return notRun;
  }
  const state = data.state ?? "";
  if (state === "reported") {
    if (data.status === "passed") {
      return { label: isEn ? "Check commands passed" : "검사 명령 통과", tone: "passed" };
    }
    if (data.status === "failed") {
      return { label: isEn ? "Checks failed" : "검사 실패", tone: "failed" };
    }
    return notRun;
  }
  if (KNOWN_ACTIVE_STATES.has(state)) {
    const activeMap: Record<string, string> = isEn
      ? {
          check_pending: "Check pending",
          check_running: "Running checks",
          retry_queued: "Auto-fix queued",
          retry_running: "Running auto-fix",
        }
      : {
          check_pending: "검사 대기 중",
          check_running: "검사 실행 중",
          retry_queued: "자동 수정 대기 중",
          retry_running: "자동 수정 실행 중",
        };
    return {
      label: activeMap[state] ?? notRun.label,
      tone: "active",
    };
  }
  return notRun;
}

function resolveBehavior(
  data: CompletionCheckData,
  isEn: boolean,
): { confirmed: boolean; label: string } | null {
  if (data.state !== "reported") return null;
  if (data.behaviorCheck === "confirmed") {
    return { confirmed: true, label: isEn ? "Behavior confirmed" : "동작 확인" };
  }
  return { confirmed: false, label: isEn ? "Behavior not confirmed" : "동작 확인 안 됨" };
}

function resolveReasonText(data: CompletionCheckData, isEn: boolean): string | null {
  const parts: string[] = [];
  if (data.reason) {
    const known = Object.hasOwn(REASON_LABELS, data.reason) ? REASON_LABELS[data.reason] : null;
    parts.push(
      known
        ? isEn
          ? known.en
          : known.ko
        : isEn
          ? `Unknown reason (${data.reason})`
          : `사유 확인 불가 (${data.reason})`,
    );
  }
  if (data.stoppedBy) {
    const known = Object.hasOwn(STOPPED_BY_LABELS, data.stoppedBy)
      ? STOPPED_BY_LABELS[data.stoppedBy]
      : null;
    parts.push(
      known
        ? isEn
          ? known.en
          : known.ko
        : isEn
          ? `Unknown stop (${data.stoppedBy})`
          : `중단 사유 확인 불가 (${data.stoppedBy})`,
    );
  }
  if (data.stopDetail) {
    parts.push(data.stopDetail);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

export function CompletionCheckCard({
  item,
  data,
  sessionId,
}: {
  item: ItemOf<"notice">;
  data: CompletionCheckData;
  sessionId: string;
}) {
  const available = isCapabilityAvailable(useCapabilities(), "sessions.completion_checks");
  if (!available) return null;
  return <CompletionCheckCardBody item={item} data={data} sessionId={sessionId} />;
}

function CompletionCheckCardBody({
  item,
  data,
  sessionId,
}: {
  item: ItemOf<"notice">;
  data: CompletionCheckData;
  sessionId: string;
}) {
  const { lang } = useI18n();
  const isEn = lang === "en";
  const usageQuery = useSessionUsage(data.autoTurnIds.length > 0 ? sessionId : undefined);
  const checkUsage = usageQuery.data?.completionChecks;

  const { label, tone } = resolveStateDisplay(data, isEn);
  const behavior = resolveBehavior(data, isEn);
  const reasonText = resolveReasonText(data, isEn);
  const Icon =
    tone === "passed"
      ? CheckCircle2
      : tone === "failed"
        ? AlertCircle
        : tone === "active"
          ? Clock
          : CircleSlash;

  const usageText = (() => {
    if (data.autoTurnIds.length === 0) return null;
    if (!checkUsage || checkUsage.usageStatus === "unknown" || checkUsage.totals === null) {
      return isEn
        ? "Auto-turn usage (whole session): Unknown"
        : "이 대화의 자동 턴 전체 사용량: 모름";
    }
    const tokens = resolveTotalsTokens(checkUsage.totals);
    if (checkUsage.usageStatus === "partial") {
      return isEn
        ? `Auto-turn usage (whole session): ${tokens.toLocaleString()} tok (partial, ${checkUsage.unknownTurns} unknown)`
        : `이 대화의 자동 턴 전체 사용량: ${tokens.toLocaleString()} tok (일부 모름 · ${checkUsage.unknownTurns}턴 미집계)`;
    }
    return isEn
      ? `Auto-turn usage (whole session): ${tokens.toLocaleString()} tok`
      : `이 대화의 자동 턴 전체 사용량: ${tokens.toLocaleString()} tok`;
  })();

  return (
    <section
      data-testid="completion-check-card"
      data-chain-id={data.chainId}
      data-item-id={item.id}
      data-check-tone={tone}
      aria-label={label}
      className="min-w-0 max-w-full rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3 text-[length:var(--t-ui)]"
    >
      <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-2 gap-y-1">
        <div className="flex min-w-0 items-center gap-1.5 font-semibold text-[var(--fg)]">
          <Icon
            className={cn(
              "size-4 shrink-0",
              tone === "failed" ? "text-[var(--failed)]" : "text-[var(--fg2)]",
            )}
            aria-hidden="true"
          />
          <span data-testid="completion-check-status">{label}</span>
        </div>
        <span
          data-testid="completion-check-returns"
          className="shrink-0 text-[length:var(--t-2xs)] tabular-nums text-[var(--fg3)]"
        >
          {isEn
            ? `Auto-returns ${data.returnedCount}/${data.maxReturns} · Auto-turns ${data.autoTurnIds.length}`
            : `자동 반환 ${data.returnedCount}/${data.maxReturns}회 · 자동 턴 ${data.autoTurnIds.length}회`}
        </span>
      </div>

      {behavior && (
        <p
          data-testid="completion-check-behavior"
          data-confirmed={behavior.confirmed}
          className="mt-1.5 text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          {behavior.label}
        </p>
      )}

      {reasonText && (
        <p
          data-testid="completion-check-reason"
          className="mt-1.5 break-words text-[length:var(--t-2xs)] text-[var(--fg2)]"
        >
          {reasonText}
        </p>
      )}

      {data.failures.length > 0 && (
        <ul className="mt-2 space-y-1">
          {data.failures.map((failure) => (
            <li
              key={`${failure.index}:${failure.command}`}
              className="flex min-w-0 flex-wrap items-baseline justify-between gap-2 rounded-[var(--r-sm)] bg-[var(--s2)] px-2.5 py-1.5 text-[length:var(--t-2xs)]"
            >
              <code className="min-w-0 flex-1 font-mono text-[var(--fg)] [overflow-wrap:anywhere]">
                {failure.command}
              </code>
              <span className="shrink-0 tabular-nums text-[var(--fg2)]">
                {failure.timedOut
                  ? isEn
                    ? "Timed out"
                    : "시간 초과"
                  : failure.exitCode !== null && failure.exitCode !== undefined
                    ? `exit ${failure.exitCode}`
                    : isEn
                      ? "Failed"
                      : "실패"}
              </span>
            </li>
          ))}
        </ul>
      )}

      {usageText && (
        <p
          data-testid="completion-check-usage"
          className="mt-2 border-t border-[var(--line)] pt-1.5 text-[length:var(--t-2xs)] tabular-nums text-[var(--fg3)]"
        >
          {usageText}
        </p>
      )}
    </section>
  );
}
