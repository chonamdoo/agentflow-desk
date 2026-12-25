import type {
  AfAttachBlocked,
  AfCapacity,
  AfCard,
  AfPr,
  AfRecordUiRenderRequest,
  AfRun,
} from "@codeden/contracts";
import {
  AlertTriangle,
  ChevronRight,
  GitMerge,
  GitPullRequest,
  Pause,
  Pin,
  Play,
  RefreshCw,
  RotateCcw,
  Trash2,
  XCircle,
} from "lucide-react";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { recordUiCardRendered } from "@/lib/af-diagnostics";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { attachBlockedNextKey, formatAttachBlockedReason } from "./af-attach";
import { AfCardActions, type ExecuteAf } from "./af-card-actions";
import { AfRequestBanner } from "./af-request-banner";
import {
  type AfRequestBannerRecord,
  type PinnedAbortTarget,
  pinnedTargetId,
  resolvePinnedAbortTarget,
} from "./af-request-banner-state";
import { AfRunReviewersView } from "./af-review-panel";
import { resolveAuthoritativeCardState } from "./af-run-truth";
import { ABORTING_SLOW_HEADING, ABORTING_THRESHOLD_MS } from "./af-scope-badge";
import type { TaskDetailTrigger } from "./af-task-navigation";

export function cardStateBadgeClass(state: string): string {
  switch (state.toUpperCase()) {
    case "WORKING":
      return "border-transparent bg-[color-mix(in_oklch,var(--running,var(--status-running))_15%,transparent)] text-[var(--running,var(--status-running))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--running,var(--status-running))_30%,transparent)]";
    case "IDLE":
    case "QUEUED":
    case "PAUSED":
    case "CANCELLED":
      return "border-transparent bg-[color-mix(in_oklch,var(--idle,var(--status-idle))_15%,transparent)] text-[var(--idle,var(--status-idle))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--idle,var(--status-idle))_30%,transparent)]";
    case "NEEDS_YOU":
      return "border-transparent bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_15%,transparent)] text-[var(--needs,var(--status-waiting))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--needs,var(--status-waiting))_30%,transparent)]";
    case "READY_TO_MERGE":
      return "border-transparent bg-[color-mix(in_oklch,var(--done,var(--status-done))_15%,transparent)] text-[var(--done,var(--status-done))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--done,var(--status-done))_30%,transparent)]";
    case "PR_OPEN":
      return "border-transparent bg-[color-mix(in_oklch,var(--human)_15%,transparent)] text-[var(--human)] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--human)_30%,transparent)]";
    case "MERGED":
      return "border-transparent bg-[color-mix(in_oklch,var(--merged)_15%,transparent)] text-[var(--merged)] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--merged)_30%,transparent)]";
    case "BLOCKED":
      return "border-transparent bg-[color-mix(in_oklch,var(--failed)_15%,transparent)] text-[var(--failed)] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_30%,transparent)]";
    case "ABORTING":
      return "border-transparent bg-[color-mix(in_oklch,var(--refusal)_15%,transparent)] text-[var(--refusal)] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--refusal)_30%,transparent)]";
    default:
      return "border-transparent bg-[var(--s2,var(--muted))] text-[var(--fg3,var(--muted-foreground))] shadow-[inset_0_0_0_1px_var(--line,var(--border))]";
  }
}

