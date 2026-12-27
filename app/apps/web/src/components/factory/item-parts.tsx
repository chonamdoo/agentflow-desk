import {
  type FactoryItem,
  type FactoryItemCost,
  type MergeCheck,
  type Session,
  stoppedRetry,
  WorkType,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { AlertTriangle, Check, Clock, Minus, ShieldAlert, UserCheck, X } from "lucide-react";
import { toast } from "sonner";
import { SectionLabel } from "@/components/common/bits";
import { Markdown } from "@/components/thread/markdown";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import { factoryKeys } from "@/lib/factory";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSessionLookups } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { CheckPill } from "./factory-columns";
import { costFact, costTitle, hasCost } from "./item-cost";
import { CHECK_HELP, OUTCOME_LABEL, TYPE_LABEL } from "./meta";
import { RetryButton } from "./retry-button";

export function SessionLink({ id, label }: { id: string | null; label: string }) {
  if (!id) return <span className="text-fg3">{label === "session" ? "—" : label}</span>;
  return (
    <Link
      to="/sessions/$sessionId"
      params={{ sessionId: id }}
      className="text-fg underline decoration-[var(--line-2)] underline-offset-2 hover:decoration-current"
    >
      {label}
    </Link>
  );
}

function sessionRole(s: Session): string {
  if (s.workKey.startsWith("factory:review:")) return "Reviewer";
  if (s.workKey.startsWith("factory:integrate:")) return "Integrator";
  return "Builder";
}

