import {
  type FactoryItem,
  type FactorySpecDecisionRequest,
  SPEC_FEEDBACK_MAX,
  type SpecApproval,
  specChangesUnsent,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Check, MessageSquareWarning, PencilLine } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { SectionLabel } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Textarea } from "@/components/ui/textarea";
import { useClient } from "@/lib/api";
import { factoryKeys, useFactoryItem } from "@/lib/factory";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useConnectionStore } from "@/stores/connection";

/**
 * The optional spec approval (§10.1, "Approve specs before building"): a feature's spec waits for
 * you after Analyze. Approve it and the agent builds it; ask for changes and it revises its
 * analysis first. Used on the item page and on the spec's inbox card.
 */

/**
 * Approve a spec that waits for you, or ask for changes (with what to change). The decision
 * carries the version shown, so one made on a spec the agent revised since is refused.
 */
export function SpecDecision({
  projectId,
  itemId,
  version,
  compact = false,
}: {
  projectId: string;
  itemId: string;
  /** The version of the spec shown (`SpecApproval.requestedAt`). */
  version: string;
  /** Smaller buttons, for an inbox card. */
  compact?: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const [asking, setAsking] = useState(false);
  const [feedback, setFeedback] = useState("");
  const decide = useMutation({
    mutationFn: (req: FactorySpecDecisionRequest) =>
      client.factory.decideSpec(projectId, itemId, { ...req, version }),
    onSuccess: (item, req) => {
      toast.success(
        req.decision === "approve"
          ? "Spec approved: the agent builds it next"
          : specChangesUnsent(item)
            ? t("factory.spec.changesSaved")
            : "Changes requested: the agent revises the spec",
      );
      setAsking(false);
      setFeedback("");
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
    },
    onError: (e: Error) => {
      toast.error("Couldn't record your decision", { description: e.message });
      // The spec changed or was decided meanwhile: show it as it is now.
      void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
    },
  });
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const locked = decide.isPending || viewOnly;
  const size = compact ? "sm" : "default";
  const text = feedback.trim();
  return (
    <div className="space-y-2" data-testid="spec-decision">
      <div className="flex flex-wrap gap-1.5">
        <Button
          size={size}
          variant="action"
          onClick={() => decide.mutate({ decision: "approve" })}
          disabled={locked}
        >
          <Check /> Approve spec
        </Button>
        <Button
          size={size}
          variant={asking ? "secondary" : "outline"}
          onClick={() => setAsking((v) => !v)}
          disabled={locked}
          aria-expanded={asking}
        >
          <PencilLine /> Request changes
        </Button>
      </div>
      {viewOnly && <p className="text-2xs text-muted-foreground">{t("factory.spec.viewOnly")}</p>}
      {asking && (
        <div className="space-y-1.5">
          <Textarea
            value={feedback}
            onChange={(e) => setFeedback(e.target.value)}
            maxLength={SPEC_FEEDBACK_MAX}
            placeholder={t("factory.spec.changesPlaceholder")}
            aria-label="What to change in the spec"
            className="min-h-20 text-[13px]"
            autoFocus
          />
          <Button
            size="sm"
            onClick={() => decide.mutate({ decision: "request_changes", feedback: text })}
            disabled={locked || !text}
          >
            Send to the agent
          </Button>
        </div>
      )}
    </div>
  );
}

/** Why a revised analysis decided not to build the feature after all. */
const NOT_BUILT: Record<string, string> = {
  already_done: "it is already possible",
  needs_info: "it needs more information",
  out_of_scope: "it is out of scope for the vision",
};

const BUILT = new Set<FactoryItem["stage"]>(["watching", "merged", "reverted"]);

/**
 * After a request for changes: the agent revises its analysis while the item is in building;
 * once it stopped, what the revision decided (or that it stopped before one was submitted).
 */
function ChangesRequested({ item, spec }: { item: FactoryItem; spec: SpecApproval }) {
  const { t } = useI18n();
  const asked = `Changes requested${spec.decidedAt ? ` ${ago(spec.decidedAt, "en")}` : ""}`;
  const inv = item.investigation;
  const notBuilt = inv?.kind === "analysis" && inv.outcome !== "implement";
  const unsent = spec.sentAt === null;
  const ran = item.stage !== "backlog" && (!!item.runId || BUILT.has(item.stage));
  const text = specChangesUnsent(item)
    ? t("factory.spec.changesSaved")
    : unsent && ran
      ? t("factory.spec.startedWithout")
      : item.stage === "building"
        ? `${asked}: the agent revises its analysis, then asks you again.`
        : item.stage === "backlog"
          ? t("factory.spec.asksAgain")
          : notBuilt
            ? `${asked}. The revised analysis decided not to build it: ${NOT_BUILT[inv.outcome] ?? inv.outcome}.`
            : unsent
              ? t("factory.spec.stoppedUnsent")
              : `${asked}. The item stopped before the agent submitted a revised spec.`;
  return (
    <p className="flex items-start gap-2">
      <MessageSquareWarning className="mt-0.5 size-3.5 shrink-0 text-status-waiting" />
      <span>
        {text}
        {spec.feedback && (
          <span className="mt-1 block text-2xs text-muted-foreground">{spec.feedback}</span>
        )}
      </span>
    </p>
  );
}

function SpecOutcome({ item, spec }: { item: FactoryItem; spec: SpecApproval }) {
  return spec.state === "changes_requested" ? (
    <ChangesRequested item={item} spec={spec} />
  ) : spec.state === "approved" ? (
    <p className="flex items-start gap-2">
      <Check className="mt-0.5 size-3.5 shrink-0 text-status-done" />
      <span>
        {spec.by === "auto"
          ? "Approved automatically: spec approval was turned off while it waited."
          : `Approved by you${spec.decidedAt ? ` ${ago(spec.decidedAt, "en")}` : ""}.`}
        {spec.rounds > 0 &&
          ` After ${spec.rounds} round${spec.rounds === 1 ? "" : "s"} of changes.`}
      </span>
    </p>
  ) : (
    <p className="text-muted-foreground">It was waiting for approval when the item stopped.</p>
  );
}

function specWaits(item: FactoryItem): boolean {
  return item.specApproval?.state === "pending" && item.stage === "building";
}

export function InboxSpecDecision({ projectId, itemId }: { projectId: string; itemId: string }) {
  const { t } = useI18n();
  const { data, error } = useFactoryItem(projectId, itemId);
  if (!data && error)
    return (
      <p role="alert" className="text-[length:var(--t-ui)] text-destructive">
        {t("factory.spec.loadFailed")} {error.message}
      </p>
    );
  if (!data) return <Skeleton className="h-8 w-56 rounded-md" />;
  const spec = data.item.specApproval;
  if (spec && specWaits(data.item))
    return (
      <SpecDecision projectId={projectId} itemId={itemId} version={spec.requestedAt} compact />
    );
  return (
    <div className="text-[length:var(--t-ui)]" data-testid="spec-outcome">
      {spec ? <SpecOutcome item={data.item} spec={spec} /> : t("factory.spec.notWaiting")}
    </div>
  );
}

/**
 * Where the item's spec is in its approval, on the item page: the decision controls while it
 * waits for you, then what was decided. Nothing for a spec that needed no approval.
 */
export function SpecApprovalCard({ item, projectId }: { item: FactoryItem; projectId: string }) {
  const spec = item.specApproval;
  if (!spec) return null;
  const waiting = specWaits(item);
  return (
    <section data-testid="spec-approval">
      <SectionLabel className="mb-2">Spec approval</SectionLabel>
      {waiting ? (
        <div className="space-y-3 rounded-xl border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_9%,var(--s1,var(--card)))] p-4 text-[13px] shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]">
          <p className="leading-relaxed">
            <span className="font-medium">The spec waits for you</span>
            <span className="text-muted-foreground">
              {" "}
              (submitted {ago(spec.requestedAt, "en")}). Read the analysis and the acceptance
              criteria above. Approve it and the agent builds it; ask for changes and it isn't built
              yet.
            </span>
          </p>
          {spec.feedback && (
            <p className="text-2xs text-muted-foreground">
              You asked earlier: <span className="text-foreground">{spec.feedback}</span>
            </p>
          )}
          <SpecDecision projectId={projectId} itemId={item.id} version={spec.requestedAt} />
        </div>
      ) : (
        <div className="rounded-xl border border-border bg-card p-4 text-[13px]">
          <SpecOutcome item={item} spec={spec} />
        </div>
      )}
    </section>
  );
}
