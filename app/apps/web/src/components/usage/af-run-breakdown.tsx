import type { AfRunUsageRow, AfTaskUsageRow, UsageBreakdownResponse } from "@codeden/contracts";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { nullableCostText, tokens, tokensOrUnknown } from "./format";

export type AfRunGroupBy = "af_run" | "af_task";

const RUN_STATE_KEYS = new Map<string, MessageKey>([
  ["live", "status.afRun.live"],
  ["paused", "status.afRun.paused"],
  ["held", "status.afRun.held"],
  ["aborted", "status.afRun.aborted"],
]);

function runStateKey(row: AfRunUsageRow): MessageKey {
  if (row.completed) return "status.run.completed";
  return RUN_STATE_KEYS.get(row.runState ?? "") ?? "status.afRun.unfinished";
}

function SummaryStat({
  label,
  value,
  sub,
  testId,
}: {
  label: string;
  value: string;
  sub: string;
  testId?: string;
}) {
  return (
    <div className="stat min-w-0">
      <div className="l">{label}</div>
      <div className="v text-fg">
        <span className="tabular-nums" data-testid={testId}>
          {value}
        </span>
      </div>
      <div className="d truncate tabular-nums">{sub}</div>
    </div>
  );
}

function RunRows({ rows }: { rows: AfRunUsageRow[] }) {
  const { t } = useI18n();
  if (rows.length === 0) {
    return (
      <p className="py-6 text-center text-xs text-muted-foreground">
        No tracked run usage in this range.
      </p>
    );
  }
  return (
    <Table className="dt">
      <TableHeader>
        <TableRow className="hover:bg-transparent">
          <TableHead>Run</TableHead>
          <TableHead>Status</TableHead>
          <TableHead className="text-right">Tokens</TableHead>
          <TableHead className="text-right">Cost</TableHead>
          <TableHead className="text-right">Turns</TableHead>
          <TableHead className="text-right">Sessions</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row) => (
          <TableRow key={`${row.projectId ?? ""}:${row.afRun}`} data-testid="af-run-usage-row">
            <TableCell className="max-w-64">
              <div className="flex min-w-0 flex-col">
                <span className="truncate font-mono text-fg">{row.afRun}</span>
                {row.afTask && <span className="truncate text-2xs text-fg4">{row.afTask}</span>}
              </div>
            </TableCell>
            <TableCell>
              <span
                className={cn(
                  "chip px-2 py-0 text-3xs font-medium",
                  row.completed ? "text-[var(--done)]" : "text-fg3",
                )}
              >
                {t(runStateKey(row))}
              </span>
            </TableCell>
            <TableCell className="num text-fg2">
              {tokensOrUnknown(row.totalTokens, row.unknownTokenTurns)}
            </TableCell>
            <TableCell className="num font-medium">
              {nullableCostText(row.costUsd, row.knownCostUsd, row.estimatedCostUsd)}
            </TableCell>
            <TableCell className="num text-fg2">{row.turns.toLocaleString("en-US")}</TableCell>
            <TableCell className="num text-fg2">{row.sessions.toLocaleString("en-US")}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

function TaskRows({ rows }: { rows: AfTaskUsageRow[] }) {
  const { t } = useI18n();
  if (rows.length === 0) {
    return (
      <p className="py-6 text-center text-xs text-muted-foreground">
        No tracked task usage in this range.
      </p>
    );
  }
  return (
    <Table className="dt">
      <TableHeader>
        <TableRow className="hover:bg-transparent">
          <TableHead>Task</TableHead>
          <TableHead>Status</TableHead>
          <TableHead className="text-right">Runs</TableHead>
          <TableHead className="text-right">Tokens</TableHead>
          <TableHead className="text-right">Cost</TableHead>
          <TableHead className="text-right">Turns</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row) => (
          <TableRow
            key={`${row.projectId ?? ""}:${row.afRun}:${row.afTask}`}
            data-testid="af-task-usage-row"
          >
            <TableCell className="max-w-64">
              <div className="flex min-w-0 flex-col">
                <span className="truncate font-mono text-fg">{row.afTask}</span>
                {row.afRun && <span className="truncate text-2xs text-fg4">{row.afRun}</span>}
              </div>
            </TableCell>
            <TableCell>
              <span
                className={cn(
                  "chip px-2 py-0 text-3xs font-medium",
                  row.completed ? "text-[var(--done)]" : "text-fg3",
                )}
              >
                {t(row.completed ? "status.run.completed" : "status.afRun.unfinished")}
              </span>
            </TableCell>
            <TableCell className="num text-fg2">
              {row.completedRuns}/{row.runs}
            </TableCell>
            <TableCell className="num text-fg2">
              {tokensOrUnknown(row.totalTokens, row.unknownTokenTurns)}
            </TableCell>
            <TableCell className="num font-medium">
              {nullableCostText(row.costUsd, row.knownCostUsd, row.estimatedCostUsd)}
            </TableCell>
            <TableCell className="num text-fg2">{row.turns.toLocaleString("en-US")}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

export function AfRunBreakdownCard({
  breakdown,
  groupBy,
  onGroupBy,
  isError = false,
  errorMessage,
}: {
  breakdown: UsageBreakdownResponse | undefined;
  groupBy: AfRunGroupBy;
  onGroupBy: (next: AfRunGroupBy) => void;
  isError?: boolean;
  errorMessage?: string;
}) {
  useI18n();
  const summary = breakdown?.afRunSummary;
  const runs = breakdown?.afRuns ?? [];
  const tasks = breakdown?.afTasks ?? [];
  const perRunLabel =
    summary && summary.tokensPerCompletedRun !== null
      ? tokens(Math.round(summary.tokensPerCompletedRun))
      : "—";
  const perTaskLabel =
    summary && summary.tokensPerCompletedTask !== null
      ? tokens(Math.round(summary.tokensPerCompletedTask))
      : "—";
  const costLabel =
    summary && summary.turns > 0
      ? nullableCostText(summary.costUsd, summary.knownCostUsd, summary.estimatedCostUsd)
      : "—";
  const costSub =
    !summary || summary.turns === 0
      ? "No tracked turns"
      : summary.unpricedTurns > 0
        ? `${summary.unpricedTurns} unpriced turns`
        : "All turns priced";
  return (
    <section className="card overflow-hidden" data-testid="af-run-breakdown-card">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-5 py-3.5">
        <div className="mr-auto min-w-0">
          <h2 className="t-title text-fg">Run &amp; task token usage</h2>
        </div>
        <div role="tablist" aria-label="Run usage grouping" className="seg">
          {(
            [
              { id: "af_run", label: "By run" },
              { id: "af_task", label: "By task" },
            ] as const
          ).map((opt) => {
            const active = groupBy === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                role="tab"
                aria-selected={active}
                onClick={() => onGroupBy(opt.id)}
                className={cn(
                  "transition-colors hover:text-fg",
                  active &&
                    "bg-s2 font-semibold text-fg shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]",
                )}
              >
                {opt.label}
              </button>
            );
          })}
        </div>
      </div>
      {summary && (
        <div className="grid grid-cols-2 gap-3 border-b border-line px-5 py-4 md:grid-cols-4">
          <SummaryStat
            testId="tokens-per-completed-run"
            label="Tokens / completed run"
            value={perRunLabel}
            sub={`${summary.completedRuns} / ${summary.totalRuns} completed runs`}
          />
          <SummaryStat
            testId="tokens-per-completed-task"
            label="Tokens / completed task"
            value={perTaskLabel}
            sub={`${summary.completedTasks} / ${summary.totalTasks} completed tasks`}
          />
          <SummaryStat
            testId="af-run-total-tokens"
            label="Tracked run tokens"
            value={tokensOrUnknown(summary.totalTokens, summary.unknownTokenTurns)}
            sub={`${summary.turns.toLocaleString("en-US")} turns · ${summary.sessions.toLocaleString("en-US")} sessions`}
          />
          <SummaryStat
            testId="af-run-total-cost"
            label="Tracked run cost"
            value={costLabel}
            sub={costSub}
          />
        </div>
      )}
      <div className="overflow-x-auto">
        {isError ? (
          <p
            className="py-6 text-center text-xs text-destructive"
            data-testid="af-run-breakdown-error"
          >
            {errorMessage
              ? `Couldn't load run usage breakdown: ${errorMessage}`
              : "Couldn't load run usage breakdown."}
          </p>
        ) : groupBy === "af_run" ? (
          <RunRows rows={runs} />
        ) : (
          <TaskRows rows={tasks} />
        )}
      </div>
    </section>
  );
}
