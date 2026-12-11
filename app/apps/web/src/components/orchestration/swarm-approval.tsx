import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

export function SwarmApproval({ projectId, updatedAt }: { projectId: string; updatedAt: string }) {
  const { t } = useI18n();
  const { orchestration } = useClient();
  const cache = useQueryClient();
  const queryKey = ["swarm-batches", projectId];
  const proposals = useQuery({
    queryKey: [...queryKey, updatedAt],
    queryFn: () => orchestration.proposedBatches(projectId),
  });
  const decide = useMutation({
    mutationFn: ({
      batchId,
      planSha,
      action,
    }: {
      batchId: string;
      planSha: string;
      action: "approve" | "reject";
    }) => orchestration.decideBatch(projectId, batchId, planSha, action),
    onSuccess: (result, { action }) => {
      if (result.dispatchError) {
        toast.error(result.dispatchError.message, {
          description: t("role.swarmStarted", {
            count: result.slices.filter((s) => s.afRunId).length,
          }),
        });
        return;
      }
      if (action === "reject") toast.success(t("role.swarmRejected"));
      else
        toast.info(
          t("role.swarmStarted", { count: result.slices.filter((s) => s.afRunId).length }),
        );
    },
    onError: (error) => toast.error(error.message),
    onSettled: () => cache.invalidateQueries({ queryKey }),
  });
  if (proposals.isError)
    return (
      <p role="alert" className="px-4 text-sm text-destructive">
        {t("role.swarmLoadError")}
      </p>
    );
  if (!proposals.data?.batches.length) return null;
  return (
    <section className="mx-auto max-h-64 w-full max-w-[46rem] overflow-auto px-4">
      {proposals.data.batches.map((batch) => (
        <article
          key={batch.planSha + batch.batchId}
          className="mb-2 space-y-2 rounded-lg border border-border bg-card p-3 text-sm"
        >
          <h3 className="font-semibold">{t("role.swarmReview")}</h3>
          <ul className="space-y-2">
            {batch.slices.map((slice) => (
              <li key={slice.ref} className="break-words">
                <strong>{slice.ref}</strong> · {slice.provider} / {slice.model} {slice.effort}
                <p className="whitespace-pre-wrap">{slice.task ?? t("role.swarmMissingTask")}</p>
                <div className="font-mono text-xs">{slice.ownedPaths.join(", ")}</div>
                <code>{slice.acceptanceCommand}</code>
              </li>
            ))}
          </ul>
          <div className="flex gap-2">
            {(["approve", "reject"] as const).map((action) => (
              <Button
                key={action}
                size="sm"
                variant={action === "approve" ? "default" : "outline"}
                disabled={
                  decide.isPending || (action === "approve" && batch.slices.some((s) => !s.task))
                }
                onClick={() =>
                  decide.mutate({ batchId: batch.batchId, planSha: batch.planSha, action })
                }
              >
                {t(action === "approve" ? "role.swarmApprove" : "role.swarmReject")}
              </Button>
            ))}
          </div>
        </article>
      ))}
    </section>
  );
}
