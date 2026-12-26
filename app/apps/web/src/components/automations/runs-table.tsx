import type { AutomationRun, AutomationRunStatus } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ArrowUpRight, History, X } from "lucide-react";
import { type CSSProperties, useState } from "react";
import { EmptyState } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { useAutomationRuns, useAutomations } from "@/lib/automations";
import { ago, duration } from "@/lib/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { RUN_STATUS, SKIP_REASON, TRIGGERED_BY } from "./meta";
import { useAutomationActions } from "./use-automation-actions";

const FILTERS: readonly (AutomationRunStatus | "all")[] = [
  "all",
  "running",
  "queued",
  "skipped",
  "failed",
];

const SKIP_REASON_ENTRIES = Object.entries(SKIP_REASON) as [
  NonNullable<AutomationRun["skipReason"]>,
  MessageKey,
][];

const REFUSAL_TONE_STYLE = { "--tone": "var(--refusal)" } as CSSProperties;

function RunDetailLine({ run, name }: { run: AutomationRun; name: string }) {
  const { t } = useI18n();
  if (run.skipReason) {
    return (
      <span
        className="mt-0.5 block truncate t-3xs text-[var(--refusal)]"
        data-tone="refusal"
        data-skip-reason={run.skipReason}
      >
        {t(SKIP_REASON[run.skipReason])}
      </span>
    );
  }
  if (run.error) {
    return (
      <span className="mt-0.5 block truncate t-3xs text-[var(--failed)]">{run.error.message}</span>
    );
  }
  const text = run.progress?.text ?? (run.purpose === name ? run.workKey : run.purpose);
  if (!text) return null;
  return <span className="mt-0.5 block truncate t-3xs ink4">{text}</span>;
}

function RunActionCell({ run, onCancel }: { run: AutomationRun; onCancel: () => void }) {
  const { t } = useI18n();
  if (run.status === "queued") {
    return (
      <Button
        size="xs"
        variant="ghost"
        className="t-3xs text-[var(--ember)] hover:text-[var(--ember)]"
        onClick={onCancel}
      >
        <X /> {t("ambient.cancel")}
      </Button>
    );
  }
  if (run.sessionId) {
    return (
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: run.sessionId }}
        className="inline-flex items-center gap-0.5 t-3xs font-medium text-[var(--ember)] hover:underline"
        data-testid="run-session-link"
      >
        Session <ArrowUpRight className="size-3" />
      </Link>
    );
  }
  return null;
}

function RunTableRow({
  run,
  name,
  projectId,
  onCancel,
}: {
  run: AutomationRun;
  name: string;
  projectId: string;
  onCancel: () => void;
}) {
  const { lang, t } = useI18n();
  const status = RUN_STATUS[run.status];
  const took =
    run.finishedAt && run.status !== "skipped"
      ? duration(Date.parse(run.finishedAt) - Date.parse(run.startedAt), lang)
      : null;
  return (
    <tr
      data-testid="run-row"
      data-status={run.status}
      data-tone={status.tone}
      data-skip-reason={run.skipReason ?? undefined}
    >
      <td className="whitespace-nowrap">
        <span className="inline-flex items-center gap-2 t-2xs font-medium">
          <StatusDot tone={status.tone} />
          <span
            data-tone={status.tone}
            className={cn(
              run.status === "skipped"
                ? "text-[var(--refusal)]"
                : run.status === "failed"
                  ? "text-[var(--failed)]"
                  : "text-fg",
            )}
          >
            {t(status.label)}
          </span>
        </span>
      </td>
      <td className="min-w-[180px] whitespace-normal">
        <Link
          to="/projects/$projectId/automations/$automationId"
          params={{ projectId, automationId: run.automationId }}
          className="block truncate t-ui font-semibold text-fg hover:underline"
        >
          {name}
        </Link>
        <RunDetailLine run={run} name={name} />
      </td>
      <td className="whitespace-nowrap">{TRIGGERED_BY[run.triggeredBy]}</td>
      <td className="whitespace-nowrap tabular-nums" title={run.startedAt}>
        {ago(run.startedAt, lang)}
      </td>
      <td className="num">{took ?? "—"}</td>
      <td className="text-right whitespace-nowrap">
        <RunActionCell run={run} onCancel={onCancel} />
      </td>
    </tr>
  );
}

