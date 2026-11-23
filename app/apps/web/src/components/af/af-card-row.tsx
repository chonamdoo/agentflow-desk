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
      return "border-blue-500/30 bg-blue-500/10 text-blue-500";
    case "IDLE":
      return "border-sky-500/30 bg-sky-500/10 text-sky-500";
    case "QUEUED":
      return "border-amber-500/30 bg-amber-500/10 text-amber-500";
    case "PAUSED":
      return "border-yellow-500/30 bg-yellow-500/10 text-yellow-500";
    case "NEEDS_YOU":
      return "border-purple-500/30 bg-purple-500/10 text-purple-500 animate-pulse";
    case "READY_TO_MERGE":
    case "PR_OPEN":
    case "MERGED":
      return "border-emerald-500/30 bg-emerald-500/10 text-emerald-500";
    case "BLOCKED":
      return "border-rose-500/30 bg-rose-500/10 text-rose-500";
    case "ABORTING":
    case "CANCELLED":
      return "border-zinc-500/30 bg-zinc-500/10 text-zinc-400";
    default:
      return "border-border bg-muted text-muted-foreground";
  }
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
        "rounded-xl border border-border bg-card p-4 transition-colors",
        isSelected && "border-primary ring-1 ring-primary/40",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span className="font-mono text-xs font-semibold text-foreground">
            {card.title || cardKey}
          </span>
          <span
            data-testid="af-card-state"
            className={cn(
              "inline-flex items-center rounded border px-1.5 py-0.5 text-2xs font-medium uppercase",
              cardStateBadgeClass(card.card_state),
            )}
          >
            {card.card_state}
          </span>
          {card.refused && (
            <span className="text-2xs text-muted-foreground">시작 거부: {card.refused}</span>
          )}
          {grade && (
            <span
              data-testid="af-scope-grade"
              className="inline-flex items-center rounded bg-secondary px-1.5 py-0.5 text-3xs font-medium text-secondary-foreground"
            >
              Grade: {grade}
            </span>
          )}
          {containment && (
            <span
              data-testid="af-scope-containment"
              className="inline-flex items-center rounded bg-secondary px-1.5 py-0.5 text-3xs font-medium text-secondary-foreground"
            >
              {containment}
            </span>
          )}
          {cleanupPending.length > 0 && (
            <span
              data-testid="af-cleanup-pending"
              className="inline-flex items-center rounded border border-amber-500/30 px-1.5 py-0.5 text-3xs font-medium text-amber-500"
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
            className="font-mono text-2xs text-muted-foreground hover:text-foreground cursor-pointer underline decoration-dotted"
          >
            run: {card.run}
          </button>
        )}
      </div>

      <div className="mt-2 flex flex-wrap items-center gap-2 text-2xs text-muted-foreground">
        {card.origin && <span>출처: {card.origin}</span>}
        {card.provider && <span>모델: {card.provider}</span>}
        {card.host && <span>호스트: {card.host}</span>}
        {matchingRun?.worktree && (
          <span className="truncate font-mono">경로: {matchingRun.worktree}</span>
        )}
        {card.card_state === "QUEUED" && (
          <span data-testid="af-card-queued-note" className="text-amber-500">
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
              className="font-mono text-emerald-500 hover:underline"
            >
              PR{matchingPr.merged || card.card_state === "MERGED" ? " 병합됨" : ""}
              {matchingPr.sha ? ` (${matchingPr.sha.slice(0, 7)})` : ""}
            </a>
          ) : (
            <span data-testid="af-card-pr-link" className="font-mono text-emerald-500">
              PR{matchingPr.merged || card.card_state === "MERGED" ? " 병합됨" : ""}
              {matchingPr.sha ? ` (${matchingPr.sha.slice(0, 7)})` : ""}
            </span>
          ))}
      </div>

      {isAborting && abortingSlow && (
        <div
          role="alert"
          data-testid="af-aborting-slow-notice"
          className="mt-3 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs text-amber-500 space-y-1"
        >
          <div className="flex items-center gap-1.5 font-medium">
            <AlertTriangle className="size-3.5 shrink-0" />
            <span>{ABORTING_SLOW_HEADING}</span>
          </div>
          <p className="text-2xs text-amber-500/90">
            <code>af doctor</code> 및 <code>af status --all --board</code>
            {card.run ? (
              <>
                {" "}
                실행 후 필요하면 <code>af reconcile --run {card.run}</code> 또는 프로세스 목록을
                확인하세요.
              </>
            ) : (
              "로 잔류 프로세스와 정리 상태를 확인하세요."
            )}
          </p>
          {recoverySteps.length > 0 && (
            <div className="font-mono text-3xs text-amber-500/80">{recoverySteps.join(" · ")}</div>
          )}
        </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-1.5 pt-2 border-t border-border/40">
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