export function CardStateGlyph({ state }: { state: string }) {
  const s = state.toUpperCase();
  return (
    <svg
      aria-hidden="true"
      viewBox="0 0 12 12"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.4"
      strokeLinecap="round"
      strokeLinejoin="round"
      className="size-3 shrink-0"
    >
      {s === "WORKING" && <path d="M6 1.5a4.5 4.5 0 1 1-3.18 1.32" />}
      {s === "QUEUED" && (
        <>
          <rect x="2" y="2" width="5.5" height="5.5" rx="1" />
          <path d="M4.5 9.5h4.5a1 1 0 0 0 1-1V4.5" />
        </>
      )}
      {s === "NEEDS_YOU" && (
        <>
          <circle cx="6" cy="6" r="4.5" />
          <path d="M6 3.7v2.7" />
          <circle cx="6" cy="8.4" r="0.4" fill="currentColor" stroke="none" />
        </>
      )}
      {s === "BLOCKED" && (
        <>
          <circle cx="6" cy="6" r="4.5" />
          <path d="M3.8 6h4.4" />
        </>
      )}
      {s === "PAUSED" && (
        <>
          <path d="M4.3 3v6" />
          <path d="M7.7 3v6" />
        </>
      )}
      {s === "READY_TO_MERGE" && (
        <>
          <circle cx="6" cy="6" r="4.5" />
          <path d="M4 6.1 5.4 7.5 8.2 4.6" />
        </>
      )}
      {s === "PR_OPEN" && (
        <>
          <circle cx="3.5" cy="3" r="1.2" />
          <circle cx="3.5" cy="9" r="1.2" />
          <circle cx="8.5" cy="4.2" r="1.2" />
          <path d="M3.5 4.2v3.6M8.5 5.4v.6c0 1.4-1 2-2.5 2H4.7" />
        </>
      )}
      {s === "MERGED" && (
        <>
          <circle cx="3.5" cy="3" r="1.2" />
          <circle cx="3.5" cy="9" r="1.2" />
          <circle cx="8.5" cy="8.5" r="1.2" />
          <path d="M3.5 4.2v3.6M3.5 4.5c0 2 1.2 3.2 3.8 3.8" />
        </>
      )}
      {s === "ABORTING" && <circle cx="6" cy="6" r="4.5" strokeDasharray="2.1 1.7" />}
      {s === "CANCELLED" && (
        <>
          <circle cx="6" cy="6" r="4.5" />
          <path d="M4.3 4.3 7.7 7.7M7.7 4.3 4.3 7.7" />
        </>
      )}
      {(s === "IDLE" ||
        ![
          "WORKING",
          "QUEUED",
          "NEEDS_YOU",
          "BLOCKED",
          "PAUSED",
          "READY_TO_MERGE",
          "PR_OPEN",
          "MERGED",
          "ABORTING",
          "CANCELLED",
        ].includes(s)) && <circle cx="6" cy="6" r="2.2" fill="currentColor" stroke="none" />}
    </svg>
  );
}

