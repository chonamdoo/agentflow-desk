import type { AfCard } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import type { ExecuteAf } from "./af-card-actions";
import { AfCardRow } from "./af-card-row";
import { afPendingMessage } from "./af-feedback";
import { AfStartDialog } from "./af-start-dialog";

export { cardStateBadgeClass } from "./af-card-row";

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
  const [busy, setBusy] = useState(false);
  const [startCard, setStartCard] = useState<AfCard | null | undefined>(undefined);
  const project = afState?.projects.find((p) => p.id === projectId);
  const cards = project?.cards ?? afState?.cards.filter((card) => card.project === projectId) ?? [];
  const runs = project?.runs ?? afState?.runs.filter((run) => run.project === projectId) ?? [];
  const runMap = new Map(runs.map((run) => [run.run, run]));
  const empty = cards.length === 0 && runs.length === 0;

  const executeAf: ExecuteAf = async (op, body, successMsg) => {
    setBusy(true);
    try {
      const result = await client.afOp(op, body);
      await queryClient.refetchQueries({ queryKey: snapshotKey });
      if (result.code === 4 && op === "resume") {
        toast.warning("정리가 남아 있어 작업을 재개하지 못했습니다.");
      } else if (result.code === 4) {
        toast.info(afPendingMessage(op));
      } else {
        toast.success(successMsg);
      }
      return result.code === 0;
    } catch (err) {
      toast.error("조작 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
      return false;
    } finally {
      setBusy(false);
    }
  };

  const startButton = (
    <Button
      size="sm"
      variant="outline"
      data-testid="af-action-new-task"
      onClick={() => setStartCard(null)}
    >
      <Plus className="mr-1 size-3" />새 작업 시작
    </Button>
  );

  return (
    <>
      {empty ? (
        <div
          data-testid="af-cards-empty"
          className="rounded-xl border border-dashed border-border px-4 py-8 text-center text-xs text-muted-foreground space-y-3"
        >
          <p>등록된 AgentFlow 작업(카드)이 없습니다.</p>
          {startButton}
        </div>
      ) : (
        <div className="space-y-3" data-testid="af-card-list">
          <div className="flex items-center justify-between pb-1">
            <span className="text-xs font-medium text-muted-foreground">작업 카드 목록</span>
            {startButton}
          </div>
          {cards.map((card) => {
            const run = card.run ? runMap.get(card.run) : undefined;
            return (
              <AfCardRow
                key={card.key}
                projectId={projectId}
                card={card}
                matchingRun={run}
                grade={run?.scope?.grade ?? project?.scope?.grade}
                containment={run?.scope?.containment ?? project?.scope?.containment}
                selectedRunId={selectedRunId}
                onSelectRun={onSelectRun}
                onRestart={() => setStartCard(card)}
                busy={busy}
                executeAf={executeAf}
              />
            );
          })}
        </div>
      )}
      {startCard !== undefined && (
        <AfStartDialog
          projectId={projectId}
          card={startCard}
          busy={busy}
          executeAf={executeAf}
          onOpenChange={(open) => {
            if (!open) setStartCard(undefined);
          }}
        />
      )}
    </>
  );
}
