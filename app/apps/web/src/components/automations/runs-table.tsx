import type { AutomationRun, AutomationRunStatus } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ArrowUpRight, History, X } from "lucide-react";
import { useState } from "react";
import { EmptyState } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { useAutomationRuns, useAutomations } from "@/lib/automations";
import { ago, duration } from "@/lib/format";
import { cn } from "@/lib/utils";
import { RUN_STATUS, SKIP_REASON, TRIGGERED_BY } from "./meta";
import { useAutomationActions } from "./use-automation-actions";

const FILTERS: { id: AutomationRunStatus | "all"; label: string }[] = [
  { id: "all", label: "All" },
  { id: "running", label: "Running" },
  { id: "queued", label: "Queued" },
  { id: "skipped", label: "Skipped" },
  { id: "failed", label: "Failed" },
];

function RunRow({
  run,
  name,
  projectId,
  onCancel,
  showAutomation,
}: {
  run: AutomationRun;
  name: string;
  projectId: string;
  onCancel: () => void;
  showAutomation: boolean;
}) {
  const status = RUN_STATUS[run.status];
  const took =
    run.finishedAt && run.status !== "skipped"
      ? duration(Date.parse(run.finishedAt) - Date.parse(run.startedAt))
      : null;
  return (
    <div
      className={cn(
        "grid items-center gap-3 border-b border-border px-4 py-3 text-[12.5px] last:border-0",
        showAutomation
          ? "grid-cols-[112px_minmax(0,1fr)_96px_92px_86px_76px]"
          : "grid-cols-[84px_minmax(0,1fr)_auto] [&>[data-wide]]:hidden",
      )}
      data-testid="run-row"
      data-status={run.status}
    >
      <span className="flex items-center gap-2 text-2xs font-medium text-foreground/85">
        {run.status === "skipped" ? (
          <span
            aria-hidden="true"
            className="inline-block size-2 shrink-0 rounded-full bg-[var(--refusal,oklch(0.50_0.05_250))] dark:bg-[var(--refusal,oklch(0.705_0.05_250))]"
          />
        ) : (
          <StatusDot tone={status.tone} />
        )}
        <span
          className={cn(
            run.status === "skipped" &&
              "text-[var(--refusal,oklch(0.50_0.05_250))] dark:text-[var(--refusal,oklch(0.705_0.05_250))]",
          )}
        >
          {status.label}
        </span>
      </span>
      <span className="min-w-0">
        {showAutomation && (
          <Link
            to="/projects/$projectId/automations/$automationId"
            params={{ projectId, automationId: run.automationId }}
            className="block truncate font-semibold text-foreground hover:underline"
          >
            {name}
          </Link>
        )}
        <span className="mt-0.5 block truncate text-3xs text-muted-foreground">
          {run.skipReason ? (
            <span className="text-[var(--refusal,oklch(0.50_0.05_250))] dark:text-[var(--refusal,oklch(0.705_0.05_250))]">
              {SKIP_REASON[run.skipReason]}
            </span>
          ) : run.error ? (
            <span className="text-status-failed">{run.error.message}</span>
          ) : (
            (run.progress?.text ?? (run.purpose === name ? run.workKey : run.purpose))
          )}
        </span>
        {!showAutomation && (
          <span className="mt-0.5 block text-3xs text-muted-foreground/80">
            {TRIGGERED_BY[run.triggeredBy]} · {ago(run.startedAt)}
            {took && ` · ${took}`}
          </span>
        )}
      </span>
      <span data-wide className="text-2xs text-muted-foreground">
        {TRIGGERED_BY[run.triggeredBy]}
      </span>
      <span data-wide className="text-2xs text-muted-foreground tabular-nums" title={run.startedAt}>
        {ago(run.startedAt)}
      </span>
      <span data-wide className="text-right font-mono text-2xs text-foreground tabular-nums">
        {took ?? "—"}
      </span>
      <span className="flex justify-end">
        {run.status === "queued" ? (
          <Button
            size="xs"
            variant="ghost"
            className="text-3xs text-[var(--ember,var(--primary))] hover:text-[var(--ember,var(--primary))]"
            onClick={onCancel}
          >
            <X /> Cancel
          </Button>
        ) : run.sessionId ? (
          <Link
            to="/sessions/$sessionId"
            params={{ sessionId: run.sessionId }}
            className="flex items-center gap-0.5 text-3xs font-medium text-[var(--ember,var(--primary))] hover:underline"
            data-testid="run-session-link"
          >
            Session <ArrowUpRight className="size-3" />
          </Link>
        ) : null}
      </span>
    </div>
  );
}

/** Runs history (§10): status, trigger, skip reasons, the linked session, cancel queued. */
export function RunsTable({
  projectId,
  automationId,
  limit = 100,
}: {
  projectId: string;
  automationId?: string;
  limit?: number;
}) {
  const [filter, setFilter] = useState<AutomationRunStatus | "all">("all");
  const runs = useAutomationRuns({
    projectId,
    automationId,
    limit,
    ...(filter === "all" ? {} : { status: filter }),
  });
  const { data } = useAutomations(projectId);
  const actions = useAutomationActions(projectId);
  const nameOf = (id: string) =>
    data?.automations.find((i) => i.automation.id === id)?.automation.name ?? id;
  const list = runs.data ?? [];

  return (
    <div className="space-y-4">
      <div className={cn("flex flex-wrap items-center gap-2", automationId && "hidden")}>
        {FILTERS.map((f) => (
          <button
            key={f.id}
            type="button"
            aria-pressed={filter === f.id}
            onClick={() => setFilter(f.id)}
            className={cn(
              "inline-flex items-center rounded-full px-3 py-1 text-2xs font-semibold transition-colors",
              filter === f.id
                ? "bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                : "bg-[var(--s2,var(--muted))] text-foreground/80 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))] hover:bg-[var(--s3,var(--accent))] hover:text-foreground",
            )}
          >
            {f.label}
          </button>
        ))}
      </div>
      {list.length === 0 && !runs.isLoading ? (
        <div className="rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
          <EmptyState icon={<History />} title="No runs yet" className="py-14">
            Runs appear here when a schedule, an event or Run now fires, including skipped ones with
            the reason.
          </EmptyState>
        </div>
      ) : (
        <div
          className="overflow-hidden rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]"
          data-testid="runs"
        >
          {!automationId && (
            <div className="grid grid-cols-[112px_minmax(0,1fr)_96px_92px_86px_76px] items-center gap-3 border-b border-border px-4 py-2.5 text-3xs font-bold tracking-[0.07em] text-muted-foreground uppercase">
              <span>Status</span>
              <span>Automation</span>
              <span>Trigger</span>
              <span>Started</span>
              <span className="text-right">Duration</span>
              <span />
            </div>
          )}
          {list.map((run) => (
            <RunRow
              key={run.id}
              run={run}
              name={nameOf(run.automationId)}
              projectId={projectId}
              showAutomation={!automationId}
              onCancel={() => actions.cancelRun.mutate(run.id)}
            />
          ))}
        </div>
      )}
    </div>
  );
}