export function AfCardRow({
  projectId,
  card,
  matchingRun,
  matchingPr,
  attachBlocked,
  capacity,
  grade,
  containment,
  selectedRunId,
  onSelectRun,
  onNavKeyDown,
  onRestart,
  busy,
  cancelBusy = busy,
  startLocked = false,
  mutationsLocked = false,
  reachable = true,
  requestBanners = [],
  onAbortTarget,
  onRetryBanner,
  onRereadBoard,
  executeAf,
  onRenderReport,
}: {
  projectId: string;
  card: AfCard;
  matchingRun?: AfRun;
  matchingPr?: AfPr;
  attachBlocked?: AfAttachBlocked;
  capacity?: AfCapacity | null;
  grade?: string;
  containment?: string;
  selectedRunId?: string | null;
  onSelectRun?: (runId: string | null, trigger?: TaskDetailTrigger) => void;
  onNavKeyDown?: (event: React.KeyboardEvent<HTMLButtonElement>) => void;
  onRestart: () => void;
  busy: boolean;
  cancelBusy?: boolean;
  startLocked?: boolean;
  mutationsLocked?: boolean;
  reachable?: boolean;
  requestBanners?: readonly AfRequestBannerRecord[];
  onAbortTarget?: (target: PinnedAbortTarget) => void;
  onRetryBanner?: (banner: AfRequestBannerRecord) => void;
  onRereadBoard?: () => void;
  executeAf: ExecuteAf;
  onRenderReport?: (report: AfRecordUiRenderRequest) => void;
}) {
  const cardKey = card.key;
  const authState = resolveAuthoritativeCardState(card, matchingRun);
  const effectiveState = authState.displayState;
  const completionAuthorized = authState.runDoneConfirmed;
  const isSelected = Boolean(card.run && card.run === selectedRunId);
  const cleanupPending = matchingRun?.cleanup?.pending?.length
    ? matchingRun.cleanup.pending
    : (card.cleanup?.pending ?? []);
  const abort = resolvePinnedAbortTarget(projectId, card);
  const isAborting = effectiveState === "ABORTING";
  const { lang, t } = useI18n();
  const gcRunAvailable = isCapabilityAvailable(useCapabilities(), "af.gc_run");
  const [localAbortingSince, setLocalAbortingSince] = useState<number | null>(null);
  const [abortingSlow, setAbortingSlow] = useState(false);

  useEffect(() => {
    const report = recordUiCardRendered(
      {
        projectId,
        runId: card.run,
        requestId: card.request_id,
        origin: card.origin,
      },
      effectiveState,
      undefined,
      { autoPostOnly: true },
    );
    if (report && onRenderReport) {
      onRenderReport(report);
    }
  }, [onRenderReport, projectId, card.run, card.request_id, card.origin, effectiveState]);

  useEffect(() => {
    if (!isAborting) {
      setLocalAbortingSince(null);
      setAbortingSlow(false);
      return;
    }
    const since = card.aborting_since ?? localAbortingSince ?? Date.now();
    if (card.aborting_since === undefined && localAbortingSince === null) {
      setLocalAbortingSince(since);
    }
    const remaining = ABORTING_THRESHOLD_MS + 1 - (Date.now() - since);
    if (remaining <= 0) {
      setAbortingSlow(true);
      return;
    }
    setAbortingSlow(false);
    const timer = setTimeout(() => setAbortingSlow(true), remaining);
    return () => clearTimeout(timer);
  }, [isAborting, card.aborting_since, localAbortingSince]);

  const recoverySteps = matchingRun?.cleanup?.recovery ?? [];

  return (
    <div
      data-testid={`af-card-${cardKey}`}
      data-af-card-row={cardKey}
      data-af-card-key={cardKey}
      data-af-run-id={card.run ?? undefined}
      data-state={effectiveState}
      data-run-done={authState.runDoneConfirmed ? "true" : "false"}
      className={cn(
        "px-4 py-3.5 transition-colors duration-[var(--dur-1)] ease-[var(--e-out)] hover:bg-[var(--s2)]/45 [box-shadow:inset_0_-1px_0_var(--line)] last:[box-shadow:none]",
        effectiveState === "NEEDS_YOU" && "bg-[color-mix(in_oklch,var(--needs)_5%,var(--s1))]",
        isSelected &&
          "bg-[var(--s2)] [box-shadow:inset_2px_0_0_var(--ember),inset_0_-1px_0_var(--line)]",
      )}
    >
      <div className="flex flex-wrap items-start justify-between gap-3 max-md:gap-2">
        <div className="flex min-w-0 flex-[1_1_12rem] flex-wrap items-center gap-2">
          <span
            data-testid="af-card-state"
            className={cn(
              "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-mono text-2xs font-medium uppercase tracking-[0.02em]",
              cardStateBadgeClass(effectiveState),
            )}
          >
            <CardStateGlyph state={effectiveState} />
            {effectiveState}
          </span>
          {card.run ? (
            <button
              type="button"
              data-testid={`af-card-title-${cardKey}`}
              data-af-nav-control="title"
              data-af-card-key={cardKey}
              data-af-run-id={card.run}
              aria-controls="project-work-drawer"
              aria-label={`${card.title || cardKey} · 실행 ${card.run} 상세 열기`}
              onKeyDown={onNavKeyDown}
              onClick={(event) => {
                if (!card.run) return;
                onSelectRun?.(card.run, {
                  cardKey,
                  runId: card.run,
                  control: "title",
                  element: event.currentTarget,
                });
              }}
              className="t-ui inline-flex min-h-11 max-w-full cursor-pointer items-center rounded-[var(--r-sm)] text-left font-semibold leading-snug text-[var(--fg)] [overflow-wrap:anywhere] transition-colors hover:text-[var(--ember)] hover:underline hover:underline-offset-4 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ember)] focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--s1)] md:min-h-0"
            >
              {card.title || cardKey}
            </button>
          ) : (
            <span
              data-testid={`af-card-title-${cardKey}`}
              className="t-ui max-w-full font-semibold leading-snug text-[var(--fg)] [overflow-wrap:anywhere]"
            >
              {card.title || cardKey}
            </span>
          )}
          {authState.unverifiedCompletionClaim && (
            <span
              data-testid="af-card-run-done-missing"
              className="inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[color-mix(in_oklch,var(--needs)_12%,transparent)] px-[var(--s2u)] py-[var(--s1u)] font-mono text-3xs font-medium text-[var(--needs)]"
            >
              run.done 미확인 · 자기 보고({authState.claimedState})
            </span>
          )}
          {card.refused && (
            <span
              data-testid="af-card-refused"
              className="inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--refusal)_36%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_14%,transparent)] px-2 py-0.5 font-mono text-2xs text-[var(--refusal)]"
            >
              시작 거부: {card.refused}
            </span>
          )}
          {grade && (
            <span
              data-testid="af-scope-grade"
              className="chip t-3xs py-0.5 font-mono text-[var(--fg2)]"
            >
              Grade: {grade}
            </span>
          )}
          {containment && (
            <span
              data-testid="af-scope-containment"
              className="chip t-3xs py-0.5 font-mono text-[var(--fg3)]"
            >
              {containment}
            </span>
          )}
          {cleanupPending.length > 0 && (
            <span
              data-testid="af-cleanup-pending"
              className="inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[color-mix(in_oklch,var(--needs)_12%,transparent)] px-2 py-0.5 font-mono text-3xs font-medium text-[var(--needs)]"
            >
              정리 대기:{" "}
              {cleanupPending
                .map((p) => (typeof p === "string" ? p : JSON.stringify(p)))
                .join(", ")}
            </span>
          )}
        </div>

        {card.run && (
          <button
            type="button"
            data-testid={`af-card-select-run-${card.run}`}
            data-af-nav-control="run"
            data-af-card-key={cardKey}
            data-af-run-id={card.run}
            aria-controls="project-work-drawer"
            aria-label={`실행 ${card.run} 상세`}
            onKeyDown={onNavKeyDown}
            onClick={(event) => {
              if (!card.run) return;
              onSelectRun?.(card.run, {
                cardKey,
                runId: card.run,
                control: "run",
                element: event.currentTarget,
              });
            }}
            className={cn(
              "chip t-3xs inline-flex min-h-11 max-w-full shrink-0 cursor-pointer items-center gap-[var(--s3u)] py-1 pl-2.5 pr-[var(--s3u)] font-mono transition-[background-color,color,box-shadow] duration-[var(--dur-1)] ease-[var(--e-out)] transform-none hover:transform-none active:transform-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--ember)] focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--s1)] max-md:gap-1.5 md:min-h-8",
              isSelected &&
                "text-[var(--fg)] [box-shadow:inset_0_0_0_1px_color-mix(in_oklch,var(--ember)_48%,transparent)]",
            )}
          >
            <span className="min-w-0 whitespace-normal [overflow-wrap:anywhere]">
              run: {card.run}
            </span>
            <ChevronRight className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
          </button>
        )}
      </div>

      <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 font-mono text-3xs text-[var(--fg4)]">
        {card.origin && <span>출처: {card.origin}</span>}
        {card.provider && <span>모델: {card.provider}</span>}
        {card.host && <span>호스트: {card.host}</span>}
        {matchingRun?.worktree && <span className="truncate">경로: {matchingRun.worktree}</span>}
        {effectiveState === "QUEUED" && (
          <span data-testid="af-card-queued-note" className="text-[var(--refusal)]">
            동시 실행 상한 대기 중
            {capacity && capacity.max_live_runs > 0
              ? ` (${capacity.counted}/${capacity.max_live_runs})`
              : ""}
          </span>
        )}
        {matchingPr &&
          completionAuthorized &&
          (effectiveState === "PR_OPEN" || effectiveState === "MERGED") &&
          (/^https?:\/\//.test(matchingPr.url) ? (
            <a
              data-testid="af-card-pr-link"
              href={matchingPr.url}
              target="_blank"
              rel="noreferrer"
              className={cn(
                "hover:underline",
                matchingPr.merged || effectiveState === "MERGED"
                  ? "text-[var(--merged)]"
                  : "text-[var(--human)]",
              )}
            >
              PR{matchingPr.merged || effectiveState === "MERGED" ? " 머지됨" : ""}
              {matchingPr.sha ? ` (${matchingPr.sha.slice(0, 7)})` : ""}
            </a>
          ) : (
            <span
              data-testid="af-card-pr-link"
              className={cn(
                matchingPr.merged || effectiveState === "MERGED"
                  ? "text-[var(--merged)]"
                  : "text-[var(--human)]",
              )}
            >
              PR{matchingPr.merged || effectiveState === "MERGED" ? " 머지됨" : ""}
              {matchingPr.sha ? ` (${matchingPr.sha.slice(0, 7)})` : ""}
            </span>
          ))}
      </div>

      {matchingRun?.review && <AfRunReviewersView review={matchingRun.review} />}

      {attachBlocked && (
        <div
          data-testid="af-card-attach-blocked"
          data-attach-code={attachBlocked.code}
          className={cn(
            "mt-2 flex items-center gap-1.5 rounded-[var(--r-md)] border px-2.5 py-1.5 text-2xs",
            attachBlocked.code === "stalled"
              ? "border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] text-[var(--needs)]"
              : attachBlocked.code === "backed_off"
                ? "border-[color-mix(in_oklch,var(--failed)_36%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] text-[var(--failed)]"
                : "border-[color-mix(in_oklch,var(--refusal)_36%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_10%,var(--s1))] text-[var(--refusal)]",
          )}
        >
          <AlertTriangle className="size-3.5 shrink-0" />
          <div className="min-w-0">
            <p>{formatAttachBlockedReason(attachBlocked, lang)}</p>
            <p data-testid="af-card-attach-next">{t(attachBlockedNextKey(attachBlocked.code))}</p>
          </div>
        </div>
      )}

      {isAborting && abortingSlow && (
        <div
          role="alert"
          data-testid="af-aborting-slow-notice"
          className="mt-3 space-y-1 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3.5 py-2.5 text-xs text-[var(--needs)]"
        >
          <div className="flex items-center gap-1.5 font-medium">
            <AlertTriangle className="size-3.5 shrink-0" />
            <span>{ABORTING_SLOW_HEADING}</span>
          </div>
          <p className="text-2xs text-[var(--fg2)]">
            <code className="rounded bg-[var(--sunk)] px-1 py-0.5 font-mono">af doctor</code> 및{" "}
            <code className="rounded bg-[var(--sunk)] px-1 py-0.5 font-mono">
              af status --all --board
            </code>
            {card.run ? (
              <>
                {" "}
                실행 후 필요하면{" "}
                <code className="rounded bg-[var(--sunk)] px-1 py-0.5 font-mono">
                  af reconcile --run {card.run}
                </code>{" "}
                또는 프로세스 목록을 확인하세요.
              </>
            ) : (
              "로 잔류 프로세스와 정리 상태를 확인하세요."
            )}
          </p>
          {recoverySteps.length > 0 && (
            <div className="font-mono text-3xs text-[var(--fg3)]">{recoverySteps.join(" · ")}</div>
          )}
        </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-1.5">
        {(effectiveState === "CANCELLED" ||
          (effectiveState === "MERGED" && completionAuthorized)) && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy || startLocked}
            data-testid="af-action-restart"
            onClick={onRestart}
          >
            <RotateCcw className="mr-1 size-3" />
            다시 시작
          </Button>
        )}

        {card.run &&
          (effectiveState === "WORKING" ||
            effectiveState === "IDLE" ||
            effectiveState === "NEEDS_YOU") && (
            <Button
              size="sm"
              variant="outline"
              disabled={busy || mutationsLocked}
              data-testid="af-action-pause"
              onClick={() =>
                void executeAf("pause", { project: projectId, run: card.run }, "작업을 멈췄습니다.")
              }
            >
              <Pause className="mr-1 size-3" />
              멈춤
            </Button>
          )}

        {card.run && effectiveState === "PAUSED" && matchingRun?.desired !== "held" && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy || mutationsLocked}
            data-testid="af-action-resume"
            onClick={() =>
              void executeAf(
                "resume",
                { project: projectId, run: card.run },
                "작업을 다시 켰습니다.",
              )
            }
          >
            <Play className="mr-1 size-3" />
            다시 켜기
          </Button>
        )}

        {abort &&
          effectiveState !== "CANCELLED" &&
          effectiveState !== "MERGED" &&
          effectiveState !== "ABORTING" && (
            <Button
              size="sm"
              variant="destructive"
              disabled={cancelBusy || mutationsLocked}
              data-testid="af-action-abort"
              onClick={() => {
                if (onAbortTarget) {
                  onAbortTarget(abort);
                } else {
                  void executeAf(abort.op, abort.body, "작업 끝내기를 요청했습니다.");
                }
              }}
            >
              <XCircle className="mr-1 size-3" />
              작업 끝내기
            </Button>
          )}

        {card.run && effectiveState === "READY_TO_MERGE" && completionAuthorized && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy || mutationsLocked}
            data-testid="af-action-publish"
            onClick={() =>
              void executeAf(
                "publish",
                { project: projectId, run: card.run },
                "PR 작성을 요청했습니다.",
              )
            }
          >
            <GitPullRequest className="mr-1 size-3" />
            PR 만들기
          </Button>
        )}

        {card.run &&
          effectiveState === "PR_OPEN" &&
          completionAuthorized &&
          matchingPr &&
          !matchingPr.merged &&
          matchingPr.sha && (
            <Button
              size="sm"
              variant="default"
              disabled={busy || mutationsLocked}
              data-testid="af-action-merge"
              className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
              onClick={() =>
                void executeAf(
                  "merge",
                  { project: projectId, run: card.run, expect: matchingPr.sha },
                  "머지를 요청했습니다.",
                )
              }
            >
              <GitMerge className="mr-1 size-3" />
              머지
            </Button>
          )}

        {(card.run || (card.request_id && cleanupPending.length > 0)) && (
          <Button
            size="sm"
            variant="ghost"
            disabled={busy || mutationsLocked}
            data-testid="af-action-reconcile"
            onClick={() => {
              if (card.run) {
                void executeAf(
                  "reconcile",
                  { project: projectId, run: card.run },
                  "정리 다시 하기를 요청했습니다.",
                );
              } else if (card.request_id) {
                void executeAf(
                  "abort",
                  { project: projectId, request_id: card.request_id },
                  "정리 다시 하기를 요청했습니다.",
                );
              }
            }}
          >
            <RefreshCw className="mr-1 size-3" />
            정리 다시 하기
          </Button>
        )}

        {Boolean(card.origin?.startsWith("card:")) && (
          <Button
            size="sm"
            variant="ghost"
            disabled={busy || mutationsLocked}
            data-testid="af-action-claim"
            onClick={() =>
              void executeAf(
                "claim",
                {
                  project: projectId,
                  card: card.origin?.slice("card:".length) ?? "",
                },
                "작업을 이 호스트에 연결했습니다.",
              )
            }
          >
            <Pin className="mr-1 size-3" />
            여기에 연결
          </Button>
        )}

        {card.run && matchingRun?.worktree && gcRunAvailable && (
          <span className="inline-flex items-center gap-1.5">
            <Button
              size="sm"
              variant="ghost"
              disabled={busy || mutationsLocked}
              data-testid="af-action-gc"
              onClick={() =>
                void executeAf(
                  "gc",
                  { project: projectId, run: card.run },
                  "워크트리 정리를 요청했습니다.",
                )
              }
            >
              <Trash2 className="mr-1 size-3" />
              워크트리 정리
            </Button>
            <span className="text-xs text-[var(--fg3)]">{t("project.gcCacheNote")}</span>
          </span>
        )}

        {card.run && matchingRun?.actions && (
          <AfCardActions
            actions={matchingRun.actions}
            projectId={projectId}
            runId={card.run}
            busy={busy || mutationsLocked}
            executeAf={executeAf}
          />
        )}
      </div>

      {requestBanners.map((banner) => (
        <AfRequestBanner
          key={pinnedTargetId(banner.target)}
          banner={banner}
          reachable={reachable}
          busy={cancelBusy || mutationsLocked}
          onRetry={(item) => onRetryBanner?.(item)}
          onReread={() => onRereadBoard?.()}
        />
      ))}
    </div>
  );
}
