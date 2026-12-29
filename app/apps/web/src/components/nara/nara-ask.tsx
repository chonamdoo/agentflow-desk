import { Check, ChevronLeft, ChevronRight } from "lucide-react";
import type * as React from "react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraAskState = "loading" | "waiting" | "sending" | "failed" | "offline" | "done";

export function AskCardSurface({
  state = "waiting",
  className,
  ...props
}: React.ComponentProps<"section"> & { state?: NaraAskState }) {
  return (
    <section
      data-part="ask"
      data-state={state}
      className={cn(
        "overflow-hidden rounded-[var(--r-xl)] bg-[var(--card)] shadow-[var(--lift-2)]",
        className,
      )}
      {...props}
    />
  );
}

export function AskCardHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      className={cn(
        "flex flex-wrap items-center gap-[var(--s2u)] bg-[var(--s2)] px-[var(--s3_5u)] py-[var(--s2u)]",
        className,
      )}
      {...props}
    />
  );
}

export function AskCheckFirstButton({
  onClick,
  loading = false,
  disabled = false,
  variant = "card",
  className,
}: {
  onClick?: () => void;
  loading?: boolean;
  disabled?: boolean;
  variant?: "card" | "dock";
  className?: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      data-testid="nara-ask-check-first"
      className={cn(
        variant === "dock"
          ? "nara-qsn nara-focus-inset"
          : "nara-focus-inset inline-flex min-h-[var(--sz-control-md)] items-center justify-center rounded-[var(--r-md)] bg-[var(--action)] px-[var(--s4u)] text-[length:var(--t-body)] font-semibold text-[var(--action-ink)] disabled:cursor-default disabled:opacity-60",
        className,
      )}
    >
      {loading ? "확인 중…" : "먼저 확인하기"}
    </button>
  );
}

export function AskCardActions({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-ask-actions=""
      className={cn("flex shrink-0 flex-wrap items-center gap-[var(--s2u)]", className)}
      {...props}
    />
  );
}

export interface NaraAskImpact {
  changed?: string;
  unverified?: string;
  targetCount?: string;
  cost?: string;
  reversible?: string;
}