export function EarlierSessions({ item }: { item: FactoryItem }) {
  const current = new Set([item.builderSessionId, item.reviewerSessionId]);
  const ids = item.sessionIds.filter((id) => !current.has(id));
  const sessions = useSessionLookups(ids);
  if (ids.length === 0) return null;
  return (
    <div className="space-y-1 text-xs" data-testid="item-earlier-sessions">
      <p className="text-fg3">Earlier sessions</p>
      <ul className="space-y-0.5">
        {ids.map((id) => {
          const s = sessions.get(id);
          return (
            <li key={id} className="flex items-baseline justify-between gap-3">
              <SessionLink id={id} label={s ? `${sessionRole(s)} · ${s.provider}` : "Session"} />
              {s && (
                <span
                  className={cn(
                    "text-3xs",
                    s.status === "failed" ? "text-[var(--failed)]" : "text-fg4",
                  )}
                >
                  {s.status}
                  {s.archivedAt && " · archived"}
                </span>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export function CostValue({ cost }: { cost: FactoryItemCost | null }) {
  const { t } = useI18n();
  if (!hasCost(cost)) return <span className="text-fg3">{t("usage.cost.noUsageYet")}</span>;
  return (
    <span className="tabular-nums" title={costTitle(cost)} data-testid="item-cost">
      {costFact(cost)}
    </span>
  );
}

export function CheckRow({ check }: { check: MergeCheck }) {
  const protectedBoundary =
    check.name === "protected_paths" && (check.state === "fail" || check.escalate === true);
  const resultAttr = protectedBoundary
    ? "skip"
    : check.escalate
      ? "warn"
      : check.state === "pass"
        ? "ok"
        : check.state === "fail"
          ? "no"
          : "skip";

  return (
    <div
      className="check px-3.5"
      data-r={resultAttr}
      data-check-row={check.name}
      data-boundary={protectedBoundary ? "refusal" : undefined}
    >
      {protectedBoundary ? (
        <ShieldAlert className="m size-4 text-[var(--refusal)]" aria-hidden />
      ) : check.escalate ? (
        <AlertTriangle className="m size-4" aria-hidden />
      ) : check.state === "pass" ? (
        <Check className="m size-4" aria-hidden />
      ) : check.state === "fail" ? (
        <X className="m size-4" aria-hidden />
      ) : check.state === "pending" ? (
        <Clock className="m size-4" aria-hidden />
      ) : (
        <Minus className="m size-4" aria-hidden />
      )}
      <div className="min-w-0 space-y-1 text-2xs">
        <div className="flex flex-wrap items-center gap-2">
          <CheckPill check={check} />
          <p
            className={cn(
              "min-w-0",
              protectedBoundary
                ? "text-fg2"
                : check.state === "fail"
                  ? "text-[var(--failed)]"
                  : "text-fg2",
            )}
          >
            {check.detail ?? CHECK_HELP[check.name]}
          </p>
        </div>
        {protectedBoundary ? (
          <p className="flex items-center gap-1 text-[var(--refusal)]">
            <ShieldAlert className="size-3 shrink-0" aria-hidden /> Authority boundary: a human has
            to review and merge this
          </p>
        ) : check.escalate ? (
          <p className="flex items-center gap-1 text-[var(--needs)]">
            <AlertTriangle className="size-3 shrink-0" aria-hidden /> Escalated: a human has to
            review and merge this
          </p>
        ) : null}
      </div>
      <span className="shrink-0 font-mono text-3xs text-fg4">{ago(check.at, "en")}</span>
    </div>
  );
}

export function InvestigationCard({ item }: { item: FactoryItem }) {
  const inv = item.investigation;
  if (!inv) return null;
  const ok = inv.outcome === "reproduced" || inv.outcome === "implement";
  return (
    <section>
      <SectionLabel className="mb-2">
        {inv.kind === "reproduction" ? "Reproduction" : "Analysis"}
      </SectionLabel>
      <div className="card p-4 text-[length:var(--t-ui)]">
        <p className={cn("font-medium", ok ? "text-[var(--done)]" : "text-[var(--needs)]")}>
          {OUTCOME_LABEL[inv.outcome]}
        </p>
        <p className="mt-1 leading-relaxed text-fg2">{inv.summary}</p>
        {inv.testPath && (
          <p className="mt-2 text-2xs text-fg3">
            Test: <code className="font-mono text-fg2">{inv.testPath}</code>
          </p>
        )}
        {inv.details && (
          <div
            className="mt-3 border-t border-[var(--line)] pt-3"
            data-testid="investigation-details"
          >
            <Markdown>{inv.details}</Markdown>
          </div>
        )}
      </div>
    </section>
  );
}

export function ItemActions({ item, projectId }: { item: FactoryItem; projectId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const done = (title: string) => () => {
    toast.success(title);
    void queryClient.invalidateQueries({ queryKey: factoryKeys.all });
  };
  const fail = (title: string) => (e: Error) => toast.error(title, { description: e.message });
  const admit = useMutation({
    mutationFn: () => client.factory.admit(projectId, { itemId: item.id }),
    onSuccess: done("Let in: a person merges the result"),
    onError: fail("Couldn't let it in"),
  });
  const setType = useMutation({
    mutationFn: (type: WorkType) => client.factory.setType(projectId, { itemId: item.id, type }),
    onSuccess: done("Pipeline changed"),
    onError: fail("Couldn't change the pipeline"),
  });
  const notStarted = item.stage === "candidate" || item.stage === "backlog";
  if (item.stage === "ignored") {
    return (
      <Button
        size="sm"
        variant="action"
        className="w-full"
        onClick={() => admit.mutate()}
        disabled={admit.isPending}
      >
        <UserCheck /> Let the factory take it on
      </Button>
    );
  }
  const stopped = stoppedRetry(item);
  if (stopped) {
    const pr = stopped.pr;
    return (
      <div className="space-y-1.5">
        {stopped.label && <p className="text-2xs text-fg3">{stopped.label}</p>}
        <div className="flex gap-1.5">
          <RetryButton
            projectId={projectId}
            item={item}
            size="sm"
            variant="outline"
            className="flex-1"
          />
          {pr && (
            <RetryButton
              projectId={projectId}
              item={item}
              mode="rebuild"
              size="sm"
              variant="ghost"
            />
          )}
        </div>
        {pr && (
          <p className="text-3xs text-fg4">
            Retry sends #{pr.number} back to a fresh review; Rebuild starts over and replaces it.
          </p>
        )}
      </div>
    );
  }
  if (!notStarted) return null;
  return (
    <div className="space-y-1">
      <p className="text-3xs text-fg3">Pipeline</p>
      <fieldset className="flex gap-1 border-0 p-0" aria-label="Pipeline">
        {WorkType.options.map((t) => (
          <Button
            key={t}
            size="xs"
            variant={item.type === t ? "action" : "outline"}
            disabled={setType.isPending || item.type === t}
            onClick={() => setType.mutate(t)}
          >
            {TYPE_LABEL[t]}
          </Button>
        ))}
      </fieldset>
    </div>
  );
}
