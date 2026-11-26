import type { AfCard } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Plus, ShieldAlert, X } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  recordAfSnapshotCards,
  recordUiCancelAfResponse,
  recordUiCancelClick,
} from "@/lib/af-diagnostics";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import type { ExecuteAf } from "./af-card-actions";
import { AfCardRow } from "./af-card-row";
import { afPendingMessage } from "./af-feedback";
import { BEST_EFFORT_NOTICE, isBestEffortGrade, isBestEffortStdout } from "./af-scope-badge";
import { AfStartDialog } from "./af-start-dialog";

export { CardStateGlyph, cardStateBadgeClass } from "./af-card-row";

export function AfCardList({
  projectId,
  selectedRunId,
  onSelectRun,
}: {
  projectId: string;
  selectedRunId?: string | null;
  onSelectRun?: (runId: string | null) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const afState = useSnapshotData((s) => s.af, undefined);
  const [pending, setPending] = useState(() => new Set<string>());
  const [startCard, setStartCard] = useState<AfCard | null | undefined>(undefined);
  const [startRefusal, setStartRefusal] = useState<string | null>(null);
  const [hasShownStartNotice, setHasShownStartNotice] = useState(false);
  const [trackedProjectId, setTrackedProjectId] = useState(projectId);
  const [bestEffortNotice, setBestEffortNotice] = useState<{
    seq: number;
    trigger: "start" | "cancel";
  } | null>(null);

  if (trackedProjectId !== projectId) {
    setTrackedProjectId(projectId);
    setStartCard(undefined);
    setStartRefusal(null);
    setHasShownStartNotice(false);
    setBestEffortNotice(null);
  }
  const project = afState?.projects.find((p) => p.id === projectId);
  const cards = project?.cards ?? afState?.cards.filter((card) => card.project === projectId) ?? [];
  const runs = project?.runs ?? afState?.runs.filter((run) => run.project === projectId) ?? [];
  const runMap = new Map(runs.map((run) => [run.run, run]));
  const prMap = new Map((project?.prs ?? []).map((pr) => [pr.run, pr]));
  const capacity = project?.capacity ?? null;
  const queuedCount = cards.filter((card) => card.card_state === "QUEUED").length;
  const activeCards = cards.filter((card) =>
    ["WORKING", "QUEUED", "NEEDS_YOU", "IDLE", "PAUSED"].includes(card.card_state.toUpperCase()),
  );
  const empty = cards.length === 0 && runs.length === 0;
  const scopeGrade =
    project?.scope?.grade ??
    runs.find((run) => run.scope?.grade)?.scope?.grade ??
    afState?.scope?.grade;
  const bestEffortEnv = isBestEffortGrade(scopeGrade);

  const startKey = `${projectId}:start`;
  recordAfSnapshotCards(afState);
  const executeAf =
    (actionKey: string, cancelKey = actionKey, card?: AfCard): ExecuteAf =>
    async (op, body, successMsg) => {
      const isCancel = op === "abort" || op === "abort-run";
      const key = isCancel ? cancelKey : actionKey;
      const diagTarget = isCancel
        ? {
            projectId,
            runId: typeof body.run === "string" ? body.run : (card?.run ?? null),
            requestId:
              typeof body.request_id === "string" ? body.request_id : (card?.request_id ?? null),
            origin: typeof body.card === "string" ? `card:${body.card}` : (card?.origin ?? null),
          }
        : null;
      if (diagTarget) recordUiCancelClick(diagTarget);
      if (op === "start") setStartRefusal(null);
      setPending((current) => new Set(current).add(key));
      try {
        const result = await client.afOp(op, body);
        if (diagTarget) recordUiCancelAfResponse(diagTarget);
        await queryClient.refetchQueries({ queryKey: snapshotKey });
        const resultBestEffort = isBestEffortStdout(result.stdout) || bestEffortEnv;
        if (op === "start" && result.code === 0 && resultBestEffort && !hasShownStartNotice) {
          setHasShownStartNotice(true);
          setBestEffortNotice((prev) => ({ seq: (prev?.seq ?? 0) + 1, trigger: "start" }));
        } else if (
          (op === "abort" || op === "abort-run") &&
          (result.code === 0 || result.code === 4) &&
          resultBestEffort
        ) {
          setBestEffortNotice((prev) => ({ seq: (prev?.seq ?? 0) + 1, trigger: "cancel" }));
        }
        if (result.code === 4 && op === "resume") {
          toast.warning("정리가 남아 있어 작업을 재개하지 못했습니다.");
        } else if (result.code === 4) {
          toast.info(afPendingMessage(op));
        } else {
          toast.success(successMsg);
        }
        return result.code === 0;
      } catch (err) {
        const description = err instanceof Error ? err.message : String(err);
        if (op === "start") setStartRefusal(description);
        toast.error("조작 실패", { description });
        return false;
      } finally {
        setPending((current) => {
          const remaining = new Set(current);
          remaining.delete(key);
          return remaining;
        });
      }
    };

  const startButton = (
    <Button
      size="sm"
      variant="outline"
      data-testid="af-action-new-task"
      className="border-[var(--line-2)] bg-[var(--s2)] shadow-[inset_0_1px_0_var(--hl)] hover:bg-[var(--s3)]"
      onClick={() => {
        setStartRefusal(null);
        setStartCard(null);
      }}
    >
      <Plus className="mr-1 size-3" />새 작업 시작
    </Button>
  );

  const capacityBadge = capacity ? (
    <span
      data-testid="af-capacity-badge"
      className="chip t-3xs py-0.5 font-mono tabular-nums text-[var(--fg3)]"
    >
      동시 실행: {capacity.counted} /{" "}
      {capacity.max_live_runs === 0 ? "무제한" : capacity.max_live_runs}
      {queuedCount > 0 ? ` · 대기 ${queuedCount}` : ""}
    </span>
  ) : null;

  return (
    <>
      {bestEffortNotice && (
        <div
          key={bestEffortNotice.seq}
          role="alert"
          data-testid="af-best-effort-notice"
          className="mb-3 flex items-start justify-between gap-3 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-4 py-3 text-xs text-[var(--needs)] shadow-[var(--lift-1)]"
        >
          <div className="flex items-start gap-2">
            <ShieldAlert className="mt-0.5 size-4 shrink-0" />
            <span>{BEST_EFFORT_NOTICE}</span>
          </div>
          <Button
            size="sm"
            variant="ghost"
            className="h-6 px-2 text-2xs"
            data-testid="af-best-effort-dismiss"
            onClick={() => setBestEffortNotice(null)}
          >
            <X className="size-3" />
          </Button>
        </div>
      )}
      {empty ? (
        <div
          data-testid="af-cards-empty"
          className="space-y-3 rounded-[var(--r-lg)] border border-dashed border-[var(--line-2)] bg-[var(--sunk)] px-4 py-8 text-center text-xs text-[var(--fg3)]"
        >
          <p>등록된 AgentFlow 작업(카드)이 없습니다.</p>
          {capacityBadge && <div className="flex justify-center">{capacityBadge}</div>}
          {startButton}
        </div>
      ) : (
        <div className="lst ds-card-enter" data-testid="af-card-list">
          <div className="flex flex-wrap items-center justify-between gap-2 bg-[var(--sunk)] px-4 py-2.5 [box-shadow:inset_0_-1px_0_var(--line)]">
            <div className="flex flex-wrap items-center gap-2">
              <span className="t-3xs caps text-[var(--fg4)]">작업 카드 목록</span>
              {capacityBadge}
            </div>
            {startButton}
          </div>
          {cards.map((card) => {
            const run = card.run ? runMap.get(card.run) : undefined;
            const pr = card.run ? prMap.get(card.run) : undefined;
            const cancelTarget = card.request_id
              ? `req:${card.request_id}`
              : card.run
                ? `run:${card.run}`
                : `key:${card.key}`;
            const actionKey = `${projectId}:card:${card.key}:${cancelTarget}`;
            const cancelKey = `${projectId}:cancel:${card.key}:${cancelTarget}`;
            const cancelBusy = pending.has(cancelKey);
            return (
              <AfCardRow
                key={`${projectId}:${card.key}`}
                projectId={projectId}
                card={card}
                matchingRun={run}
                matchingPr={pr}
                capacity={capacity}
                grade={run?.scope?.grade ?? project?.scope?.grade ?? afState?.scope?.grade}
                containment={project?.scope?.containment ?? afState?.scope?.containment}
                selectedRunId={selectedRunId}
                onSelectRun={onSelectRun}
                onRestart={() => {
                  setStartRefusal(null);
                  setStartCard(card);
                }}
                busy={pending.has(actionKey) || cancelBusy}
                cancelBusy={cancelBusy}
                executeAf={executeAf(actionKey, cancelKey, card)}
                onRenderReport={(report) => void client.reportAfRender(report).catch(() => {})}
              />
            );
          })}
        </div>
      )}
      {startCard !== undefined && (
        <AfStartDialog
          projectId={projectId}
          card={startCard}
          presets={afState?.presets}
          activeCards={activeCards}
          refusalMessage={startRefusal}
          busy={pending.has(startKey)}
          bestEffortNotice={bestEffortEnv && !hasShownStartNotice}
          executeAf={executeAf(startKey)}
          onOpenChange={(open) => {
            if (!open) {
              setStartRefusal(null);
              setStartCard(undefined);
            }
          }}
        />
      )}
    </>
  );
}
