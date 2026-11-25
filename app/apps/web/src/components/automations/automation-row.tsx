import type { AutomationListItem } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Clock, Hand, Pause, Play, Zap } from "lucide-react";
import { StatusDot } from "@/components/common/status-dot";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { stateIn, switchValue } from "@/lib/automations";
import { ago, until } from "@/lib/format";
import { cn } from "@/lib/utils";
import { OriginBadges } from "./detail-actions";
import { describeTrigger, RUN_STATUS, SKIP_REASON } from "./meta";
import type { useAutomationActions } from "./use-automation-actions";

export const triggerIcon = { cron: Clock, event: Zap, manual: Hand };

/** One automation in a project: trigger, next and last run, run now and its switch (§10). */
export function AutomationRow({
  item,
  projectId,
  actions,
  compact = false,
}: {
  item: AutomationListItem;
  projectId: string;
  actions: ReturnType<typeof useAutomationActions>;
  compact?: boolean;
}) {
  const a = item.automation;
  const state = stateIn(item, projectId);
  const on = switchValue(item, projectId);
  const Icon = triggerIcon[a.trigger.type];
  const last = item.lastRun;
  const blocked = on && state && !state.enabled;
  return (
    <div
      className="group flex items-center gap-3 border-b border-border px-4 py-3.5 transition-colors last:border-0 hover:bg-[var(--s2,var(--accent))]/50"
      data-testid="automation-row"
      data-automation={a.id}
    >
      <span
        className={cn(
          "flex size-7 shrink-0 items-center justify-center rounded-[var(--r-md,9px)] border border-border bg-[var(--s2,var(--surface))] text-muted-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]",
          state?.enabled &&
            "border-[color-mix(in_oklch,var(--ember,var(--primary))_35%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_10%,transparent)] text-[var(--ember,var(--primary))]",
        )}
      >
        <Icon className="size-3.5" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2">
          <Link
            to="/projects/$projectId/automations/$automationId"
            params={{ projectId, automationId: a.id }}
            className="truncate text-[12.5px] font-semibold tracking-[-0.005em] hover:underline"
          >
            {a.name}
          </Link>
          <OriginBadges item={item} />
          {state?.paused && (
            <span className="rounded-full bg-status-idle/15 px-2 py-0.5 text-3xs font-semibold text-status-idle shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--status-idle)_30%,transparent)]">
              Paused
            </span>
          )}
          {state?.enabledOverride != null && (
            <span className="rounded-full bg-[var(--s2,var(--muted))] px-2 py-0.5 text-3xs font-semibold text-muted-foreground shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
              Project override
            </span>
          )}
        </div>
        {!compact && a.description && (
          <p className="mt-0.5 truncate text-2xs text-muted-foreground">{a.description}</p>
        )}
        <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-2xs text-muted-foreground">
          <span>{describeTrigger(a.trigger)}</span>
          {state?.nextRunAt && (
            <span className="text-foreground/75">
              · next {until(state.nextRunAt)}
              {state.skipNextAt === state.nextRunAt && " (skipped)"}
            </span>
          )}
          {blocked && <span className="text-status-waiting">· off for this project</span>}
          {last && (
            <span
              className="flex items-center gap-1.5 text-3xs text-muted-foreground/85"
              title={last.purpose}
            >
              ·{" "}
              {last.status === "skipped" ? (
                <span
                  aria-hidden="true"
                  className="inline-block size-1.5 shrink-0 rounded-full bg-[var(--refusal,oklch(0.50_0.05_250))] dark:bg-[var(--refusal,oklch(0.705_0.05_250))]"
                />
              ) : (
                <StatusDot tone={RUN_STATUS[last.status].tone} className="size-1.5" />
              )}
              <span
                className={cn(
                  last.status === "skipped" &&
                    "text-[var(--refusal,oklch(0.50_0.05_250))] dark:text-[var(--refusal,oklch(0.705_0.05_250))]",
                )}
              >
                {RUN_STATUS[last.status].label}
                {last.skipReason && ` (${SKIP_REASON[last.skipReason].toLowerCase()})`}
              </span>{" "}
              {ago(last.startedAt)}
            </span>
          )}
        </div>
      </div>
      {!compact && state?.enabled && a.trigger.type !== "manual" && (
        <Button
          size="icon-xs"
          variant="ghost"
          className="text-muted-foreground opacity-0 group-hover:opacity-100 focus-visible:opacity-100 touch:opacity-100"
          aria-label={state.paused ? `Resume ${a.name}` : `Pause ${a.name}`}
          onClick={() => actions.pause.mutate({ id: a.id, paused: !state.paused })}
        >
          {state.paused ? <Play /> : <Pause />}
        </Button>
      )}
      <Button
        size="sm"
        variant="outline"
        className="h-7 text-2xs"
        disabled={actions.run.isPending || a.action.type === "triage"}
        title={a.action.type === "triage" ? "Triage runs when an issue opens" : "Run now"}
        onClick={() => actions.run.mutate({ id: a.id, name: a.name })}
      >
        <Play /> Run
      </Button>
      <Switch
        checked={on}
        onCheckedChange={(enabled) => actions.toggle.mutate({ item, enabled })}
        aria-label={`Enable ${a.name}`}
      />
    </div>
  );
}