export function NaraAsk({
  question,
  body,
  impact,
  conflictText,
  unknownOutcome = false,
  ownerTurnLabel,
  state = "waiting",
  pageIndex,
  pageTotal,
  onPrevPage,
  onNextPage,
  onOpenEvidence,
  primaryLabel = "확인",
  secondaryLabel = "취소",
  onPrimary,
  onSecondary,
  onCheckFirst,
  doneSummary,
  staleReason,
  errorText,
  className,
}: {
  question: string;
  body?: ReactNode;
  impact?: NaraAskImpact;
  conflictText?: string;
  unknownOutcome?: boolean;
  ownerTurnLabel?: string;
  state?: NaraAskState;
  pageIndex?: number;
  pageTotal?: number;
  onPrevPage?: () => void;
  onNextPage?: () => void;
  onOpenEvidence?: () => void;
  primaryLabel?: string;
  secondaryLabel?: string;
  onPrimary?: () => void;
  onSecondary?: () => void;
  onCheckFirst?: () => void;
  doneSummary?: string;
  staleReason?: string;
  errorText?: string;
  className?: string;
}) {
  if (state === "done") {
    return (
      <div
        data-part="ask"
        data-state="done"
        className={cn(
          "flex items-center gap-2 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2 text-[length:var(--t-ui)] text-[var(--fg3)]",
          className,
        )}
      >
        <Check className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span className="min-w-0 flex-1 truncate">{doneSummary ?? question}</span>
        {staleReason && (
          <span
            data-testid="nara-ask-stale"
            className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--failed)]"
          >
            더는 맞지 않음 · {staleReason}
          </span>
        )}
      </div>
    );
  }

  const locked = state === "sending" || state === "offline" || Boolean(ownerTurnLabel);

  return (
    <AskCardSurface
      state={state}
      data-unknown={unknownOutcome ? "true" : undefined}
      className={cn("flex min-w-0 flex-col gap-[var(--s3u)] p-4", className)}
    >
      <div className="flex items-start gap-2">
        <h2 className="min-w-0 flex-1 [overflow-wrap:anywhere] text-[length:var(--t-h2)] font-semibold leading-snug text-[var(--fg)]">
          {question}
        </h2>
        {typeof pageIndex === "number" && typeof pageTotal === "number" && pageTotal > 1 && (
          <div className="flex shrink-0 items-center gap-1 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
            <button
              type="button"
              onClick={onPrevPage}
              disabled={!onPrevPage || pageIndex <= 0}
              aria-label="이전 질문"
              className="nara-focus-inset grid size-7 place-items-center rounded-[var(--r-sm)] hover:bg-[var(--hov)] disabled:opacity-40"
            >
              <ChevronLeft className="size-3.5" aria-hidden="true" />
            </button>
            <span data-testid="nara-ask-pager">
              {pageIndex + 1}/{pageTotal}
            </span>
            <button
              type="button"
              onClick={onNextPage}
              disabled={!onNextPage || pageIndex >= pageTotal - 1}
              aria-label="다음 질문"
              className="nara-focus-inset grid size-7 place-items-center rounded-[var(--r-sm)] hover:bg-[var(--hov)] disabled:opacity-40"
            >
              <ChevronRight className="size-3.5" aria-hidden="true" />
            </button>
          </div>
        )}
      </div>
      {body && (
        <div className="min-w-0 [overflow-wrap:anywhere] text-[length:var(--t-body)] text-[var(--fg2)]">
          {body}
        </div>
      )}
      {impact && (
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 rounded-[var(--r-md)] bg-[var(--sunk)] p-3 text-[length:var(--t-ui)]">
          {impact.changed && (
            <>
              <dt className="text-[var(--fg3)]">함께 바뀜</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere] text-[var(--fg)]">
                {impact.changed}
              </dd>
            </>
          )}
          {impact.unverified && (
            <>
              <dt className="text-[var(--fg3)]">확인 못 함</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere] text-[var(--fg)]">
                {impact.unverified}
              </dd>
            </>
          )}
          {impact.targetCount && (
            <>
              <dt className="text-[var(--fg3)]">대상 수</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere] text-[var(--fg)] tabular-nums">
                {impact.targetCount}
              </dd>
            </>
          )}
          {impact.cost && (
            <>
              <dt className="text-[var(--fg3)]">금액</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere] text-[var(--fg)] tabular-nums">
                {impact.cost}
              </dd>
            </>
          )}
          {impact.reversible && (
            <>
              <dt className="text-[var(--fg3)]">되돌림</dt>
              <dd className="min-w-0 [overflow-wrap:anywhere] text-[var(--fg)]">
                {impact.reversible}
              </dd>
            </>
          )}
        </dl>
      )}
      {conflictText && (
        <p className="[overflow-wrap:anywhere] text-[length:var(--t-ui)] text-[var(--failed)]">
          {conflictText}
        </p>
      )}
      {ownerTurnLabel && (
        <p className="[overflow-wrap:anywhere] text-[length:var(--t-ui)] text-[var(--fg3)]">
          {ownerTurnLabel}
        </p>
      )}
      {state === "offline" && (
        <p className="[overflow-wrap:anywhere] text-[length:var(--t-ui)] text-[var(--fg3)]">
          연결이 끊겨 답을 보낼 수 없어요.
        </p>
      )}
      {errorText && state === "failed" && (
        <p className="[overflow-wrap:anywhere] text-[length:var(--t-ui)] text-[var(--failed)]">
          {errorText}
        </p>
      )}
      <AskCardActions className="mt-[var(--s1u)]">
        {onOpenEvidence && (
          <button
            type="button"
            onClick={onOpenEvidence}
            className="nara-focus-inset mr-auto inline-flex min-h-9 items-center rounded-[var(--r-md)] px-2 text-[length:var(--t-ui)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            근거 열기
          </button>
        )}
        {state === "loading" ? (
          <>
            <span className="h-9 w-20 rounded-[var(--r-md)] bg-[var(--s2)]" />
            <span className="h-9 w-20 rounded-[var(--r-md)] bg-[var(--s2)]" />
          </>
        ) : unknownOutcome ? (
          <AskCheckFirstButton onClick={onCheckFirst} />
        ) : (
          <>
            {onSecondary && (
              <button
                type="button"
                disabled={locked}
                onClick={onSecondary}
                className="nara-focus-inset inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-4 text-[length:var(--t-body)] font-medium text-[var(--fg)] disabled:cursor-default disabled:opacity-40"
              >
                {secondaryLabel}
              </button>
            )}
            {onPrimary && (
              <button
                type="button"
                disabled={locked}
                onClick={onPrimary}
                className="nara-focus-inset inline-flex min-h-9 items-center rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-body)] font-semibold text-[var(--action-ink)] disabled:cursor-default disabled:opacity-40"
              >
                {state === "failed" ? "다시 하기" : primaryLabel}
              </button>
            )}
          </>
        )}
      </AskCardActions>
    </AskCardSurface>
  );
}
