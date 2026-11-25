import type { AfCapacity, AfCard, AfPr, AfRecordUiRenderRequest, AfRun } from "@codeden/contracts";
import {
  AlertTriangle,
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
import { cn } from "@/lib/utils";
import { AfCardActions, type ExecuteAf } from "./af-card-actions";
import { ABORTING_SLOW_HEADING, ABORTING_THRESHOLD_MS } from "./af-scope-badge";

export function cardStateBadgeClass(state: string): string {
  switch (state.toUpperCase()) {
    case "WORKING":
      return "border-[color-mix(in_oklch,var(--running,var(--status-running))_32%,transparent)] bg-[color-mix(in_oklch,var(--running,var(--status-running))_12%,transparent)] text-[var(--running,var(--status-running))]";
    case "IDLE":
    case "QUEUED":
    case "PAUSED":
    case "CANCELLED":
      return "border-[color-mix(in_oklch,var(--idle,var(--status-idle))_32%,transparent)] bg-[color-mix(in_oklch,var(--idle,var(--status-idle))_12%,transparent)] text-[var(--idle,var(--status-idle))]";
    case "NEEDS_YOU":
      return "border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_38%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_14%,transparent)] text-[var(--needs,var(--status-waiting))]";
    case "READY_TO_MERGE":
      return "border-[color-mix(in_oklch,var(--done,var(--status-done))_32%,transparent)] bg-[color-mix(in_oklch,var(--done,var(--status-done))_12%,transparent)] text-[var(--done,var(--status-done))]";
    case "PR_OPEN":
      return "border-[color-mix(in_oklch,var(--human,oklch(0.735_0.145_212))_32%,transparent)] bg-[color-mix(in_oklch,var(--human,oklch(0.735_0.145_212))_12%,transparent)] text-[var(--human,oklch(0.735_0.145_212))]";
    case "MERGED":
      return "border-[color-mix(in_oklch,var(--merged,oklch(0.745_0.140_302))_32%,transparent)] bg-[color-mix(in_oklch,var(--merged,oklch(0.745_0.140_302))_12%,transparent)] text-[var(--merged,oklch(0.745_0.140_302))]";
    case "BLOCKED":
      return "border-[color-mix(in_oklch,var(--failed,var(--status-failed))_34%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_12%,transparent)] text-[var(--failed,var(--status-failed))]";
    case "ABORTING":
      return "border-[color-mix(in_oklch,var(--refusal,oklch(0.705_0.050_250))_34%,transparent)] bg-[color-mix(in_oklch,var(--refusal,oklch(0.705_0.050_250))_12%,transparent)] text-[var(--refusal,oklch(0.705_0.050_250))]";
    default:
      return "border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--fg3,var(--muted-foreground))]";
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
  capacity,
  grade,
  containment,
  selectedRunId,
  onSelectRun,
  onRestart,
  busy,
  cancelBusy = busy,
  executeAf,
  onRenderReport,
}: {
  projectId: string;
  card: AfCard;
  matchingRun?: AfRun;
  matchingPr?: AfPr;
  capacity?: AfCapacity | null;
  grade?: string;
  containment?: string;
  selectedRunId?: string | null;
  onSelectRun?: (runId: string | null) => void;
  onRestart: () => void;
  busy: boolean;
  cancelBusy?: boolean;
  executeAf: ExecuteAf;
  onRenderReport?: (report: AfRecordUiRenderRequest) => void;
}) {
  const cardKey = card.key;
  const isSelected = Boolean(card.run && card.run === selectedRunId);
  const cleanupPending = matchingRun?.cleanup?.pending?.length
    ? matchingRun.cleanup.pending
    : (card.cleanup?.pending ?? []);
  const originCard = card.origin?.startsWith("card:") ? card.origin.slice("card:".length) : null;
  const abort = originCard
    ? { op: "abort", body: { project: projectId, card: originCard } }
    : card.run
      ? { op: "abort-run", body: { project: projectId, run: card.run } }
      : null;
  const isAborting = card.card_state === "ABORTING";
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
      card.card_state,
      undefined,
      { autoPostOnly: true },
    );
    if (report && onRenderReport) {
      onRenderReport(report);
    }
  }, [onRenderReport, projectId, card.run, card.request_id, card.origin, card.card_state]);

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
      data-state={card.card_state}
      className={cn(
        "rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))] transition-all",
        card.card_state === "NEEDS_YOU" &&
          "border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_38%,transparent)]",
        isSelected &&
          "border-[color-mix(in_oklch,var(--ember,var(--primary))_55%,transparent)] bg-[var(--s2,var(--card))] ring-1 ring-[color-mix(in_oklch,var(--ember,var(--primary))_35%,transparent)]",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <span className="font-mono text-xs font-semibold tracking-[-0.01em] text-[var(--fg,var(--foreground))]">
            {card.title || cardKey}
          </span>
          <span
            data-testid="af-card-state"
            className={cn(
              "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-mono text-2xs font-medium uppercase tracking-[0.02em]",
              cardStateBadgeClass(card.card_state),
            )}
          >
            <CardStateGlyph state={card.card_state} />
            {card.card_state}
          </span>
          {card.refused && (
            <span
              data-testid="af-card-refused"
              className="inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--refusal,oklch(0.705_0.050_250))_34%,transparent)] bg-[color-mix(in_oklch,var(--refusal,oklch(0.705_0.050_250))_12%,transparent)] px-2 py-0.5 font-mono text-2xs text-[var(--refusal,oklch(0.705_0.050_250))]"
            >
              시작 거부: {card.refused}
            </span>
          )}
          {grade && (
            <span
              data-testid="af-scope-grade"
              className="inline-flex items-center rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 font-mono text-3xs font-medium text-[var(--fg2,var(--secondary-foreground))]"
            >
              Grade: {grade}
            </span>
          )}
          {containment && (
            <span
              data-testid="af-scope-containment"
              className="inline-flex items-center rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 font-mono text-3xs font-medium text-[var(--fg3,var(--secondary-foreground))]"
            >
              {containment}
            </span>
          )}
          {cleanupPending.length > 0 && (
            <span
              data-testid="af-cleanup-pending"
              className="inline-flex items-center rounded-full border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_35%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,transparent)] px-2 py-0.5 font-mono text-3xs font-medium text-[var(--needs,var(--status-waiting))]"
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
            onClick={() => onSelectRun?.(card.run === selectedRunId ? null : (card.run ?? null))}
            className={cn(
              "inline-flex items-center rounded-full border px-2 py-0.5 font-mono text-2xs transition-colors cursor-pointer",
              isSelected
                ? "border-[color-mix(in_oklch,var(--ember,var(--primary))_45%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] text-[var(--fg,var(--foreground))]"
                : "border-[var(--line,var(--border))] bg-[var(--s2,var(--muted))] text-[var(--fg3,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]",
            )}
          >
            run: {card.run}
          </button>
        )}
      </div>

      <div className="mt-2.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-2xs text-[var(--fg3,var(--muted-foreground))]">
        {card.origin && <span className="font-mono">출처: {card.origin}</span>}
        {card.provider && <span>모델: {card.provider}</span>}
        {card.host && <span className="font-mono">호스트: {card.host}</span>}
        {matchingRun?.worktree && (
          <span className="truncate font-mono">경로: {matchingRun.worktree}</span>
        )}
        {card.card_state === "QUEUED" && (
          <span
            data-testid="af-card-queued-note"
            className="font-mono text-[var(--refusal,oklch(0.705_0.050_250))]"
          >
            동시 실행 상한 대기 중
            {capacity && capacity.max_live_runs > 0
              ? ` (${capacity.counted}/${capacity.max_live_runs})`
              : ""}
          </span>
        )}
        {matchingPr &&
          (card.card_state === "PR_OPEN" || card.card_state === "MERGED") &&
          (/^https?:\/\//.test(matchingPr.url) ? (
            <a
              data-testid="af-card-pr-link"
              href={matchingPr.url}
              target="_blank"
              rel="noreferrer"
              className={cn(
                "font-mono hover:underline",
                matchingPr.merged || card.card_state === "MERGED"
                  ? "text-[var(--merged,oklch(0.745_0.140_302))]"
                  : "text-[var(--human,oklch(0.735_0.145_212))]",
              )}
            >
              PR{matchingPr.merged || card.card_state === "MERGED" ? " 병합됨" : ""}
              {matchingPr.sha ? ` (${matchingPr.sha.slice(0, 7)})` : ""}
            </a>
          ) : (
            <span
              data-testid="af-card-pr-link"
              className={cn(
                "font-mono",
                matchingPr.merged || card.card_state === "MERGED"
                  ? "text-[var(--merged,oklch(0.745_0.140_302))]"
                  : "text-[var(--human,oklch(0.735_0.145_212))]",
              )}
            >
              PR{matchingPr.merged || card.card_state === "MERGED" ? " 병합됨" : ""}
              {matchingPr.sha ? ` (${matchingPr.sha.slice(0, 7)})` : ""}
            </span>
          ))}
      </div>

      {isAborting && abortingSlow && (
        <div
          role="alert"
          data-testid="af-aborting-slow-notice"
          className="mt-3 rounded-lg border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_10%,var(--s1,var(--card)))] px-3 py-2.5 text-xs text-[var(--needs,var(--status-waiting))] space-y-1"
        >
          <div className="flex items-center gap-1.5 font-medium">
            <AlertTriangle className="size-3.5 shrink-0" />
            <span>{ABORTING_SLOW_HEADING}</span>
          </div>
          <p className="text-2xs text-[var(--fg2,var(--foreground))]/90">
            <code className="rounded bg-[var(--sunk,var(--muted))] px-1 py-0.5 font-mono">
              af doctor
            </code>{" "}
            및{" "}
            <code className="rounded bg-[var(--sunk,var(--muted))] px-1 py-0.5 font-mono">
              af status --all --board
            </code>
            {card.run ? (
              <>
                {" "}
                실행 후 필요하면{" "}
                <code className="rounded bg-[var(--sunk,var(--muted))] px-1 py-0.5 font-mono">
                  af reconcile --run {card.run}
                </code>{" "}
                또는 프로세스 목록을 확인하세요.
              </>
            ) : (
              "로 잔류 프로세스와 정리 상태를 확인하세요."
            )}
          </p>
          {recoverySteps.length > 0 && (
            <div className="font-mono text-3xs text-[var(--fg3,var(--muted-foreground))]">
              {recoverySteps.join(" · ")}
            </div>
          )}
        </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t border-[var(--line,var(--border))] pt-2.5">
        {(card.card_state === "CANCELLED" || card.card_state === "MERGED") && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            data-testid="af-action-restart"
            onClick={onRestart}
          >
            <RotateCcw className="mr-1 size-3" />
            다시 시작
          </Button>
        )}

        {card.run &&
          (card.card_state === "WORKING" ||
            card.card_state === "IDLE" ||
            card.card_state === "NEEDS_YOU") && (
            <Button
              size="sm"
              variant="outline"
              disabled={busy}
              data-testid="af-action-pause"
              onClick={() =>
                void executeAf(
                  "pause",
                  { project: projectId, run: card.run },
                  "작업을 일시정지했습니다.",
                )
              }
            >
              <Pause className="mr-1 size-3" />
              일시정지
            </Button>
          )}

        {card.run && card.card_state === "PAUSED" && matchingRun?.desired !== "held" && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            data-testid="af-action-resume"
            onClick={() =>
              void executeAf(
                "resume",
                { project: projectId, run: card.run },
                "작업을 재개했습니다.",
              )
            }
          >
            <Play className="mr-1 size-3" />
            재개
          </Button>
        )}

        {abort &&
          card.card_state !== "CANCELLED" &&
          card.card_state !== "MERGED" &&
          card.card_state !== "ABORTING" && (
            <Button
              size="sm"
              variant="destructive"
              disabled={cancelBusy}
              data-testid="af-action-abort"
              onClick={() => void executeAf(abort.op, abort.body, "작업 취소를 요청했습니다.")}
            >
              <XCircle className="mr-1 size-3" />
              취소
            </Button>
          )}

        {card.run && card.card_state === "READY_TO_MERGE" && (
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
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
          card.card_state === "PR_OPEN" &&
          matchingPr &&
          !matchingPr.merged &&
          matchingPr.sha && (
            <Button
              size="sm"
              variant="default"
              disabled={busy}
              data-testid="af-action-merge"
              className="bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] hover:bg-[var(--action-hover,var(--foreground))]/90"
              onClick={() =>
                void executeAf(
                  "merge",
                  { project: projectId, run: card.run, expect: matchingPr.sha },
                  "병합을 요청했습니다.",
                )
              }
            >
              <GitMerge className="mr-1 size-3" />
              병합
            </Button>
          )}

        {(card.run || (card.request_id && cleanupPending.length > 0)) && (
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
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
            disabled={busy}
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
            여기에 붙이기
          </Button>
        )}

        {card.run && matchingRun?.worktree && (
          <Button
            size="sm"
            variant="ghost"
            disabled={busy}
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
        )}

        {card.run && matchingRun?.actions && (
          <AfCardActions
            actions={matchingRun.actions}
            projectId={projectId}
            runId={card.run}
            busy={busy}
            executeAf={executeAf}
          />
        )}
      </div>
    </div>
  );
}
