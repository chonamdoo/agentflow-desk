import type { WorkTask } from "@codeden/contracts";
import { RotateCcw } from "lucide-react";
import { ProviderMark } from "@/components/common/bits";
import { PlanWorkflow } from "@/components/orchestration/plan-workflow";
import { Badge, Button } from "@/components/ui/design-system";
import type { SwarmBatchDetail, SwarmBatchSliceDetail } from "@/lib/api/feature-apis";
import { useI18n } from "@/lib/i18n";
import { kindLabel } from "@/lib/work-tasks";
import { startDraft } from "./start-draft";

function PlanSlice({ slice, task }: { slice: SwarmBatchSliceDetail; task: WorkTask | undefined }) {
  const { t } = useI18n();
  const kind = kindLabel(task?.kind, t);
  const after = task?.waitingFor.map((other) => other.title ?? other.ref) ?? [];
  return (
    <li
      data-testid={`swarm-slice-${slice.ref}`}
      className="flex items-start gap-3 border-t border-line py-2.5 first:border-t-0"
    >
      <ProviderMark provider={slice.provider} className="mt-0.5 size-5" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="font-medium break-words text-fg">{task?.title ?? slice.ref}</p>
        <p className="text-2xs text-fg3">
          {[kind, slice.provider, slice.model, slice.effort].filter(Boolean).join(" · ")}
        </p>
        <p className="text-2xs whitespace-pre-wrap text-fg2">
          {slice.task ?? t("role.swarmMissingTask")}
        </p>
        <PlanWorkflow sliceRef={slice.ref} workflow={slice.composition} />
        {slice.ownedPaths.length > 0 ? (
          <p className="text-2xs text-fg3">
            {t("work.planPaths")} <code className="font-mono">{slice.ownedPaths.join(", ")}</code>
          </p>
        ) : null}
        {slice.acceptanceCommand ? (
          <p className="text-2xs text-fg3">
            {t("work.planCheck")} <code className="font-mono">{slice.acceptanceCommand}</code>
          </p>
        ) : null}
      </div>
      {after.length > 0 ? (
        <Badge tone="idle" plain className="max-w-40 shrink-0">
          {t("work.planAfter", { names: after.join(", ") })}
        </Badge>
      ) : null}
    </li>
  );
}

export function WorkPlanCard({
  batch,
  tasks,
  sessionId,
  disabled,
  onDecide,
  onRefresh,
  refreshing,
}: {
  batch: SwarmBatchDetail;
  tasks: readonly WorkTask[];
  sessionId: string;
  disabled: boolean;
  onDecide: (action: "approve" | "reject") => void;
  onRefresh?: () => void;
  refreshing?: boolean;
}) {
  const { t } = useI18n();
  const incomplete = batch.slices.some((slice) => !slice.task);
  const title = t("work.planTitle", { count: batch.slices.length });
  return (
    <article
      aria-label={title}
      data-testid={`swarm-batch-${batch.batchId}`}
      data-batch-state={batch.state}
      className="mb-2 rounded-[var(--r-xl)] border border-line-2 bg-s1 p-4 text-sm text-fg shadow-[var(--lift-1)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="font-semibold">{title}</h3>
        {onRefresh && (
          <Button
            size="xs"
            variant="ghost"
            data-testid="swarm-batch-refresh"
            disabled={refreshing}
            onClick={onRefresh}
          >
            <RotateCcw className={refreshing ? "animate-spin" : undefined} />
            {t("role.swarmRefresh")}
          </Button>
        )}
      </div>
      <p className="text-2xs text-fg3">{t("work.planBody")}</p>
      <ul className="mt-2">
        {batch.slices.map((slice) => (
          <PlanSlice
            key={slice.ref}
            slice={slice}
            task={tasks.find((task) => task.batchId === batch.batchId && task.ref === slice.ref)}
          />
        ))}
      </ul>
      <div className="mt-3 flex flex-wrap gap-2">
        <Button
          size="sm"
          data-testid="swarm-batch-approve"
          disabled={disabled || incomplete}
          onClick={() => onDecide("approve")}
        >
          {t("work.planStart")}
        </Button>
        <Button
          size="sm"
          variant="outline"
          data-testid="swarm-batch-reject"
          disabled={disabled}
          onClick={() => onDecide("reject")}
        >
          {t("work.planSingle")}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          onClick={() => startDraft(sessionId, t("work.planReviseDraft"))}
        >
          {t("work.planRevise")}
        </Button>
      </div>
    </article>
  );
}
