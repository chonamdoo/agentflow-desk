import { AlertCircle, CheckCircle2, ChevronDown, ChevronUp, CircleSlash, Loader2 } from "lucide-react";
import { useState } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import type { CompactionPhase } from "@/stores/compaction-status";

export interface CompactionStatusBarProps {
  readonly phase: CompactionPhase;
  readonly error?: string | null;
  readonly canRetry?: boolean;
  readonly retryBlockedReason?: string | null;
  readonly onRetry?: () => void;
  readonly className?: string;
}

export function CompactionStatusBar({
  phase,
  error = null,
  canRetry = false,
  retryBlockedReason = null,
  onRetry,
  className,
}: CompactionStatusBarProps) {
  const { lang } = useI18n();
  const isKo = lang === "ko";
  const [expanded, setExpanded] = useState(false);

  if (phase === "idle") return null;

  const isBusy = phase === "busy";
  const isFailed = phase === "failed";
  const isInterrupted = phase === "interrupted";
  const showRetry = isFailed || isInterrupted;

  const label = isBusy
    ? isKo
      ? "대화 압축 요청 중"
      : "Requesting compaction"
    : isFailed
      ? isKo
        ? "대화를 압축하지 못했어요"
        : "Couldn't compact the conversation"
      : isInterrupted
        ? isKo
          ? "대화 압축이 중단됐어요"
          : "Compaction interrupted"
        : isKo
          ? "압축 준비됨 · 다음 답변부터 적용"
          : "Compaction queued · applies next reply";

  const detail = isKo
    ? "이전 대화를 요약해 다음 답변부터 사용해요. 대화 기록과 작성 중인 글은 그대로 남아요."
    : "Older messages are summarized for the next reply. Your history and draft stay intact.";

  const retryLabel = isKo ? "다시 시도" : "Retry";
  const explainAria = isKo ? "압축 설명" : "About compaction";
  const retryDisabled = !canRetry || !onRetry;

  return (
    <div
      data-testid="compaction-status-bar"
      data-phase={phase}
      className={cn(
        "mx-auto flex w-full max-w-[min(92%,480px)] flex-col items-center px-3 pb-1 text-[var(--fg2)]",
        className,
      )}
    >
      <div className="flex min-h-9 w-full flex-wrap items-center justify-center gap-x-2 gap-y-1 text-[length:var(--t-ui)] [@media(max-height:430px)]:min-h-7">
        {isBusy ? (
          <Loader2
            className="size-4 shrink-0 animate-spin text-[var(--fg2)] motion-reduce:animate-none"
            aria-hidden="true"
          />
        ) : isFailed ? (
          <AlertCircle className="size-4 shrink-0 text-[var(--failed)]" aria-hidden="true" />
        ) : isInterrupted ? (
          <CircleSlash className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        ) : (
          <CheckCircle2 className="size-4 shrink-0 text-[var(--done)]" aria-hidden="true" />
        )}
        <span role="status" aria-live="polite" className="min-w-0 font-medium text-[var(--fg2)]">
          {label}
        </span>
        {showRetry ? (
          <button
            type="button"
            data-testid="compaction-status-retry"
            disabled={retryDisabled}
            title={retryDisabled ? (retryBlockedReason ?? undefined) : undefined}
            onClick={() => {
              if (!retryDisabled) onRetry();
            }}
            className="nara-focus-inset inline-flex min-h-9 min-w-8 shrink-0 items-center justify-center rounded-[var(--r-pill)] px-2.5 text-[length:var(--t-2xs)] font-medium text-[var(--fg)] transition-colors hover:bg-[var(--hov)] disabled:cursor-default disabled:opacity-45 max-md:min-h-11 touch:min-h-11 [@media(max-height:430px)]:min-h-7"
          >
            {retryLabel}
          </button>
        ) : (
          <button
            type="button"
            data-testid="compaction-status-explain-toggle"
            aria-label={explainAria}
            aria-expanded={expanded}
            onClick={() => setExpanded((prev) => !prev)}
            className="nara-focus-inset inline-flex min-h-9 min-w-8 shrink-0 items-center justify-center rounded-[var(--r-pill)] px-2 text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)] max-md:min-h-11 max-md:min-w-11 touch:min-h-11 touch:min-w-11 [@media(max-height:430px)]:min-h-7"
          >
            {expanded ? (
              <ChevronUp className="size-4" aria-hidden="true" />
            ) : (
              <ChevronDown className="size-4" aria-hidden="true" />
            )}
          </button>
        )}
      </div>
      {showRetry && (error || (retryDisabled && retryBlockedReason)) && (
        <small
          data-testid="compaction-status-error"
          className="block w-full px-2 pb-1 text-center text-[length:var(--t-2xs)] text-[var(--fg3)] break-words [@media(max-height:430px)]:max-h-[42px] [@media(max-height:430px)]:overflow-y-auto"
        >
          {error || retryBlockedReason}
        </small>
      )}
      {!showRetry && expanded && (
        <small
          data-testid="compaction-status-explain"
          className="block w-full px-2 pb-1.5 text-center text-[length:var(--t-2xs)] text-[var(--fg3)] break-words [@media(max-height:430px)]:max-h-[42px] [@media(max-height:430px)]:overflow-y-auto"
        >
          {detail}
        </small>
      )}
    </div>
  );
}