function CompactRunRow({
  run,
  name,
  onCancel,
}: {
  run: AutomationRun;
  name: string;
  onCancel: () => void;
}) {
  const { lang, t } = useI18n();
  const status = RUN_STATUS[run.status];
  const took =
    run.finishedAt && run.status !== "skipped"
      ? duration(Date.parse(run.finishedAt) - Date.parse(run.startedAt), lang)
      : null;
  return (
    <div
      className="grid grid-cols-[84px_minmax(0,1fr)_auto] items-center gap-3 px-3.5 py-2.5 shadow-[inset_0_-1px_0_var(--line)] last:shadow-none"
      data-testid="run-row"
      data-status={run.status}
      data-tone={status.tone}
      data-skip-reason={run.skipReason ?? undefined}
    >
      <span className="flex items-center gap-2 t-2xs font-medium">
        <StatusDot tone={status.tone} />
        <span
          data-tone={status.tone}
          className={cn(
            run.status === "skipped"
              ? "text-[var(--refusal)]"
              : run.status === "failed"
                ? "text-[var(--failed)]"
                : "text-fg",
          )}
        >
          {t(status.label)}
        </span>
      </span>
      <span className="min-w-0">
        <RunDetailLine run={run} name={name} />
        <span className="mt-0.5 block t-3xs ink4">
          {TRIGGERED_BY[run.triggeredBy]} · {ago(run.startedAt, lang)}
          {took && ` · ${took}`}
        </span>
      </span>
      <span className="flex justify-end">
        <RunActionCell run={run} onCancel={onCancel} />
      </span>
    </div>
  );
}

export function RunsTable({
  projectId,
  automationId,
  limit = 100,
}: {
  projectId: string;
  automationId?: string;
  limit?: number;
}) {
  const { t } = useI18n();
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
      {!automationId && (
        <div className="flex flex-wrap items-center gap-2">
          {FILTERS.map((f) => (
            <button
              key={f}
              type="button"
              aria-pressed={filter === f}
              onClick={() => setFilter(f)}
              className="chip"
            >
              <span>{t(f === "all" ? "status.run.all" : RUN_STATUS[f].label)}</span>
            </button>
          ))}
        </div>
      )}
      {list.length === 0 && !runs.isLoading ? (
        <div className="card">
          <EmptyState icon={<History />} title="No runs yet" className="py-14">
            Runs appear here when a schedule, an event or Run now fires, including skipped ones with
            the reason.
          </EmptyState>
        </div>
      ) : automationId ? (
        <div className="lst" data-testid="runs">
          {list.map((run) => (
            <CompactRunRow
              key={run.id}
              run={run}
              name={nameOf(run.automationId)}
              onCancel={() => actions.cancelRun.mutate(run.id)}
            />
          ))}
        </div>
      ) : (
        <div className="card overflow-x-auto" data-testid="runs">
          <table className="dt">
            <thead>
              <tr>
                <th>Status</th>
                <th>Automation</th>
                <th>Trigger</th>
                <th>Started</th>
                <th className="num">Duration</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {list.map((run) => (
                <RunTableRow
                  key={run.id}
                  run={run}
                  name={nameOf(run.automationId)}
                  projectId={projectId}
                  onCancel={() => actions.cancelRun.mutate(run.id)}
                />
              ))}
            </tbody>
          </table>
        </div>
      )}
      {!automationId && (
        <div className="space-y-3 pt-1" data-testid="skip-reasons-legend">
          <p className="measure t-2xs ink3">
            Skipped runs are not failures. They use the neutral refusal tone and always record why
            the run did not start.
          </p>
          <div className="space-y-2">
            <h3 className="t-title text-fg">Eight skip reasons</h3>
            <div className="flex flex-wrap items-center gap-2">
              {SKIP_REASON_ENTRIES.map(([reason, label]) => (
                <span
                  key={reason}
                  className="badge"
                  data-tone="refusal"
                  data-skip-reason={reason}
                  style={REFUSAL_TONE_STYLE}
                >
                  <span>{t(label)}</span>
                </span>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
